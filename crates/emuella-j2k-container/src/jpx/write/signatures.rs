//! The ranges of bytes that the Digital Signature boxes of a file are of.

use super::metadata::SIGNATURE;
use super::{JpxContents, WriteResult, refuse};
use crate::jpx::{
    ASSOCIATION, CODESTREAM_HEADER, GROUP, JpxMetadata, LAYER_EXTENSIONS, LAYER_HEADER,
};
use crate::{FourCc, boxes, parse_box_header, read_u64};
use alloc::vec::Vec;

/// The superboxes in which metadata is written.
const WITH_METADATA: [FourCc; 6] = [
    boxes::JP2_HEADER,
    CODESTREAM_HEADER,
    LAYER_HEADER,
    LAYER_EXTENSIONS,
    ASSOCIATION,
    GROUP,
];

/// Check the ranges that signatures in `file` state, which is written from
/// `contents`: each is of whole boxes, and begins with one that is beside the
/// signature (Table M.51, page 221).
pub(super) fn check(contents: &JpxContents<'_>, file: &[u8]) -> WriteResult<()> {
    let ranged = contents.metadata.iter().any(|one| {
        FourCc(one.box_type) == SIGNATURE
            && matches!(&one.contents, JpxMetadata::Contents(contents) if contents.get(1) == Some(&1))
    });
    if ranged && check_boxes(file, 0, file.len()).is_none() {
        return refuse(
            "metadata",
            "the range of a Digital Signature box begins with a box that is beside it, and ends \
             with one or with the file",
        );
    }
    Ok(())
}

/// Check the signatures among the boxes from `start` to `end`, and in those
/// boxes. `None` is for one with another range.
fn check_boxes(file: &[u8], start: usize, end: usize) -> Option<()> {
    // Where each box begins, and where the last one ends.
    let mut edges = alloc::vec![start as u64];
    let mut signatures = Vec::new();
    let mut offset = start;
    while offset < end {
        let one = parse_box_header(file, offset, end).ok()?;
        offset = one.end_offset().ok()?;
        edges.push(offset as u64);
        if WITH_METADATA.contains(&one.box_type) {
            check_boxes(file, one.data_offset, offset)?;
        } else if one.box_type == SIGNATURE && file.get(one.data_offset + 1) == Some(&1) {
            let field = |at| read_u64(file, one.data_offset + at).ok();
            signatures.push((field(2)?, field(10)?));
        }
    }
    let whole = |(from, length): (u64, u64)| {
        let last = match length {
            0 => file.len() as u64,
            _ => from.checked_add(length)?,
        };
        let begins = from < end as u64 && edges.binary_search(&from).is_ok();
        let ends = last == file.len() as u64 || edges.binary_search(&last).is_ok();
        (begins && ends).then_some(())
    };
    signatures.into_iter().try_for_each(whole)
}
