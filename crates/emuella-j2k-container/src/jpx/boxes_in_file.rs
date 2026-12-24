//! Boxes of a JPX file, those that a Cross-Reference box stands for included,
//! and the budget that bounds the work of reading them.

use super::{JpxDeparture, JpxError, JpxFragment, JpxLimits, JpxRule, Result};
use crate::{
    BoxRecord, ContainerError, FourCc, checked_slice, invalid, parse_box_header, read_u16,
    read_u32, read_u64,
};
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub(super) const CROSS_REFERENCE: FourCc = FourCc::new(*b"cref");
pub(super) const FRAGMENT_LIST: FourCc = FourCc::new(*b"flst");

/// The most superboxes, one inside another, that are read.
pub(super) const MAX_DEPTH: usize = 32;

/// The bytes before the contents of the first box of a file, which no
/// fragment can start before (Table M.17, page 187).
const FIRST_FRAGMENT_OFFSET: u64 = 12;

/// A box, and the bytes that its record is about: those of the whole file,
/// unless the box comes from fragments that had to be joined.
#[derive(Debug, Clone)]
pub(super) struct Item<'a> {
    pub(super) data: Cow<'a, [u8]>,
    pub(super) record: BoxRecord,
    /// Whether the box has no stated length and so ends with the file.
    open: bool,
}

impl<'a> Item<'a> {
    /// The whole file, as a superbox that ends with it.
    pub(super) fn file(input: &'a [u8]) -> Self {
        Self {
            data: Cow::Borrowed(input),
            record: contents_record(FourCc::new([0; 4]), 0, input.len()),
            open: true,
        }
    }

    pub(super) fn kind(&self) -> FourCc {
        self.record.box_type
    }

    pub(super) fn len(&self) -> usize {
        self.record.data_len
    }

    /// The contents of the box.
    pub(super) fn contents(&self) -> Result<&[u8]> {
        Ok(checked_slice(
            &self.data,
            self.record.data_offset,
            self.record.data_len,
        )?)
    }

    /// The contents of the box from byte `start` of them, borrowed from the
    /// file when they are of one piece there.
    pub(super) fn payload(&self, start: usize) -> Result<Cow<'a, [u8]>> {
        let len = self.len().checked_sub(start).ok_or_else(|| {
            self.error(format!(
                "the {} box is shorter than its fields",
                name(self.kind())
            ))
        })?;
        let offset = self.record.data_offset + start;
        Ok(match &self.data {
            Cow::Borrowed(data) => Cow::Borrowed(checked_slice(data, offset, len)?),
            Cow::Owned(data) => Cow::Owned(copied(checked_slice(data, offset, len)?)?),
        })
    }

    /// The box at `offset` in this one, and whether it has no length. Only
    /// the last box of a file can lack one, and then those that it ends
    /// (Part 1, I.4).
    fn child(&self, offset: usize) -> Result<(BoxRecord, bool)> {
        let open = read_u32(&self.data, offset)? == 0;
        if open && !self.open {
            return Err(self.error("a box without a length is inside one that has a length"));
        }
        let record = parse_box_header(&self.data, offset, self.record.end_offset()?)?;
        Ok((record, open))
    }

    /// `N` bytes at `start` of the contents.
    pub(super) fn field<const N: usize>(&self, start: usize) -> Result<[u8; N]> {
        self.contents()?
            .get(start..)
            .and_then(|bytes| bytes.first_chunk::<N>())
            .copied()
            .ok_or_else(|| {
                self.error(format!(
                    "the {} box is shorter than its fields",
                    name(self.kind())
                ))
            })
    }

    pub(super) fn u16(&self, start: usize) -> Result<u16> {
        self.field(start).map(u16::from_be_bytes)
    }

    pub(super) fn u32(&self, start: usize) -> Result<u32> {
        self.field(start).map(u32::from_be_bytes)
    }

    pub(super) fn error(&self, message: impl Into<String>) -> JpxError {
        invalid(
            Some(self.record.header_offset),
            Some(self.record.box_type),
            message.into(),
        )
        .into()
    }

    pub(super) fn unsupported(&self, message: impl Into<String>) -> JpxError {
        ContainerError::Unsupported {
            offset: Some(self.record.header_offset),
            box_type: Some(self.record.box_type),
            message: message.into(),
        }
        .into()
    }

    /// The box is one that its place does not admit.
    pub(super) fn misplaced(&self, place: &str) -> JpxError {
        self.error(format!(
            "a {} box cannot be {place}",
            name(self.record.box_type)
        ))
    }
}

/// The characters of a box type, less the space that pads them.
pub(super) fn name(kind: FourCc) -> String {
    String::from(format!("{kind}").trim_end())
}

fn contents_record(box_type: FourCc, data_offset: usize, data_len: usize) -> BoxRecord {
    BoxRecord {
        box_type,
        header_offset: data_offset,
        data_offset,
        data_len,
        total_len: data_len,
    }
}

/// What is common to all of a reading: the file, the budget and the rules
/// that the file breaks.
pub(super) struct Reader<'a> {
    pub(super) input: &'a [u8],
    limits: JpxLimits,
    boxes: usize,
    bytes: u64,
    pub(super) departures: Vec<JpxDeparture>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(input: &'a [u8], limits: &JpxLimits) -> Self {
        Self {
            input,
            limits: limits.clone(),
            boxes: 0,
            bytes: 0,
            departures: Vec::new(),
        }
    }

    /// Record that the file breaks `rule`, once for each rule. `docs/jpx.md`
    /// has why every picture is certain in spite of it. Where one is not, use
    /// [`Self::doubt`].
    pub(super) fn depart(&mut self, rule: JpxRule, offset: usize) {
        self.record(rule, offset, None);
    }

    /// Record that the file breaks `rule` in a way that leaves a picture in
    /// doubt.
    pub(super) fn doubt(&mut self, rule: JpxRule, offset: usize) {
        self.record(rule, offset, Some(offset as u64));
    }

    fn record(&mut self, rule: JpxRule, offset: usize, doubt: Option<u64>) {
        match self.departures.iter_mut().find(|known| known.rule == rule) {
            Some(known) => known.doubt = known.doubt.or(doubt),
            None => self.departures.push(JpxDeparture {
                rule,
                offset: offset as u64,
                doubt,
            }),
        }
    }

    /// Count `bytes` that are read again, because a box refers to them or
    /// because they are a default.
    pub(super) fn charge(&mut self, bytes: u64) -> Result<()> {
        self.bytes = self.bytes.saturating_add(bytes);
        within("max_bytes", self.bytes, self.limits.max_bytes)
    }

    /// Whether a superbox `depth` levels deep may be read.
    pub(super) fn descend(&self, item: &Item<'a>, depth: usize) -> Result<usize> {
        if depth >= MAX_DEPTH {
            return Err(item.unsupported(format!(
                "more than {MAX_DEPTH} superboxes are inside one another"
            )));
        }
        Ok(depth + 1)
    }

    /// The boxes directly inside `parent`, as they are there.
    pub(super) fn children(&mut self, parent: &Item<'a>) -> Result<Vec<Item<'a>>> {
        self.children_after(parent, 0)
    }

    /// The boxes in `parent` after `fields` bytes of its contents.
    pub(super) fn children_after(
        &mut self,
        parent: &Item<'a>,
        fields: usize,
    ) -> Result<Vec<Item<'a>>> {
        let end = parent.record.end_offset()?;
        let mut offset = parent.record.data_offset + fields;
        let mut children = Vec::new();
        while offset < end {
            self.boxes += 1;
            within("max_boxes", self.boxes as u64, self.limits.max_boxes as u64)?;
            let (record, open) = parent.child(offset)?;
            offset += record.total_len;
            children.push(match &parent.data {
                Cow::Borrowed(data) => Item {
                    data: Cow::Borrowed(data),
                    record,
                    open,
                },
                Cow::Owned(data) => {
                    self.charge(record.data_len as u64)?;
                    let contents = checked_slice(data, record.data_offset, record.data_len)?;
                    Item {
                        data: Cow::Owned(copied(contents)?),
                        record: contents_record(record.box_type, 0, record.data_len),
                        open,
                    }
                }
            });
        }
        Ok(children)
    }

    /// Call `visit` with `item`, or with the box that it refers to when it is
    /// a Cross-Reference box (M.11.4, pages 187 and 188).
    pub(super) fn resolved<T>(
        &mut self,
        item: &Item<'a>,
        visit: impl FnOnce(&mut Self, &Item<'a>) -> Result<T>,
    ) -> Result<T> {
        if item.kind() != CROSS_REFERENCE {
            return visit(self, item);
        }
        let referenced = self.reference(item)?;
        let owned = matches!(referenced.data, Cow::Owned(_));
        let before = self.departures.len();
        let visited = visit(self, &referenced);
        if owned {
            for departure in &mut self.departures[before..] {
                departure.offset = item.record.header_offset as u64;
            }
        }
        visited.map_err(|error| match error {
            // Positions are in the joined bytes, which are nowhere in the file.
            JpxError::Container(error) if owned => {
                JpxError::Container(placed(error, item.record.header_offset))
            }
            error => error,
        })
    }

    fn reference(&mut self, item: &Item<'a>) -> Result<Item<'a>> {
        let box_type = FourCc::new(item.field(0)?);
        if box_type == CROSS_REFERENCE {
            return Err(item.error("a cref box refers to another cref box"));
        }
        // A Cross-Reference box is not a superbox (M.11.4, page 188).
        let (list, _) = item.child(item.record.data_offset + 4)?;
        if list.box_type != FRAGMENT_LIST || list.end_offset()? != item.record.end_offset()? {
            return Err(item.error("the cref box does not hold one flst box and nothing after it"));
        }
        let fragments = fragment_list(self.input, &item.data, &list)?;
        if fragments
            .iter()
            .any(|fragment| fragment.data_reference != 0)
        {
            return Err(item.unsupported(format!(
                "the cref box refers to a {} box in another file",
                name(box_type)
            )));
        }
        self.charge(fragments.iter().map(|one| u64::from(one.length)).sum())?;
        let (start, data) = join(self.input, &fragments, u64::MAX)?;
        let len = data.len();
        Ok(match data {
            Cow::Borrowed(_) => Item {
                data: Cow::Borrowed(self.input),
                record: contents_record(box_type, start, len),
                open: false,
            },
            owned => Item {
                data: owned,
                record: contents_record(box_type, 0, len),
                open: false,
            },
        })
    }
}

/// Room for so many bytes.
fn room_for(bytes: usize) -> Result<Vec<u8>> {
    let mut room = Vec::new();
    room.try_reserve_exact(bytes)
        .map_err(|_| JpxError::Allocation(bytes))?;
    Ok(room)
}

fn copied(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut copy = room_for(bytes.len())?;
    copy.extend_from_slice(bytes);
    Ok(copy)
}

/// Refuse `requested` when it is above the limit of the given name.
pub(super) fn within(limit: &'static str, requested: u64, maximum: u64) -> Result<()> {
    if requested > maximum {
        return Err(JpxError::LimitExceeded {
            limit,
            requested,
            maximum,
        });
    }
    Ok(())
}

/// `error` at `position`, for one whose own is not a position in the file.
pub(super) fn placed(error: ContainerError, position: usize) -> ContainerError {
    match error {
        // Its position is part of what it is recognised by.
        error if error.is_allocation_failure() => error,
        ContainerError::InvalidBox {
            box_type, message, ..
        } => ContainerError::InvalidBox {
            offset: Some(position),
            box_type,
            message,
        },
        ContainerError::Unsupported {
            box_type, message, ..
        } => ContainerError::Unsupported {
            offset: Some(position),
            box_type,
            message,
        },
        ContainerError::TruncatedInput {
            needed, remaining, ..
        } => ContainerError::TruncatedInput {
            offset: position,
            needed,
            remaining,
        },
        error => error,
    }
}

/// Read the Fragment List box `list` in `data` (M.11.3.1, pages 186 and 187).
/// Every fragment in this file is within `input`.
pub(super) fn fragment_list(
    input: &[u8],
    data: &[u8],
    list: &BoxRecord,
) -> Result<Vec<JpxFragment>> {
    let malformed = |message: &str| -> JpxError {
        invalid(Some(list.header_offset), Some(list.box_type), message).into()
    };
    if list.data_len < 2 {
        return Err(malformed("the flst box is shorter than its count"));
    }
    let count = usize::from(read_u16(data, list.data_offset)?);
    if list.data_len != 2 + count * 14 {
        return Err(malformed(
            "the length of the flst box does not fit its number of fragments",
        ));
    }
    let mut fragments = Vec::with_capacity(count);
    for entry in 0..count {
        let start = list.data_offset + 2 + entry * 14;
        let fragment = JpxFragment {
            offset: read_u64(data, start)?,
            length: read_u32(data, start + 8)?,
            data_reference: read_u16(data, start + 12)?,
        };
        if fragment.offset < FIRST_FRAGMENT_OFFSET {
            return Err(malformed("a fragment starts before byte 12 of its file"));
        }
        if fragment.data_reference == 0 {
            let offset =
                usize::try_from(fragment.offset).map_err(|_| ContainerError::SizeOverflow)?;
            let needed =
                usize::try_from(fragment.length).map_err(|_| ContainerError::SizeOverflow)?;
            let remaining = input.len().saturating_sub(offset);
            if offset > input.len() || needed > remaining {
                return Err(ContainerError::TruncatedInput {
                    offset,
                    needed,
                    remaining,
                }
                .into());
            }
        }
        fragments.push(fragment);
    }
    Ok(fragments)
}

/// The bytes of `fragments`, all of which are within `input`, and the position
/// of the first: borrowed when each follows the one before it, and otherwise
/// joined, when they are at most `maximum`. A caller can have changed them.
pub(super) fn join<'a>(
    input: &'a [u8],
    fragments: &[JpxFragment],
    maximum: u64,
) -> Result<(usize, Cow<'a, [u8]>)> {
    let mut fragments = fragments.iter().filter(|fragment| fragment.length != 0);
    let Some(first) = fragments.next() else {
        return Ok((0, Cow::Borrowed(&[])));
    };
    let start = first.offset as usize;
    let mut end = start.saturating_add(first.length as usize);
    let mut rest = fragments.peekable();
    while let Some(next) = rest.next_if(|next| next.offset as usize == end) {
        end = end.saturating_add(next.length as usize);
    }
    let first = checked_slice(input, start, end - start)?;
    if rest.peek().is_none() {
        return Ok((start, Cow::Borrowed(first)));
    }
    let length = |fragment: &JpxFragment| u64::from(fragment.length);
    let total = first.len() as u64 + rest.clone().map(length).sum::<u64>();
    within("max_bytes", total, maximum)?;
    let total = usize::try_from(total).map_err(|_| ContainerError::SizeOverflow)?;
    let mut joined = room_for(total)?;
    joined.extend_from_slice(first);
    for fragment in rest {
        joined.extend_from_slice(checked_slice(
            input,
            fragment.offset as usize,
            fragment.length as usize,
        )?);
    }
    Ok((start, Cow::Owned(joined)))
}
