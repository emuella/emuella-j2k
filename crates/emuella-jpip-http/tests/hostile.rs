//! What clients that do not keep to the rules get, and what they cannot take.
mod common;

use common::*;
use emuella_jpip::{Decoder, EndReason, Event, Query, StreamKind};
use emuella_jpip_http::{
    Catalogue, CatalogueError, ClientError, ClientOptions, Server, ServerOptions,
};
use std::{
    io::{ErrorKind, Read, Write},
    net::{Shutdown, TcpStream},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

/// The status that answers these bytes, which end the connection.
fn last_status(server: &Server, bytes: impl AsRef<[u8]>) -> u16 {
    let mut client = Client::new(server);
    client.send(bytes);
    let response = client.read();
    assert_eq!(response.header("connection"), Some("close"));
    assert_eq!(response.header("content-length"), Some("0"));
    assert!(client.is_over());
    response.status
}

#[test]
fn a_target_is_found_in_the_catalogue_alone() {
    let mut catalogue = Catalogue::new();
    for name in ["", "/etc/passwd", "a\nb"] {
        let result = catalogue.add(name, "a", Shelf::new(file()));
        assert!(matches!(result, Err(CatalogueError::Name)), "{name:?}");
    }
    for id in ["", "0", "a b", "a\r\nb", "a,b", &"a".repeat(256)] {
        let result = catalogue.add("a", id, Shelf::new(file()));
        assert!(matches!(result, Err(CatalogueError::Id)), "{id:?}");
    }
    let result = catalogue.add("a", "a", Shelf::new(b"no image".to_vec()));
    assert!(matches!(result, Err(CatalogueError::Image(_))));
    assert!(catalogue.is_empty());
    catalogue.add("a", "a", Shelf::new(file())).unwrap();
    catalogue.add("b c", "b", Shelf::new(file())).unwrap();
    for (name, id) in [("a", "c"), ("c", "a")] {
        let result = catalogue.add(name, id, Shelf::new(file()));
        assert!(matches!(result, Err(CatalogueError::Taken)));
    }
    assert_eq!(catalogue.len(), 2);

    let server = Server::start(catalogue, ServerOptions::default()).unwrap();
    let mut client = Client::new(&server);
    let mut get = |target: &str| {
        client.send(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n"));
        let response = client.read();
        (
            response.status,
            response.header("jpip-tid").map(String::from),
        )
    };
    let is = |id: &str| (200, Some(id.to_string()));
    assert_eq!(get("/a"), is("a"));
    assert_eq!(get("/b%20c"), is("b"));
    assert_eq!(get("/c?target=b%20c"), is("b"));
    assert_eq!(get("/?tid=b"), (200, None));
    for nothing in [
        "/",
        "/c",
        "/b",
        "//a",
        "/a/",
        "/A",
        "/./a",
        "/%2e%2e/a",
        "/a%00",
        "/?tid=c",
        "/?tid=0",
        "/a?target=../a",
        "/a?target=/etc/passwd",
        "/a?target=file:///a",
        "/C:%5Ca",
    ] {
        assert_eq!(get(nothing), (404, None), "{nothing}");
    }
}

#[test]
fn malformed_requests_are_refused() {
    let server = serve(|limits| {
        limits.head_bytes = 2000;
        limits.headers = 5;
        limits.body_bytes = 100;
    });
    let host = "Host: localhost\r\n";
    let long = "a".repeat(3000);
    for (bytes, status) in [
        ("\0\0\0\0\r\n\r\n".into(), 400),
        ("\r\n\r\n\r\n".into(), 400),
        ("\u{16}\u{3}\u{1}\u{2}\r\n\r\n".into(), 400),
        (format!("GET / HTTP/1.1\r\n{host}{host}\r\n"), 400),
        (format!("GET / HTTP/3.0\r\n{host}\r\n"), 505),
        (format!("DELETE / HTTP/1.1\r\n{host}\r\n"), 405),
        (format!("BREW / HTTP/1.1\r\n{host}\r\n"), 501),
        ("GET / HTTP/1.1\r\nHost: elsewhere.test\r\n\r\n".into(), 421),
        (format!("GET /{long} HTTP/1.1\r\n{host}\r\n"), 414),
        (long.clone(), 414),
        (format!("GET / HTTP/1.1\r\n{host}a: {long}\r\n\r\n"), 431),
        (format!("GET / HTTP/1.1\r\n{}\r\n", host.repeat(6)), 431),
        (format!("POST / HTTP/1.1\r\n{host}\r\n"), 411),
        (
            format!("POST / HTTP/1.1\r\n{host}Content-Length: 101\r\n\r\n"),
            413,
        ),
        (
            format!("POST / HTTP/1.1\r\n{host}Content-Length: 1\r\n\r\n\u{ff}"),
            400,
        ),
        (
            format!("POST / HTTP/1.1\r\n{host}Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n"),
            411,
        ),
    ] {
        // The last but one is not text.
        let mut bytes = bytes.into_bytes();
        if bytes.ends_with("\u{ff}".as_bytes()) {
            bytes.truncate(bytes.len() - 2);
            bytes.push(0xff);
        }
        let shown = String::from_utf8_lossy(&bytes[..bytes.len().min(80)]).into_owned();
        assert_eq!(last_status(&server, &bytes), status, "{shown:?}");
    }
    // A refusal of what a request asks for does not end the connection.
    let mut client = Client::new(&server);
    for (fields, status) in [
        ("fsiz=1", 400),
        ("fsiz=1,1&fsiz=1,1", 400),
        ("nothing=1", 400),
        ("fsiz=1,+1", 400),
        ("fsiz=99999999999999999999,1", 501),
        ("upload=image/jp2", 501),
        ("subtarget=0-99", 501),
        ("stream=1", 501),
        ("cid=unheard", 503),
        ("cclose=unheard", 503),
        ("target=unheard", 404),
        ("type=image/jpeg", 415),
        ("cnew=http&model=t9c9r9p9:L3,P99999:L1&fsiz=1,1", 200),
        ("model=t9c9r9p9:L3,P99999:L1,t0-3c0-2r*p*:L1&fsiz=1,1", 200),
    ] {
        let response = client.get(fields);
        assert_eq!(response.status, status, "{fields}");
        assert_eq!(response.header("connection"), None);
    }
    let kinds = vec!["jp2h"; 65].join(";");
    assert_eq!(client.get(&format!("metareq=[{kinds}]")).status, 501);
}

#[test]
fn a_form_and_old_clients_are_served() {
    let server = serve(|_| {});
    let mut client = Client::new(&server);
    let body = client.get(WHOLE).body;
    // Two at once, and one whose client waits to be asked for the rest.
    let fields = format!("target={NAME}&{WHOLE}");
    let post = format!(
        "POST /elsewhere HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n",
        fields.len()
    );
    client.send(format!("{post}\r\n{fields}{post}\r\n{fields}"));
    assert_eq!(client.read().body, body);
    assert_eq!(client.read().body, body);
    client.send(format!("{post}Expect: 100-continue\r\n\r\n"));
    let line = b"HTTP/1.1 100 Continue\r\n\r\n";
    while client.rest.len() < line.len() {
        let mut byte = [0];
        client.stream.read_exact(&mut byte).unwrap();
        client.rest.push(byte[0]);
    }
    assert_eq!(client.rest, line);
    client.rest.clear();
    client.send(&fields);
    assert_eq!(client.read().body, body);

    client.send(format!("GET /{NAME}?{WHOLE} HTTP/1.0\r\n\r\n"));
    let old = client.read();
    assert_eq!(old.header("transfer-encoding"), None);
    assert_eq!(
        (old.header("connection"), &old.body),
        (Some("close"), &body)
    );
    assert!(client.is_over());
    // One byte at a time is slow, and no fault.
    let mut client = Client::new(&server);
    for byte in format!("\r\nGET /{NAME} HTTP/1.1\r\nHost: localhost\r\n\r\n").bytes() {
        client.send([byte]);
    }
    assert_eq!(client.read().status, 200);
}

#[test]
fn slow_clients_do_not_stay() {
    let server = serve(|limits| {
        limits.request_time = Duration::from_millis(200);
        limits.idle_time = Duration::from_millis(400);
    });
    assert_eq!(last_status(&server, "GET / HTTP/1.1\r\n"), 408);
    let half = "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 9\r\n\r\ntarget";
    assert_eq!(last_status(&server, half), 408);
    assert!(Client::new(&server).is_over());
    let mut client = Client::new(&server);
    assert_eq!(client.get("").status, 200);
    assert!(client.is_over());
}

/// A client that takes nothing in is let go after a while. What did not go out
/// then does not count as sent.
#[test]
fn a_client_that_does_not_read_is_let_go() {
    let server = serve_shelf(Shelf::new(noisy_file()), |limits| {
        limits.write_time = Duration::from_millis(300);
        limits.connections = 1;
    });
    let mut idle = Client::new(&server);
    let opened = idle.get("cnew=http");
    let cid = opened.header("jpip-cnew").unwrap()[4..]
        .split(',')
        .next()
        .unwrap();
    ask_for_too_much(&mut idle, &format!("cid={cid}&wait=yes"));
    // An answer is on its way, and stays unread.
    let mut first = [0; 13];
    let count = idle.stream.peek(&mut first).unwrap();
    assert_eq!(first[..count], b"HTTP/1.1 200 "[..]);
    let start = Instant::now();
    loop {
        // One that is turned away has its answer all the same.
        let mut stream = TcpStream::connect(server.address()).unwrap();
        let request = format!("GET /{NAME} HTTP/1.0\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        if bytes.starts_with(b"HTTP/1.1 200 ") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(40));
        std::thread::sleep(Duration::from_millis(50));
    }

    // What did go out is here, and the last response has no end. Each has
    // everything, so only the last counts.
    let mut bytes = Vec::new();
    // The requests that were not read come back as an error at the end. Windows
    // then drops what has come and was not taken yet.
    let ended = idle.stream.read_to_end(&mut bytes);
    let lost = cfg!(windows) && bytes.is_empty();
    if lost {
        assert_eq!(ended.unwrap_err().kind(), ErrorKind::ConnectionReset);
    }
    let (mut rest, mut responses, mut ended) = (&bytes[..], 0, true);
    let mut cache = empty_cache(StreamKind::Jpp);
    let mut decoder = Decoder::for_stream(StreamKind::Jpp, 1 << 20);
    while let Some(at) = rest.windows(2).position(|two| two == b"\r\n") {
        let line = std::str::from_utf8(&rest[..at]).unwrap();
        rest = &rest[at + 2..];
        if line.starts_with("HTTP/1.1 200 ") {
            assert!(ended);
            (responses, ended) = (responses + 1, false);
            cache = empty_cache(StreamKind::Jpp);
            decoder = Decoder::for_stream(StreamKind::Jpp, 1 << 20);
        }
        let Ok(size) = usize::from_str_radix(line, 16) else {
            continue;
        };
        let end = size.min(rest.len());
        let take = |event: Event<'_>| match event {
            Event::Data(message) => cache.insert(message),
            Event::End { .. } => {
                ended = true;
                Ok(())
            }
        };
        decoder.push(&rest[..end], take).unwrap();
        rest = &rest[end..];
    }
    assert!(lost || (1..REPEATS).contains(&responses), "{responses}");
    // Nothing is known of what was lost, so another channel starts anew.
    let channel = if lost {
        "cnew=http".into()
    } else {
        format!("cid={cid}")
    };
    let next = loop {
        let next = Client::new(&server).get(&format!("{NOISE}&{channel}"));
        // The one connection that there may be is that of the loop before.
        if next.status != 503 {
            break next;
        }
        assert!(start.elapsed() < Duration::from_secs(40));
        std::thread::sleep(Duration::from_millis(20));
    };
    let reason = take(&mut cache, StreamKind::Jpp, &next);
    assert_eq!(reason, EndReason::WindowDone);
    assert!(rebuild(&cache, StreamKind::Jpp).is_complete());
}

/// The answer comes before the request, which must not break the connection
/// before the answer is read.
#[test]
fn a_client_that_is_turned_away_gets_its_answer() {
    let server = serve(|limits| limits.connections = 1);
    let mut kept = Client::new(&server);
    assert_eq!(kept.get("").status, 200);
    for _ in 0..20 {
        let mut client = Client::new(&server);
        assert_eq!(client.stream.peek(&mut [0]).unwrap(), 1);
        for part in [
            format!("GET /{NAME} HTTP/1.1\r\n"),
            "Host: a\r\n\r\n".into(),
        ] {
            std::thread::sleep(Duration::from_millis(10));
            client.send(part);
        }
        std::thread::sleep(Duration::from_millis(10));
        let response = client.read();
        assert_eq!(response.status, 503);
        assert_eq!(response.header("connection"), Some("close"));
        assert_eq!(client.stream.read(&mut [0]).unwrap(), 0);
    }
    let url = format!("http://{}/{NAME}", server.address());
    let mut client = emuella_jpip_http::Client::new(&url, ClientOptions::default()).unwrap();
    let result = client.fetch(&Query::default());
    assert!(matches!(result, Err(ClientError::Status(503))));

    // Only a few of them stay open, so the first of many is closed.
    let mut crowd = [(); 40].map(|()| Client::new(&server));
    let start = Instant::now();
    while crowd[0].stream.write_all(b"a").is_ok() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(kept.get("").status, 200);
}

/// The window of all of [`noisy_file`].
const NOISE: &str = "fsiz=1000,1000";
const REPEATS: usize = 64;

/// A megabyte again and again, which is more than the buffers of the system
/// take in.
fn ask_for_too_much(client: &mut Client, fields: &str) {
    for _ in 0..REPEATS {
        client.ask(&format!(
            "{NOISE}&{fields}&model=-P5,-P4,-P3,-P2,-P1,-P0,-H0,-Hm,-M0"
        ));
    }
}

/// Noise, which does not get smaller.
fn noisy_file() -> Vec<u8> {
    use emuella_j2k::{
        GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode_general,
    };
    let mut state = 7_u32;
    let plane: Vec<u8> = std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    })
    .take(1_000_000)
    .collect();
    let component = GeneralEncodeComponent::new(8, false, &plane, 1000);
    let image = GeneralEncodeImage::new(1000, 1000, std::slice::from_ref(&component));
    encode_general(&image, &GeneralEncodeOptions::default()).unwrap()
}

#[test]
fn every_limit_holds() {
    // Connections, and requests on one.
    let server = serve(|limits| {
        limits.connections = 2;
        limits.requests = 2;
    });
    let mut kept = [(); 2].map(|()| Client::new(&server));
    assert_eq!(kept[0].get("").header("connection"), None);
    kept[1].get("");
    assert_eq!(Client::new(&server).read().status, 503);
    assert_eq!(kept[0].get("").header("connection"), Some("close"));
    assert!(kept[0].is_over());
    drop(server);

    // Sessions. The request is served without one.
    let server = serve(|limits| {
        limits.sessions.sessions = 2;
        limits.sessions.idle = 200;
    });
    let mut client = Client::new(&server);
    for _ in 0..2 {
        assert!(client.get("cnew=http").header("jpip-cnew").is_some());
    }
    let without = client.get("cnew=http");
    assert_eq!((without.status, without.header("jpip-cnew")), (200, None));
    std::thread::sleep(Duration::from_millis(300));
    assert!(client.get("cnew=http").header("jpip-cnew").is_some());
    drop(server);

    // Bytes and steps of a response.
    let ends = |server: &Server| {
        let response = Client::new(server).get(WHOLE);
        let (messages, end) = response.messages(StreamKind::Jpp);
        (messages.len(), response.body.len(), end)
    };
    let all = ends(&serve(|_| {}));
    assert_eq!(all.2, EndReason::WindowDone);
    let (_, bytes, end) = ends(&serve(|limits| limits.response_bytes = 3000));
    assert!(bytes <= 3003 && end == EndReason::ResponseLimit);
    let (messages, _, end) = ends(&serve(|limits| limits.response_steps = 9));
    assert!(messages <= 9 && end == EndReason::ResponseLimit);
    let (messages, _, end) = ends(&serve(|limits| limits.message_bytes = 50));
    assert!(messages > all.0 && end == EndReason::WindowDone);
    let server = serve(|limits| limits.response_time = Duration::ZERO);
    assert_eq!(Client::new(&server).get(WHOLE).status, 503);

    // The turn of a request on its channel.
    let server = serve(|limits| limits.queue_time = Duration::from_millis(100));
    let mut client = Client::new(&server);
    let opened = client.get("cnew=http&qid=1");
    let cid = opened.header("jpip-cnew").unwrap()[4..]
        .split(',')
        .next()
        .unwrap();
    assert_eq!(client.get(&format!("cid={cid}&qid=3")).status, 503);
}

/// The memory for packets holds one tile at a time, or none.
#[test]
fn a_small_store_of_packets_is_enough() {
    let all = Client::new(&serve(|_| {})).get(WHOLE).body;
    let least = (1..).map(|size| size * 1024).find(|&bytes| {
        let server = serve(|limits| limits.index_bytes = bytes);
        let response = Client::new(&server).get(WHOLE);
        if response.status != 200 || response.messages(StreamKind::Jpp).1 != EndReason::WindowDone {
            return false;
        }
        assert_eq!(response.body, all);
        // One that says what it has of the last tile does not hold on to it.
        let response = Client::new(&server).get(&format!("{WHOLE}&model=P3:L1"));
        let (_, end) = response.messages(StreamKind::Jpp);
        assert_eq!(end, EndReason::WindowDone);
        assert!(response.body.len() < all.len());
        // Several at once wait for each other.
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| assert_eq!(Client::new(&server).get(WHOLE).body, all));
            }
        });
        true
    });
    assert!(least > Some(1024));
}

/// A request in a session may name tiles in thousands of statements, and make the server look
/// up their packets again and again. That ends with its time, or the server.
#[test]
fn work_on_what_a_client_holds_has_an_end() {
    let many = vec!["P0:L1,P1:L1"; 1000].join(",");
    let shelf = Shelf::new(file());
    let slow = shelf.slow.clone();
    let start = |response_time| {
        slow.store(false, Ordering::SeqCst);
        let server = serve_shelf(shelf.clone(), |limits| {
            limits.index_bytes = 7 << 10;
            limits.response_time = response_time;
            limits.stop_time = Duration::from_millis(100);
        });
        slow.store(true, Ordering::SeqCst);
        server
    };
    let fields = format!("{WHOLE}&cnew=http&model={many}");
    let server = start(Duration::from_millis(300));
    let began = Instant::now();
    assert_eq!(Client::new(&server).get(&fields).status, 503);
    assert!(began.elapsed() < Duration::from_secs(5));
    drop(server);

    let server = start(Duration::from_secs(60));
    let mut client = Client::new(&server);
    client.ask(&fields);
    std::thread::sleep(Duration::from_millis(200));
    let began = Instant::now();
    server.stop();
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(client.stream.read(&mut [0]).is_ok_and(|count| count == 1));
}

#[test]
fn a_stop_leaves_nothing_behind() {
    let server = serve(|limits| limits.stop_time = Duration::from_millis(300));
    let address = server.address();
    let mut clients = [(); 4].map(|()| Client::new(&server));
    let [idle, half, waiting, _new] = &mut clients;
    let opened = idle.get("cnew=http&qid=1");
    let cid = opened.header("jpip-cnew").unwrap()[4..]
        .split(',')
        .next()
        .unwrap();
    half.send("GET / HTTP/1.1\r\nHost:");
    waiting.ask(&format!("cid={cid}&qid=9"));
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    server.stop();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(waiting.read().status, 503);
    for client in &mut clients {
        assert!(client.is_over());
    }
    assert!(TcpStream::connect(address).is_err());
    // One that was never asked for anything stops too, as does one that is
    // dropped in the middle of a response that nobody takes.
    drop(serve(|_| {}));
    let server = serve_shelf(Shelf::new(noisy_file()), |limits| {
        limits.stop_time = Duration::from_millis(100);
    });
    let mut busy = Client::new(&server);
    ask_for_too_much(&mut busy, "cnew=http");
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    drop(server);
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// Whatever comes, the server goes on.
#[test]
fn noise_does_no_harm() {
    let server = serve(|limits| limits.request_time = Duration::from_millis(500));
    let mut state = 99_u32;
    let mut next = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize % below
    };
    let good = format!(
        "POST /{NAME} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 75\r\n\r\n\
         fsiz=75,52&roff=9,9&rsiz=30,8&model=Hm,t1c0r*p0:L1,P3:7&metareq=[jp2h]&len=700"
    );
    let marks = b"\r\n :/?&=%,;-*[]!\0\xff019aL";
    for _ in 0..400 {
        let mut bytes = good.clone().into_bytes();
        for _ in 0..=next(4) {
            let at = next(bytes.len());
            match next(3) {
                0 => bytes[at] = marks[next(marks.len())],
                1 => bytes.insert(at, marks[next(marks.len())]),
                _ => drop(bytes.drain(at..(at + next(9)).min(bytes.len()))),
            }
        }
        let mut stream = TcpStream::connect(server.address()).unwrap();
        // The server may have had enough of it.
        let _ = stream.write_all(&bytes);
        let _ = stream.shutdown(Shutdown::Write);
        let _ = std::io::copy(&mut stream, &mut std::io::sink());
    }
    assert_eq!(Client::new(&server).get(WHOLE).status, 200);
}
