#![no_main]

use emuella_jpip_http::test_support::{head_length, request_head, response_head, url};
use libfuzzer_sys::fuzz_target;

#[path = "support/jpip.rs"]
mod jpip;
use emuella_jpip_http::test_support::samples::{LINES, URLS};
use jpip::*;

const MOST_HEADERS: usize = 6;

// The readers of what comes before a body, and of a URL. No line break or
// other control character gets through any of them.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    let step = usize::from(input.byte());
    let lines = input.byte() % 8;
    if lines == 7 {
        let mut text = input.one_of(URLS).as_bytes().to_vec();
        input.spoil(&mut text);
        check_url(&String::from_utf8_lossy(&text));
        check_url(&String::from_utf8_lossy(input.0));
        return;
    }
    let mut bytes = Vec::new();
    for _ in 0..lines {
        bytes.extend(input.one_of(LINES).as_bytes());
        bytes.extend(b"\r\n");
    }
    bytes.extend(b"\r\n");
    input.spoil(&mut bytes);
    if lines == 0 {
        bytes = input.0.to_vec();
    }

    let end = head_length(&bytes, step);
    assert_eq!(end, head_length(&bytes, bytes.len()));
    let head = end.map_or(&bytes[..], |end| &bytes[..end]);
    match request_head(head, MOST_HEADERS) {
        Ok((_, query, _)) => {
            assert!(end.is_some());
            assert!(!query.contains(char::is_control));
        }
        Err(status) => assert!((400..600).contains(&status)),
    }
    if let Ok((status, headers)) = response_head(head, MOST_HEADERS) {
        assert!((100..600).contains(&status) && headers.len() <= MOST_HEADERS);
        for (name, value) in headers {
            assert!(!name.is_empty() && !name.contains([' ', ':', '\t']));
            assert!(!value.contains(|c: char| c.is_control() && c != '\t'));
        }
    }
});

fn check_url(text: &str) {
    if let Some((authority, path)) = url(text) {
        assert!(path.starts_with('/') && path.bytes().all(|byte| byte.is_ascii_graphic()));
        assert!(authority.bytes().all(|byte| byte.is_ascii_graphic()));
        let again = format!("http://{authority}{path}");
        assert_eq!(url(&again), Some((authority, path)));
    }
}
