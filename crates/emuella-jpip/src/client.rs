//! What a client can do and would rather have: the `type`, `cap` and `pref`
//! fields. A channel keeps the last two from one request to the next.
use crate::{
    StreamKind,
    query::Refusal,
    syntax::{four_characters, is_token, list, uint, write_four_characters},
};
use alloc::{string::String, vec::Vec};
use core::{fmt, mem::discriminant};

/// A form in which the client takes the response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImageType {
    /// A JPP- or JPT-stream. `extended` asks for the longer headers of
    /// precinct and tile messages.
    Stream { kind: StreamKind, extended: bool },
    /// The bytes of the target as they are.
    Raw,
    /// Any other media type or token, as it was written.
    Other(String),
}
impl ImageType {
    pub(crate) fn parse(text: &str) -> Result<Self, Refusal> {
        let mut parts = text.split(';');
        let name = parts.next().unwrap_or_default();
        let known = match name.split_once('/') {
            Some((kind, subtype)) => is_token(kind) && is_token(subtype),
            None => is_token(name),
        };
        let parameters = parts.clone().all(|parameter| {
            parameter
                .split_once('=')
                .is_some_and(|(name, value)| is_token(name) && is_token(value))
        });
        if !known || !parameters {
            return Err(Refusal::Malformed);
        }
        let parameters = (parts.next(), parts.next());
        Ok(
            match (name.strip_prefix("image/").unwrap_or(name), parameters) {
                ("jpp-stream", (None, _)) => Self::stream(StreamKind::Jpp, false),
                ("jpp-stream", (Some("ptype=ext"), None)) => Self::stream(StreamKind::Jpp, true),
                ("jpt-stream", (None, _)) => Self::stream(StreamKind::Jpt, false),
                ("jpt-stream", (Some("ttype=ext"), None)) => Self::stream(StreamKind::Jpt, true),
                ("raw", (None, _)) if name == "raw" => Self::Raw,
                _ => Self::Other(text.into()),
            },
        )
    }
    fn stream(kind: StreamKind, extended: bool) -> Self {
        Self::Stream { kind, extended }
    }
}
impl fmt::Display for ImageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stream { kind, extended } => match (kind, extended) {
                (StreamKind::Jpp, false) => "jpp-stream",
                (StreamKind::Jpp, true) => "jpp-stream;ptype=ext",
                (StreamKind::Jpt, false) => "jpt-stream",
                (StreamKind::Jpt, true) => "jpt-stream;ttype=ext",
            },
            Self::Raw => "raw",
            Self::Other(text) => text,
        })
    }
}

/// One thing that a client says it can do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Capability {
    /// `cc.`: it reads files that list this brand.
    Brand([u8; 4]),
    /// `vc.`: a vendor's own, with its value.
    Vendor { code: String, value: Option<String> },
    /// `depth:`: the most bits a sample that it has a use for.
    Depth(u64),
    /// `config:`: flags for colour, pointer and keyboard.
    Config(u8),
}
impl Capability {
    pub(crate) fn parse(text: &str) -> Result<Self, Refusal> {
        if let Some(code) = text.strip_prefix("cc.") {
            Ok(Self::Brand(four_characters(code)?))
        } else if let Some(rest) = text.strip_prefix("vc.") {
            let (code, value) = match rest.split_once(':') {
                Some((code, value)) => (code, Some(value)),
                None => (rest, None),
            };
            let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b);
            if code.is_empty()
                || !code.bytes().all(plain)
                || value.is_some_and(|value| !is_token(value))
            {
                return Err(Refusal::Malformed);
            }
            Ok(Self::Vendor {
                code: code.into(),
                value: value.map(Into::into),
            })
        } else if let Some(depth) = text.strip_prefix("depth:") {
            Ok(Self::Depth(uint(depth)?))
        } else if let Some(flags) = text.strip_prefix("config:") {
            let flags = uint(flags)?.try_into().map_err(|_| Refusal::Malformed)?;
            Ok(Self::Config(flags))
        } else {
            Err(Refusal::Malformed)
        }
    }
    fn group(&self) -> u8 {
        match self {
            Self::Brand(_) | Self::Vendor { .. } => 0,
            Self::Depth(_) => 1,
            Self::Config(_) => 2,
        }
    }
}
impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Brand(code) => {
                write!(f, "cc.")?;
                write_four_characters(f, *code)
            }
            Self::Vendor { code, value } => {
                write!(f, "vc.{code}")?;
                match value {
                    Some(value) => write!(f, ":{value}"),
                    None => Ok(()),
                }
            }
            Self::Depth(depth) => write!(f, "depth:{depth}"),
            Self::Config(flags) => write!(f, "config:{flags}"),
        }
    }
}

/// One set of related preferences.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Preference {
    Window(WindowHandling),
    /// Ways of giving a colour space, the best first, each with the worst
    /// approximation that is still of use.
    Colour(Vec<(ColourMethod, Option<u64>)>),
    /// The most bits a second to send.
    MaxBandwidth(u64),
    /// This channel's share of the bandwidth, against the shares of the rest.
    Slice(u64),
    Placeholder(PlaceholderChoice),
    Sequence(CodestreamOrder),
    Excess(Conciseness),
    /// One that this version does not know, as it was written.
    Other(String),
}
/// What to do when the window is too much to serve as asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowHandling {
    /// Serve it all, in any order.
    Full,
    /// Serve less of it, but evenly. This is the default.
    Progressive,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColourMethod {
    Enumerated,
    RestrictedIcc,
    AnyIcc,
    Vendor,
}
/// Which content that a placeholder box offers is the most wanted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaceholderChoice {
    Incremental,
    Equivalent,
    Original,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodestreamOrder {
    Sequential,
    Reverse,
    Interleaved,
}
/// Whether data that was not asked for may come too.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Conciseness {
    Loose,
    Concise,
}
impl Preference {
    /// `most` limits the ways of giving a colour space.
    pub(crate) fn parse(text: &str, most: usize) -> Result<Self, Refusal> {
        Ok(match text {
            "fullwindow" => Self::Window(WindowHandling::Full),
            "progressive" => Self::Window(WindowHandling::Progressive),
            "loose" => Self::Excess(Conciseness::Loose),
            "concise" => Self::Excess(Conciseness::Concise),
            "meta:incr" => Self::Placeholder(PlaceholderChoice::Incremental),
            "meta:equiv" => Self::Placeholder(PlaceholderChoice::Equivalent),
            "meta:orig" => Self::Placeholder(PlaceholderChoice::Original),
            "codeseq:sequential" => Self::Sequence(CodestreamOrder::Sequential),
            "codeseq:reverse-sequential" => Self::Sequence(CodestreamOrder::Reverse),
            "codeseq:interleaved" => Self::Sequence(CodestreamOrder::Interleaved),
            _ if text.starts_with("mbw:") => Self::MaxBandwidth(bandwidth(&text[4..])?),
            _ if text.starts_with("slice:") => Self::Slice(positive(&text[6..])?),
            _ if text.split(';').all(|entry| colour_method(entry).is_some()) => {
                Self::Colour(list(text, ';', most, |entry| {
                    let limit = entry.split_once(':').map(|(_, limit)| uint(limit));
                    let method = colour_method(entry).ok_or(Refusal::Malformed)?;
                    Ok((method, limit.transpose()?))
                })?)
            }
            // The text has a server pass over what it does not understand, but
            // may have it repeat the words in a header: hold them to visible
            // characters.
            _ if !text.is_empty() && text.bytes().all(|b| (33..=126).contains(&b)) => {
                Self::Other(text.into())
            }
            _ => return Err(Refusal::Malformed),
        })
    }
    fn same_set(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Other(a), Self::Other(b)) => a == b,
            _ => discriminant(self) == discriminant(other),
        }
    }
}
const COLOURS: [(&str, ColourMethod); 4] = [
    ("color-enum", ColourMethod::Enumerated),
    ("color-ricc", ColourMethod::RestrictedIcc),
    ("color-icc", ColourMethod::AnyIcc),
    ("color-vend", ColourMethod::Vendor),
];
fn colour_method(entry: &str) -> Option<ColourMethod> {
    let name = entry.split(':').next()?;
    COLOURS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, method)| *method)
}
fn positive(text: &str) -> Result<u64, Refusal> {
    match uint(text)? {
        0 => Err(Refusal::Malformed),
        n => Ok(n),
    }
}
fn bandwidth(text: &str) -> Result<u64, Refusal> {
    let (digits, shift) = match text.as_bytes().last() {
        Some(b'K') => (&text[..text.len() - 1], 10),
        Some(b'M') => (&text[..text.len() - 1], 20),
        Some(b'G') => (&text[..text.len() - 1], 30),
        Some(b'T') => (&text[..text.len() - 1], 40),
        _ => (text, 0),
    };
    positive(digits)?
        .checked_mul(1 << shift)
        .ok_or(Refusal::Limit)
}
impl fmt::Display for Preference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Window(WindowHandling::Full) => "fullwindow",
            Self::Window(WindowHandling::Progressive) => "progressive",
            Self::Excess(Conciseness::Loose) => "loose",
            Self::Excess(Conciseness::Concise) => "concise",
            Self::Placeholder(PlaceholderChoice::Incremental) => "meta:incr",
            Self::Placeholder(PlaceholderChoice::Equivalent) => "meta:equiv",
            Self::Placeholder(PlaceholderChoice::Original) => "meta:orig",
            Self::Sequence(CodestreamOrder::Sequential) => "codeseq:sequential",
            Self::Sequence(CodestreamOrder::Reverse) => "codeseq:reverse-sequential",
            Self::Sequence(CodestreamOrder::Interleaved) => "codeseq:interleaved",
            Self::MaxBandwidth(bits) => return write!(f, "mbw:{bits}"),
            Self::Slice(share) => return write!(f, "slice:{share}"),
            Self::Colour(methods) => {
                for (at, (method, limit)) in methods.iter().enumerate() {
                    if at > 0 {
                        write!(f, ";")?;
                    }
                    for (name, known) in COLOURS {
                        if known == *method {
                            write!(f, "{name}")?;
                        }
                    }
                    if let Some(limit) = limit {
                        write!(f, ":{limit}")?;
                    }
                }
                return Ok(());
            }
            Self::Other(text) => text,
        })
    }
}

/// A preference and whether the request must fail without it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preferred {
    pub preference: Preference,
    /// The `/r` suffix.
    pub required: bool,
}
impl Preferred {
    pub(crate) fn parse(text: &str, most: usize) -> Result<Self, Refusal> {
        let (text, required) = match text.strip_suffix("/r") {
            Some(text) => (text, true),
            None => (text, false),
        };
        Ok(Self {
            preference: Preference::parse(text, most)?,
            required,
        })
    }
}
impl fmt::Display for Preferred {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.preference)?;
        if self.required {
            write!(f, "/r")?;
        }
        Ok(())
    }
}
pub(crate) fn parse_preferences(text: &str, most: usize) -> Result<Vec<Preferred>, Refusal> {
    let all = list(text, ',', most, |entry| Preferred::parse(entry, most))?;
    let mut kept: Vec<&Preferred> = Vec::new();
    for entry in &all {
        // Sets of a known kind are few, so only names that this version does
        // not know make the list long, and `most` bounds it.
        if kept
            .iter()
            .any(|other| other.preference.same_set(&entry.preference))
        {
            return Err(Refusal::Malformed);
        }
        kept.push(entry);
    }
    Ok(all)
}

/// What a channel remembers of its client.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClientProfile {
    pub capabilities: Vec<Capability>,
    pub preferences: Vec<Preference>,
}
impl ClientProfile {
    /// Take over what a request says. A group of capabilities or a set of
    /// preferences that it names replaces the old one whole, and the others
    /// stay. Preferences that this version does not know are not kept. At most
    /// `most` capabilities are.
    pub fn update(
        &mut self,
        capabilities: &[Capability],
        preferences: &[Preferred],
        most: usize,
    ) -> Result<(), Refusal> {
        let mut next = self.clone();
        next.capabilities
            .retain(|old| !capabilities.iter().any(|new| new.group() == old.group()));
        next.capabilities.extend_from_slice(capabilities);
        next.preferences
            .retain(|old| !preferences.iter().any(|new| new.preference.same_set(old)));
        next.preferences.extend(
            preferences
                .iter()
                .map(|new| &new.preference)
                .filter(|new| !matches!(new, Preference::Other(_)))
                .cloned(),
        );
        if next.capabilities.len() > most {
            return Err(Refusal::Limit);
        }
        *self = next;
        Ok(())
    }
    /// How to treat a window that is too much to serve as asked.
    pub fn window_handling(&self) -> WindowHandling {
        self.preferences
            .iter()
            .find_map(|preference| match preference {
                Preference::Window(handling) => Some(*handling),
                _ => None,
            })
            .unwrap_or(WindowHandling::Progressive)
    }
}
