#![no_main]

use emuella_j2k::{CodestreamSource, SliceSource, SourceError};
use emuella_jpip::{Decoder, StreamKind};
use emuella_jpip_http::{Catalogue, Server, ServerOptions};
use libfuzzer_sys::fuzz_target;
use std::{
    io::{ErrorKind, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        LazyLock,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

#[path = "support/jpip.rs"]
mod jpip;
#[path = "support/jpip_query.rs"]
mod jpip_query;
use jpip::*;

struct Shelf(&'static [u8]);

impl CodestreamSource for Shelf {
    fn len(&self) -> Result<u64, SourceError> {
        Ok(self.0.len() as u64)
    }
    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), SourceError> {
        SliceSource::new(self.0).read_exact_at(offset, destination)
    }
}

/// One server for all inputs, which keeps its sessions from one to the next.
static SERVER: LazyLock<Server> = LazyLock::new(|| {
    let mut catalogue = Catalogue::new();
    let ids = [ID, "b.1", "c.1"];
    for ((name, id), sample) in [NAME, "b c", "d/e"].iter().zip(ids).zip(SAMPLES.iter()) {
        catalogue.add(name, id, Shelf(sample)).expect("a sample");
    }
    let mut options = ServerOptions::default();
    let limits = &mut options.limits;
    limits.head_bytes = 2 << 10;
    limits.headers = 8;
    limits.body_bytes = 1 << 10;
    limits.queue_time = Duration::from_millis(20);
    limits.sessions.sessions = 4;
    limits.sessions.bins = 64;
    limits.sessions.idle = 1000;
    limits.message_bytes = 200;
    limits.response_bytes = 4 << 10;
    limits.response_steps = 200;
    Server::start(catalogue, options).expect("a server on the loopback interface")
});

/// Send this, and nothing after it, and take all that comes back.
fn exchange(bytes: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(SERVER.address()).expect("a connection");
    let time = Some(Duration::from_secs(20));
    stream.set_read_timeout(time).expect("a time");
    // The server may have closed the connection already.
    let _ = stream.write_all(bytes);
    let _ = stream.shutdown(Shutdown::Write);
    let mut answer = Vec::new();
    match stream.read_to_end(&mut answer) {
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            panic!("a connection that does not end")
        }
        _ => answer,
    }
}

// Whole connections to a server: every one ends, whatever comes is a response
// of HTTP, and the server goes on to serve others.
fuzz_target!(|data: &[u8]| {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let mut input = Input(data);
    let mut bytes = Vec::new();
    for _ in 0..input.byte() % 6 {
        let query = jpip_query::text(&mut input);
        let target = *input.one_of(&["a", "", "b%20c", "d/e", "../a", "%2fa"]);
        let end = *input.one_of(&["", "Connection: close\r\n", "Expect: 100-continue\r\n"]);
        let request = match input.byte() % 4 {
            0 => format!(
                "POST /{target} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n{end}\r\n{query}",
                query.len()
            ),
            1 => format!("HEAD /{target}?{query} HTTP/1.1\r\nHost: localhost\r\n{end}\r\n"),
            _ => format!("GET /{target}?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n{end}\r\n"),
        };
        bytes.extend(request.into_bytes());
    }
    input.spoil(&mut bytes);
    if bytes.is_empty() {
        bytes = input.0.to_vec();
    }
    let answer = exchange(&bytes);
    assert!(answer.is_empty() || answer.starts_with(b"HTTP/1.1 "));

    if COUNT.fetch_add(1, Ordering::Relaxed).is_multiple_of(64) {
        let answer = exchange(b"GET /a?fsiz=23,17 HTTP/1.0\r\n\r\n");
        assert!(answer.starts_with(b"HTTP/1.1 200 "));
        let body = answer.windows(4).position(|four| four == b"\r\n\r\n");
        let body = &answer[body.expect("the end of a head") + 4..];
        let mut decoder = Decoder::for_stream(StreamKind::Jpp, 1 << 10);
        decoder.push(body, |_| Ok(())).expect("messages");
        decoder.finish().expect("the end of a response");
    }
});
