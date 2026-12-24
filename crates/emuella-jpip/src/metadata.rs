//! What a client asks of the boxes of a file: the `metareq` field.
use crate::{
    query::Refusal,
    syntax::{four_characters, join, uint, write_four_characters},
};
use alloc::vec::Vec;
use core::fmt;

/// A `metareq` field: groups of box types, each with a place to look.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MetadataRequest {
    pub groups: Vec<MetadataGroup>,
    /// The response holds metadata and nothing of the image.
    pub only: bool,
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MetadataGroup {
    pub boxes: Vec<BoxRequest>,
    /// The metadata-bin to look in and below. None is bin 0.
    pub root: Option<u64>,
    /// How many levels below the root's own to look at. None is all.
    pub depth: Option<u64>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoxRequest {
    /// None is a box of any type.
    pub box_type: Option<[u8; 4]>,
    pub limit: BoxLimit,
    pub contexts: BoxContexts,
    /// Before the data of the image.
    pub first: bool,
}
/// How much of a box that matches is wanted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoxLimit {
    Whole,
    /// The header and this many bytes of the contents.
    Bytes(u64),
    /// Its header, and those of the boxes in it down to the group's depth.
    Skeleton,
}
/// The relations to the view window from which boxes are taken. With all four
/// unset the request does not name any.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BoxContexts {
    /// `w`: tied to a region that meets the window.
    pub window: bool,
    /// `s`: tied to a codestream of the window, not to a region.
    pub stream: bool,
    /// `g`: relevant to the window in any other way.
    pub general: bool,
    /// `a`: every box of the target.
    pub all: bool,
}

impl MetadataRequest {
    /// `most` limits the box types and the groups together.
    pub(crate) fn parse(text: &str, most: usize) -> Result<Self, Refusal> {
        let (text, only) = match text.strip_suffix("!!") {
            Some(text) => (text, true),
            None => (text, false),
        };
        let mut left = most;
        let mut groups = Vec::new();
        for part in text.split(',') {
            left = left.checked_sub(1).ok_or(Refusal::Limit)?;
            let (boxes, place) = part
                .strip_prefix('[')
                .and_then(|part| part.split_once(']'))
                .ok_or(Refusal::Malformed)?;
            let mut group = MetadataGroup::default();
            for text in boxes.split(';') {
                left = left.checked_sub(1).ok_or(Refusal::Limit)?;
                group.boxes.push(BoxRequest::parse(text)?);
            }
            let place = match place.strip_prefix('R') {
                Some(rest) => {
                    let (root, rest) = leading_uint(rest)?;
                    group.root = Some(root);
                    rest
                }
                None => place,
            };
            let place = match place.strip_prefix('D') {
                Some(rest) => {
                    let (depth, rest) = leading_uint(rest)?;
                    group.depth = Some(depth);
                    rest
                }
                None => place,
            };
            if !place.is_empty() {
                return Err(Refusal::Malformed);
            }
            groups.push(group);
        }
        Ok(Self { groups, only })
    }
}
fn leading_uint(text: &str) -> Result<(u64, &str), Refusal> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    Ok((uint(&text[..end])?, &text[end..]))
}
impl BoxRequest {
    /// Every box of one type, or of any type, whole.
    pub fn whole(box_type: Option<[u8; 4]>) -> Self {
        Self {
            box_type,
            limit: BoxLimit::Whole,
            contexts: BoxContexts::default(),
            first: false,
        }
    }
    fn parse(text: &str) -> Result<Self, Refusal> {
        let (text, first) = match text.strip_suffix('!') {
            Some(text) => (text, true),
            None => (text, false),
        };
        let (text, contexts) = match text.split_once('/') {
            Some((text, flags)) => (text, BoxContexts::parse(flags)?),
            None => (text, BoxContexts::default()),
        };
        let (text, limit) = match text.split_once(':') {
            Some((text, "r")) => (text, BoxLimit::Skeleton),
            Some((text, bytes)) => (text, BoxLimit::Bytes(uint(bytes)?)),
            None => (text, BoxLimit::Whole),
        };
        let box_type = match text {
            "*" => None,
            _ => Some(four_characters(text)?),
        };
        Ok(Self {
            box_type,
            limit,
            contexts,
            first,
        })
    }
}
impl BoxContexts {
    fn parse(text: &str) -> Result<Self, Refusal> {
        if text.is_empty() {
            return Err(Refusal::Malformed);
        }
        let mut out = Self::default();
        for flag in text.bytes() {
            match flag {
                b'w' => out.window = true,
                b's' => out.stream = true,
                b'g' => out.general = true,
                b'a' => out.all = true,
                _ => return Err(Refusal::Malformed),
            }
        }
        Ok(out)
    }
}
impl fmt::Display for MetadataRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", join(&self.groups, ','))?;
        if self.only {
            write!(f, "!!")?;
        }
        Ok(())
    }
}
impl fmt::Display for MetadataGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", join(&self.boxes, ';'))?;
        if let Some(root) = self.root {
            write!(f, "R{root}")?;
        }
        if let Some(depth) = self.depth {
            write!(f, "D{depth}")?;
        }
        Ok(())
    }
}
impl fmt::Display for BoxRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.box_type {
            Some(bytes) => write_four_characters(f, bytes)?,
            None => write!(f, "*")?,
        }
        match self.limit {
            BoxLimit::Whole => {}
            BoxLimit::Bytes(bytes) => write!(f, ":{bytes}")?,
            BoxLimit::Skeleton => write!(f, ":r")?,
        }
        if self.contexts != BoxContexts::default() {
            write!(f, "/")?;
            for (set, flag) in [
                (self.contexts.window, 'w'),
                (self.contexts.stream, 's'),
                (self.contexts.general, 'g'),
                (self.contexts.all, 'a'),
            ] {
                if set {
                    write!(f, "{flag}")?;
                }
            }
        }
        if self.first {
            write!(f, "!")?;
        }
        Ok(())
    }
}
