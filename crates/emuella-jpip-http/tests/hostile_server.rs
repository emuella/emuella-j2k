//! What the client makes of servers that do not keep to the rules.
mod common;

use common::{HEIGHT, Listener, NAME, Script, WIDTH, serve};
use emuella_j2k::{DataBin, DataBinRebuild, J2kError};
use emuella_jpip::{
    BinKey, DataMessage, EndReason, Error, FrameSize, Query, Round, encode_end, encode_message,
};
use emuella_jpip_http::{Client, ClientError, ClientLimits, ClientOptions};
use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const MAIN: BinKey = BinKey { class: 6, id: 0 };
const BOXES: BinKey = BinKey { class: 8, id: 0 };

fn client(address: SocketAddr, change: impl FnOnce(&mut ClientLimits)) -> Client {
    let mut options = ClientOptions::default();
    options.limits.pause = Duration::ZERO;
    options.limits.read_time = Duration::from_secs(20);
    change(&mut options.limits);
    Client::new(&format!("http://{address}/{NAME}"), options).unwrap()
}

/// The bytes of a bin from `offset` on, and whether they are its last.
fn message(key: BinKey, offset: u64, bytes: &[u8], final_bin: bool) -> Vec<u8> {
    let auxiliary = None;
    encode_message(DataMessage {
        key,
        offset,
        final_bin,
        auxiliary,
        bytes,
    })
    .unwrap()
}

fn stream(messages: &[Vec<u8>]) -> Vec<u8> {
    [&messages.concat()[..], &encode_end(2)].concat()
}

/// A response with these headers, each with its line break.
fn respond(headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\nContent-Length: {}\r\n{headers}\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

/// What one request gets from a server that answers every one like this.
fn fetch(answer: &[u8], change: impl FnOnce(&mut ClientLimits)) -> Result<EndReason, ClientError> {
    let script = Script::start(vec![vec![answer.to_vec()]; 4]);
    let mut client = client(script.address(), change);
    let fetched = client.fetch(&Query::default());
    fetched.map(|fetched| fetched.end)
}

fn head_and(body: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\n{body}").into_bytes()
}

/// Another program that connects to the port of a test does not take the answer.
#[test]
fn a_script_answers_requests_alone() {
    let script = Script::start(vec![vec![head_and("Content-Length: 0\r\n\r\n")]]);
    let open = [(); 3].map(|()| TcpStream::connect(script.address()).unwrap());
    (&open[1]).write_all(b"GE").unwrap();
    (&open[2]).write_all(b"HELO a\r\n\r\n").unwrap();
    drop(TcpStream::connect(script.address()));
    let result = client(script.address(), |limits| limits.attempts = 1).fetch(&Query::default());
    assert!(!matches!(result, Err(ClientError::Io(_))), "{result:?}");
    assert_eq!(script.requests().len(), 1);
}

#[test]
fn a_response_that_breaks_the_rules_is_an_error() {
    type Is = fn(&ClientError) -> bool;
    let http: Is = |error| matches!(error, ClientError::Http(_));
    let header: Is = |error| matches!(error, ClientError::Header(_));
    let malformed: Is = |error| matches!(error, ClientError::Message(Error::Malformed));
    let limit: Is = |error| matches!(error, ClientError::Limit(_));
    let lost: Is = |error| match error {
        ClientError::Io(error) => match error.kind() {
            ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset => true,
            // Windows says this for some of the same losses.
            ErrorKind::ConnectionAborted => cfg!(windows),
            _ => false,
        },
        _ => false,
    };
    let endless = "x".repeat(40 << 10);
    let waits = "HTTP/1.1 100 Continue\r\n\r\n".repeat(2000);
    let sound = stream(&[message(MAIN, 0, b"abc", true)]);
    let mut tile = message(MAIN, 0, b"abc", true);
    tile[1] = 4;
    for (name, answer, is) in [
        ("nothing", vec![], lost),
        ("another protocol", b"SSH-2.0-a\r\n\r\n".to_vec(), http),
        ("no end of a head", endless.clone().into_bytes(), limit),
        ("only heads that ask to wait", waits.into_bytes(), limit),
        (
            "a change of protocol",
            b"HTTP/1.1 101 A\r\n\r\n".to_vec(),
            http,
        ),
        (
            "two identifiers",
            respond("JPIP-tid: a\r\nJPIP-tid: a\r\n", &sound),
            header,
        ),
        (
            "an identifier with a space",
            respond("JPIP-tid: a b\r\n", &sound),
            header,
        ),
        (
            "a channel without a name",
            respond("JPIP-cnew: transport=http\r\n", &sound),
            header,
        ),
        (
            "a channel at a path that would end the request line",
            respond("JPIP-cnew: cid=a,path=b c\r\n", &sound),
            header,
        ),
        (
            "a channel at a path with a query",
            respond("JPIP-cnew: cid=a,path=b?c\r\n", &sound),
            header,
        ),
        (
            "another media type",
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\n\r\na".to_vec(),
            http,
        ),
        (
            "no media type",
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\na".to_vec(),
            http,
        ),
        (
            "a chunk without a size",
            head_and("Transfer-Encoding: chunked\r\n\r\n;a\r\n"),
            http,
        ),
        (
            "a chunk of a negative size",
            head_and("Transfer-Encoding: chunked\r\n\r\n-1\r\n"),
            http,
        ),
        (
            "a chunk that is too large to count",
            head_and("Transfer-Encoding: chunked\r\n\r\n10000000000000000\r\n"),
            http,
        ),
        (
            "a chunk whose line does not end",
            head_and(&format!("Transfer-Encoding: chunked\r\n\r\n1;{endless}")),
            http,
        ),
        (
            "a chunk that goes on",
            head_and("Transfer-Encoding: chunked\r\n\r\n1\r\npp\r\n"),
            http,
        ),
        ("a length of nothing", respond("", b""), |error| {
            matches!(error, ClientError::Message(Error::Truncated))
        }),
        (
            "no reason for the end",
            respond("", &message(MAIN, 0, b"abc", true)),
            |error| matches!(error, ClientError::Message(Error::Truncated)),
        ),
        (
            "no reason for the end of the connection",
            [head_and("\r\n"), message(MAIN, 0, b"abc", true)].concat(),
            lost,
        ),
        (
            "messages after the end",
            respond("", &[&sound[..], &sound].concat()),
            malformed,
        ),
        (
            "a bin of the other form",
            respond("", &stream(&[tile])),
            malformed,
        ),
        (
            "bytes that contradict each other",
            respond(
                "",
                &stream(&[
                    message(MAIN, 0, b"abc", false),
                    message(MAIN, 2, b"d", false),
                ]),
            ),
            |error| matches!(error, ClientError::Message(Error::Conflict)),
        ),
        (
            "a bin that is longer than it was",
            respond(
                "",
                &stream(&[
                    message(MAIN, 0, b"abc", true),
                    message(MAIN, 3, b"d", false),
                ]),
            ),
            |error| matches!(error, ClientError::Message(Error::Conflict)),
        ),
        (
            "a bin that starts at the end of the numbers",
            respond("", &stream(&[message(MAIN, u64::MAX - 1, b"a", false)])),
            limit,
        ),
        (
            "a bin in more pieces than the client puts together",
            respond(
                "",
                &stream(&Vec::from_iter(
                    (0..17).map(|at| message(MAIN, 2 * at, b"a", false)),
                )),
            ),
            limit,
        ),
        (
            "somewhere else to go",
            b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/a\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
            |error| matches!(error, ClientError::Status(302)),
        ),
        (
            "an error with a page",
            b"HTTP/1.1 503 Busy\r\nContent-Length: 100000000000\r\n\r\na".to_vec(),
            |error| matches!(error, ClientError::Status(503)),
        ),
    ] {
        match fetch(&answer, |_| {}) {
            Err(error) if is(&error) => assert!(!error.to_string().is_empty()),
            other => panic!("{name}: {other:?}"),
        }
    }
}

/// The least that is sound, in each way to send a body, and with everything
/// that a server may leave out left out.
#[test]
fn a_sound_response_is_read_in_every_framing() {
    let body = stream(&[message(MAIN, 0, b"abc", true)]);
    let half = body.len() / 2;
    let mut chunks = head_and("Transfer-Encoding: chunked\r\n\r\n");
    for part in [&body[..half], &body[half..]] {
        chunks.extend(format!("0{:X} ;a=\"b\"\r\n", part.len()).bytes());
        chunks.extend(part);
        chunks.extend(b"\r\n");
    }
    chunks.extend(b"0\r\nA: b\r\n\r\n");
    let waits = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 A\r\nB: c\r\n\r\n";
    for answer in [
        respond("", &body),
        [&waits[..], &respond("", &body)].concat(),
        [head_and("\r\n"), body.clone()].concat(),
        [
            &b"HTTP/1.0 200 OK\r\ncontent-type:IMAGE/jpp-stream ; ptype=ext\r\n\r\n"[..],
            &body,
        ]
        .concat(),
        // The end of the framing never comes, and does not matter.
        chunks[..chunks.len() - 9].to_vec(),
        [respond("Connection: keep-alive\r\n", &body)].concat(),
        chunks,
    ] {
        let script = Script::start(vec![vec![answer.clone()]]);
        let mut client = client(script.address(), |_| {});
        let fetched = client.fetch(&Query::default());
        let text = String::from_utf8_lossy(&answer);
        let fetched = fetched.unwrap_or_else(|error| panic!("{error}: {text}"));
        assert_eq!(fetched.end, EndReason::WindowDone, "{text}");
        assert_eq!(client.cache().held(MAIN), Some((&b"abc"[..], true)));
    }
}

#[test]
fn a_response_has_a_limit() {
    let body = stream(&[message(MAIN, 0, &[0xff; 5000], true)]);
    let answer = respond("", &body);
    for change in [
        (|limits| limits.response_bytes = 5000) as fn(&mut ClientLimits),
        |limits| limits.head_bytes = 70,
    ] {
        let error = fetch(&answer, change).unwrap_err();
        assert!(matches!(error, ClientError::Limit(_)), "{error}");
    }
    let error = fetch(&answer, |limits| limits.headers = 1).unwrap_err();
    assert!(matches!(error, ClientError::Http(_)), "{error}");
    for change in [
        (|limits| limits.cache.bytes = 4999) as fn(&mut ClientLimits),
        |limits| limits.cache.bins = 0,
    ] {
        let error = fetch(&answer, change).unwrap_err();
        assert!(matches!(error, ClientError::CacheFull), "{error}");
    }
    let long = fetch(&answer, |limits| limits.cache.max_bin_length = 4999);
    assert!(matches!(long, Err(ClientError::Message(Error::Limit))));
    let list = respond("JPIP-handled: fsiz,roff,rsiz\r\n", &body);
    assert!(fetch(&list, |limits| limits.entries = 3).is_ok());
    let error = fetch(&list, |limits| limits.entries = 2).unwrap_err();
    assert!(matches!(error, ClientError::Header(_)), "{error}");
}

/// An end-of-response with no preceding bins completes a discovery request
/// without leaving enough information to choose a window.
#[test]
fn completed_discovery_can_leave_the_image_size_unknown() {
    let script = Script::start(vec![vec![respond("", &encode_end(2))]]);
    let mut client = client(script.address(), |_| {});
    let discovery = client.fetch(&Query::default()).unwrap();
    assert!(discovery.is_complete());
    assert_eq!(discovery.end, EndReason::WindowDone);
    assert_eq!((client.image_size(), client.image_area()), (None, None));
    assert_eq!(
        client.codestream().unwrap(),
        DataBinRebuild::Waiting(DataBin::MainHeader)
    );
}

/// A zero connection timeout prevents every attempt from writing a request.
#[test]
fn failed_connections_send_nothing() {
    let script = Script::start(vec![vec![respond("", &stream(&[]))]]);
    let mut client = client(script.address(), |limits| {
        limits.connect_time = Duration::ZERO
    });
    assert!(matches!(
        client.fetch(&Query::default()),
        Err(ClientError::Io(_))
    ));
    assert!(script.requests().is_empty());
    assert_eq!((client.requests_sent(), client.bytes_received()), (0, 0));
}

/// A server that stops in the middle, or sends a byte now and then, has the
/// time of the client's limits and no more.
#[test]
fn a_slow_server_has_a_time_limit() {
    let timed_out = |result: Result<_, ClientError>| match result {
        Err(ClientError::Io(error)) => error.kind() == ErrorKind::TimedOut,
        _ => false,
    };
    // Bytes of one bin that never ends.
    let mut answer = head_and("\r\n");
    answer.extend(&message(MAIN, 0, &[1; 4000], false)[..100]);
    let drip = Listener::start(move |_, mut stream| {
        let _ = stream.read(&mut [0; 4096]);
        for byte in &answer {
            if stream.write_all(&[*byte]).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let start = Instant::now();
    let mut slow = client(drip.address, |limits| {
        limits.fetch_time = Duration::from_millis(400);
    });
    assert!(timed_out(slow.fetch(&Query::default()).map(|_| ())));
    assert!(start.elapsed() < Duration::from_secs(10));
    drop(slow);

    // Each attempt has the time for a read.
    let quiet = Listener::start(|_, mut stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n");
        while matches!(stream.read(&mut [0; 4096]), Ok(count) if count > 0) {}
    });
    let mut still = client(quiet.address, |limits| {
        limits.read_time = Duration::from_millis(300);
        limits.attempts = 2;
    });
    assert!(timed_out(still.fetch(&Query::default()).map(|_| ())));
    assert_eq!(still.requests_sent(), 2);
    assert_eq!(still.bytes_received(), 34);
}

#[test]
fn a_flag_ends_a_wait() {
    let stopped = |result: Result<_, ClientError>| matches!(result, Err(ClientError::Stopped));
    let quiet =
        Listener::start(
            |_, mut stream| {
                while matches!(stream.read(&mut [0; 4096]), Ok(count) if count > 0) {}
            },
        );
    let mut client = client(quiet.address, |_| {});
    let stop = Arc::new(AtomicBool::new(false));
    client.stop_with(Some(Arc::clone(&stop)));
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        assert!(stopped(client.fetch(&Query::default()).map(|_| ())));
    });
    // The limits alone would let it wait for 30 seconds, three times.
    assert!(start.elapsed() < Duration::from_secs(20));

    // While the flag is set, nothing is sent.
    let sent = client.requests_sent();
    assert!(stopped(client.fetch(&Query::default()).map(|_| ())));
    assert_eq!(client.requests_sent(), sent);
    assert_eq!(client.bytes_received(), 0);

    // It ends the pause after an attempt that fails too.
    let gone = Listener::start(|_, stream| drop(stream));
    let mut client = self::client(gone.address, |limits| {
        limits.pause = Duration::from_secs(60);
    });
    stop.store(false, Ordering::SeqCst);
    client.stop_with(Some(Arc::clone(&stop)));
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        assert!(stopped(client.fetch(&Query::default()).map(|_| ())));
    });
    assert!(start.elapsed() < Duration::from_secs(30));
}

/// The client goes nowhere else for a channel, and to another path on the same
/// server.
#[test]
fn a_channel_is_followed_on_the_same_server_alone() {
    let body = stream(&[message(MAIN, 0, b"abc", false)]);
    let answer = |cnew: &str| respond(&format!("JPIP-tid: t1\r\nJPIP-cnew: {cnew}\r\n"), &body);
    for elsewhere in [
        "cid=c1,transport=http-tcp",
        "cid=c1,transport=http,host=other.test",
        "cid=c1,transport=http,port=1",
        "cid=c1,transport=http,port=x",
    ] {
        let script = Script::start(vec![vec![answer(elsewhere), respond("", &body)]]);
        let mut client = client(script.address(), |_| {});
        for _ in 0..2 {
            client.fetch(&Query::default()).unwrap();
        }
        let requests = script.requests();
        assert!(requests[0].starts_with(&format!("GET /{NAME}?tid=0&cnew=http&")));
        assert!(
            requests[1].starts_with(&format!("GET /{NAME}?tid=t1&type="))
                && requests[1].contains("&model=Hm:3"),
            "{requests:?}"
        );
    }
    let address = "127.0.0.1";
    let cnew = format!("cid=c1,transport=http,host={address},path=session/1");
    let again = respond("", &body);
    let script = Script::start(vec![
        vec![answer(&cnew), again.clone()],
        vec![answer("cid=c2,transport=http")],
    ]);
    let mut client = client(script.address(), |_| {});
    for _ in 0..3 {
        client.fetch(&Query::default()).unwrap();
    }
    client.close();
    let requests = script.requests();
    assert!(requests[1].starts_with("GET /session/1?tid=t1&cid=c1&type="));
    // The server closed the connection, and then broke the channel's request
    // that it had not told of. It is a new session where the first began.
    assert_eq!(requests.len(), 3, "{requests:?}");
}

/// An image that is another than before is an error once, after which the client
/// has nothing of the old one.
#[test]
fn an_image_that_changes_is_an_error() {
    let body = |bytes: &[u8]| stream(&[message(MAIN, 0, bytes, false)]);
    let first = "JPIP-tid: t1\r\nJPIP-cnew: cid=c1,transport=http\r\n";
    for (second, now) in [("JPIP-tid: t2\r\n", "t2"), ("JPIP-tid: 0\r\n", "0")] {
        let script = Script::start(vec![
            vec![
                respond(first, &body(b"abc")),
                respond(second, &body(b"xyz")),
            ],
            vec![respond(second, &body(b"xyz"))],
        ]);
        let mut client = client(script.address(), |_| {});
        client.fetch(&Query::default()).unwrap();
        let error = client.fetch(&Query::default()).unwrap_err();
        assert!(matches!(error, ClientError::Changed), "{error}");
        let cache = client.cache();
        assert_eq!((cache.identity(), cache.bytes()), (Some(now), 0));
        client.fetch(&Query::default()).unwrap();
        assert_eq!(client.cache().held(MAIN), Some((&b"xyz"[..], false)));
        let last = script.requests().pop().unwrap();
        assert!(last.contains(&format!("?tid={now}&cnew=http&cclose=c1&")));
        assert!(!last.contains("model"), "{last}");
    }
}

/// The server gives no identifier that holds for more than one session, so what
/// one session has brought is of no use in the next.
#[test]
fn an_image_without_an_identifier_is_fetched_again_in_each_session() {
    let new = |cid| format!("JPIP-tid: 0\r\nJPIP-cnew: cid={cid},transport=http\r\n");
    let boxes = stream(&[message(BOXES, 0, b"", true)]);
    let main = stream(&[message(MAIN, 0, b"abc", true)]);
    let script = Script::start(vec![
        vec![respond(&new("c1"), &boxes), respond("", &main), vec![]],
        vec![respond(&new("c2"), &main)],
    ]);
    let mut client = client(script.address(), |_| {});
    client.fetch(&Query::default()).unwrap();
    client.fetch(&Query::default()).unwrap();
    assert_eq!(client.cache().bin_count(), 2);
    let fetched = client.fetch(&Query::default()).unwrap();
    assert_eq!((fetched.attempts, client.cache().bin_count()), (2, 1));
}

/// Without a session either, each request starts from nothing. The second for a
/// window that has no more than the first is an error, and one for another
/// window is not.
#[test]
fn a_server_that_can_never_go_on_is_an_error() {
    let answer = |bytes: &[u8]| {
        let body = [&message(MAIN, 0, bytes, false)[..], &encode_end(4)].concat();
        respond("", &body)
    };
    let more = [&b"abc"[..], b"xyz", b"abcd", b"abcd"].map(answer);
    let script = Script::start(vec![more.to_vec()]);
    let mut client = client(script.address(), |_| {});
    let mut query = Query::default();
    query.len = Some(50);
    assert!(!client.fetch(&query).unwrap().is_complete());
    query.layers = Some(1);
    assert!(client.fetch(&query).is_ok());
    assert!(client.fetch(&query).is_ok());
    let error = client.fetch(&query).unwrap_err();
    let stalled = matches!(error, ClientError::Stalled(EndReason::ByteLimit));
    assert!(stalled, "{error}");
}

/// A session that ends between calls is not one that gets nowhere, as long as
/// each brings more than the ones before. A server whose sessions do not is
/// found out, although each call is new to the client.
#[test]
fn sessions_that_keep_ending_without_an_identifier_are_an_error() {
    // Each session has so many responses, of 10 bytes each, and is then gone.
    let run = |sessions: &[u64]| {
        let session = |(number, &responses): (usize, &u64)| {
            let mut answers: Vec<_> = (0..responses)
                .map(|at| {
                    let new = format!("JPIP-cnew: cid=s{number},transport=http\r\n");
                    let bytes: Vec<u8> = (0..10).map(|byte| (10 * at + byte) as u8).collect();
                    let body = [
                        message(MAIN, 10 * at, &bytes, false),
                        encode_end(4).to_vec(),
                    ];
                    respond(if at == 0 { &new } else { "" }, &body.concat())
                })
                .collect();
            answers.push(b"HTTP/1.1 503 Gone\r\nContent-Length: 0\r\n\r\n".to_vec());
            answers
        };
        // The request for a new session ends the old one too, which is gone.
        let script = Script::start(vec![
            sessions.iter().enumerate().flat_map(session).collect(),
        ]);
        let mut client = client(script.address(), |_| {});
        let mut query = Query::default();
        query.len = Some(30);
        let (mut calls, mut held) = (0, 0);
        loop {
            match client.fetch(&query) {
                Ok(fetched) => assert_eq!(fetched.end, EndReason::ByteLimit),
                Err(error) => return (calls, held, error),
            }
            (calls, held) = (calls + 1, client.cache().bytes());
        }
    };
    let (calls, held, error) = run(&[3; 9]);
    assert!(
        matches!(error, ClientError::Stalled(EndReason::ByteLimit)),
        "{error}"
    );
    // All of the second session, and the first call of the third.
    assert_eq!((calls, held), (6, 30));
    // Every session is longer, and the script is over after the last.
    let (calls, held, error) = run(&[2, 3, 4, 5]);
    assert!(matches!(error, ClientError::Io(_)), "{error}");
    assert_eq!((calls, held), (14, 50));
}

/// A call that ends with an error after it brought something new leaves no
/// count of what came twice before that.
#[test]
fn an_error_does_not_hide_what_came_before_it() {
    let part = |offset, bytes: &[u8]| message(MAIN, offset, bytes, false);
    let ends = |messages: &[Vec<u8>]| [&messages.concat()[..], &encode_end(4)].concat();
    let new = "JPIP-tid: a\r\nJPIP-cnew: cid=c1,transport=http\r\n";
    let again = ends(&[part(0, b"abc")]);
    let known = respond("JPIP-tid: a\r\n", &again);
    // Something new, and then the end without a reason, which ends the
    // connection too.
    let broken = respond("", &part(3, b"d"));
    let script = Script::start(vec![
        vec![respond(new, &again), known.clone(), broken],
        vec![known.clone(), known],
    ]);
    let mut client = client(script.address(), |_| {});
    let mut query = Query::default();
    query.len = Some(50);
    assert!(client.fetch(&query).is_ok());
    assert!(client.fetch(&query).is_ok());
    let error = client.fetch(&query).unwrap_err();
    assert!(
        matches!(error, ClientError::Message(Error::Truncated)),
        "{error}"
    );
    assert!(client.fetch(&query).is_ok());
    let error = client.fetch(&query).unwrap_err();
    assert!(
        matches!(error, ClientError::Stalled(EndReason::ByteLimit)),
        "{error}"
    );
}

/// The session is gone, and so is the channel to close, and then the connection
/// is lost and lost again. Those are the three attempts there are.
#[test]
fn a_channel_to_close_that_is_gone_is_no_attempt() {
    let body = stream(&[message(MAIN, 0, b"abc", true)]);
    let new = |cid| format!("JPIP-tid: a\r\nJPIP-cnew: cid={cid},transport=http\r\n");
    let gone = || b"HTTP/1.1 503 Gone\r\nContent-Length: 0\r\n\r\n".to_vec();
    let start = |lost: usize| {
        let mut connections = vec![vec![respond(&new("c1"), &body), gone(), gone(), vec![]]];
        // Each ends after its first request, without an answer.
        connections.extend(vec![vec![vec![]]; lost - 1]);
        connections.push(vec![respond(&new("c2"), &body)]);
        let script = Script::start(connections);
        let mut client = client(script.address(), |_| {});
        client.fetch(&Query::default()).unwrap();
        let result = client.fetch(&Query::default());
        let requests = script.requests().len();
        assert_eq!(client.requests_sent(), requests as u64);
        (result, requests)
    };
    let (fetched, _) = start(1);
    assert_eq!(fetched.unwrap().attempts, 4);
    let (fetched, requests) = start(2);
    assert!(matches!(fetched, Err(ClientError::Io(_))), "{fetched:?}");
    assert_eq!(requests, 5);
}

/// A picture is asked of whatever came, and is an image, an error or the bin
/// that must come first.
#[test]
fn damaged_responses_give_errors_and_no_panic() {
    let server = serve(|limits| limits.sessions.sessions = 0);
    let mut stream = TcpStream::connect(server.address()).unwrap();
    let ask = |kind| {
        format!("GET /{NAME}?fsiz={WIDTH},{HEIGHT}&type={kind} HTTP/1.0\r\n\r\n").into_bytes()
    };
    stream.write_all(&ask("jpp-stream")).unwrap();
    let mut sound = Vec::new();
    stream.read_to_end(&mut sound).unwrap();
    let mut wanted = Query::default();
    wanted.fsiz = Some(FrameSize {
        size: [WIDTH.into(), HEIGHT.into()],
        round: Round::Down,
    });
    // Every byte of the head and the first headers, and bytes all over the rest.
    let places: Vec<usize> = (0..900.min(sound.len()))
        .chain((900..sound.len()).step_by(41))
        .collect();
    let damage = |at: usize| {
        let mut bytes = sound.clone();
        bytes[at] ^= 1 << (at % 8);
        bytes
    };
    let script = Script::start(places.iter().map(|at| vec![damage(*at)]).collect());
    let (mut errors, mut pictures) = (0, 0);
    for at in &places {
        let mut client = client(script.address(), |limits| {
            limits.attempts = 1;
            limits.read_time = Duration::from_secs(5);
        });
        let fetched = client.fetch(&wanted);
        match (fetched, client.picture()) {
            (_, Ok(DataBinRebuild::Rebuilt(_))) => pictures += 1,
            (_, Ok(DataBinRebuild::Waiting(bin))) => {
                assert!(matches!(bin, DataBin::MainHeader | DataBin::Metadata(_)));
            }
            (_, Err(ClientError::Image(J2kError::InternalInvariant { .. }))) => panic!("{at}"),
            (_, Err(ClientError::Image(_))) => errors += 1,
            (_, other) => panic!("{at}: {other:?}"),
        }
    }
    assert!(errors > 50 && pictures > 50, "{errors} {pictures}");
}
