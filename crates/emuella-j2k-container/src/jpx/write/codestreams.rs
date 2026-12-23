//! The codestreams of a file, whole or in pieces, and the boxes round them.

use super::{JpxContents, JpxWriteError, WriteResult, box_length, put, put_header, refuse};
use crate::boxes;
use crate::jpx::boxes_in_file::{FRAGMENT_LIST, MAX_DEPTH};
use crate::jpx::{FRAGMENT_TABLE, MEDIA_DATA, MULTIPLE_CODESTREAMS, MULTIPLE_CODESTREAMS_INFO};
use alloc::borrow::Cow;
use alloc::vec::Vec;

/// A codestream to write.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxCodestreamSource<'a> {
    /// The codestream, from SOC to EOC.
    pub bytes: Cow<'a, [u8]>,
    /// The lengths of the pieces that a Fragment Table box lists (M.11.3, pages
    /// 186 and 187), or nothing for a Contiguous Codestream box.
    pub pieces: Vec<u32>,
}

impl<'a> JpxCodestreamSource<'a> {
    /// A codestream in one piece.
    #[must_use]
    pub fn new(bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        Self {
            bytes: bytes.into(),
            pieces: Vec::new(),
        }
    }

    /// Set [`Self::pieces`]. Together they are the whole codestream, and none
    /// is empty.
    #[must_use]
    pub fn with_pieces(mut self, pieces: Vec<u32>) -> Self {
        self.pieces = pieces;
        self
    }
}

/// A Multiple Codestream box (M.11.23, pages 225 and 226).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct JpxCodestreamGroup<'a> {
    /// What it holds. There is a codestream at least.
    pub items: Vec<JpxCodestreamItem<'a>>,
}

impl<'a> JpxCodestreamGroup<'a> {
    /// A box of `items`.
    #[must_use]
    pub const fn new(items: Vec<JpxCodestreamItem<'a>>) -> Self {
        Self { items }
    }

    /// Add the codestreams of the box to `all`.
    pub(super) fn collect<'c>(
        &'c self,
        all: &mut Vec<&'c JpxCodestreamSource<'a>>,
        depth: usize,
    ) -> WriteResult<()> {
        let parameter = "codestream_groups";
        if depth >= MAX_DEPTH {
            return refuse(parameter, "groups of codestreams are at most 32 deep");
        }
        if self.items.is_empty() {
            return refuse(parameter, "a group of codestreams has one at least");
        }
        self.items.iter().try_for_each(|item| match item {
            JpxCodestreamItem::Codestream(source) => {
                all.push(source);
                Ok(())
            }
            JpxCodestreamItem::Group(group) => group.collect(all, depth + 1),
        })
    }
}

/// What a Multiple Codestream box holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxCodestreamItem<'a> {
    /// A codestream.
    Codestream(JpxCodestreamSource<'a>),
    /// Another such box.
    Group(JpxCodestreamGroup<'a>),
}

/// The bytes after the header of the box of `source`.
fn codestream_contents(source: &JpxCodestreamSource<'_>) -> u64 {
    match source.pieces.len() as u64 {
        0 => source.bytes.len() as u64,
        // The header of the Fragment List box, its count and its entries.
        pieces => 8 + 2 + 14 * pieces,
    }
}

/// The length and the codestreams of the box of `item`.
fn measure(item: &JpxCodestreamItem<'_>) -> (u64, u64) {
    match item {
        JpxCodestreamItem::Codestream(source) => (box_length(codestream_contents(source)), 1),
        JpxCodestreamItem::Group(group) => {
            let (contents, count) = measure_group(group);
            (box_length(contents), count)
        }
    }
}

/// The bytes after the header of the box of `group`, and its codestreams.
fn measure_group(group: &JpxCodestreamGroup<'_>) -> (u64, u64) {
    let boxes = group.items.iter().map(measure);
    boxes.fold((16, 0), |(length, count), one| {
        (length.saturating_add(one.0), count + one.1)
    })
}

/// The Ltbl field (M.11.24, page 226): the length and codestreams that all
/// boxes but the last have in common, or 0.
fn common_length(group: &JpxCodestreamGroup<'_>) -> u32 {
    let Some((_, first @ [one, ..])) = group.items.split_last() else {
        return 0;
    };
    let (length, count) = measure(one);
    let common = first.iter().all(|other| measure(other) == (length, count));
    // R is up to 63, but the field leaves it 6 bits, and a file cannot have so
    // many codestreams.
    match u32::try_from(length) {
        Ok(length) if common && count.is_power_of_two() && length < 1 << 26 => {
            count.trailing_zeros() << 26 | length
        }
        _ => 0,
    }
}

/// Where the pieces of the codestreams are in the file.
struct Pieces {
    /// By codestream, and by piece in it.
    offsets: Vec<Vec<u64>>,
    /// Where each begins in its codestream.
    starts: Vec<Vec<usize>>,
    /// The order in which they are written.
    order: Vec<(usize, usize)>,
}

impl Pieces {
    /// Place the pieces of `all` in a Media Data box whose contents begin at
    /// `start`.
    fn new(
        contents: &JpxContents<'_>,
        all: &[&JpxCodestreamSource<'_>],
        start: u64,
    ) -> WriteResult<Self> {
        let mut offsets: Vec<Vec<u64>> = all
            .iter()
            .map(|source| alloc::vec![0; source.pieces.len()])
            .collect();
        let order: Vec<_> = if contents.piece_order.is_empty() {
            let pieces = offsets.iter().enumerate();
            pieces
                .flat_map(|(codestream, pieces)| {
                    (0..pieces.len()).map(move |piece| (codestream, piece))
                })
                .collect()
        } else {
            contents.piece_order.clone()
        };
        if order.len() != offsets.iter().map(Vec::len).sum::<usize>() {
            return refuse("piece_order", "every piece has one place in the order");
        }
        let mut next = start;
        for &(codestream, piece) in &order {
            // An offset is never 0, as the signature box is there.
            match offsets
                .get_mut(codestream)
                .and_then(|pieces| pieces.get_mut(piece))
            {
                Some(offset @ 0) => *offset = next,
                _ => return refuse("piece_order", "every piece has one place in the order"),
            }
            next = next.saturating_add(all[codestream].pieces[piece].into());
        }
        let starts = all.iter().map(|source| {
            let pieces = source.pieces.iter();
            pieces
                .scan(0, |next, length| {
                    let start = *next;
                    *next += *length as usize;
                    Some(start)
                })
                .collect()
        });
        Ok(Self {
            offsets,
            starts: starts.collect(),
            order,
        })
    }
}

/// Check the pieces of `source`.
fn check_pieces(source: &JpxCodestreamSource<'_>) -> WriteResult<()> {
    let total: u64 = source.pieces.iter().map(|one| u64::from(*one)).sum();
    if source.pieces.is_empty() {
        return Ok(());
    }
    if source.pieces.contains(&0) || total != source.bytes.len() as u64 {
        return refuse(
            "pieces",
            "the pieces of a codestream are not empty, and together are all of it",
        );
    }
    if source.pieces.len() > usize::from(u16::MAX) {
        return refuse("pieces", "a codestream has at most 65535 pieces");
    }
    Ok(())
}

/// Write the codestreams, and then the pieces of those that are in pieces.
pub(super) fn write(out: &mut Vec<u8>, contents: &JpxContents<'_>, media: bool) -> WriteResult<()> {
    let all = super::all_codestreams(contents)?;
    if contents.codestreams.is_empty() {
        return refuse(
            "codestreams",
            "a file has a codestream at its top level that no group has",
        );
    }
    all.iter().try_for_each(|source| check_pieces(source))?;
    let mut writer = Writer {
        pieces: None,
        next: 0,
    };
    let mut data = 0_u64;
    if media {
        let top = contents.codestreams.iter();
        let top = top.map(|source| box_length(codestream_contents(source)));
        let groups = contents.codestream_groups.iter();
        let groups = groups.map(|group| box_length(measure_group(group).0));
        let length = top.chain(groups).fold(0, u64::saturating_add);
        let in_pieces = all.iter().filter(|source| !source.pieces.is_empty());
        data = in_pieces
            .map(|source| source.bytes.len() as u64)
            .fold(0, u64::saturating_add);
        let total = length.saturating_add(if data == 0 { 0 } else { box_length(data) });
        let total = usize::try_from(total).unwrap_or(usize::MAX);
        out.try_reserve_exact(total)
            .map_err(|_| JpxWriteError::Allocation(total))?;
        let start = (out.len() as u64)
            .saturating_add(length)
            .saturating_add(box_length(data) - data);
        writer.pieces = Some(Pieces::new(contents, &all, start)?);
    }
    for source in &contents.codestreams {
        writer.codestream(out, source)?;
    }
    for group in &contents.codestream_groups {
        writer.group(out, group)?;
    }
    let Some(pieces) = writer.pieces.filter(|_| data != 0) else {
        return Ok(());
    };
    put_header(out, MEDIA_DATA, data)?;
    for (codestream, piece) in pieces.order {
        let source = all[codestream];
        let start = pieces.starts[codestream][piece];
        let length = source.pieces[piece] as usize;
        put(out, &source.bytes[start..start + length])?;
    }
    Ok(())
}

/// Writes the boxes of codestreams in the order of their numbers.
struct Writer {
    /// `None` to leave every codestream empty.
    pieces: Option<Pieces>,
    /// The number of the next codestream.
    next: usize,
}

impl Writer {
    fn codestream(
        &mut self,
        out: &mut Vec<u8>,
        source: &JpxCodestreamSource<'_>,
    ) -> WriteResult<()> {
        let index = self.next;
        self.next += 1;
        let Some(pieces) = &self.pieces else {
            return put_header(out, boxes::CONTIGUOUS_CODESTREAM, 0);
        };
        let length = codestream_contents(source);
        if source.pieces.is_empty() {
            put_header(out, boxes::CONTIGUOUS_CODESTREAM, length)?;
            return put(out, &source.bytes);
        }
        put_header(out, FRAGMENT_TABLE, length)?;
        put_header(out, FRAGMENT_LIST, length - 8)?;
        // No more than check_pieces admits.
        put(out, &(source.pieces.len() as u16).to_be_bytes())?;
        for (offset, length) in pieces.offsets[index].iter().zip(&source.pieces) {
            put(out, &offset.to_be_bytes())?;
            put(out, &length.to_be_bytes())?;
            // In this file, and no other.
            put(out, &0_u16.to_be_bytes())?;
        }
        Ok(())
    }

    fn group(&mut self, out: &mut Vec<u8>, group: &JpxCodestreamGroup<'_>) -> WriteResult<()> {
        let (length, count) = measure_group(group);
        let Ok(count) = u32::try_from(count) else {
            return refuse("codestream_groups", "a group has too many codestreams");
        };
        let start = out.len();
        // The length of the box without its codestreams is set below.
        let length = if self.pieces.is_some() { length } else { 0 };
        put_header(out, MULTIPLE_CODESTREAMS, length)?;
        put_header(out, MULTIPLE_CODESTREAMS_INFO, 8)?;
        put(out, &count.to_be_bytes())?;
        put(out, &common_length(group).to_be_bytes())?;
        for item in &group.items {
            match item {
                JpxCodestreamItem::Codestream(source) => self.codestream(out, source)?,
                JpxCodestreamItem::Group(group) => self.group(out, group)?,
            }
        }
        if self.pieces.is_none() {
            let length = (out.len() - start) as u32;
            out[start..start + 4].copy_from_slice(&length.to_be_bytes());
        }
        Ok(())
    }
}
