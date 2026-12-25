//! The precinct lengths of RLT marker segments (ISO/IEC 15444-2:2021
//! A.3.14).
//!
//! They let a reader find a precinct without parsing the packets before it.
//! The general path parses every packet of a tile that it decodes, so it
//! needs none of them, and only checks here that they add up.

use crate::HeaderMap;

use super::Part2Signalling;
use super::segments::{Part2PrecinctLengths, Part2SegmentContent, RLT};
use crate::{Codestream, CodestreamError, Result, invalid};

/// Refuse a tile whose precinct lengths differ from its packet data in total.
/// Its RLT segments give the length of every precinct with all its packets,
/// SOP and EPH included, and exclude packed packet headers, so the sum is
/// that of its tile-part payloads.
pub(crate) fn check(signalling: &Part2Signalling, codestream: &Codestream) -> Result<()> {
    let mut tiles = HeaderMap::<u16, (usize, u64)>::default();
    for header in &signalling.tile_parts {
        for segment in &header.segments {
            if let (Some(tile), Part2SegmentContent::PrecinctLengths(lengths)) =
                (header.tile_index, &segment.content)
            {
                tiles.insert_once(tile, (segment.offset, 0))?;
                let (_, declared) = tiles.get_mut(&tile).ok_or(CodestreamError::SizeOverflow)?;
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
    let mut payloads = HeaderMap::<u16, u64>::default();
    for part in &codestream.tiles {
        let length = part.payload_len.ok_or(CodestreamError::SizeOverflow)?;
        let payload = payloads.get_or_default(part.tile_index)?;
        *payload = payload.saturating_add(length as u64);
    }
    if let Some((_, &(offset, _))) = tiles
        .entries()
        .filter(|(tile, (_, declared))| payloads.get(tile) != Some(declared))
        .min_by_key(|(tile, _)| *tile)
    {
        return Err(invalid(
            Some(offset),
            Some(RLT),
            "the precinct lengths of a tile do not add up to its packet data",
        ));
    }
    Ok(())
}
