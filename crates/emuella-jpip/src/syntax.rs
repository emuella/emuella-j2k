//! Lexical pieces that request fields and response headers share.
use crate::query::Refusal;
use alloc::{string::String, vec::Vec};
use core::fmt;

/// A run of indices, `first` to `last` with both ends included. Without a
/// `last` it has no upper end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexRange {
    pub first: u64,
    pub last: Option<u64>,
}
impl IndexRange {
    /// A range of one index.
    pub fn one(index: u64) -> Self {
        Self {
            first: index,
            last: Some(index),
        }
    }
    pub fn contains(&self, index: u64) -> bool {
        index >= self.first && self.last.is_none_or(|last| index <= last)
    }
    pub(crate) fn is_one(&self) -> bool {
        self.last == Some(self.first)
    }
    pub(crate) fn parse(text: &str) -> Result<Self, Refusal> {
        let Some((first, last)) = text.split_once('-') else {
            return Ok(Self::one(uint(text)?));
        };
        let first = uint(first)?;
        let last = if last.is_empty() {
            None
        } else {
            Some(uint(last)?)
        };
        if last.is_some_and(|last| last < first) {
            return Err(Refusal::Malformed);
        }
        Ok(Self { first, last })
    }
}
impl fmt::Display for IndexRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.last {
            Some(last) if last == self.first => write!(f, "{last}"),
            Some(last) => write!(f, "{}-{last}", self.first),
            None => write!(f, "{}-", self.first),
        }
    }
}

/// A run of codestream indices of which every `step`th is meant, from the first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SampledRange {
    pub range: IndexRange,
    pub step: u64,
}
impl SampledRange {
    pub fn contains(&self, index: u64) -> bool {
        self.range.contains(index)
            && (index - self.range.first)
                .checked_rem(self.step)
                .is_some_and(|rest| rest == 0)
    }
    pub(crate) fn parse(text: &str) -> Result<Self, Refusal> {
        let (range, step) = match text.split_once(':') {
            Some((range, step)) => (range, uint(step)?),
            None => (text, 1),
        };
        if step == 0 {
            return Err(Refusal::Malformed);
        }
        Ok(Self {
            range: IndexRange::parse(range)?,
            step,
        })
    }
}
impl fmt::Display for SampledRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.range)?;
        if self.step != 1 {
            write!(f, ":{}", self.step)?;
        }
        Ok(())
    }
}

/// Digits alone. More digits than a `u64` holds are a limit, not bad syntax.
pub(crate) fn uint(text: &str) -> Result<u64, Refusal> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Refusal::Malformed);
    }
    text.parse().map_err(|_| Refusal::Limit)
}
pub(crate) fn pair(text: &str) -> Result<[u64; 2], Refusal> {
    let (a, b) = text.split_once(',').ok_or(Refusal::Malformed)?;
    Ok([uint(a)?, uint(b)?])
}
/// One or more entries with `separator` between them, at most `most` of them.
pub(crate) fn list<T>(
    text: &str,
    separator: char,
    most: usize,
    entry: impl Fn(&str) -> Result<T, Refusal>,
) -> Result<Vec<T>, Refusal> {
    let mut out = Vec::new();
    for part in text.split(separator) {
        if out.len() >= most {
            return Err(Refusal::Limit);
        }
        out.push(entry(part)?);
    }
    Ok(out)
}
pub(crate) fn join<T: fmt::Display>(entries: &[T], separator: char) -> String {
    use fmt::Write;
    let mut out = String::new();
    for (at, entry) in entries.iter().enumerate() {
        if at > 0 {
            out.push(separator);
        }
        // Writing to a string cannot fail.
        let _ = write!(out, "{entry}");
    }
    out
}
fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._-".contains(&b)
}
pub(crate) fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(token_byte)
}
/// Identifiers of targets and channels: at most 255 characters.
pub(crate) fn is_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= 255 && text.bytes().all(|b| token_byte(b) || b == b';')
}
pub(crate) fn id(text: &str) -> Result<String, Refusal> {
    if is_id(text) {
        Ok(text.into())
    } else {
        Err(Refusal::Malformed)
    }
}
pub(crate) fn yes_no(text: &str) -> Result<bool, Refusal> {
    match text {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(Refusal::Malformed),
    }
}

/// Four characters of a box type or a file brand: letters and digits stand for
/// themselves, `_` for a space, and a backslash with three octal digits for
/// any byte.
pub(crate) fn four_characters(text: &str) -> Result<[u8; 4], Refusal> {
    let mut rest = text.as_bytes();
    let mut out = [0; 4];
    for byte in &mut out {
        *byte = match rest {
            [
                b'\\',
                a @ b'0'..=b'3',
                b @ b'0'..=b'7',
                c @ b'0'..=b'7',
                tail @ ..,
            ] => {
                rest = tail;
                ((a - b'0') << 6) | ((b - b'0') << 3) | (c - b'0')
            }
            [b'_', tail @ ..] => {
                rest = tail;
                b' '
            }
            [b, tail @ ..] if b.is_ascii_alphanumeric() => {
                rest = tail;
                *b
            }
            _ => return Err(Refusal::Malformed),
        };
    }
    if rest.is_empty() {
        Ok(out)
    } else {
        Err(Refusal::Malformed)
    }
}
pub(crate) fn write_four_characters(f: &mut fmt::Formatter<'_>, bytes: [u8; 4]) -> fmt::Result {
    for b in bytes {
        match b {
            b' ' => write!(f, "_")?,
            b if b.is_ascii_alphanumeric() => write!(f, "{}", b as char)?,
            b => write!(f, "\\{b:03o}")?,
        }
    }
    Ok(())
}

/// Undo percent encoding. A bare `+` means a space in a form and itself in a
/// path, so it is refused rather than guessed at.
pub(crate) fn percent_decode(text: &str) -> Result<String, Refusal> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let mut digit = || {
                    bytes
                        .next()
                        .and_then(|b| (b as char).to_digit(16))
                        .ok_or(Refusal::Malformed)
                };
                (digit()? * 16 + digit()?) as u8
            }
            b'+' => return Err(Refusal::Malformed),
            // Controls and spaces do not belong in a query as they stand.
            0..=32 | 127 => return Err(Refusal::Malformed),
            b => b,
        });
    }
    String::from_utf8(out).map_err(|_| Refusal::Malformed)
}
pub(crate) fn percent_encode(text: &str, out: &mut String) {
    use fmt::Write;
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~,:;*!/".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
}
