//! Variable scalar quantisation and trellis coded quantisation (ISO/IEC
//! 15444-2:2021 Annexes C and D), resolved from parsed signalling.
//!
//! An extended QCD or QCC segment holds the step sizes of a Part 1 one, and
//! either a deadzone adjustment beside them or a style that selects trellis
//! coded quantisation. [`part1_payload`] leaves the Part 1 half to the
//! resolution of step sizes that every codestream takes, and [`Quantisers`]
//! keeps the other half with the same precedence. Nothing is expanded for each
//! tile or component, so the storage follows the marker segments.
//!
//! The reading chosen where Equation C-3 contradicts the quantiser that it
//! inverts is recorded in `docs/part2-offsets-and-deadzones.md`.

use crate::{HeaderItems, HeaderMap, Result, header_vec};
use alloc::vec::Vec;

use super::segments::{Part2QuantisationStyle, Part2SegmentContent};
use super::{PART2_RSIZ_BIT, Part2Header, Part2Signalling};

/// Rsiz bit 1: the codestream may use variable scalar quantisation.
const DEADZONE_RSIZ_BIT: u16 = 0x0002;
/// Rsiz bit 2: the codestream may use trellis coded quantisation.
const TRELLIS_RSIZ_BIT: u16 = 0x0004;

/// The Part 1 payload with the step sizes of `payload`, from Sqcd or Sqcc on,
/// when its style is one that Table A.12 adds and `rsiz` declares the
/// extension that uses it. Otherwise `payload` stands as it is. A payload with
/// a wrong length keeps one.
pub(crate) fn part1_payload(rsiz: u16, payload: &[u8]) -> Result<Option<Vec<u8>>> {
    let Some((&style, values)) = payload.split_first() else {
        return Ok(None);
    };
    // Styles 3 and 5 pair each step with a 16-bit adjustment that precedes
    // it; style 4 has one adjustment before all the steps. Styles 9 and 10
    // hold steps alone.
    let (extension, part1, skipped, paired) = match style & 0x1f {
        3 => (DEADZONE_RSIZ_BIT, 1, 0, true),
        4 => (DEADZONE_RSIZ_BIT, 2, 2, false),
        5 => (DEADZONE_RSIZ_BIT, 2, 0, true),
        9 => (TRELLIS_RSIZ_BIT, 1, 0, false),
        10 => (TRELLIS_RSIZ_BIT, 2, 0, false),
        _ => return Ok(None),
    };
    let declared = PART2_RSIZ_BIT | extension;
    if rsiz & declared != declared {
        return Ok(None);
    }
    let mut output = header_vec(payload.len())?;
    output.push(style & 0xe0 | part1);
    if paired {
        for pair in values.chunks(4) {
            output.extend_from_slice(pair.get(2..).unwrap_or(pair));
        }
    } else {
        output.extend_from_slice(values.get(skipped..).unwrap_or(values));
    }
    Ok(Some(output))
}

/// How the indices of a sub-band are dequantised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quantiser {
    /// By the scalar quantiser with this num_nz (Equation C-1), which is zero
    /// for that of Part 1.
    Scalar(i16),
    /// By the trellis coded quantiser of Annex D.
    Trellis,
}

/// The quantisers of a codestream's tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Quantisers {
    main: Declarations,
    tiles: HeaderMap<u16, Declarations>,
}

/// What one QCD or QCC segment gives beside the step sizes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Declaration {
    /// The num_nz values: one for all sub-bands (Equation C-2), one for each,
    /// or none in a segment of a Part 1 style.
    Scalar(Vec<i16>),
    Trellis,
}

/// The QCD and QCC segments of one header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Declarations {
    default: Option<Declaration>,
    components: HeaderMap<u16, Declaration>,
}

impl Declarations {
    fn new(header: &Part2Header) -> Result<Self> {
        let mut declarations = Self::default();
        for segment in &header.segments {
            if let Part2SegmentContent::Quantisation { component, values } = &segment.content {
                let declaration = match values.style {
                    Part2QuantisationStyle::TrellisDerived
                    | Part2QuantisationStyle::TrellisExpounded => Declaration::Trellis,
                    _ => Declaration::Scalar(values.deadzones.iter().copied().collect_header()?),
                };
                match component {
                    Some(index) => {
                        declarations.components.set(*index, declaration)?;
                    }
                    None => declarations.default = Some(declaration),
                }
            }
        }
        Ok(declarations)
    }

    fn get(&self, component: u16) -> Option<&Declaration> {
        self.components.get(&component).or(self.default.as_ref())
    }

    /// Whether any segment selects another quantiser than that of Part 1.
    fn extends(&self) -> bool {
        self.default
            .iter()
            .chain(self.components.values())
            .any(|declaration| match declaration {
                Declaration::Scalar(deadzones) => deadzones.iter().any(|deadzone| *deadzone != 0),
                Declaration::Trellis => true,
            })
    }

    fn is_empty(&self) -> bool {
        self.default.is_none() && self.components.is_empty()
    }
}

impl Quantisers {
    /// The quantisers of `signalling`, or `None` when all of them are that of
    /// Part 1, which an adjustment of zero leaves (C.1).
    pub(crate) fn resolve(signalling: &Part2Signalling) -> Result<Option<Self>> {
        let main = Declarations::new(&signalling.main)?;
        let mut tiles = HeaderMap::default();
        for header in &signalling.tile_parts {
            if let Some(tile) = header.tile_index {
                let declarations = Declarations::new(header)?;
                if !declarations.is_empty() {
                    tiles.set(tile, declarations)?;
                }
            }
        }
        Ok(
            (main.extends() || tiles.values().any(Declarations::extends))
                .then_some(Self { main, tiles }),
        )
    }

    /// The quantiser of sub-band `band`, in the order of QCD, for codestream
    /// component `component` of tile `tile_index`. The segment that gives the
    /// step sizes gives it too: a QCC of the tile, its QCD, then a QCC and the
    /// QCD of the main header (ISO/IEC 15444-1 A.6.4 and A.6.5).
    pub(crate) fn get(&self, tile_index: u16, component: u16, band: usize) -> Quantiser {
        let declaration = self
            .tiles
            .get(&tile_index)
            .and_then(|declarations| declarations.get(component))
            .or_else(|| self.main.get(component));
        match declaration {
            Some(Declaration::Trellis) => Quantiser::Trellis,
            Some(Declaration::Scalar(deadzones)) => Quantiser::Scalar(match deadzones[..] {
                [single] => single,
                _ => deadzones.get(band).copied().unwrap_or(0),
            }),
            None => Quantiser::Scalar(0),
        }
    }
}
