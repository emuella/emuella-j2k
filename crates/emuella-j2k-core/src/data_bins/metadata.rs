//! The metadata-bins (A.3.6) of a JP2 or JPH file.
//!
//! Metadata-bin 0 has the boxes of the file's top level in order. A
//! placeholder stands there for the codestream's box and for each large one,
//! whose contents are a metadata-bin of their own.

use crate::*;
use alloc::vec::Vec;
use codestream::source::{CodestreamSource, SourceError};
use container::FourCc;

/// The longest box that stays in metadata-bin 0, but for the signature and
/// File Type boxes, which always do.
const LARGEST_IN_ROOT: u64 = 256;

/// The placeholder of a codestream whose box has the longer header.
const LONGEST_PLACEHOLDER: usize = 60;

/// The boxes of interest in a request for metadata (C.5.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DataBinBoxes {
    /// The metadata-bin to look in. In 0 it is the whole file.
    pub bin: u64,
    /// How many boxes deep to look below those at the top of the
    /// metadata-bin; `None` is any depth.
    pub depth: Option<u64>,
    /// The type looked for; `None` is any.
    pub box_type: Option<[u8; 4]>,
    /// How much of each box is wanted.
    pub amount: DataBinBoxAmount,
}

impl DataBinBoxes {
    /// The whole of every box of this type, or of any, in the file.
    #[must_use]
    pub const fn new(box_type: Option<[u8; 4]>) -> Self {
        Self {
            bin: 0,
            depth: None,
            box_type,
            amount: DataBinBoxAmount::Whole,
        }
    }

    /// Returns this request with `bin` replaced.
    #[must_use]
    pub const fn with_bin(mut self, bin: u64) -> Self {
        self.bin = bin;
        self
    }

    /// Returns this request with `depth` replaced.
    #[must_use]
    pub const fn with_depth(mut self, depth: Option<u64>) -> Self {
        self.depth = depth;
        self
    }

    /// Returns this request with `amount` replaced.
    #[must_use]
    pub const fn with_amount(mut self, amount: DataBinBoxAmount) -> Self {
        self.amount = amount;
        self
    }
}

/// How much of a box is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DataBinBoxAmount {
    /// Its header and all its contents.
    Whole,
    /// Its header and this many bytes of its contents.
    Bytes(u64),
    /// Its header and those of the boxes in it, as deep as the request looks.
    Headers,
}

/// Where part of a metadata-bin comes from.
#[derive(Debug, Clone, Copy)]
enum Part {
    /// This many bytes at this offset of the file.
    File(u64, u64),
    /// The first bytes of a placeholder.
    Made([u8; LONGEST_PLACEHOLDER], u64),
}

impl Part {
    const fn len(&self) -> u64 {
        match *self {
            Self::File(_, length) | Self::Made(_, length) => length,
        }
    }
}

/// A box of the file, wherever it is.
#[derive(Debug, Clone, Copy)]
struct FileBox {
    box_type: FourCc,
    start: u64,
    header: u64,
    end: u64,
    depth: u64,
    /// One past the last box inside this one, in the order of the file.
    after: usize,
    /// The metadata-bin that has its header, and where. For a box that a
    /// placeholder stands for, it is the placeholder's end.
    bin: u64,
    place: u64,
    /// The metadata-bin that has its contents, unless they follow its header.
    contents: Contents,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Contents {
    Here,
    Bin(u64),
    Codestream,
}

#[derive(Debug, Clone, Default)]
pub(super) struct MetadataBins {
    /// Every box in the order of the file, each before those inside it.
    boxes: Vec<FileBox>,
    /// Metadata-bin 0: each part, and the end of it in the metadata-bin.
    root: Vec<(Part, u64)>,
    /// The box whose contents each further metadata-bin has, from 1 on.
    moved: Vec<usize>,
}

/// The boxes that hold boxes, of those that a JP2 or JPH file may have.
pub(super) fn holds_boxes(box_type: FourCc) -> bool {
    use container::boxes::{JP2_HEADER, RESOLUTION, UUID_INFO};
    matches!(box_type, JP2_HEADER | RESOLUTION | UUID_INFO)
        || [b"asoc", b"jpch", b"jplh", b"cgrp", b"ftbl"]
            .iter()
            .any(|name| box_type == FourCc::new(**name))
}

struct BoxHeader {
    bytes: [u8; 16],
    len: u64,
    end: u64,
}

/// The header of the box at `offset`, or `None` where no box that ends by
/// `end` is.
fn read_header(
    source: &dyn CodestreamSource,
    offset: u64,
    end: u64,
    file_end: u64,
) -> core::result::Result<Option<BoxHeader>, SourceError> {
    let room = end - offset;
    let mut bytes = [0; 16];
    if room < 8 {
        return Ok(None);
    }
    source.read_exact_at(offset, &mut bytes[..8])?;
    let [l0, l1, l2, l3, ..] = bytes;
    let (len, total) = match u32::from_be_bytes([l0, l1, l2, l3]) {
        0 if end == file_end => (8, room),
        1 if room >= 16 => {
            source.read_exact_at(offset + 8, &mut bytes[8..])?;
            let [.., e0, e1, e2, e3, e4, e5, e6, e7] = bytes;
            (16, u64::from_be_bytes([e0, e1, e2, e3, e4, e5, e6, e7]))
        }
        length => (8, u64::from(length)),
    };
    Ok((total >= len && total <= room).then(|| BoxHeader {
        bytes,
        len,
        end: offset + total,
    }))
}

/// The Placeholder box (A.3.6.3) of a box with this header, whose contents
/// are in metadata-bin `bin`, or for `None` are the codestream of number 0.
fn placeholder(header: &BoxHeader, bin: Option<u64>) -> Part {
    let mut bytes = [0; LONGEST_PLACEHOLDER];
    let mut length = 8;
    let mut put = |field: &[u8]| {
        bytes[length..length + field.len()].copy_from_slice(field);
        length += field.len();
    };
    // Where the contents are: in a metadata-bin, or in one codestream.
    put(&if bin.is_some() { 1_u32 } else { 4 }.to_be_bytes());
    put(&bin.unwrap_or(0).to_be_bytes());
    put(&header.bytes[..header.len as usize]);
    if bin.is_none() {
        // No equivalent box, but the fields that come before the codestream's
        // number are there: its metadata-bin and its header.
        put(&[0; 16]);
        put(&0_u64.to_be_bytes());
    }
    bytes[..4].copy_from_slice(&(length as u32).to_be_bytes());
    bytes[4..8].copy_from_slice(b"phld");
    Part::Made(bytes, length as u64)
}

impl MetadataBins {
    /// Read the headers of the boxes of a file whose top level has been found
    /// sound, and of those inside them.
    ///
    /// Contents that are not boxes, where boxes should be, are left as one
    /// piece. No more than `most` headers are read.
    pub(super) fn open(source: &dyn CodestreamSource, length: u64, most: usize) -> Result<Self> {
        let mut bins = Self::default();
        // The boxes that hold the present place, each in the one before.
        let mut open = Vec::<usize>::new();
        let (mut offset, mut read, mut root_end) = (0, 0_usize, 0);
        loop {
            let end = open.last().map_or(length, |last| bins.boxes[*last].end);
            if offset == end {
                let Some(closed) = open.pop() else {
                    return Ok(bins);
                };
                bins.boxes[closed].after = bins.boxes.len();
                continue;
            }
            if read == most {
                return Err(J2kError::LimitExceeded {
                    limit: "max_boxes",
                    requested: read as u64 + 1,
                    maximum: most as u64,
                });
            }
            read += 1;
            let header = read_header(source, offset, end, length)
                .map_err(|error| map_codestream_error(error.into()))?;
            let Some(header) = header else {
                let Some(parent) = open.last() else {
                    return Err(J2kError::InvalidInput {
                        offset: Some(offset),
                        message: "a box does not fit the file".into(),
                    });
                };
                bins.boxes.truncate(parent + 1);
                offset = end;
                continue;
            };
            let [_, _, _, _, t0, t1, t2, t3, ..] = header.bytes;
            let mut found = FileBox {
                box_type: FourCc::new([t0, t1, t2, t3]),
                start: offset,
                header: header.len,
                end: header.end,
                depth: open.len() as u64,
                after: bins.boxes.len() + 1,
                bin: 0,
                place: root_end,
                contents: Contents::Here,
            };
            if let Some(parent) = open.last() {
                let parent = bins.boxes[*parent];
                (found.bin, found.place) = match parent.contents {
                    Contents::Bin(bin) => (bin, offset - (parent.start + parent.header)),
                    _ => (parent.bin, parent.place + (offset - parent.start)),
                };
            } else {
                let total = header.end - offset;
                let part = match found.box_type {
                    container::boxes::CONTIGUOUS_CODESTREAM => {
                        found.contents = Contents::Codestream;
                        placeholder(&header, None)
                    }
                    container::boxes::SIGNATURE | container::boxes::FILE_TYPE => {
                        Part::File(offset, total)
                    }
                    _ if total <= LARGEST_IN_ROOT => Part::File(offset, total),
                    _ => {
                        bins.moved.push(bins.boxes.len());
                        let bin = bins.moved.len() as u64;
                        found.contents = Contents::Bin(bin);
                        placeholder(&header, Some(bin))
                    }
                };
                root_end += part.len();
                if found.contents != Contents::Here {
                    found.place = root_end;
                }
                bins.root.push((part, root_end));
            }
            if holds_boxes(found.box_type) {
                open.push(bins.boxes.len());
                offset += found.header;
            } else {
                offset = found.end;
            }
            bins.boxes.push(found);
        }
    }

    /// The box whose contents this metadata-bin has; not of 0.
    fn moved(&self, bin: u64) -> Option<usize> {
        let index = usize::try_from(bin.checked_sub(1)?).ok()?;
        self.moved.get(index).copied()
    }

    pub(super) fn length(&self, bin: u64) -> Option<u64> {
        if bin == 0 {
            return Some(self.root.last().map_or(0, |(_, end)| *end));
        }
        let found = self.boxes[self.moved(bin)?];
        Some(found.end - found.start - found.header)
    }

    pub(super) fn boundary(&self, bin: u64, position: u64) -> Option<u64> {
        let length = self.length(bin)?;
        if position >= length {
            return Some(length);
        }
        let Some(moved) = self.moved(bin) else {
            let after = self.root.partition_point(|(_, end)| *end <= position);
            return Some(after.checked_sub(1).map_or(0, |last| self.root[last].1));
        };
        let last = self
            .children(moved)
            .map(|child| child.place + (child.end - child.start))
            .take_while(|end| *end <= position)
            .last();
        Some(last.unwrap_or(0))
    }

    /// The boxes immediately inside one.
    fn children(&self, parent: usize) -> impl Iterator<Item = &FileBox> {
        let after = self.boxes[parent].after;
        let mut next = parent + 1;
        core::iter::from_fn(move || {
            let child = (next < after).then(|| &self.boxes[next])?;
            next = child.after;
            Some(child)
        })
    }

    /// Read a range that the metadata-bin has.
    pub(super) fn copy(
        &self,
        source: &dyn CodestreamSource,
        bin: u64,
        offset: u64,
        mut destination: &mut [u8],
    ) -> core::result::Result<(), SourceError> {
        if let Some(moved) = self.moved(bin) {
            let found = self.boxes[moved];
            return source.read_exact_at(found.start + found.header + offset, destination);
        }
        let first = self.root.partition_point(|(_, end)| *end <= offset);
        let mut offset = offset;
        for (part, end) in &self.root[first..] {
            if destination.is_empty() {
                break;
            }
            let skip = offset - (end - part.len());
            let left = destination.len();
            let take = usize::try_from(end - offset).unwrap_or(left).min(left);
            let (now, rest) = destination.split_at_mut(take);
            match part {
                Part::File(start, _) => source.read_exact_at(start + skip, now)?,
                Part::Made(bytes, _) => {
                    let skip = skip as usize;
                    now.copy_from_slice(&bytes[skip..skip + take]);
                }
            }
            offset += take as u64;
            destination = rest;
        }
        Ok(())
    }

    /// What the metadata-bins from 0 on must have, given a length for each.
    fn ordered(&self, wanted: &[Option<u64>]) -> Vec<DataBinStep> {
        wanted
            .iter()
            .enumerate()
            .filter_map(|(bin, wanted)| {
                let bin = bin as u64;
                let wanted = (*wanted)?;
                Some(DataBinStep {
                    bin: DataBin::Metadata(bin),
                    amount: if self.length(bin) == Some(wanted) {
                        DataBinAmount::Whole
                    } else {
                        DataBinAmount::Bytes(wanted)
                    },
                })
            })
            .collect()
    }

    pub(super) fn window_steps(&self) -> Vec<DataBinStep> {
        let mut wanted = alloc::vec![None; self.moved.len() + 1];
        wanted[0] = self.length(0);
        for (index, moved) in self.moved.iter().enumerate() {
            let box_type = self.boxes[*moved].box_type;
            if box_type == container::boxes::JP2_HEADER
                || box_type == FourCc::new(*b"rreq")
                || box_type == FourCc::new(*b"comp")
            {
                wanted[index + 1] = self.length(index as u64 + 1);
            }
        }
        self.ordered(&wanted)
    }

    pub(super) fn steps(&self, requests: &[DataBinBoxes]) -> Vec<DataBinStep> {
        let mut wanted = alloc::vec![None; self.moved.len() + 1];
        for request in requests {
            let (inside, top) = match self.moved(request.bin) {
                None if request.bin == 0 => (0..self.boxes.len(), 0),
                None => continue,
                Some(moved) => (
                    moved + 1..self.boxes[moved].after,
                    self.boxes[moved].depth + 1,
                ),
            };
            let deepest = request
                .depth
                .map_or(u64::MAX, |depth| depth.saturating_add(top));
            // The boxes before this one are inside a box whose headers are
            // wanted.
            let mut headers_until = 0;
            for index in inside {
                let found = self.boxes[index];
                if found.depth > deepest {
                    continue;
                }
                let matches = request
                    .box_type
                    .is_none_or(|box_type| found.box_type == FourCc::new(box_type));
                if !matches && index >= headers_until {
                    continue;
                }
                let contents = found.end - found.start - found.header;
                let contents = match request.amount {
                    DataBinBoxAmount::Whole => contents,
                    DataBinBoxAmount::Bytes(bytes) => contents.min(bytes),
                    DataBinBoxAmount::Headers => {
                        headers_until = headers_until.max(found.after);
                        0
                    }
                };
                self.want(&mut wanted, &found, contents);
            }
        }
        self.ordered(&wanted)
    }

    /// Ask for the header of a box and the first bytes of its contents, and
    /// for the placeholder that leads there.
    fn want(&self, wanted: &mut [Option<u64>], found: &FileBox, contents: u64) {
        let mut need = |bin: u64, end: u64| {
            // Metadata-bins are numbered by the places of `moved`.
            let slot = &mut wanted[bin as usize];
            *slot = Some(slot.map_or(end, |wanted| wanted.max(end)));
        };
        match found.contents {
            Contents::Here => need(found.bin, found.place + found.header + contents),
            Contents::Codestream => need(found.bin, found.place),
            Contents::Bin(bin) => {
                need(found.bin, found.place);
                if contents != 0 {
                    need(bin, contents);
                }
            }
        }
        if let Some(moved) = self.moved(found.bin) {
            need(0, self.boxes[moved].place);
        }
    }
}
