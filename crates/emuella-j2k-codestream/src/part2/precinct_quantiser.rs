//! Precinct-dependent quantisation (ISO/IEC 15444-2:2021 A.3.11 and A.3.12):
//! QPD and QPC marker segments give the sub-bands of one resolution level
//! other quantisation parameters in one precinct.
//!
//! [`PrecinctQuantisers`] keeps each segment once, by the tile, component,
//! level and precinct that it names, and finds the one that applies when a
//! packet needs it. Nothing is expanded for each tile, component or precinct,
//! so the storage follows the marker segments. The readings are recorded in
//! `docs/part2-precinct-quantisation.md`.

use crate::{HeaderItems, HeaderMap};
use alloc::vec::Vec;

use super::decomposition::Decomposition;
use super::quantiser::Quantiser;
use super::segments::{
    self, Context, Fields, Part2Quantisation, Part2QuantisationStyle, Part2SegmentContent, QPC, QPD,
};
use super::{PART2_RSIZ_BIT, headers};
use crate::{
    CodestreamError, ComponentQuantization, EntropyCoder, Marker, MarkerSegment,
    Part1PrecinctTopology, Result, SizMarker, UnsupportedConstruct, WaveletTransform,
    checked_slice, invalid, unsupported,
};
use emuella_j2k_transform::{IrreversibleQuantizationStep, QuantizationStyle};

/// Rsiz bit 11: the codestream may use precinct-dependent quantisation, and
/// its SOT marker segments have the widths of the extended Table A.4.
const PRECINCT_RSIZ_BIT: u16 = 0x0800;

/// Whether `rsiz` declares precinct-dependent quantisation.
pub(crate) fn declared(rsiz: u16) -> bool {
    let declared = PART2_RSIZ_BIT | PRECINCT_RSIZ_BIT;
    rsiz & declared == declared
}

/// A tile, or `None` for the main header; a component, or `None` for all;
/// a resolution level; and a precinct of it.
type Key = (Option<u16>, Option<u16>, u8, u16);

/// What one QPD or QPC marker segment gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrecinctQuantiser {
    marker: Marker,
    offset: usize,
    /// The ordinal of the tile-part whose header holds the segment.
    tile_part: usize,
    values: Part2Quantisation,
}

/// The QPD and QPC marker segments of a codestream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrecinctQuantisers {
    entries: HeaderMap<Key, PrecinctQuantiser>,
    /// The tiles and components with a QCD (`None`) or QCC segment of their
    /// own, which override QPD and QPC of the main header.
    own: HeaderMap<(u16, Option<u16>), ()>,
}

/// How one precinct of a sub-band is dequantised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubbandQuantiser {
    /// The magnitude bit-planes M_b (ISO/IEC 15444-1 Equation E-2).
    pub(crate) available_bitplanes: u8,
    /// The step of an irreversible transform.
    pub(crate) step: Option<IrreversibleQuantizationStep>,
    pub(crate) quantiser: Quantiser,
}

impl PrecinctQuantiser {
    fn invalid(&self, message: &'static str) -> CodestreamError {
        invalid(Some(self.offset), Some(self.marker), message)
    }

    /// Fail when the segment's tile-part follows `tile_part`, which holds a
    /// packet of its precinct.
    pub(crate) fn check_position(&self, tile_part: usize) -> Result<()> {
        if self.tile_part <= tile_part {
            return Ok(());
        }
        Err(self.invalid(
            "a QPD or QPC marker segment follows a packet of the precinct that it quantises",
        ))
    }

    /// The parameters of the sub-band at `position` among those of resolution
    /// level `level`, in a tile-component with `transform`.
    pub(crate) fn subband(
        &self,
        transform: WaveletTransform,
        decomposition: Option<&Decomposition>,
        level: u8,
        position: usize,
    ) -> Result<SubbandQuantiser> {
        let values = &self.values;
        let (style, derived) = match values.style {
            Part2QuantisationStyle::None => (QuantizationStyle::NoQuantization, false),
            Part2QuantisationStyle::ScalarDerived
            | Part2QuantisationStyle::DeadzoneAndStepDerived
            | Part2QuantisationStyle::TrellisDerived => (QuantizationStyle::ScalarDerived, true),
            Part2QuantisationStyle::ScalarExpounded
            | Part2QuantisationStyle::DeadzoneDerived
            | Part2QuantisationStyle::DeadzoneExpounded
            | Part2QuantisationStyle::TrellisExpounded => {
                (QuantizationStyle::ScalarExpounded, false)
            }
        };
        crate::validate_quantization_transform_compatibility(
            style,
            transform,
            self.marker,
            self.offset,
        )?;
        let packed = *values
            .steps
            .get(if derived { 0 } else { position })
            .ok_or_else(|| {
                self.invalid("a QPD or QPC marker segment omits a sub-band of its resolution level")
            })?;
        let (exponent, mantissa) = match style {
            QuantizationStyle::NoQuantization => (packed >> 3, 0),
            _ => (packed >> 11, packed & 0x07ff),
        };
        let exponent = u8::try_from(exponent).map_err(|_| CodestreamError::SizeOverflow)?;
        // Equation E-5 of Part 1, from the step of the lowest LL sub-band.
        let exponent = match decomposition {
            _ if !derived => exponent,
            None => exponent.saturating_sub(level.saturating_sub(1)),
            Some(decomposition) => {
                let derived = decomposition
                    .derived_exponents(exponent)
                    .map_err(|message| {
                        unsupported(
                            Some(self.offset),
                            Some(self.marker),
                            UnsupportedConstruct::Part2Capabilities,
                            message,
                        )
                    })?;
                let (_, bands) = decomposition.bands_of(level);
                derived(bands.get(position).ok_or(CodestreamError::SizeOverflow)?)
            }
        };
        let step = IrreversibleQuantizationStep::new(exponent, mantissa).map_err(|_| {
            self.invalid("derived quantisation gives a sub-band an exponent above 31")
        })?;
        let quantization = ComponentQuantization {
            style,
            guard_bits: values.guard_bits,
            steps: alloc::vec![step],
        };
        let quantiser = match values.style {
            Part2QuantisationStyle::TrellisDerived | Part2QuantisationStyle::TrellisExpounded => {
                Quantiser::Trellis
            }
            _ => Quantiser::Scalar(match values.deadzones[..] {
                [single] => single,
                _ => values.deadzones.get(position).copied().unwrap_or(0),
            }),
        };
        Ok(SubbandQuantiser {
            available_bitplanes: quantization
                .available_bitplanes(0, EntropyCoder::ClassicTier1)
                .map_err(|_| {
                    self.invalid(
                        "a precinct's exponent and guard bits leave no magnitude bit-planes",
                    )
                })?,
            step: quantization.irreversible_step(0),
            quantiser,
        })
    }
}

impl PrecinctQuantisers {
    /// The segments that `markers` of `input` hold, or `None` without any.
    pub(crate) fn resolve(
        input: &[u8],
        siz: &SizMarker,
        markers: &[MarkerSegment],
    ) -> Result<Option<Self>> {
        if !declared(siz.capabilities)
            || !markers
                .iter()
                .any(|segment| matches!(segment.marker, QPD | QPC))
        {
            return Ok(None);
        }
        let context = Context {
            rsiz: siz.capabilities,
            ccap2: 0,
            siz,
        };
        let mut resolved = Self {
            entries: HeaderMap::default(),
            own: HeaderMap::default(),
        };
        for header in headers(input, markers) {
            let (tile_part, segments) = header?;
            let tile = tile_part.map(|tile_part| tile_part.tile_index);
            for segment in segments {
                if !matches!(segment.marker, Marker::Qcd | Marker::Qcc | QPD | QPC) {
                    continue;
                }
                let payload = checked_slice(input, segment.data_offset, segment.data_len)?;
                let content = segments::parse(
                    &mut Fields::new(segment.marker, segment.offset, payload),
                    &context,
                )?;
                match (content, tile) {
                    (Part2SegmentContent::Quantisation { component, .. }, Some(tile)) => {
                        resolved.own.insert_once((tile, component), ())?;
                    }
                    (Part2SegmentContent::PrecinctQuantisation(precinct), _) => {
                        let key = (
                            tile,
                            precinct.component,
                            precinct.resolution_level,
                            precinct.precinct,
                        );
                        let entry = PrecinctQuantiser {
                            marker: segment.marker,
                            offset: segment.offset,
                            tile_part: tile_part
                                .map_or(0, |tile_part| usize::from(tile_part.tile_part_index)),
                            values: precinct.values,
                        };
                        // A.3.11 allows one for each precinct in a header, and
                        // does not say which of two headers' applies.
                        if !resolved.entries.insert_once(key, entry)? {
                            return Err(unsupported(
                                Some(segment.offset),
                                Some(segment.marker),
                                UnsupportedConstruct::Part2Capabilities,
                                "two tile-part headers of a tile quantise the same precinct",
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(Some(resolved))
    }

    /// The segment that quantises `precinct` of resolution level `level` of a
    /// tile-component, or `None` when QCD or QCC does: a QPC or else a QPD of
    /// the tile, then, unless the tile has a QCC or QCD that applies, a QPC or
    /// else a QPD of the main header (A.3.11 and A.3.12).
    pub(crate) fn get(
        &self,
        tile: u16,
        component: u16,
        level: u8,
        precinct: u32,
    ) -> Option<&PrecinctQuantiser> {
        let precinct = u16::try_from(precinct).ok()?;
        let find = |tile| {
            [Some(component), None]
                .into_iter()
                .find_map(|component| self.entries.get(&(tile, component, level, precinct)))
        };
        find(Some(tile)).or_else(|| {
            let overridden = self.own.get(&(tile, Some(component))).is_some()
                || self.own.get(&(tile, None)).is_some();
            (!overridden).then(|| find(None)).flatten()
        })
    }

    /// The highest precinct that the segments of each scope name on each
    /// level, for [`Unplaced::place`] to compare with tile-components.
    pub(crate) fn unplaced(&self) -> Result<Unplaced> {
        let mut highest = self
            .entries
            .entries()
            .map(|(&(tile, component, level, precinct), entry)| {
                (
                    (tile, component, level),
                    u32::from(precinct),
                    Some((entry.marker, entry.offset)),
                )
            })
            .collect_header()?;
        // Keep the highest precinct for each scope and level. Sorting scopes
        // also preserves the order in which outstanding errors are reported.
        highest.sort_unstable_by_key(|&(key, precinct, _)| (key, core::cmp::Reverse(precinct)));
        highest.dedup_by_key(|(key, _, _)| *key);
        Ok(Unplaced {
            remaining: highest.len(),
            highest,
        })
    }
}

/// The segments that no tile-component yet has a precinct for.
pub(crate) struct Unplaced {
    remaining: usize,
    highest: Vec<((Option<u16>, Option<u16>, u8), u32, Option<(Marker, usize)>)>,
}

impl Unplaced {
    /// Strike the segments whose precincts `topology`, that of `component` in
    /// `tile`, has.
    pub(crate) fn place(&mut self, tile: u16, component: u16, topology: &Part1PrecinctTopology) {
        if self.remaining == 0 {
            return;
        }
        for tile in [Some(tile), None] {
            for component in [Some(component), None] {
                let start = self
                    .highest
                    .partition_point(|(key, _, _)| *key < (tile, component, 0));
                for &mut ((t, c, level), precinct, ref mut pending) in &mut self.highest[start..] {
                    if (t, c) != (tile, component) {
                        break;
                    }
                    if pending.is_some()
                        && topology
                            .resolutions
                            .get(usize::from(level))
                            .is_some_and(|resolution| precinct < resolution.precinct_count)
                    {
                        *pending = None;
                        self.remaining -= 1;
                    }
                }
            }
        }
    }

    /// Fail when a segment names a resolution level or precinct that no
    /// tile-component of its scope has.
    pub(crate) fn finish(self) -> Result<()> {
        match self.highest.into_iter().find_map(|(_, _, pending)| pending) {
            Some((marker, offset)) => Err(invalid(
                Some(offset),
                Some(marker),
                "a QPD or QPC marker segment names a resolution level or precinct that no tile-component has",
            )),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "precinct_quantiser_tests.rs"]
mod tests;
