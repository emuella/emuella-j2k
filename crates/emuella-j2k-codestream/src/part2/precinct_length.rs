//! The precinct lengths of RLT marker segments (ISO/IEC 15444-2:2021
//! A.3.14).
//!
//! They let a reader find a precinct without parsing the packets before it.
//! The general path parses every packet of a tile that it decodes, so it
//! needs none of them, and only checks here that they add up.

use alloc::collections::BTreeMap;

use super::Part2Signalling;
use super::segments::{Part2PrecinctLengths, Part2SegmentContent, RLT};
use crate::{Codestream, CodestreamError, Result, invalid};

/// Refuse a tile whose precinct lengths differ from its packet data in total.
/// Its RLT segments give the length of every precinct with all its packets,
/// SOP and EPH included, and exclude packed packet headers, so the sum is
/// that of its tile-part payloads.
pub(crate) fn check(signalling: &Part2Signalling, codestream: &Codestream) -> Result<()> {
    let mut tiles = BTreeMap::<u16, (usize, u64)>::new();
    for header in &signalling.tile_parts {
        for segment in &header.segments {
            if let (Some(tile), Part2SegmentContent::PrecinctLengths(lengths)) =
                (header.tile_index, &segment.content)
            {
                let (_, declared) = tiles.entry(tile).or_insert((segment.offset, 0));
                if let Part2PrecinctLengths::Lengths(lengths) = lengths {
                    // Each segment holds fewer than 2^15 lengths of 32 bits.
                    *declared = lengths.iter().fold(*declared, |sum, length| {
                        sum.saturating_add((*length).into())
                    });
                }
            }
        }
    }
    if tiles.is_empty() {
        return Ok(());
    }
    let mut payloads = BTreeMap::<u16, u64>::new();
    for part in &codestream.tiles {
        let length = part.payload_len.ok_or(CodestreamError::SizeOverflow)?;
        let payload = payloads.entry(part.tile_index).or_default();
        *payload = payload.saturating_add(length as u64);
    }
    for (tile, (offset, declared)) in tiles {
        if payloads.get(&tile) != Some(&declared) {
            return Err(invalid(
                Some(offset),
                Some(RLT),
                "the precinct lengths of a tile do not add up to its packet data",
            ));
        }
    }
    Ok(())
}
