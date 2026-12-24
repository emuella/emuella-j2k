//! The part of HTTP/1.1 that a JPIP server needs (RFC 9110 and RFC 9112).
//!
//! Where those let a server be lenient about how a message is framed, this one
//! is not: a proxy in front of it must not see other requests than it does.

use std::{
    net::{IpAddr, Ipv6Addr},
    time::{SystemTime, UNIX_EPOCH},
};

/// A request without its body.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Head {
    /// The path without its first `/`, decoded.
    pub path: String,
    /// What follows `?` in the URL, as it was written.
    pub query: String,
    /// The length of the body, for a POST request.
    pub body: Option<usize>,
    /// The client waits to be asked for the body.
    pub expects: bool,
    /// The client knows HTTP/1.0 alone.
    pub old: bool,
    /// The connection ends with the response.
    pub close: bool,
    /// Media types, in lower case and without their parameters.
    pub accept: Vec<String>,
}

/// Where the first empty line ends, looking from `from` on.
pub(crate) fn head_end(bytes: &[u8], from: usize) -> Option<usize> {
    let from = from.saturating_sub(3);
    let at = bytes.get(from..)?.windows(4);
    at.into_iter()
        .position(|four| four == b"\r\n\r\n")
        .map(|at| from + at + 4)
}

/// Read a request line and its headers, up to and with the empty line. An error
/// is the status to answer with, and ends the connection.
pub(crate) fn parse(bytes: &[u8], most_headers: usize, hosts: &[String]) -> Result<Head, u16> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_suffix("\r\n\r\n").ok_or(400_u16)?;
    // A line break of any other form is a control character of its line.
    if text
        .replace("\r\n", "")
        .contains(|c: char| c.is_control() && c != '\t')
    {
        return Err(400);
    }
    let mut lines = text.split("\r\n");
    let mut line = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (line.next(), line.next(), line.next(), line.next())
    else {
        return Err(400);
    };
    let old = match version.strip_prefix("HTTP/").map(str::as_bytes) {
        Some(b"1.0") => true,
        Some([b'1', b'.', minor]) if minor.is_ascii_digit() => false,
        Some([major, b'.', minor]) if major.is_ascii_digit() && minor.is_ascii_digit() => {
            return Err(505);
        }
        _ => return Err(400),
    };
    let post = match method {
        "GET" => false,
        "POST" => true,
        "HEAD" | "OPTIONS" | "PUT" | "DELETE" | "PATCH" | "TRACE" | "CONNECT" => return Err(405),
        _ if is_token(method) => return Err(501),
        _ => return Err(400),
    };
    if lines.clone().count() > most_headers {
        return Err(431);
    }
    let (mut host, mut length, mut coded, mut form) = (None, None, false, true);
    let (mut close, mut expects, mut accept) = (old, false, Vec::new());
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400_u16)?;
        // A line that starts with a space, to go on with the one before, has no
        // name either.
        if !is_token(name) {
            return Err(400);
        }
        let value = value.trim_matches([' ', '\t']);
        let mut entries = value.split(',').map(|entry| {
            let entry = entry.split(';').next().unwrap_or_default();
            entry.trim_matches([' ', '\t']).to_ascii_lowercase()
        });
        match name.to_ascii_lowercase().as_str() {
            "host" if host.is_some() => return Err(400),
            "host" => host = Some(value),
            "content-length" => {
                let digits = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
                if length.is_some() || !digits {
                    return Err(400);
                }
                // A number with too many digits is too long a body too.
                length = Some(value.parse().unwrap_or(usize::MAX));
            }
            "transfer-encoding" => coded = true,
            "connection" => close |= entries.any(|entry| entry == "close"),
            "expect" if value.eq_ignore_ascii_case("100-continue") => expects = !old,
            "expect" => return Err(417),
            "content-type" => {
                form = entries.eq(["application/x-www-form-urlencoded".to_string()]);
            }
            "accept" => accept.extend(entries),
            _ => {}
        }
    }
    let (authority, path, query) = split_target(target).ok_or(400_u16)?;
    match authority.or(host) {
        Some(host) if is_ours(host, hosts) => {}
        Some(_) => return Err(421),
        None if old => {}
        None => return Err(400),
    }
    if host.is_none() && !old {
        return Err(400);
    }
    let body = match (post, coded, length) {
        // Which of the two holds is what a proxy may see in another way.
        (_, true, Some(_)) => return Err(400),
        (_, true, None) | (true, false, None) => return Err(411),
        (false, false, None | Some(0)) => None,
        (false, false, Some(_)) => return Err(400),
        (true, false, Some(_)) if !form => return Err(415),
        (true, false, Some(length)) => Some(length),
    };
    // Fields in both places have no order between them.
    if body.is_some() && !query.is_empty() {
        return Err(400);
    }
    Ok(Head {
        path: decode(path).ok_or(400_u16)?,
        query: query.into(),
        body,
        expects,
        old,
        close,
        accept,
    })
}

/// The authority of an absolute URL, the path without its first `/`, and the
/// query.
fn split_target(target: &str) -> Option<(Option<&str>, &str, &str)> {
    if target.contains(|c: char| !c.is_ascii_graphic() || c == '#') {
        return None;
    }
    let (authority, rest) = if target.starts_with('/') {
        (None, target)
    } else {
        let (scheme, rest) = target.split_once("://")?;
        if scheme.is_empty() || !scheme.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        let (authority, rest) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        (Some(authority), rest)
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some((authority, path.strip_prefix('/').unwrap_or(path), query))
}

/// Whether the server goes by this name. A page in a browser can have any name
/// of its own lead to a numeric address, but not another numeric address.
fn is_ours(host: &str, hosts: &[String]) -> bool {
    let name = match host.strip_prefix('[').and_then(|host| host.split_once(']')) {
        Some((address, port)) => {
            let port = port.is_empty() || port.strip_prefix(':').is_some_and(is_port);
            return port && address.parse::<Ipv6Addr>().is_ok();
        }
        None => match host.split_once(':') {
            Some((name, port)) if is_port(port) => name,
            Some(_) => return false,
            None => host,
        },
    };
    name.parse::<IpAddr>().is_ok()
        || name.eq_ignore_ascii_case("localhost")
        || hosts.iter().any(|ours| ours.eq_ignore_ascii_case(name))
}

fn is_port(port: &str) -> bool {
    port.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn is_token(text: &str) -> bool {
    let fits = |byte: u8| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte);
    !text.is_empty() && text.bytes().all(fits)
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        bytes.push(if first == b'%' {
            let (digits, after) = rest.split_at_checked(2)?;
            rest = after;
            let digit = |byte: u8| char::from(byte).to_digit(16);
            (digit(digits[0])? * 16 + digit(digits[1])?) as u8
        } else {
            first
        });
    }
    String::from_utf8(bytes).ok()
}

pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        417 => "Expectation Failed",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

/// How a response ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Body {
    None,
    Chunks,
    /// With the connection, for a client that does not know chunks.
    ToTheEnd,
}

pub(crate) fn response_head(
    status: u16,
    headers: &[(String, String)],
    body: Body,
    close: bool,
) -> Vec<u8> {
    let mut text = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    let mut put = |name: &str, value: &str| {
        for part in [name, ": ", value, "\r\n"] {
            text.push_str(part);
        }
    };
    put("Date", &date(SystemTime::now()));
    // What a response holds follows from what the client has.
    put("Cache-Control", "no-cache");
    for (name, value) in headers {
        put(name, value);
    }
    match body {
        Body::None => put("Content-Length", "0"),
        Body::Chunks => put("Transfer-Encoding", "chunked"),
        Body::ToTheEnd => {}
    }
    if status == 405 {
        put("Allow", "GET, POST");
    }
    if close {
        put("Connection", "close");
    }
    text.push_str("\r\n");
    text.into_bytes()
}

/// The form of a date that RFC 9110 5.6.7 has for new messages.
fn date(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (days, second) = (seconds / 86_400, seconds % 86_400);
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let (mut year, mut day) = (1970, days);
    while day >= 365 + u64::from(leap(year)) {
        day -= 365 + u64::from(leap(year));
        year += 1;
    }
    let lengths = [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 0;
    while day >= lengths[month] {
        day -= lengths[month];
        month += 1;
    }
    format!(
        "{}, {:02} {} {year} {:02}:{:02}:{:02} GMT",
        ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days % 7) as usize],
        day + 1,
        [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"
        ][month],
        second / 3600,
        second / 60 % 60,
        second % 60,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn read(text: &str) -> Result<Head, u16> {
        parse(text.as_bytes(), 8, &["pictures.test".into()])
    }
    fn get(target: &str) -> Result<Head, u16> {
        read(&format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n"))
    }

    #[test]
    fn a_target_has_a_path_and_a_query() {
        let parts = |target: &str| get(target).map(|head| (head.path, head.query));
        let of = |path: &str, query: &str| Ok((path.into(), query.into()));
        assert_eq!(parts("/"), of("", ""));
        assert_eq!(
            parts("/a%20b/c?fsiz=7,5&x=%31"),
            of("a b/c", "fsiz=7,5&x=%31")
        );
        assert_eq!(parts("/a?b?c"), of("a", "b?c"));
        assert_eq!(parts("http://127.0.0.1:81/a?b"), of("a", "b"));
        assert_eq!(parts("jpip://pictures.test?b"), of("", "b"));
        assert_eq!(parts("/..%2f..%2Fetc"), of("../../etc", ""));
        // The authority of the URL holds, whatever the header says.
        assert_eq!(parts("http://elsewhere.test/a"), Err(421));
        for bad in ["a", "*", "/a#b", "/%4", "/%g0", "/%ff", "://a/", "/\u{e9}"] {
            assert_eq!(parts(bad), Err(400), "{bad}");
        }
    }

    #[test]
    fn headers_say_how_the_request_goes_on() {
        let head = read(
            "POST /map HTTP/1.1\r\nhost:[::1]:80\r\ncontent-LENGTH:  12\t\r\nExpect: 100-Continue\r\n\
             Content-Type: application/x-www-form-urlencoded; charset=utf-8\r\n\
             Accept: image/jpt-stream;q=1, */*\r\nAccept: text/plain\r\nConnection: x, Close\r\n\r\n",
        );
        let accept = ["image/jpt-stream", "*/*", "text/plain"].map(String::from);
        assert_eq!(
            head,
            Ok(Head {
                path: "map".into(),
                query: String::new(),
                body: Some(12),
                expects: true,
                old: false,
                close: true,
                accept: accept.into(),
            })
        );
        let old = read("GET /map HTTP/1.0\r\n\r\n").unwrap();
        assert!(old.old && old.close);
        assert!(!get("/map").unwrap().close);
    }

    #[test]
    fn a_request_that_can_be_read_in_two_ways_is_refused() {
        let with = |headers: &str| {
            let head = ["POST /a HTTP/1.1\r\nHost: localhost\r\n", headers, "\r\n"].concat();
            read(&head).map(|head| head.body)
        };
        assert_eq!(with("Content-Length: 3\r\n"), Ok(Some(3)));
        for (headers, status) in [
            ("", 411),
            ("Transfer-Encoding: chunked\r\n", 411),
            ("Transfer-Encoding: chunked\r\nContent-Length: 3\r\n", 400),
            ("Content-Length: 3\r\nContent-Length: 3\r\n", 400),
            ("Content-Length: 3, 3\r\n", 400),
            ("Content-Length: +3\r\n", 400),
            ("Content-Length:\r\n", 400),
            ("Content-Length: 3\r\nHost: localhost\r\n", 400),
            ("Content-Length : 3\r\n", 400),
            ("Content-Length: 3\r\n more: 4\r\n", 400),
            ("Content-Length: 3\nmore: 4\r\n", 400),
            ("Content-Length: 3\rmore: 4\r\n", 400),
            ("Content-Length: 3\r\nmore\r\n", 400),
            ("Content-Length: 3\r\nmore: \0\r\n", 400),
            ("Content-Length: 3\r\nContent-Type: image/jp2\r\n", 415),
            ("Content-Length: 3\r\nExpect: more\r\n", 417),
        ] {
            assert_eq!(with(headers), Err(status), "{headers:?}");
        }
        let long = with("Content-Length: 99999999999999999999999\r\n");
        assert_eq!(long, Ok(Some(usize::MAX)));
        assert_eq!(with(&"a: b\r\n".repeat(9)), Err(431));
        let both = "POST /a?b=c HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\n\r\n";
        assert_eq!(read(both), Err(400));
        let body = "GET /a HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\n\r\n";
        assert_eq!(read(body), Err(400));
    }

    #[test]
    fn a_request_line_has_three_parts() {
        for (line, status) in [
            ("GET /a", 400),
            ("GET  /a HTTP/1.1", 400),
            ("GET /a HTTP/1.1 ", 400),
            (" GET /a HTTP/1.1", 400),
            ("GET\t/a\tHTTP/1.1", 400),
            ("GET /a HTTP/11", 400),
            ("GET /a http/1.1", 400),
            ("GET /a HTTP/2.0", 505),
            ("HEAD /a HTTP/1.1", 405),
            ("OPTIONS * HTTP/1.1", 405),
            ("get /a HTTP/1.1", 501),
            ("G,T /a HTTP/1.1", 400),
            ("", 400),
        ] {
            let head = [line, "\r\nHost: localhost\r\n\r\n"].concat();
            assert_eq!(read(&head), Err(status), "{line}");
        }
        assert!(read("GET /a HTTP/1.7\r\nHost: localhost\r\n\r\n").is_ok());
        assert_eq!(read("GET /a HTTP/1.1\r\n\r\n"), Err(400));
        let without = "GET http://localhost/a HTTP/1.1\r\n\r\n";
        assert_eq!(read(without), Err(400));
    }

    #[test]
    fn only_a_name_of_the_server_is_answered() {
        let hosts = ["pictures.test".to_string()];
        for ours in [
            "localhost",
            "LocalHost:7",
            "127.0.0.1",
            "10.1.2.3:99",
            "[::1]",
            "[::1]:7",
        ] {
            assert!(is_ours(ours, &hosts), "{ours}");
        }
        assert!(is_ours("Pictures.Test:7", &hosts));
        for other in [
            "",
            "elsewhere.test",
            "localhost.elsewhere.test",
            "[::1",
            "[a]",
            "::1",
            "localhost:a",
            "127.0.0.1.elsewhere.test",
            "[::1]a",
        ] {
            assert!(!is_ours(other, &hosts), "{other}");
        }
    }

    #[test]
    fn an_empty_line_ends_the_head_wherever_the_reads_were_cut() {
        let bytes = b"GET / HTTP/1.1\r\n\r\nrest\r\n\r\n";
        for from in 0..18 {
            assert_eq!(head_end(bytes, from), Some(18));
        }
        assert_eq!(head_end(&bytes[..17], 0), None);
        assert_eq!(head_end(b"", 0), None);
    }

    #[test]
    fn a_date_has_its_day_and_month() {
        let at = |seconds| date(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(at(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(at(951_782_399), "Mon, 28 Feb 2000 23:59:59 GMT");
        assert_eq!(at(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
        assert_eq!(at(1_798_761_599), "Thu, 31 Dec 2026 23:59:59 GMT");
        assert_eq!(at(1_798_761_600), "Fri, 01 Jan 2027 00:00:00 GMT");
    }
}
