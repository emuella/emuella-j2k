//! The variable DC offsets (ISO/IEC 15444-2:2021 Annex B), resolved from
//! parsed signalling.
//!
//! [`DcOffsets::resolve`] checks every DCO segment, and [`DcOffsets::get`]
//! finds the offset that replaces the Part 1 DC level shift of a component in
//! a tile. The offsets keep the element type of their segment and nothing is
//! expanded for each tile, so the storage follows the marker segments.
//!
//! The readings chosen where Annex B is silent are recorded in
//! `docs/part2-offsets-and-deadzones.md`.

use crate::{HeaderItems, HeaderMap};
use alloc::vec::Vec;

use super::segments::{DCO, Part2Elements, Part2SegmentContent};
use super::{Part2Header, Part2Signalling};
use crate::{CodestreamError, Result, invalid};

/// The DC offsets of a codestream's tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DcOffsets {
    main: Option<Offsets>,
    tiles: HeaderMap<u16, Offsets>,
}

/// One DCO marker segment, with an offset for each codestream component.
/// Floating point offsets are finite and kept as their bits.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Offsets {
    U8(Vec<u8>),
    I16(Vec<i16>),
    F32(Vec<u32>),
    F64(Vec<u64>),
}

impl Offsets {
    /// The DCO segment of `header`, which holds at most one.
    fn new(header: &Part2Header) -> Result<Option<Self>> {
        let Some((offset, elements)) =
            header
                .segments
                .iter()
                .find_map(|segment| match &segment.content {
                    Part2SegmentContent::DcOffsets(elements) => Some((segment.offset, elements)),
                    _ => None,
                })
        else {
            return Ok(None);
        };
        let finite = |finite: bool| {
            if finite {
                Ok(())
            } else {
                Err(invalid(
                    Some(offset),
                    Some(DCO),
                    "a DC offset must be a finite number",
                ))
            }
        };
        Ok(Some(match elements {
            Part2Elements::U8(values) => Self::U8(values.iter().copied().collect_header()?),
            Part2Elements::I16(values) => Self::I16(values.iter().copied().collect_header()?),
            Part2Elements::F32(values) => {
                finite(values.iter().all(|value| value.is_finite()))?;
                Self::F32(
                    values
                        .iter()
                        .map(|value| value.to_bits())
                        .collect_header()?,
                )
            }
            Part2Elements::F64(values) => {
                finite(values.iter().all(|value| value.is_finite()))?;
                Self::F64(
                    values
                        .iter()
                        .map(|value| value.to_bits())
                        .collect_header()?,
                )
            }
            // Table A.21 has no other type.
            _ => return Err(CodestreamError::SizeOverflow),
        }))
    }

    fn get(&self, component: usize) -> Option<f64> {
        match self {
            Self::U8(values) => values.get(component).copied().map(f64::from),
            Self::I16(values) => values.get(component).copied().map(f64::from),
            Self::F32(values) => values
                .get(component)
                .map(|bits| f64::from(f32::from_bits(*bits))),
            Self::F64(values) => values.get(component).copied().map(f64::from_bits),
        }
    }
}

impl DcOffsets {
    /// The offsets of `signalling`, or `None` when it has no DCO segment.
    pub(crate) fn resolve(signalling: &Part2Signalling) -> Result<Option<Self>> {
        let main = Offsets::new(&signalling.main)?;
        let mut tiles = HeaderMap::default();
        for header in &signalling.tile_parts {
            if let Some(tile) = header.tile_index
                && let Some(offsets) = Offsets::new(header)?
            {
                tiles.set(tile, offsets)?;
            }
        }
        Ok((main.is_some() || !tiles.is_empty()).then_some(Self { main, tiles }))
    }

    /// The offset of codestream component `component` in tile `tile_index`,
    /// or `None` where the Part 1 DC level shift applies. A segment of the
    /// tile replaces that of the main header (A.3.1).
    pub(crate) fn get(&self, tile_index: u16, component: u16) -> Option<f64> {
        self.tiles
            .get(&tile_index)
            .or(self.main.as_ref())?
            .get(usize::from(component))
    }
}
