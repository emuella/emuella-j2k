//! Each sample line as it stands. One that no reader takes would lead the fuzz
//! targets nowhere.

use super::*;
use emuella_jpip::{Query, QueryLimits, Refusal, Reply};

fn head(lines: &[&str]) -> Vec<u8> {
    let lines = lines.iter().flat_map(|line| [line, "\r\n"]);
    let mut head = lines.collect::<String>().into_bytes();
    head.extend(b"\r\n");
    head
}

fn reply(line: &str) -> Reply {
    let pair = line.split_once(": ").expect(line);
    let read = Reply::parse([pair], 64);
    let read = read.unwrap_or_else(|error| panic!("{line}: {error}"));
    assert_ne!(read, Reply::default(), "{line}");
    read
}

/// A few fields mean something only beside another, and this library refuses two
/// that it knows.
#[test]
fn every_field_of_a_request_is_read() {
    for field in samples::FIELDS {
        let (name, _) = field.split_once('=').unwrap_or((field, ""));
        let company = match name {
            "cclose" => "cid=k1&",
            "roff" | "rsiz" => "fsiz=23,17&",
            _ => "",
        };
        let read = |text: &str| Query::parse(text, &QueryLimits::default());
        let found = read(&format!("{company}{field}"));
        if ["upload", "subtarget"].contains(&name) {
            let refusal = found.map_err(|error| error.refusal);
            assert_eq!(refusal, Err(Refusal::Unsupported), "{field}");
            continue;
        }
        let query = found.unwrap_or_else(|error| panic!("{field}: {error}"));
        assert_ne!(
            query,
            read(company.trim_end_matches('&')).unwrap(),
            "{field}"
        );
    }
}

#[test]
fn every_header_of_a_reply_is_read() {
    for line in samples::REPLY_HEADERS {
        reply(line);
    }
    for line in samples::CLIENT_HEADERS {
        let answer = head(&["HTTP/1.1 200 OK", line]);
        let (status, headers) = response_head(&answer, 1).expect(line);
        assert_eq!((status, headers.len()), (200, 1), "{line}");
        if line.starts_with("JPIP-") {
            reply(line);
        }
    }
}

/// A server takes GET and POST alone, and no body whose length is not given.
#[test]
fn every_line_of_http_is_read() {
    const HOST: &str = "Host: localhost";
    let request = |lines: &[&str]| request_head(&head(lines), 3).map(drop);
    for line in samples::LINES {
        if line.starts_with("HTTP/") {
            response_head(&head(&[line]), 0).expect(line);
        } else if let Some((method, target)) =
            line.split_once(" ").filter(|_| line.contains(" HTTP/"))
        {
            let (expected, lines): (_, &[_]) = match method {
                "GET" => (Ok(()), &[line, HOST]),
                "POST" => (Ok(()), &[line, HOST, "Content-Length: 0"]),
                _ => (Err(405), &[line, HOST]),
            };
            assert_eq!(request(lines), expected, "{line}");
            if method == "HEAD" {
                let same = format!("GET {target}");
                assert_eq!(request(&[&same, HOST]), Ok(()), "{line}");
            }
        } else {
            let answer = head(&["HTTP/1.1 200 OK", line]);
            let (_, headers) = response_head(&answer, 1).expect(line);
            assert_eq!(headers.len(), 1, "{line}");
            let (name, _) = line.split_once(": ").expect(line);
            let (expected, lines): (_, &[_]) = match name {
                "Host" => (Ok(()), &["GET / HTTP/1.1", line]),
                "Content-Length" => (Ok(()), &["POST / HTTP/1.1", HOST, line]),
                "Transfer-Encoding" => (Err(411), &["POST / HTTP/1.1", HOST, line]),
                _ => (Ok(()), &["GET / HTTP/1.1", HOST, line]),
            };
            assert_eq!(request(lines), expected, "{line}");
        }
    }
    for text in samples::URLS {
        assert!(url(text).is_some(), "{text}");
    }
}
