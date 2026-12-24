use crate::{BinKey, Error};
use alloc::vec::Vec;

/// The two forms in which the parts of an image are delivered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamKind {
    /// By precinct, with tile headers.
    Jpp,
    /// By tile, as a run of tile-parts.
    Jpt,
}
impl StreamKind {
    /// The bin of a message, or None for a class that no text defines and a
    /// reader passes over. A class that belongs to the other form is an error.
    fn bin(self, class: u64, id: u64) -> Result<Option<BinKey>, Error> {
        match (self, class) {
            (Self::Jpp, 0 | 1) => Ok(Some(BinKey { class: 0, id })),
            (Self::Jpp, 2) | (_, 8) => Ok(Some(BinKey { class, id })),
            (Self::Jpt, 4 | 5) => Ok(Some(BinKey::tile(id))),
            (_, 6) if id == 0 => Ok(Some(BinKey { class, id })),
            (_, 0..=2 | 4..=6) => Err(Error::Malformed),
            _ => Ok(None),
        }
    }
    /// Whether messages of this form carry bins of this key.
    pub fn carries(self, key: BinKey) -> bool {
        self.bin(key.class, key.id) == Ok(Some(key))
    }
}

/// Why a server ended a response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EndReason {
    /// The client holds all of the image that there is.
    ImageDone,
    /// The client holds all that belongs to its window.
    WindowDone,
    /// A later request took over.
    WindowChange,
    /// The request's `len` was reached.
    ByteLimit,
    /// The request's `quality` was reached.
    QualityLimit,
    /// The session is over, and its channels with it.
    SessionLimit,
    /// Some limit of the server on this one response.
    ResponseLimit,
    Unspecified,
    /// A code that the text keeps for later use.
    Reserved(u8),
}
impl EndReason {
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::ImageDone,
            2 => Self::WindowDone,
            3 => Self::WindowChange,
            4 => Self::ByteLimit,
            5 => Self::QualityLimit,
            6 => Self::SessionLimit,
            7 => Self::ResponseLimit,
            255 => Self::Unspecified,
            _ => Self::Reserved(code),
        }
    }
    pub fn code(self) -> u8 {
        match self {
            Self::ImageDone => 1,
            Self::WindowDone => 2,
            Self::WindowChange => 3,
            Self::ByteLimit => 4,
            Self::QualityLimit => 5,
            Self::SessionLimit => 6,
            Self::ResponseLimit => 7,
            Self::Unspecified => 255,
            Self::Reserved(code) => code,
        }
    }
}

/// One delivered fragment. `final_bin` applies to the end of this fragment only.
#[derive(Clone, Copy, Debug)]
pub struct DataMessage<'a> {
    pub key: BinKey,
    pub offset: u64,
    pub final_bin: bool,
    /// Given with the end of an extended message. For a precinct, the layers
    /// that are complete with all bytes up to here. For a tile, the resolution
    /// levels, from the highest, that are not: 0 when all are complete, and
    /// one more than the most levels of any component when none is.
    pub auxiliary: Option<u64>,
    pub bytes: &'a [u8],
}
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    Data(DataMessage<'a>),
    End { reason: u8 },
}
#[derive(Clone, Copy)]
struct Header {
    class: u64,
    csn: u64,
    id: u64,
    offset: u64,
    remaining: u64,
    final_bin: bool,
    auxiliary: Option<u64>,
    reason: Option<u8>,
}
/// Incremental response parser. A parser belongs to one HTTP response, while a
/// cache may outlive many responses. On any error discard this parser.
pub struct Decoder {
    header: Vec<u8>,
    pending: Option<Header>,
    class: u64,
    csn: u64,
    max_body: u64,
    ended: bool,
    failed: bool,
    kind: Option<StreamKind>,
}
impl Decoder {
    /// A reader of one form of stream. It gives tile bins as well, which `new`
    /// passes over, and refuses a class that belongs to the other form.
    pub fn for_stream(kind: StreamKind, max_body: u64) -> Self {
        Self {
            kind: Some(kind),
            ..Self::new(max_body)
        }
    }
    fn bin(&self, class: u64, id: u64) -> Result<Option<BinKey>, Error> {
        match self.kind {
            Some(kind) => kind.bin(class, id),
            None => Ok(BinKey::new(class, id).ok()),
        }
    }
    pub fn new(max_body: u64) -> Self {
        Self {
            header: Vec::new(),
            pending: None,
            class: 0,
            csn: 0,
            max_body,
            ended: false,
            failed: false,
            kind: None,
        }
    }
    pub fn push(
        &mut self,
        input: &[u8],
        mut emit: impl FnMut(Event<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Malformed);
        }
        let result = self.consume(input, &mut emit);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn consume(
        &mut self,
        mut input: &[u8],
        emit: &mut impl FnMut(Event<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while !input.is_empty() || self.pending.is_some_and(|p| p.remaining == 0) {
            if self.ended {
                return Err(Error::Malformed);
            }
            if let Some(mut h) = self.pending.take() {
                let amount = core::cmp::min(h.remaining, input.len() as u64) as usize;
                let bytes = &input[..amount];
                input = &input[amount..];
                h.remaining -= amount as u64;
                if h.reason.is_none()
                    && (h.csn == 0 || h.class == 8)
                    && let Some(key) = self.bin(h.class, h.id)?
                {
                    emit(Event::Data(DataMessage {
                        key,
                        offset: h.offset,
                        final_bin: h.final_bin && h.remaining == 0,
                        auxiliary: if h.remaining == 0 { h.auxiliary } else { None },
                        bytes,
                    }))?;
                }
                h.offset = h.offset.checked_add(amount as u64).ok_or(Error::Limit)?;
                if h.remaining == 0 {
                    if let Some(reason) = h.reason {
                        self.ended = true;
                        emit(Event::End { reason })?;
                    }
                } else {
                    self.pending = Some(h);
                }
            } else {
                self.header.push(input[0]);
                input = &input[1..];
                if self.header.len() > 64 {
                    return Err(Error::Limit);
                }
                if let Some(h) = parse_header(&self.header, self.class, self.csn)? {
                    if h.remaining > self.max_body {
                        return Err(Error::Limit);
                    }
                    h.offset.checked_add(h.remaining).ok_or(Error::Limit)?;
                    if h.reason.is_none() {
                        // Before any of the body is taken in.
                        self.bin(h.class, h.id)?;
                        self.class = h.class;
                        self.csn = h.csn;
                    }
                    self.header.clear();
                    self.pending = Some(h);
                }
            }
        }
        Ok(())
    }
    /// An EOR and an exact framing boundary are mandatory for a complete response.
    pub fn finish(&self) -> Result<(), Error> {
        if self.failed {
            Err(Error::Malformed)
        } else if self.ended && self.header.is_empty() && self.pending.is_none() {
            Ok(())
        } else {
            Err(Error::Truncated)
        }
    }
}
fn vbas(bytes: &[u8], at: &mut usize) -> Result<Option<u64>, Error> {
    let mut value = 0u64;
    for count in 0..10 {
        let Some(&b) = bytes.get(*at) else {
            return Ok(None);
        };
        *at += 1;
        value = value
            .checked_mul(128)
            .and_then(|v| v.checked_add((b & 127) as u64))
            .ok_or(Error::Limit)?;
        if b & 128 == 0 {
            return Ok(Some(value));
        }
        if count == 9 {
            return Err(Error::Limit);
        }
    }
    Err(Error::Limit)
}
fn parse_header(
    bytes: &[u8],
    previous_class: u64,
    previous_csn: u64,
) -> Result<Option<Header>, Error> {
    let first = bytes[0];
    let mut at = 1;
    if first == 0 {
        let Some(&reason) = bytes.get(at) else {
            return Ok(None);
        };
        at += 1;
        let Some(length) = vbas(bytes, &mut at)? else {
            return Ok(None);
        };
        return Ok(Some(Header {
            reason: Some(reason),
            remaining: length,
            class: 0,
            csn: 0,
            id: 0,
            offset: 0,
            final_bin: false,
            auxiliary: None,
        }));
    }
    let presence = (first >> 5) & 3;
    if presence == 0 {
        return Err(Error::Malformed);
    }
    let mut id = (first & 15) as u64;
    let mut b = first;
    while b & 128 != 0 {
        let Some(&next) = bytes.get(at) else {
            return Ok(None);
        };
        at += 1;
        b = next;
        id = id
            .checked_mul(128)
            .and_then(|v| v.checked_add((b & 127) as u64))
            .ok_or(Error::Limit)?;
        if at > 10 {
            return Err(Error::Limit);
        }
    }
    let class = if presence >= 2 {
        let Some(v) = vbas(bytes, &mut at)? else {
            return Ok(None);
        };
        v
    } else {
        previous_class
    };
    let csn = if presence == 3 {
        let Some(v) = vbas(bytes, &mut at)? else {
            return Ok(None);
        };
        v
    } else {
        previous_csn
    };
    let Some(offset) = vbas(bytes, &mut at)? else {
        return Ok(None);
    };
    let Some(remaining) = vbas(bytes, &mut at)? else {
        return Ok(None);
    };
    let auxiliary = if class & 1 != 0 {
        let Some(v) = vbas(bytes, &mut at)? else {
            return Ok(None);
        };
        Some(v)
    } else {
        None
    };
    Ok(Some(Header {
        class,
        csn,
        id,
        offset,
        remaining,
        final_bin: first & 16 != 0,
        auxiliary,
        reason: None,
    }))
}
fn put_vbas(value: u64, out: &mut Vec<u8>) {
    let mut groups = [0u8; 10];
    let mut n = groups.len();
    let mut value = value;
    loop {
        n -= 1;
        groups[n] = (value & 127) as u8;
        value >>= 7;
        if value == 0 {
            break;
        }
    }
    let end = groups.len() - 1;
    for (i, &b) in groups.iter().enumerate().skip(n) {
        out.push(b | if i == end { 0 } else { 128 });
    }
}
/// Writes the headers of one response, leaving out a class that is the same as
/// that of the message before. All bins are of codestream 0.
#[derive(Clone, Debug)]
pub(crate) struct HeaderWriter {
    class: u64,
}
impl HeaderWriter {
    pub fn new() -> Self {
        Self { class: 0 }
    }
    /// The header, and the writer for the message after it.
    pub fn header(
        &self,
        key: BinKey,
        offset: u64,
        length: u64,
        final_bin: bool,
        auxiliary: Option<u64>,
    ) -> (Vec<u8>, Self) {
        let class = key.class + u64::from(auxiliary.is_some());
        let mut out = Vec::new();
        let presence = if class == self.class { 0x20 } else { 0x40 };
        put_bin_id(presence, final_bin, key.id, &mut out);
        if class != self.class {
            put_vbas(class, &mut out);
        }
        put_vbas(offset, &mut out);
        put_vbas(length, &mut out);
        if let Some(auxiliary) = auxiliary {
            put_vbas(auxiliary, &mut out);
        }
        (out, Self { class })
    }
}
/// Four bits of the identifier go in the first byte, after the flags.
fn put_bin_id(presence: u8, final_bin: bool, id: u64, out: &mut Vec<u8>) {
    let mut trailing = [0u8; 9];
    let mut at = trailing.len();
    let mut id = id;
    while id > 15 {
        at -= 1;
        trailing[at] = (id & 127) as u8;
        id >>= 7;
    }
    let more = at < trailing.len();
    out.push(presence | u8::from(final_bin) << 4 | id as u8 | u8::from(more) << 7);
    for (i, &b) in trailing.iter().enumerate().skip(at) {
        out.push(b | u8::from(i + 1 < trailing.len()) << 7);
    }
}
/// Explicit class and codestream identifiers make each generated message
/// independently parseable. Only codestream zero is emitted.
pub fn encode_message(message: DataMessage<'_>) -> Result<Vec<u8>, Error> {
    if BinKey::new(message.key.class, message.key.id)? != message.key {
        return Err(Error::Malformed);
    }
    message
        .offset
        .checked_add(message.bytes.len() as u64)
        .ok_or(Error::Limit)?;
    if message.auxiliary.is_some() && message.key.class != 0 {
        return Err(Error::Unsupported);
    }
    let mut out = Vec::new();
    put_bin_id(0x60, message.final_bin, message.key.id, &mut out);
    put_vbas(
        message.key.class + u64::from(message.auxiliary.is_some()),
        &mut out,
    );
    put_vbas(0, &mut out);
    put_vbas(message.offset, &mut out);
    put_vbas(message.bytes.len() as u64, &mut out);
    if let Some(auxiliary) = message.auxiliary {
        put_vbas(auxiliary, &mut out);
    }
    out.extend_from_slice(message.bytes);
    Ok(out)
}
/// Empty EOR body. Reasons are protocol values; the selected server emits
/// window completion (2) or byte limit (4).
pub fn encode_end(reason: u8) -> [u8; 3] {
    [0, reason, 0]
}
