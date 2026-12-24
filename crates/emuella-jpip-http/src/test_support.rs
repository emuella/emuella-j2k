//! What reads HTTP, without a connection. It may change at any time.
use crate::{http, wire};

pub mod samples;
#[cfg(test)]
mod tests;

/// How long the head at the start of `bytes` is, when they come `step` at a
/// time.
pub fn head_length(bytes: &[u8], step: usize) -> Option<usize> {
    let mut read = 0;
    while read < bytes.len() {
        let next = (read + step.max(1)).min(bytes.len());
        if let Some(end) = http::head_end(&bytes[..next], read) {
            return Some(end);
        }
        read = next;
    }
    None
}

/// The path, the query and the length of the body of a request, or the status
/// that refuses it.
pub fn request_head(
    bytes: &[u8],
    most_headers: usize,
) -> Result<(String, String, Option<usize>), u16> {
    let head = http::parse(bytes, most_headers, &["images.test".into()])?;
    Ok((head.path, head.query, head.body))
}

/// Names and values.
pub type Headers = Vec<(String, String)>;

/// The status and the headers of a response.
pub fn response_head(bytes: &[u8], most_headers: usize) -> Result<(u16, Headers), &'static str> {
    let head = wire::Head::parse(bytes, most_headers)?;
    Ok((head.status, head.headers))
}

/// The authority and the path of a URL that a client takes.
pub fn url(text: &str) -> Option<(String, String)> {
    let url = wire::Url::parse(text)?;
    Some((url.authority, url.path))
}
