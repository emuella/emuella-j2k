//! Requests that have a chance of being read.

use super::jpip::Input;
use emuella_jpip_http::test_support::samples::FIELDS;

/// Raw text, or fields that are put together and then spoilt.
pub fn text(input: &mut Input<'_>) -> String {
    let fields = input.byte() % 16;
    let mut text = Vec::new();
    for _ in 0..fields {
        if !text.is_empty() {
            text.push(b'&');
        }
        text.extend(input.one_of(FIELDS).as_bytes());
    }
    if fields == 0 {
        text.extend(input.take(1 << 12));
    } else {
        input.spoil(&mut text);
    }
    String::from_utf8_lossy(&text).into_owned()
}
