#![no_main]

use emuella_j2k::DataBinRebuild;
use emuella_jpip::{
    EndReason, Next, Query, QueryLimits, Responder, ResponseLimits, ServerModel, StreamKind,
    encode_end,
};
use emuella_jpip_http::{Client, ClientOptions};
use libfuzzer_sys::fuzz_target;
use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

#[path = "support/jpip.rs"]
mod jpip;
use jpip::*;

/// Bytes that answer one request, and whether the connection goes on.
type Answer = (Vec<u8>, bool);

/// Give each request the next answer, on as many connections as it takes. One
/// for which none is left ends at once.
fn play(listener: &TcpListener, answers: Vec<Answer>, over: &AtomicBool) {
    let mut answers = answers.into_iter();
    loop {
        let (mut stream, _) = listener.accept().expect("a connection");
        if over.load(Ordering::SeqCst) {
            return;
        }
        for (answer, more) in answers.by_ref() {
            let mut request = Vec::new();
            let mut byte = [0; 1];
            while !request.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                request.push(byte[0]);
            }
            if request.is_empty() || stream.write_all(&answer).is_err() || !more {
                break;
            }
        }
    }
}

/// The messages of one response to a window of the first sample.
fn messages(input: &mut Input<'_>, model: &mut ServerModel) -> Vec<u8> {
    static SERVED: LazyLock<Served<'static>> =
        LazyLock::new(|| Served::new(&SAMPLES[0]).expect("a sample"));
    let window = input.window();
    let kind = StreamKind::Jpp;
    let plan = SERVED.plan(kind, &window).expect("a small plan");
    let limits = ResponseLimits {
        len: Some(20 + input.short() as u64 / 8),
        ..ResponseLimits::default()
    };
    let mut responder = Responder::new(plan.into_iter(), limits, EndReason::WindowDone);
    let mut body = Vec::new();
    loop {
        match responder.next(&*SERVED, model).expect("a response") {
            Next::Message(piece) => {
                body.extend(piece.header);
                body.extend(SERVED.read(piece.key, piece.start..piece.end));
            }
            Next::End(reason) => {
                body.extend(encode_end(reason.code()));
                return body;
            }
        }
    }
}

const HEADERS: &[&str] = &[
    "JPIP-tid: a.1",
    "JPIP-tid: b.1",
    "JPIP-cnew: cid=k1,transport=http,path=a",
    "JPIP-cnew: cid=k3,port=1,host=h",
    "JPIP-cnew: cid=k2",
    "JPIP-fsiz: 23,17",
    "JPIP-rsiz: 9,9",
    "JPIP-qid: 1",
    "Connection: close",
    "Set-Cookie: a=b",
];

fn answer(input: &mut Input<'_>, model: &mut ServerModel) -> Answer {
    let status = *input.one_of(&["200 OK", "200 OK", "200 OK", "202 ", "404 ", "503 ", "100 "]);
    let mut framed = status != "100 ";
    let mut bytes = format!("HTTP/1.1 {status}\r\n").into_bytes();
    let first = input.byte();
    if first < 240 {
        bytes.extend(b"JPIP-tid: a.1\r\nContent-Type: image/jpp-stream\r\n");
    }
    if first.is_multiple_of(2) {
        bytes.extend(b"JPIP-cnew: cid=k1,transport=http\r\n");
    }
    for _ in 0..input.byte() % 3 {
        bytes.extend(input.one_of(HEADERS).as_bytes());
        bytes.extend(b"\r\n");
    }
    let body = messages(input, model);
    let mut chunked = false;
    match input.byte() % 4 {
        0 => {
            framed = false;
            bytes.extend(b"\r\n");
        }
        1 => {
            chunked = true;
            let size = 1 + usize::from(input.byte());
            bytes.extend(b"Transfer-Encoding: chunked\r\n\r\n");
            for chunk in body.chunks(size) {
                bytes.extend(format!("{:x}\r\n", chunk.len()).bytes());
                bytes.extend(chunk);
                bytes.extend(b"\r\n");
            }
            bytes.extend(b"0\r\n\r\n");
        }
        _ => bytes.extend(format!("Content-Length: {}\r\n\r\n", body.len()).bytes()),
    }
    if !chunked {
        bytes.extend(body);
    }
    let good = bytes.clone();
    input.spoil(&mut bytes);
    // The client would wait for the rest of one that is cut short.
    let more = framed && bytes == good;
    (bytes, more)
}

// A client whose server says anything: every call ends, and what is held stays
// within the limits, with a picture of it or a typed error.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    let mut model = ServerModel::new(1 << 10);
    let calls = 1 + input.byte() % 4;
    let answers: Vec<_> = (0..input.byte() % 6)
        .map(|_| answer(&mut input, &mut model))
        .collect();
    let listener = listener();
    let address = listener.local_addr().expect("an address");
    let over = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| play(&listener, answers, &over));
        talk(address, calls);
        over.store(true, Ordering::SeqCst);
        drop(TcpStream::connect(address));
    });
});

/// The connections of earlier runs hold their ports for a while.
fn listener() -> TcpListener {
    loop {
        match TcpListener::bind(("127.0.0.1", 0)) {
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                thread::sleep(Duration::from_millis(100));
            }
            result => return result.expect("a port"),
        }
    }
}

fn talk(address: SocketAddr, calls: u8) {
    let mut options = ClientOptions::default();
    let limits = &mut options.limits;
    // The connection is over before any of these, or something is wrong.
    limits.read_time = Duration::from_secs(20);
    limits.fetch_time = Duration::from_secs(20);
    limits.attempts = 1;
    limits.head_bytes = 1 << 10;
    limits.headers = 8;
    limits.response_bytes = 1 << 14;
    limits.cache.bytes = 1 << 15;
    limits.cache.bins = 1 << 9;
    limits.rebuild = limits
        .rebuild
        .with_codestream(codestream_limits())
        .with_max_bytes(1 << 20)
        .with_max_packets(1 << 14)
        .with_max_packet_state(1 << 24)
        .with_max_boxes(1 << 10);
    let limits = options.limits;
    let mut client = Client::new(&format!("http://{address}/a"), options).expect("a URL");
    let window = Query::parse("fsiz=23,17", &QueryLimits::default()).expect("a window");
    for _ in 0..calls {
        let fetched = client.fetch(&window);
        assert!(client.cache().bytes() <= limits.cache.bytes);
        assert!(client.cache().bin_count() <= limits.cache.bins);
        if let Ok(DataBinRebuild::Rebuilt(rebuilt)) = client.picture() {
            let _ = decode_a_little(&rebuilt.bytes);
        }
        if fetched.is_err() {
            break;
        }
    }
}
