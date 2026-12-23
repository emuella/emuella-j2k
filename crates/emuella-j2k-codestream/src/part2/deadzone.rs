//! Variable scalar quantisation (ISO/IEC 15444-2:2021 Annex C), resolved
//! from parsed signalling.
//!
//! An extended QCD or QCC segment holds the step sizes of a Part 1 one and a
//! deadzone adjustment beside them. [`part1_payload`] leaves the Part 1 half
//! to the resolution of step sizes that every codestream takes, and
//! [`Deadzones`] keeps the other half with the same precedence. Nothing is
//! expanded for each tile or component, so the storage follows the marker
//! segments.
//!
//! The reading chosen where Equation C-3 contradicts the quantiser that it
//! inverts is recorded in `docs/part2-offsets-and-deadzones.md`.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use super::segments::Part2SegmentContent;
use super::{PART2_RSIZ_BIT, Part2Header, Part2Signalling};

/// Rsiz bit 1: the codestream may use variable scalar quantisation.
const DEADZONE_RSIZ_BIT: u16 = 0x0002;

/// The Part 1 payload with the step sizes of `payload`, from Sqcd or Sqcc on,
/// when its style is one that Table A.12 adds for variable scalar
/// quantisation and `rsiz` declares that. Otherwise `payload` stands as it
/// is. A payload with a wrong length keeps one.
pub(crate) fn part1_payload(rsiz: u16, payload: &[u8]) -> Option<Vec<u8>> {
    let declared = PART2_RSIZ_BIT | DEADZONE_RSIZ_BIT;
    let (&style, values) = payload.split_first()?;
    if rsiz & declared != declared {
        return None;
    }
    // Styles 3 and 5 pair each step with a 16-bit adjustment that precedes
    // it; style 4 has one adjustment before all the steps.
    let (part1, paired) = match style & 0x1f {
        3 => (1, true),
        4 => (2, false),
        5 => (2, true),
        _ => return None,
    };
    let mut output = Vec::with_capacity(payload.len());
    output.push(style & 0xe0 | part1);
    if paired {
        for pair in values.chunks(4) {
            output.extend_from_slice(pair.get(2..).unwrap_or(pair));
        }
    } else {
        output.extend_from_slice(values.get(2..).unwrap_or(values));
    }
    Some(output)
}

/// The deadzone adjustments of a codestream's tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deadzones {
    main: Declarations,
    tiles: BTreeMap<u16, Declarations>,
}

/// The num_nz values of the QCD and QCC segments of one header: one for all
/// sub-bands (Equation C-2), one for each, or none in a segment of a Part 1
/// style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Declarations {
    default: Option<Vec<i16>>,
    components: BTreeMap<u16, Vec<i16>>,
}

impl Declarations {
    fn new(header: &Part2Header) -> Self {
        let mut declarations = Self::default();
        for segment in &header.segments {
            if let Part2SegmentContent::Quantisation { component, values } = &segment.content {
                let deadzones = values.deadzones.clone();
                match component {
                    Some(index) => {
                        declarations.components.insert(*index, deadzones);
                    }
                    None => declarations.default = Some(deadzones),
                }
            }
        }
        declarations
    }

    fn get(&self, component: u16) -> Option<&[i16]> {
        self.components
            .get(&component)
            .or(self.default.as_ref())
            .map(Vec::as_slice)
    }

    /// Whether any segment moves a deadzone.
    fn adjusts(&self) -> bool {
        self.default
            .iter()
            .chain(self.components.values())
            .flatten()
            .any(|deadzone| *deadzone != 0)
    }

    fn is_empty(&self) -> bool {
        self.default.is_none() && self.components.is_empty()
    }
}

impl Deadzones {
    /// The adjustments of `signalling`, or `None` when all of them are zero,
    /// which leaves the Part 1 quantiser (C.1).
    pub(crate) fn resolve(signalling: &Part2Signalling) -> Option<Self> {
        let main = Declarations::new(&signalling.main);
        let tiles = signalling
            .tile_parts
            .iter()
            .filter_map(|header| Some((header.tile_index?, Declarations::new(header))))
            .filter(|(_, declarations)| !declarations.is_empty())
            .collect::<BTreeMap<_, _>>();
        (main.adjusts() || tiles.values().any(Declarations::adjusts))
            .then_some(Self { main, tiles })
    }

    /// The num_nz value (Equation C-1) of sub-band `band`, in the order of
    /// QCD, for codestream component `component` of tile `tile_index`. The
    /// segment that gives the step sizes gives it too: a QCC of the tile, its
    /// QCD, then a QCC and the QCD of the main header (ISO/IEC 15444-1 A.6.4
    /// and A.6.5).
    pub(crate) fn get(&self, tile_index: u16, component: u16, band: usize) -> i16 {
        let values = self
            .tiles
            .get(&tile_index)
            .and_then(|declarations| declarations.get(component))
            .or_else(|| self.main.get(component))
            .unwrap_or_default();
        match values {
            [single] => *single,
            values => values.get(band).copied().unwrap_or(0),
        }
    }
}
