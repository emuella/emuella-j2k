//! Visual masking (ISO/IEC 15444-2:2021 Annex E), resolved from parsed
//! signalling, and its inverse for one coefficient.
//!
//! [`VisualMasks::resolve`] keeps the VMS segments, [`VisualMasks::check`]
//! refuses what Annex E gives no samples for, and [`VisualMasks::get`] finds
//! the masking that a component of a tile takes. Nothing is expanded for each
//! tile or component, so the storage follows the marker segments. An
//! [`Expansion`] evaluates Equations E-4 and E-6; the general path walks the
//! sub-bands.
//!
//! The readings chosen where Annex E misprints a field or is silent are
//! recorded in `docs/part2-visual-masking.md`.

use crate::HeaderMap;

use super::point_transform::power::power;
use super::segments::{Part2SegmentContent, Part2VisualMasking, VMS};
use super::{Part2Header, Part2Signalling};
use crate::{Result, UnsupportedConstruct, invalid, unsupported};

/// Avms and Bvms count these parts of one.
const EXPONENT_PARTS: f64 = 128.0;

/// The masking of a codestream's tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisualMasks {
    main: Segments,
    tiles: HeaderMap<u16, Segments>,
}

/// The VMS segments of one header, each with its offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Segments {
    default: Option<(usize, Part2VisualMasking)>,
    components: HeaderMap<u16, (usize, Part2VisualMasking)>,
}

impl Segments {
    fn new(header: &Part2Header) -> Result<Self> {
        let mut segments = Self::default();
        for segment in &header.segments {
            if let Part2SegmentContent::VisualMasking(masking) = segment.content {
                let entry = (segment.offset, masking);
                match masking.component {
                    Some(index) => {
                        segments.components.set(index, entry)?;
                    }
                    None => segments.default = Some(entry),
                }
            }
        }
        Ok(segments)
    }

    fn get(&self, component: u16) -> Option<&(usize, Part2VisualMasking)> {
        self.components.get(&component).or(self.default.as_ref())
    }

    fn is_empty(&self) -> bool {
        self.default.is_none() && self.components.is_empty()
    }
}

impl VisualMasks {
    /// The masking of `signalling`, or `None` when it has no VMS segment.
    pub(crate) fn resolve(signalling: &Part2Signalling) -> Result<Option<Self>> {
        let main = Segments::new(&signalling.main)?;
        let mut tiles = HeaderMap::default();
        for header in &signalling.tile_parts {
            if let Some(tile) = header.tile_index {
                let segments = Segments::new(header)?;
                if !segments.is_empty() {
                    tiles.set(tile, segments)?;
                }
            }
        }
        Ok((!main.is_empty() || !tiles.is_empty()).then_some(Self { main, tiles }))
    }

    /// The segment in force: that of the component in the tile's header, that
    /// of all components there, and then those of the main header (A.3.2).
    fn segment(&self, tile_index: u16, component: u16) -> Option<&(usize, Part2VisualMasking)> {
        self.tiles
            .get(&tile_index)
            .and_then(|segments| segments.get(component))
            .or_else(|| self.main.get(component))
    }

    /// Refuse a masked tile-component of `levels` decomposition levels that
    /// Annex E gives no samples for.
    pub(crate) fn check(
        &self,
        tile_index: u16,
        component: u16,
        levels: u8,
        reversible: bool,
    ) -> Result<()> {
        let Some((offset, masking)) = self
            .segment(tile_index, component)
            .filter(|(_, masking)| masking.minimum_level <= levels)
        else {
            return Ok(());
        };
        if masking.alpha == 0 {
            return Err(invalid(
                Some(*offset),
                Some(VMS),
                "a visual masking exponent alpha of zero has no inverse",
            ));
        }
        if reversible {
            return Err(unsupported(
                Some(*offset),
                Some(VMS),
                UnsupportedConstruct::Part2Capabilities,
                "visual masking of a component with a reversible wavelet transform is not decoded: Equation E-4 gives its integer coefficients no rounding",
            ));
        }
        Ok(())
    }

    /// The masking of a tile-component whose highest decoded resolution is
    /// `resolution`, or `None` where no sub-band up to it is masked.
    pub(crate) fn get(
        &self,
        tile_index: u16,
        component: u16,
        resolution: u8,
    ) -> Option<Part2VisualMasking> {
        self.segment(tile_index, component)
            .map(|(_, masking)| *masking)
            .filter(|masking| masking.minimum_level <= resolution)
    }
}

impl Part2VisualMasking {
    /// The index `steps`, of `bitplanes` magnitude bit-planes, with only its
    /// most significant retained ones (Equation E-5).
    pub(crate) fn retained(self, steps: u32, bitplanes: u8) -> u32 {
        let dropped = u32::from(bitplanes.saturating_sub(self.bits_retained));
        steps
            .checked_shr(dropped)
            .and_then(|kept| kept.checked_shl(dropped))
            .unwrap_or(0)
    }
}

/// Equations E-4 and E-6 for the coefficients of one component.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Expansion {
    /// The normalisation constant a of clause E.3.
    strength: f64,
    /// 1/alpha.
    outer: f64,
    /// beta/alpha, by which a neighbour's masked magnitude becomes the term
    /// that Equation E-4 sums.
    neighbour: f64,
}

impl Expansion {
    /// The expansion of a component whose bit depth in SIZ is
    /// `bits_per_sample`. The admission refuses an alpha of zero.
    pub(crate) fn new(masking: Part2VisualMasking, bits_per_sample: u8) -> Self {
        let beta = f64::from(masking.beta) / EXPONENT_PARTS;
        let half_range = (1_u64 << (bits_per_sample.clamp(1, 64) - 1)) as f64;
        let alpha = f64::from(masking.alpha);
        Self {
            strength: raised(1000.0 / half_range, beta),
            outer: EXPONENT_PARTS / alpha,
            neighbour: f64::from(masking.beta) / alpha,
        }
    }

    /// The masking factor of a neighbourhood of `count` coefficients whose
    /// terms add up to `sum`: one where it is empty.
    pub(crate) fn factor(&self, sum: f64, count: usize) -> f64 {
        if count == 0 {
            return 1.0;
        }
        1.0 + self.strength * sum / count as f64
    }

    /// The magnitude that Equation E-4 gives a masked one, both divided by
    /// the gain of their sub-band.
    pub(crate) fn magnitude(&self, masked: f64, factor: f64) -> f64 {
        raised(masked * factor, self.outer)
    }

    /// The term that Equation E-4 sums for a coefficient whose masked
    /// magnitude of Equation E-5 is `masked`, divided by the gain.
    pub(crate) fn term(&self, masked: f64, factor: f64) -> f64 {
        raised(masked * factor, self.neighbour)
    }
}

/// `base` to the power `exponent`, where any `base`, zero included, to the
/// power zero is one. A `base` that is not finite is returned.
fn raised(base: f64, exponent: f64) -> f64 {
    if exponent == 0.0 {
        1.0
    } else if exponent == 1.0 || !base.is_finite() {
        base
    } else {
        power(base, exponent)
    }
}
