//! The block coder extension of ISO/IEC 15444-2:2021 Annex P: where the
//! selective arithmetic coding bypass starts.
//!
//! A COD marker segment that sets Scod bit 5 ends with SXcod, whose two low
//! bits name the first bit-plane that codes raw passes (Table A.11bis).
//! [`part1_payload`] leaves the Part 1 half of the segment to the resolution
//! of coding styles that every codestream takes, and [`BypassStarts`] keeps
//! the other half. The readings are recorded in `docs/part2-block-coder.md`.

use crate::{HeaderItems, HeaderMap};
use alloc::vec::Vec;

use super::{PART2_RSIZ_BIT, headers};
use crate::{Marker, MarkerSegment, Result, SizMarker, checked_slice};

/// Scod bit 5: SXcod ends the segment.
const EXTENDED_STYLE: u8 = 0x20;
/// The significant bit-plane of a code-block, counted from one, in which the
/// bypass of Part 1 starts.
pub(crate) const PART1_BYPASS_BITPLANE: u8 = 5;

/// The payload of a COD segment and its SXcod, where it has one.
fn split(rsiz: u16, payload: &[u8]) -> Option<(&[u8], u8)> {
    if rsiz & PART2_RSIZ_BIT == 0 || payload.first()? & EXTENDED_STYLE == 0 {
        return None;
    }
    // Scod, SGcod and the five fixed fields of SPcod precede it.
    let (part1, [_, low]) = payload.split_last_chunk()?;
    (part1.len() >= 10).then_some((part1, *low))
}

/// The Part 1 payload of a COD segment that ends with SXcod, or `None` for one
/// that stands as it is.
pub(crate) fn part1_payload(rsiz: u16, payload: &[u8]) -> Result<Option<Vec<u8>>> {
    let Some((part1, _)) = split(rsiz, payload) else {
        return Ok(None);
    };
    let mut part1 = part1.iter().copied().collect_header()?;
    part1[0] &= !EXTENDED_STYLE;
    Ok(Some(part1))
}

/// The bit-plane that starts the bypass by SXcod: the second to the fourth for
/// one to three, and that of Part 1 for zero.
pub(super) fn bitplane(extension: u8) -> u8 {
    match extension & 0x03 {
        0 => PART1_BYPASS_BITPLANE,
        delay => delay + 1,
    }
}

/// Where the bypass starts in each tile. No COC field holds SXcod, so the COD
/// segment that applies to a tile gives it for every component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BypassStarts {
    main: u8,
    tiles: HeaderMap<u16, u8>,
}

impl BypassStarts {
    /// The starts that `markers` of `input` give, or `None` when every tile
    /// has that of Part 1.
    pub(crate) fn resolve(
        input: &[u8],
        siz: &SizMarker,
        markers: &[MarkerSegment],
    ) -> Result<Option<Self>> {
        if siz.capabilities & PART2_RSIZ_BIT == 0 {
            return Ok(None);
        }
        let mut starts = Self {
            main: PART1_BYPASS_BITPLANE,
            tiles: HeaderMap::default(),
        };
        let mut moved = false;
        for header in headers(input, markers) {
            let (tile_part, segments) = header?;
            for segment in segments
                .iter()
                .filter(|segment| segment.marker == Marker::Cod)
            {
                let payload = checked_slice(input, segment.data_offset, segment.data_len)?;
                let start = split(siz.capabilities, payload)
                    .map_or(PART1_BYPASS_BITPLANE, |(_, extension)| bitplane(extension));
                moved |= start != PART1_BYPASS_BITPLANE;
                match &tile_part {
                    Some(tile_part) => {
                        starts.tiles.set(tile_part.tile_index, start)?;
                    }
                    None => starts.main = start,
                }
            }
        }
        Ok(moved.then_some(starts))
    }

    /// The bit-plane, counted from one, that starts the bypass in the
    /// code-blocks of `tile` whose style selects it.
    pub(crate) fn get(&self, tile: u16) -> u8 {
        self.tiles.get(&tile).copied().unwrap_or(self.main)
    }
}

#[cfg(test)]
#[path = "block_coder_tests.rs"]
mod tests;
