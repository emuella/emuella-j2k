//! The part of HTTP/1.1 that a JPIP client needs (RFC 9110 and RFC 9112).
//!
//! A response whose length could be read in two ways is refused, and all that a
//! server can make long has a limit.

use crate::{
    client::{ClientError, ClientLimits},
    http::{head_end, is_token},
};
use std::{
    cell::Cell,
    io::{self, ErrorKind, Read, Write},
    net::{Ipv6Addr, TcpStream, ToSocketAddrs},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// A URL of the form `http://host:port/path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Url {
    /// The host as it is written, in brackets for an IPv6 address.
    pub host: String,
    pub port: u16,
    /// With its first `/`, and encoded as the caller has it.
    pub path: String,
    /// The host, and the port if the URL has one.
    pub authority: String,
}

impl Url {
    pub fn parse(text: &str) -> Option<Self> {
        let rest = match text.split_at_checked(7)? {
            (scheme, rest) if scheme.eq_ignore_ascii_case("http://") => rest,
            _ => return None,
        };
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let port_at = match authority.strip_prefix('[') {
            Some(rest) => {
                let end = rest.find(']')?;
                rest[..end].parse::<Ipv6Addr>().ok()?;
                end + 2
            }
            None => authority.find(':').unwrap_or(authority.len()),
        };
        let (host, port) = authority.split_at(port_at);
        let named = |c: char| c.is_ascii_alphanumeric() || "-._".contains(c);
        if host.is_empty() || !(host.starts_with('[') || host.chars().all(named)) {
            return None;
        }
        let port = match port {
            "" => 80,
            _ => {
                let digits = port.strip_prefix(':')?;
                let port = digits.bytes().all(|byte| byte.is_ascii_digit());
                port.then(|| digits.parse().ok())?
                    .filter(|port| *port > 0)?
            }
        };
        if !path
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !b"?#".contains(&byte))
        {
            return None;
        }
        Some(Self {
            host: host.into(),
            port,
            path: if path.is_empty() { "/" } else { path }.into(),
            authority: authority.into(),
        })
    }
}

/// How the end of a body is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Framing {
    Length(u64),
    Chunks,
    /// The connection ends with it.
    ToTheEnd,
}

/// The status line and headers of a response.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub framing: Framing,
    /// There is no other response after this one.
    pub close: bool,
}

impl Head {
    /// Read a head, up to and with the empty line.
    pub fn parse(bytes: &[u8], most_headers: usize) -> Result<Self, &'static str> {
        let text = std::str::from_utf8(bytes).map_err(|_| "a head that is not text")?;
        let text = text.strip_suffix("\r\n\r\n").unwrap_or(text);
        // A line break of any other form is a control character of its line.
        if text
            .replace("\r\n", "")
            .contains(|c: char| c.is_control() && c != '\t')
        {
            return Err("a control character in a head");
        }
        let mut lines = text.split("\r\n");
        let line = lines.next().unwrap_or_default();
        let (old, rest) = match line.split_at_checked(9) {
            Some(("HTTP/1.1 ", rest)) => (false, rest),
            Some(("HTTP/1.0 ", rest)) => (true, rest),
            _ => return Err("a status line of another protocol"),
        };
        let code = rest.split(' ').next().unwrap_or_default();
        let status = match code.as_bytes() {
            [b'1'..=b'5', b'0'..=b'9', b'0'..=b'9'] => code.parse().unwrap_or(500),
            _ => return Err("a malformed status"),
        };
        if lines.clone().count() > most_headers {
            return Err("too many headers");
        }
        let (mut length, mut coded, mut close) = (None, false, old);
        let mut headers = Vec::new();
        for line in lines {
            let (name, value) = line.split_once(':').ok_or("a malformed header")?;
            // Nor has a line that goes on with the one before a name.
            if !is_token(name) {
                return Err("a malformed header");
            }
            let value = value.trim_matches([' ', '\t']);
            match name.to_ascii_lowercase().as_str() {
                "content-length" => {
                    let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
                    if length.is_some() || !digits {
                        return Err("a malformed length");
                    }
                    length = Some(value.parse().unwrap_or(u64::MAX));
                }
                "transfer-encoding" if coded || old || !value.eq_ignore_ascii_case("chunked") => {
                    return Err("a transfer coding other than chunks");
                }
                "transfer-encoding" => coded = true,
                "connection" => {
                    close |= value.split(',').any(|entry| {
                        entry
                            .trim_matches([' ', '\t'])
                            .eq_ignore_ascii_case("close")
                    });
                }
                _ => {}
            }
            headers.push((name.to_string(), value.to_string()));
        }
        let framing = match (length, coded, status) {
            (Some(_), true, _) => return Err("a body with two lengths"),
            (_, _, 100..=199 | 204 | 304) => Framing::Length(0),
            (Some(length), false, _) => Framing::Length(length),
            (None, true, _) => Framing::Chunks,
            (None, false, _) => Framing::ToTheEnd,
        };
        Ok(Self {
            status,
            headers,
            framing,
            close: close || framing == Framing::ToTheEnd,
        })
    }

    /// The one value of a header.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self
            .headers
            .iter()
            .filter(|(header, _)| header.eq_ignore_ascii_case(name));
        found
            .next()
            .filter(|_| found.next().is_none())
            .map(|(_, value)| value.as_str())
    }
}

/// A connection, and what has come on it and is not read yet.
#[derive(Debug)]
pub(crate) struct Connection {
    stream: TcpStream,
    rest: Vec<u8>,
    at: usize,
}

/// The time that is left, or an error when there is none.
fn left(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ErrorKind::TimedOut.into());
    }
    Ok(left)
}

/// The flag that ends the waits of a client, if it has one.
#[derive(Clone, Copy)]
pub(crate) struct Stop<'a>(pub Option<&'a AtomicBool>);

impl Stop<'_> {
    /// How long a wait goes on before it looks at the flag.
    const LOOK: Duration = Duration::from_millis(50);

    pub fn check(self) -> Result<(), ClientError> {
        match self.0 {
            Some(stop) if stop.load(Ordering::SeqCst) => Err(ClientError::Stopped),
            _ => Ok(()),
        }
    }

    /// The part of a wait of `time` that ends before the next look.
    fn part(self, time: Duration) -> Duration {
        match self.0 {
            Some(_) => time.min(Self::LOOK),
            None => time,
        }
    }

    pub fn sleep(self, time: Duration) -> Result<(), ClientError> {
        let start = Instant::now();
        loop {
            self.check()?;
            let left = time.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(self.part(left));
        }
    }
}

/// Whether a read or a write ended because its time was up. What that looks like
/// depends on the system.
fn is_over(error: &io::Error) -> bool {
    match error.kind() {
        ErrorKind::WouldBlock => true,
        ErrorKind::TimedOut => cfg!(windows),
        _ => false,
    }
}

impl Connection {
    /// Connect to the first address of the host that answers.
    pub fn open(url: &Url, limits: &ClientLimits, deadline: Instant) -> io::Result<Self> {
        /// More than a host has unless it means harm.
        const MOST: usize = 8;
        let host = url.host.trim_matches(['[', ']']);
        let mut result = Err(ErrorKind::AddrNotAvailable.into());
        for address in (host, url.port).to_socket_addrs()?.take(MOST) {
            let time = left(deadline)?.min(limits.connect_time);
            match TcpStream::connect_timeout(&address, time) {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    return Ok(Self {
                        stream,
                        rest: Vec::new(),
                        at: 0,
                    });
                }
                Err(error) => result = Err(error),
            }
        }
        result
    }

    /// Whether another request can go out on it. Not if the server has closed
    /// it, or has sent what was not asked for.
    pub fn is_ready(&self) -> bool {
        let quiet = || -> io::Result<bool> {
            self.stream.set_nonblocking(true)?;
            let peeked = self.stream.peek(&mut [0]);
            self.stream.set_nonblocking(false)?;
            Ok(matches!(peeked, Err(error) if error.kind() == ErrorKind::WouldBlock))
        };
        self.rest[self.at..].is_empty() && quiet().unwrap_or(false)
    }

    pub fn send(
        &self,
        mut bytes: &[u8],
        deadline: Instant,
        stop: Stop<'_>,
    ) -> Result<(), ClientError> {
        while !bytes.is_empty() {
            stop.check()?;
            let left = left(deadline)?;
            // Windows does not say what a write has sent whose time was up, so
            // there it is not cut into parts. A request seldom has to wait.
            let time = if cfg!(windows) { left } else { stop.part(left) };
            self.stream.set_write_timeout(Some(time))?;
            match (&self.stream).write(bytes) {
                Ok(0) => return Err(io::Error::from(ErrorKind::WriteZero).into()),
                Ok(count) => bytes = &bytes[count..],
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if is_over(&error) && !cfg!(windows) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

/// One response on its way in.
pub(crate) struct Incoming<'a> {
    pub connection: &'a mut Connection,
    pub limits: &'a ClientLimits,
    pub deadline: Instant,
    pub stop: Stop<'a>,
    /// Counts every byte that comes.
    pub received: &'a mut u64,
    /// When the last message came. What is left of the body then is only its
    /// framing.
    pub ended: &'a Cell<Option<Instant>>,
    /// The bytes that may still come.
    pub budget: u64,
}

impl Incoming<'_> {
    /// Take in what has come, or wait for it. False when no more will.
    fn fill(&mut self) -> Result<bool, ClientError> {
        const PART: usize = 16 << 10;
        /// For the end of a body after its last message.
        const TAIL: Duration = Duration::from_secs(1);
        let until = match self.ended.get() {
            Some(ended) => self.deadline.min(ended + TAIL),
            None => self.deadline,
        };
        let Connection { stream, rest, at } = &mut *self.connection;
        rest.drain(..std::mem::take(at));
        let start = rest.len();
        let asked = Instant::now();
        let count = loop {
            self.stop.check()?;
            let quiet = self.limits.read_time.saturating_sub(asked.elapsed());
            if quiet.is_zero() {
                return Err(io::Error::from(ErrorKind::TimedOut).into());
            }
            let time = self.stop.part(left(until)?.min(quiet));
            stream.set_read_timeout(Some(time))?;
            rest.resize(start + PART, 0);
            let read = stream.read(&mut rest[start..]);
            rest.truncate(start + *read.as_ref().unwrap_or(&0));
            match read {
                Ok(count) => break count,
                // The next turn finds whether all the time is up.
                Err(error) if error.kind() == ErrorKind::Interrupted || is_over(&error) => {}
                Err(error) => return Err(error.into()),
            }
        };
        *self.received = self.received.saturating_add(count as u64);
        self.budget = (self.budget.checked_sub(count as u64))
            .ok_or(ClientError::Limit("the bytes of a response"))?;
        Ok(count > 0)
    }

    fn more(&mut self) -> Result<(), ClientError> {
        match self.fill()? {
            true => Ok(()),
            false => Err(io::Error::from(ErrorKind::UnexpectedEof).into()),
        }
    }

    fn held(&self) -> &[u8] {
        &self.connection.rest[self.connection.at..]
    }

    /// The head of the response, without those that say to wait for it.
    pub fn head(&mut self) -> Result<Head, ClientError> {
        let mut most = self.limits.head_bytes;
        loop {
            let mut looked = 0;
            let end = loop {
                match head_end(self.held(), looked) {
                    Some(end) if end <= most => break end,
                    None if self.held().len() < most => {}
                    _ => return Err(ClientError::Limit("the head of a response")),
                }
                looked = self.held().len();
                self.more()?;
            };
            let head = Head::parse(&self.held()[..end], self.limits.headers);
            let head = head.map_err(ClientError::Http)?;
            self.connection.at += end;
            most -= end;
            match head.status {
                101 => return Err(ClientError::Http("another protocol")),
                100..=199 => {}
                _ => return Ok(head),
            }
        }
    }

    /// A line of the framing in chunks, without its break.
    fn line(&mut self) -> Result<Vec<u8>, ClientError> {
        const MOST: usize = 1 << 10;
        loop {
            let held = self.held();
            if let Some(at) = held.windows(2).position(|two| two == b"\r\n") {
                let line = held[..at].to_vec();
                if line.iter().any(|byte| byte.is_ascii_control()) {
                    return Err(ClientError::Http("a malformed chunk"));
                }
                self.connection.at += at + 2;
                return Ok(line);
            }
            if held.len() > MOST {
                return Err(ClientError::Http("a malformed chunk"));
            }
            self.more()?;
        }
    }

    /// Give `count` bytes to `take`.
    fn run(
        &mut self,
        mut count: u64,
        take: &mut dyn FnMut(&[u8]) -> Result<(), ClientError>,
    ) -> Result<(), ClientError> {
        while count > 0 {
            if self.held().is_empty() {
                self.more()?;
            }
            let part = count.min(self.held().len() as u64);
            take(&self.held()[..part as usize])?;
            self.connection.at += part as usize;
            count -= part;
        }
        Ok(())
    }

    /// Give the whole body to `take`, a part at a time.
    pub fn body(
        &mut self,
        framing: Framing,
        take: &mut dyn FnMut(&[u8]) -> Result<(), ClientError>,
    ) -> Result<(), ClientError> {
        /// Lines after the last chunk.
        const TRAILERS: usize = 32;
        match framing {
            Framing::Length(length) => self.run(length, take),
            Framing::ToTheEnd => {
                while self.ended.get().is_none() {
                    if self.held().is_empty() {
                        self.more()?;
                    }
                    self.run(self.held().len() as u64, take)?;
                }
                Ok(())
            }
            Framing::Chunks => loop {
                let line = self.line()?;
                let digits = line.split(|byte| *byte == b';').next().unwrap_or_default();
                let digits = std::str::from_utf8(digits.trim_ascii_end()).unwrap_or_default();
                let size = u64::from_str_radix(digits, 16)
                    .ok()
                    .filter(|_| !digits.starts_with('+'))
                    .ok_or(ClientError::Http("a malformed chunk"))?;
                self.run(size, take)?;
                if size > 0 {
                    if !self.line()?.is_empty() {
                        return Err(ClientError::Http("a malformed chunk"));
                    }
                    continue;
                }
                for _ in 0..=TRAILERS {
                    if self.line()?.is_empty() {
                        return Ok(());
                    }
                }
                return Err(ClientError::Http("too many lines after the last chunk"));
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_read() {
        let url = |host: &str, port, path: &str, authority: &str| {
            Some(Url {
                host: host.into(),
                port,
                path: path.into(),
                authority: authority.into(),
            })
        };
        for (text, expected) in [
            (
                "http://a.test/b/c%20d",
                url("a.test", 80, "/b/c%20d", "a.test"),
            ),
            ("HTTP://a.test:81", url("a.test", 81, "/", "a.test:81")),
            ("http://[::1]:82/b", url("[::1]", 82, "/b", "[::1]:82")),
            ("http://[::1]/", url("[::1]", 80, "/", "[::1]")),
            ("https://a.test/b", None),
            ("a.test/b", None),
            ("http://", None),
            ("http:///b", None),
            ("http://a.test:/b", None),
            ("http://a.test:0/b", None),
            ("http://a.test:+1/b", None),
            ("http://a.test:65536/b", None),
            ("http://me@a.test/b", None),
            ("http://a.test/b?layers=1", None),
            ("http://a.test/b#c", None),
            ("http://a.test/b c", None),
            ("http://a.test/b\r\nHost: c", None),
            ("http://a.test/é", None),
            ("http://[::1/b", None),
            ("http://[a.test]/b", None),
            ("http://[::1]b/", None),
        ] {
            assert_eq!(Url::parse(text), expected, "{text}");
        }
    }

    fn read(text: &str) -> Result<Head, &'static str> {
        Head::parse([text, "\r\n\r\n"].concat().as_bytes(), 3)
    }

    #[test]
    fn the_length_of_a_body_is_read_in_one_way() {
        for (text, framing, close) in [
            (
                "HTTP/1.1 200 OK\r\ncontent-LENGTH:  7 ",
                Framing::Length(7),
                false,
            ),
            (
                "HTTP/1.1 200\r\nTransfer-Encoding: Chunked",
                Framing::Chunks,
                false,
            ),
            ("HTTP/1.1 200 OK", Framing::ToTheEnd, true),
            (
                "HTTP/1.0 200 OK\r\nContent-Length: 7",
                Framing::Length(7),
                true,
            ),
            ("HTTP/1.1 204 None", Framing::Length(0), false),
            (
                "HTTP/1.1 503 A\r\nContent-Length: 0\r\nConnection: a, Close",
                Framing::Length(0),
                true,
            ),
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999",
                Framing::Length(u64::MAX),
                false,
            ),
        ] {
            let head = read(text).unwrap();
            assert_eq!((head.framing, head.close), (framing, close), "{text}");
        }
        for text in [
            "",
            "HTTP/2 200 OK",
            "HTTP/1.1  200 OK",
            "HTTP/1.1 20 OK",
            "HTTP/1.1 600 OK",
            "HTTP/1.1 2x0 OK",
            "HTTP/1.1 200 OK\r\nA: 1\r\nB: 1\r\nC: 1\r\nD: 1",
            "HTTP/1.1 200 OK\r\nA : 1",
            "HTTP/1.1 200 OK\r\nA: 1\r\n more",
            "HTTP/1.1 200 OK\r\nA",
            "HTTP/1.1 200 OK\r\nA: 1\nB: 1",
            "HTTP/1.1 200 OK\r\nA: 1\0",
            "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 1",
            "HTTP/1.1 200 OK\r\nContent-Length: 1, 1",
            "HTTP/1.1 200 OK\r\nContent-Length: +1",
            "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
            "HTTP/1.0 200 OK\r\nTransfer-Encoding: chunked",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_header_that_is_there_twice_has_no_value() {
        let head = read("HTTP/1.1 200 OK\r\nA: 1\r\nB: 2\r\na: 3").unwrap();
        assert_eq!([head.header("A"), head.header("b")], [None, Some("2")]);
    }
}
