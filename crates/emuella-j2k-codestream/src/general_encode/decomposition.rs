//! Arbitrary decomposition (Annex F) and whole-sample symmetric wavelet
//! kernels (Annex G) of ISO/IEC 15444-2: what a caller asks for, and what it
//! makes of a component's sub-bands and of its marker segments.
//!
//! [`Shapes`] resolves each distinct request once, before any sample is read,
//! to a [`Shape`]: the splits of every decomposition level, the list of
//! sub-bands in codestream order, and the [`Filter`] of `wavelet.rs`. A
//! component that asks for what Part 1 has gets none, and [`SubBands`] then
//! gives the sub-bands of Part 1 without a list.
//!
//! Clauses and PDF pages in this module are those of ISO/IEC 15444-2:2021,
//! retrieval revision `cfb91bb6371f797e23b4a589faa555746fef4be6`.
//! `docs/part2-encoding.md` records the model and the readings chosen.

use alloc::vec::Vec;

use super::geometry::{Axis, Orientation, SubBand};
use super::wavelet::Filter;
use super::{
    Execution, GeneralEncodeCoding, GeneralEncodeComponent, GeneralEncodeError, GeneralEncodeImage,
    GeneralEncodeOptions, GeneralEncodePart2, GeneralEncodeQuantization, MAX_DECOMPOSITION_LEVELS,
    Result, Store, check_limit, numbered, put_u16, reserve,
};

const DFS: u16 = 0xff72;
const ADS: u16 = 0xff73;
const ATK: u16 = 0xff79;
/// Marks the index of a DFS or ADS marker segment where COD and COC otherwise
/// count the decomposition levels (Tables A.7 and A.9, pages 28 to 30).
const NAMED: u8 = 0x80;
/// The most DFS and ADS marker segments (A.3.3 and A.3.4, pages 36 and 37).
/// ATK has the indices 2 to 255 (Table A.28, page 40).
const MAX_DFS: u8 = 15;
const MAX_ADS: u8 = 127;
const FIRST_ATK: u8 = 2;
const MAX_ATK: u8 = 254;
/// The most distinct requests in one image.
const MAX_SHAPES: usize = 254;
/// The deepest that a level splits its sub-bands (Table A.26, page 38, has two
/// bits for it).
const MAX_SUB_LEVELS: u8 = 3;
/// The most elements of a string, which a marker segment counts in a byte.
const MAX_ELEMENTS: usize = 255;
/// The most lifting steps and coefficients of a kernel together, as the
/// decoder admits: each costs time for every sample at every level.
pub(super) const MAX_TERMS: usize = 64;
/// How far a kernel's gain may be from what G.2.1 (page 96) asks, relative to
/// it. Reversible kernels have dyadic fractions, which are exact.
const REVERSIBLE_TOLERANCE: f64 = 1e-9;
const IRREVERSIBLE_TOLERANCE: f64 = 1.0 / 1024.0;

/// How a sub-band is split into the next ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeSplit {
    /// Not at all. The first split of a decomposition level cannot be this.
    None,
    /// Into four, across and down, as Part 1 splits.
    #[default]
    Both,
    /// Into two, left and right in the plane: each row is transformed and no
    /// column is.
    Horizontal,
    /// Into two, one above the other in the plane: each column is transformed
    /// and no row is.
    Vertical,
}

impl GeneralEncodeSplit {
    /// Whether it halves the samples across, and down.
    pub(super) const fn halves(self) -> (bool, bool) {
        (
            matches!(self, Self::Both | Self::Horizontal),
            matches!(self, Self::Both | Self::Vertical),
        )
    }

    /// The parts it makes, from the low-pass one, by whether each is the
    /// high-pass one across, and down.
    pub(super) const fn parts(self) -> &'static [(bool, bool)] {
        match self {
            Self::None => &[],
            Self::Both => &[(false, false), (true, false), (false, true), (true, true)],
            Self::Horizontal => &[(false, false), (true, false)],
            Self::Vertical => &[(false, false), (false, true)],
        }
    }

    /// The element that stands for it in both strings (Table A.25, page 37,
    /// and F.2.5, page 78).
    const fn element(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Both => 1,
            Self::Horizontal => 2,
            Self::Vertical => 3,
        }
    }
}

/// How the wavelet transform divides a component into sub-bands (Annex F of
/// ISO/IEC 15444-2, PDF pages 72 to 95).
///
/// Each decomposition level splits the lowest band that the one before left,
/// from the finest on. The parts that are not the lowest may be split again,
/// one or two times more.
///
/// Where the outcome is the decomposition of Part 1, it is coded as that and
/// the codestream does not say otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeDecomposition<'a> {
    /// The first split of each decomposition level, the finest first: as many
    /// as the component's `decomposition_levels`, and none of them
    /// [`GeneralEncodeSplit::None`].
    pub splits: &'a [GeneralEncodeSplit],
    /// How many times each level splits at most, in the same order: 1 to 3,
    /// where 1 is the first split alone. The last one holds for all levels
    /// after it, and no value at all means 1 for every level.
    pub depths: &'a [u8],
    /// The splits below the first ones, at most 255 of them, as an ADS marker
    /// segment holds them; or none to split every part both ways down to the
    /// depth of its level.
    ///
    /// The levels are read from the finest on. Of each level's parts other than
    /// the lowest band, the last in codestream order comes first. Each part
    /// that is less deep than its level allows takes one split, and the parts
    /// of that split follow at once, the last first again. A level that uses
    /// the last split up is followed by one that starts where that level did.
    /// Every split must be used, and no level may end short of splits.
    pub structure: &'a [GeneralEncodeSplit],
}

impl<'a> GeneralEncodeDecomposition<'a> {
    /// One split for each level, and no more below them.
    #[must_use]
    pub const fn new(splits: &'a [GeneralEncodeSplit]) -> Self {
        Self {
            splits,
            depths: &[],
            structure: &[],
        }
    }

    /// Returns this decomposition with further splits: `depths` for each level
    /// and their `structure`.
    #[must_use]
    pub const fn with_sub_levels(
        mut self,
        depths: &'a [u8],
        structure: &'a [GeneralEncodeSplit],
    ) -> Self {
        self.depths = depths;
        self.structure = structure;
        self
    }

    /// The base-2 logarithm of the gain of every sub-band, in the order of the
    /// codestream: the order in which
    /// [`GeneralEncodeQuantization::ScalarExpounded`](super::GeneralEncodeQuantization::ScalarExpounded)
    /// and [`GeneralEncodeDeadzone::Expounded`](super::GeneralEncodeDeadzone::Expounded)
    /// want an entry for each. Each step's size doubles for each of them, as
    /// it does under Part 1.
    ///
    /// `None` for a decomposition that an encode refuses, with the reason, or
    /// where there is no storage for the list.
    #[must_use]
    pub fn sub_band_gains(&self) -> Option<Vec<u8>> {
        let tree = Tree::new(self).ok()?;
        let mut gains = Vec::new();
        reserve(&mut gains, tree.count()).ok()?;
        tree.each_band(&mut |band| gains.push(band.log2_gain));
        Some(gains)
    }

    /// Whether a checked decomposition is another than that of Part 1. Every
    /// element of its strings is used, so one that asks for a split has it.
    pub(super) fn is_used(&self) -> bool {
        self.splits
            .iter()
            .any(|split| *split != GeneralEncodeSplit::Both)
            || self.has_sub_levels()
    }

    /// How many sub-bands it makes, or what is wrong with it.
    pub(super) fn sub_bands(&self) -> core::result::Result<usize, &'static str> {
        Tree::new(self).map(|tree| tree.count())
    }

    fn has_sub_levels(&self) -> bool {
        self.depths.iter().any(|depth| *depth > 1)
            && (self.structure.is_empty()
                || self
                    .structure
                    .iter()
                    .any(|split| *split != GeneralEncodeSplit::None))
    }
}

/// A whole-sample symmetric wavelet kernel in the place of the 5-3 or 9-7
/// transform (Annex G of ISO/IEC 15444-2, PDF pages 96 to 104).
///
/// Its lifting steps are those of the decoder's transform, in the order of the
/// ATK marker segment. The decoder applies them from the last to the first, and
/// they change the samples at even and at odd positions in turn. Coefficient
/// `k` of a step multiplies the sum of the two samples `2k + 1` positions
/// before and after the one that it changes. The steps and all their
/// coefficients together may be 64 at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeKernel<'a> {
    /// Whole samples in, whole coefficients out, for a component without
    /// quantisation.
    Reversible(GeneralEncodeReversibleKernel<'a>),
    /// For a component with quantisation.
    Irreversible(GeneralEncodeIrreversibleKernel<'a>),
}

/// A kernel whose steps are rounded (Equation G-2, PDF page 98).
///
/// The steps must leave the low-pass band with a gain of one (G.2.1.1, PDF
/// page 97).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeReversibleKernel<'a> {
    /// Whether the decoder's first step, the last one of `steps`, changes the
    /// samples at odd positions (`m_init` of one).
    pub starts_odd: bool,
    /// The steps.
    pub steps: &'a [GeneralEncodeReversibleStep<'a>],
}

impl<'a> GeneralEncodeReversibleKernel<'a> {
    /// A kernel of these `steps`.
    #[must_use]
    pub const fn new(starts_odd: bool, steps: &'a [GeneralEncodeReversibleStep<'a>]) -> Self {
        Self { starts_odd, steps }
    }
}

/// A lifting step of a reversible kernel. The decoder subtracts from each
/// sample that it changes the sum of the coefficients' products and `residue`,
/// divided by two to the power `exponent` and rounded down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeReversibleStep<'a> {
    /// The exponent.
    pub exponent: u8,
    /// What is added before the division.
    pub residue: i16,
    /// The coefficients, from the nearest samples outwards.
    pub coefficients: &'a [i16],
}

impl<'a> GeneralEncodeReversibleStep<'a> {
    /// A step of these parts.
    #[must_use]
    pub const fn new(exponent: u8, residue: i16, coefficients: &'a [i16]) -> Self {
        Self {
            exponent,
            residue,
            coefficients,
        }
    }
}

/// A kernel whose steps are not rounded (Equation G-3, PDF page 98).
///
/// Every number must be finite. The steps must give the low-pass band a gain
/// that is `scale` to within one part in 1024 (G.2.1.2, PDF page 97). The
/// codestream holds the numbers in 32 bits if that loses nothing from any, and
/// otherwise in 64.
///
/// Two of these are equal when they have the same bits.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct GeneralEncodeIrreversibleKernel<'a> {
    /// Whether the decoder's first step, the last one of `steps`, changes the
    /// samples at odd positions (`m_init` of one).
    pub starts_odd: bool,
    /// `K`, which the decoder multiplies low-pass coefficients by, and divides
    /// high-pass ones by, before its first step.
    pub scale: f64,
    /// The steps, each as its coefficients from the nearest samples outwards.
    pub steps: &'a [&'a [f64]],
}

impl<'a> GeneralEncodeIrreversibleKernel<'a> {
    /// A kernel of these `steps`.
    #[must_use]
    pub const fn new(starts_odd: bool, scale: f64, steps: &'a [&'a [f64]]) -> Self {
        Self {
            starts_odd,
            scale,
            steps,
        }
    }

    /// The scale, and then every coefficient.
    fn numbers(&self) -> impl Iterator<Item = f64> {
        core::iter::once(self.scale).chain(self.steps.iter().flat_map(|step| step.iter().copied()))
    }
}

impl PartialEq for GeneralEncodeIrreversibleKernel<'_> {
    fn eq(&self, other: &Self) -> bool {
        let lengths = |kernel: &Self| kernel.steps.iter().map(|step| step.len());
        self.starts_odd == other.starts_odd
            && lengths(self).eq(lengths(other))
            && self
                .numbers()
                .map(f64::to_bits)
                .eq(other.numbers().map(f64::to_bits))
    }
}

impl Eq for GeneralEncodeIrreversibleKernel<'_> {}

impl GeneralEncodeKernel<'_> {
    pub(super) const fn is_reversible(&self) -> bool {
        matches!(self, Self::Reversible(_))
    }

    /// Check the kernel by itself, or say what is wrong with it.
    fn check(&self) -> core::result::Result<(), &'static str> {
        // Counting stops soon after there are too many.
        let count = |lengths: &mut dyn Iterator<Item = usize>| {
            lengths
                .take(MAX_TERMS + 1)
                .fold(0_usize, |sum, length| sum.saturating_add(1 + length))
        };
        let (terms, numbers) = match self {
            Self::Reversible(kernel) => (
                count(&mut kernel.steps.iter().map(|step| step.coefficients.len())),
                true,
            ),
            Self::Irreversible(kernel) => (
                count(&mut kernel.steps.iter().map(|step| step.len())),
                kernel.scale != 0.0,
            ),
        };
        if terms > MAX_TERMS {
            return Err("a kernel may have 64 lifting steps and coefficients together");
        }
        if !numbers {
            return Err("the scale of a kernel must not be zero");
        }
        if let Self::Irreversible(kernel) = self
            && !kernel.numbers().all(f64::is_finite)
        {
            return Err("every number of a kernel must be finite");
        }
        // G.2.1: the low-pass gain after each step, and after the one before.
        let (mut before, mut gain) = (1.0, 1.0);
        let mut step = |sum: f64| (before, gain) = (gain, sum * gain + before);
        let (starts_odd, expected, tolerance) = match self {
            Self::Reversible(kernel) => {
                for own in kernel.steps {
                    let sum = own.coefficients.iter().copied().map(f64::from).sum::<f64>();
                    step(2.0 * sum * negative_power_of_two(own.exponent));
                }
                (kernel.starts_odd, 1.0, REVERSIBLE_TOLERANCE)
            }
            Self::Irreversible(kernel) => {
                kernel
                    .steps
                    .iter()
                    .for_each(|own| step(2.0 * own.iter().sum::<f64>()));
                (kernel.starts_odd, kernel.scale, IRREVERSIBLE_TOLERANCE)
            }
        };
        let gain = if starts_odd { before } else { gain };
        // Written so that what is not a number fails.
        if (gain - expected).abs() <= tolerance * expected.abs() {
            Ok(())
        } else {
            Err(
                "the lifting steps of a kernel do not give the low-pass band the gain that ISO/IEC 15444-2 G.2.1 asks for",
            )
        }
    }

    /// Bytes of one coefficient, and Coeff_Typ (Table A.28, page 40).
    fn number_type(&self) -> (usize, u16) {
        match self {
            Self::Reversible(kernel) => {
                let short = |number: i16| i8::try_from(number).is_ok();
                let fits = kernel.steps.iter().all(|step| {
                    short(step.residue) && step.coefficients.iter().copied().all(short)
                });
                if fits { (1, 0) } else { (2, 1) }
            }
            Self::Irreversible(kernel) => {
                let fits = kernel
                    .numbers()
                    .all(|number| f64::from(number as f32) == number);
                if fits { (4, 2) } else { (8, 3) }
            }
        }
    }

    /// Latk (Equation A-4, page 38).
    fn segment_length(&self) -> usize {
        let bytes = self.number_type().0;
        5 + match self {
            Self::Reversible(kernel) => kernel
                .steps
                .iter()
                .map(|step| 2 + bytes * (1 + step.coefficients.len()))
                .sum::<usize>(),
            Self::Irreversible(kernel) => {
                let steps = kernel.steps.iter().map(|step| 1 + bytes * step.len());
                bytes + steps.sum::<usize>()
            }
        }
    }

    /// Write the ATK marker segment of index `index` (A.3.5, pages 38 to 40).
    fn put(&self, output: &mut Vec<u8>, index: u8) {
        /// Whole-sample symmetric filters, extended as such at the ends.
        const SYMMETRIC: u16 = 0x4800;
        const REVERSIBLE: u16 = 0x1000;
        const STARTS_ODD: u16 = 0x2000;
        let (bytes, coefficient_type) = self.number_type();
        let starts_odd = match self {
            Self::Reversible(kernel) => kernel.starts_odd,
            Self::Irreversible(kernel) => kernel.starts_odd,
        };
        let style = SYMMETRIC
            | u16::from(index)
            | coefficient_type << 8
            | if self.is_reversible() { REVERSIBLE } else { 0 }
            | if starts_odd { STARTS_ODD } else { 0 };
        put_u16(output, ATK);
        put_u16(output, self.segment_length() as u16);
        put_u16(output, style);
        match self {
            Self::Reversible(kernel) => {
                let put = |output: &mut Vec<u8>, number: i16| {
                    output.extend(&number.to_be_bytes()[2 - bytes..]);
                };
                output.push(kernel.steps.len() as u8);
                for step in kernel.steps {
                    output.push(step.exponent);
                    put(output, step.residue);
                    output.push(step.coefficients.len() as u8);
                    for coefficient in step.coefficients {
                        put(output, *coefficient);
                    }
                }
            }
            Self::Irreversible(kernel) => {
                let put = |output: &mut Vec<u8>, number: f64| {
                    if bytes == 4 {
                        output.extend((number as f32).to_be_bytes());
                    } else {
                        output.extend(number.to_be_bytes());
                    }
                };
                put(output, kernel.scale);
                output.push(kernel.steps.len() as u8);
                for step in kernel.steps {
                    output.push(step.len() as u8);
                    for coefficient in *step {
                        put(output, *coefficient);
                    }
                }
            }
        }
    }
}

/// Two to the power `-exponent`.
pub(super) fn negative_power_of_two(exponent: u8) -> f64 {
    f64::from_bits(u64::from(1023 - u16::from(exponent)) << 52)
}

/// The splits of one level: the first one, then those of its parts, then those
/// of the parts of each of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LevelSplits([GeneralEncodeSplit; 16]);

impl LevelSplits {
    pub(super) fn first(&self) -> GeneralEncodeSplit {
        self.0[0]
    }

    /// The split of part `part` of the first split, and of part `inner` of
    /// that one.
    pub(super) fn below(&self, part: usize, inner: Option<usize>) -> GeneralEncodeSplit {
        self.0[Self::place(part, inner)]
    }

    /// The lowest part is never split here, so that of index zero has no place.
    fn place(part: usize, inner: Option<usize>) -> usize {
        inner.map_or(part, |inner| 4 * part + inner)
    }
}

/// The splits of every level, the finest first.
#[derive(Debug, Clone, Copy)]
struct Tree {
    levels: u8,
    splits: [LevelSplits; MAX_DECOMPOSITION_LEVELS as usize],
    /// How many times each level may split.
    depths: [u8; MAX_DECOMPOSITION_LEVELS as usize],
}

/// Reads the string of the splits below the first ones (Figures F.11 and F.13,
/// pages 80 and 82).
struct Structure<'a> {
    elements: &'a [GeneralEncodeSplit],
    next: usize,
    used: usize,
}

impl Structure<'_> {
    fn take(&mut self) -> core::result::Result<GeneralEncodeSplit, &'static str> {
        if self.elements.is_empty() {
            return Ok(GeneralEncodeSplit::Both);
        }
        let split = *self
            .elements
            .get(self.next)
            .ok_or("the structure ends inside a decomposition level")?;
        self.next += 1;
        self.used = self.used.max(self.next);
        Ok(split)
    }
}

impl Tree {
    /// That of Part 1.
    fn dyadic(levels: u8) -> Self {
        let mut level = LevelSplits([GeneralEncodeSplit::None; 16]);
        level.0[0] = GeneralEncodeSplit::Both;
        Self {
            levels,
            splits: [level; MAX_DECOMPOSITION_LEVELS as usize],
            depths: [1; MAX_DECOMPOSITION_LEVELS as usize],
        }
    }

    /// The splits that `decomposition` describes, or what is wrong with it.
    fn new(
        decomposition: &GeneralEncodeDecomposition<'_>,
    ) -> core::result::Result<Self, &'static str> {
        let &GeneralEncodeDecomposition {
            splits,
            depths,
            structure,
        } = decomposition;
        if splits.len() > usize::from(MAX_DECOMPOSITION_LEVELS) {
            return Err("at most 32 decomposition levels are allowed");
        }
        if depths.len() > splits.len() {
            return Err("there are more depths than decomposition levels");
        }
        if depths
            .iter()
            .any(|depth| !(1..=MAX_SUB_LEVELS).contains(depth))
        {
            return Err("a decomposition level splits one to three times");
        }
        if structure.len() > MAX_ELEMENTS {
            return Err("a structure has at most 255 splits");
        }
        let mut tree = Self::dyadic(splits.len() as u8);
        let mut elements = Structure {
            elements: structure,
            next: 0,
            used: 0,
        };
        for (level, first) in splits.iter().enumerate() {
            if *first == GeneralEncodeSplit::None {
                return Err("the first split of a decomposition level divides something");
            }
            let depth = *depths.get(level).or(depths.last()).unwrap_or(&1);
            let start = elements.next;
            let own = &mut tree.splits[level].0;
            own[0] = *first;
            if depth > 1 {
                for part in (1..first.parts().len()).rev() {
                    let split = elements.take()?;
                    own[LevelSplits::place(part, None)] = split;
                    if depth > 2 {
                        for inner in (0..split.parts().len()).rev() {
                            own[LevelSplits::place(part, Some(inner))] = elements.take()?;
                        }
                    }
                }
            }
            if elements.next >= structure.len() && level + 1 < splits.len() {
                elements.next = start;
            }
            tree.depths[level] = depth;
        }
        if elements.used != structure.len() {
            return Err("the structure has more splits than the decomposition levels use");
        }
        if !decomposition.has_sub_levels() {
            tree.depths = [1; MAX_DECOMPOSITION_LEVELS as usize];
        }
        Ok(tree)
    }

    /// How many halvings, across and down, lie between the tile-component and
    /// resolution level `resolution` (F.2.3, page 74).
    fn finer(&self, resolution: u8) -> (u8, u8) {
        self.splits[..usize::from(self.levels - resolution)]
            .iter()
            .fold((0, 0), |(across, down), level| {
                let (x, y) = level.first().halves();
                (across + u8::from(x), down + u8::from(y))
            })
    }

    /// Give `add` each sub-band in codestream order (F.2.4 and Figures F.4 to
    /// F.7, pages 75 to 77): the lowest, and then the parts of each split from
    /// the first on, those of one before the next.
    fn each_band(&self, add: &mut dyn FnMut(SubBand)) {
        let axes = |resolution| {
            let (across, down) = self.finer(resolution);
            let axis = |finer| Axis {
                finer,
                ..Axis::default()
            };
            (axis(across), axis(down))
        };
        // Halvings that a level of Part 1 would have made of the lowest band.
        let whole = 2 * i16::from(self.levels);
        let mut number = 0;
        let mut add = |resolution, orientation, (across, down): (Axis, Axis)| {
            let halvings = across.finer + across.own + down.finer + down.own;
            add(SubBand {
                resolution,
                orientation,
                number,
                log2_gain: (across.high.count_ones() + down.high.count_ones()) as u8,
                relative: (i16::from(halvings) - whole).div_euclid(2) as i8,
                across,
                down,
            });
            number += 1;
        };
        add(0, Orientation::Ll, axes(0));
        for resolution in 1..=self.levels {
            let level = &self.splits[usize::from(self.levels - resolution)];
            let whole = axes(resolution);
            for (part, high) in level.first().parts().iter().enumerate().skip(1) {
                let own = part_of(whole, level.first(), *high);
                // Table F.1 (page 74): the first split decides the contexts.
                let orientation = match high {
                    (true, true) => Orientation::Hh,
                    (true, false) => Orientation::Hl,
                    _ => Orientation::Lh,
                };
                let split = level.below(part, None);
                if split == GeneralEncodeSplit::None {
                    add(resolution, orientation, own);
                }
                for (inner, high) in split.parts().iter().enumerate() {
                    let own = part_of(own, split, *high);
                    let split = level.below(part, Some(inner));
                    if split == GeneralEncodeSplit::None {
                        add(resolution, orientation, own);
                    }
                    for high in split.parts() {
                        add(resolution, orientation, part_of(own, split, *high));
                    }
                }
            }
        }
    }

    fn count(&self) -> usize {
        let mut count = 0;
        self.each_band(&mut |_| count += 1);
        count
    }
}

/// The part of `whole` that is high-pass across and down, or not, where
/// `split` divides that direction.
fn part_of(
    (across, down): (Axis, Axis),
    split: GeneralEncodeSplit,
    (x, y): (bool, bool),
) -> (Axis, Axis) {
    let (halves_x, halves_y) = split.halves();
    let halved = |axis: Axis, halves, high| if halves { axis.halved(high) } else { axis };
    (halved(across, halves_x, x), halved(down, halves_y, y))
}

/// The sub-bands of a tile-component, whatever the tile.
#[derive(Clone, Copy)]
pub(super) struct SubBands<'a> {
    pub(super) levels: u8,
    pub(super) shape: Option<&'a Shape<'a>>,
}

impl<'a> SubBands<'a> {
    /// How many times the samples are halved across and down before resolution
    /// level `resolution`.
    pub(super) fn finer(&self, resolution: u8) -> (u8, u8) {
        self.shape.map_or(
            (self.levels - resolution, self.levels - resolution),
            |shape| shape.finer[usize::from(resolution)],
        )
    }

    pub(super) fn count(&self) -> usize {
        self.shape
            .map_or(1 + 3 * usize::from(self.levels), |shape| shape.bands.len())
    }

    /// The most in one resolution level.
    pub(super) fn most(&self) -> usize {
        self.shape.map_or(3, |shape| {
            shape
                .first
                .windows(2)
                .map(|ends| usize::from(ends[1] - ends[0]))
                .fold(0, usize::max)
        })
    }

    /// Those that resolution level `resolution` adds.
    pub(super) fn of(&self, resolution: u8) -> impl Iterator<Item = SubBand> + use<'a> {
        let levels = self.levels;
        let (dyadic, listed): (&[Orientation], &[SubBand]) = match self.shape {
            None if resolution == 0 => (&[Orientation::Ll], &[]),
            None => (&[Orientation::Hl, Orientation::Lh, Orientation::Hh], &[]),
            Some(shape) => {
                let ends = |level: u8| usize::from(shape.first[usize::from(level)]);
                (&[], &shape.bands[ends(resolution)..ends(resolution + 1)])
            }
        };
        dyadic
            .iter()
            .map(move |orientation| SubBand::dyadic(levels, resolution, *orientation))
            .chain(listed.iter().copied())
    }

    /// All of them, in codestream order.
    pub(super) fn all(self) -> impl Iterator<Item = SubBand> + use<'a> {
        (0..=self.levels).flat_map(move |resolution| self.of(resolution))
    }

    /// Whether these have the same gains as `other`, in the same order.
    pub(super) fn gain_as(&self, other: &Self) -> bool {
        let gains = |bands: &Self| bands.all().map(|band| band.log2_gain);
        match (self.shape, other.shape) {
            (None, None) => self.levels == other.levels,
            (Some(own), Some(other)) if core::ptr::eq(own, other) => true,
            _ => gains(self).eq(gains(other)),
        }
    }
}

/// What one distinct request makes of a tile-component's wavelet transform.
pub(super) struct Shape<'e> {
    splits: Tree,
    bands: Store<'e, SubBand>,
    /// Where each resolution level's sub-bands start, and where the last end.
    first: [u16; MAX_DECOMPOSITION_LEVELS as usize + 2],
    finer: [(u8, u8); MAX_DECOMPOSITION_LEVELS as usize + 1],
    pub(super) filter: Filter,
    /// The component that asked first.
    component: u16,
    /// The marker segments that describe it.
    names: Names,
    /// The most that a sub-band's coefficients exceed what its gain allows.
    pub(super) excess: f64,
}

/// The indices of the marker segments that a component names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Names {
    dfs: Option<u8>,
    ads: Option<u8>,
    atk: Option<u8>,
}

impl Names {
    /// What COD and COC of the main header say in the place of `levels`, and in
    /// that of the transform, which `transform` is under Part 1.
    pub(super) fn main(&self, levels: u8, transform: u8) -> (u8, u8) {
        (
            self.dfs.map_or(levels, |index| NAMED | index),
            self.atk.unwrap_or(transform),
        )
    }

    /// What COD and COC of a tile say in the place of the levels, if the
    /// component needs one there.
    pub(super) fn tile(&self) -> Option<u8> {
        self.ads.map(|index| NAMED | index)
    }
}

impl Shape<'_> {
    /// The splits of level `level`, which counts from the finest.
    pub(super) fn level(&self, level: u8) -> &LevelSplits {
        &self.splits.splits[usize::from(level)]
    }

    /// The least guard bits that hold any samples of `bits` bits. A sub-band's
    /// bit-planes hold what its gain allows (Equation E-2 of Part 1, PDF page
    /// 128) without any. Rounding adds a little, which matters only beside
    /// samples of a few bits.
    pub(super) fn guard_bits(&self, bits: u8) -> u8 {
        let most = self.excess * (1.0 + 8.0 * negative_power_of_two(bits));
        (0..u8::MAX)
            .find(|guard_bits| negative_power_of_two(*guard_bits) * most <= 1.0)
            .unwrap_or(u8::MAX)
    }
}

/// The shapes of all components.
pub(super) struct Shapes<'e> {
    list: Store<'e, Shape<'e>>,
    /// The shape of each component, or [`NONE`]. Empty if none has any.
    of: Store<'e, u8>,
    requests: &'e [super::GeneralEncodePart2Component<'e>],
    /// Working bytes that finding one filter takes at most, and frees again:
    /// no more than [`wavelet::MOST_PEAK`](super::wavelet::MOST_PEAK). The
    /// shapes made before it are held too and not counted here. They are part
    /// of what is kept.
    pub(super) peak: usize,
    pub(super) kept: usize,
}

const NONE: u8 = u8::MAX;

impl<'e> Shapes<'e> {
    /// Those of an image without any.
    pub(super) fn none(execution: &'e Execution<'e>) -> Self {
        Self {
            list: Store::new(execution),
            of: Store::new(execution),
            requests: &[],
            peak: 0,
            kept: 0,
        }
    }

    /// Resolve and check what `part2` asks of the wavelet transform of each
    /// component. What the other checks refuse does no harm here.
    pub(super) fn new(
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
        part2: &GeneralEncodePart2<'e>,
        execution: &'e Execution<'e>,
    ) -> Result<Self> {
        let mut shapes = Self::none(execution);
        shapes.requests = part2.components;
        let asks = |own: &super::GeneralEncodePart2Component<'_>| {
            own.decomposition.is_some() || own.kernel.is_some()
        };
        if !part2.components.iter().any(asks) {
            return Ok(shapes);
        }
        // A later check refuses more levels.
        let levels =
            |component: &GeneralEncodeComponent<'_>| component.coding(options).decomposition_levels;
        if image
            .components
            .iter()
            .any(|component| levels(component) > MAX_DECOMPOSITION_LEVELS)
        {
            return Ok(shapes);
        }
        let before = execution.held();
        // The first component of each distinct request that needs a shape.
        let mut distinct = [0_u16; MAX_SHAPES];
        let mut count = 0;
        let mut last = None;
        shapes.of.room(part2.components.len())?;
        for ((index, component), own) in numbered(image).zip(part2.components) {
            execution.check()?;
            let refused = |parameter, message| GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(index),
                message,
            };
            let coding = component.coding(options);
            check(own, &coding, component.quantization)
                .map_err(|(parameter, message)| refused(parameter, message))?;
            let same = |other: u16| {
                let theirs = &part2.components[usize::from(other)];
                own.decomposition == theirs.decomposition
                    && own.kernel == theirs.kernel
                    && coding.decomposition_levels
                        == image.components[usize::from(other)]
                            .coding(options)
                            .decomposition_levels
                    && component.quantization.is_reversible()
                        == image.components[usize::from(other)]
                            .quantization
                            .is_reversible()
            };
            let number = match last {
                _ if !own.changes_wavelet() => NONE,
                // Most often a component is like the one before.
                Some((other, number)) if same(other) => number,
                _ => {
                    let known = distinct[..count].iter().position(|other| same(*other));
                    let number = known.unwrap_or(count);
                    if known.is_none() {
                        check_limit(
                            "decompositions and kernels",
                            count as u64 + 1,
                            MAX_SHAPES as u64,
                        )?;
                        distinct[count] = index;
                        count += 1;
                    }
                    number as u8
                }
            };
            last = (number != NONE).then_some((index, number));
            shapes.of.push(number);
        }
        shapes.list.room(count)?;
        let mut segments = [0_u8; 3];
        for index in &distinct[..count] {
            let place = usize::from(*index);
            let own = &part2.components[place];
            let component = &image.components[place];
            let levels = component.coding(options).decomposition_levels;
            let splits = own
                .decomposition
                .and_then(|decomposition| Tree::new(&decomposition).ok())
                .unwrap_or(Tree::dyadic(levels));
            let mut shape = Shape {
                splits,
                bands: Store::new(execution),
                first: [0; MAX_DECOMPOSITION_LEVELS as usize + 2],
                finer: [(0, 0); MAX_DECOMPOSITION_LEVELS as usize + 1],
                filter: Filter::EMPTY,
                component: *index,
                names: shapes.name(own, &mut segments, *index)?,
                excess: 0.0,
            };
            shape.bands.room(splits.count())?;
            splits.each_band(&mut |band| {
                // The levels after it start later, if they have any.
                for first in &mut shape.first[usize::from(band.resolution) + 1..] {
                    *first = band.number + 1;
                }
                shape.bands.push(band);
            });
            for (resolution, finer) in (0..=levels).zip(&mut shape.finer) {
                *finer = splits.finer(resolution);
            }
            let reversible = component.quantization.is_reversible();
            let known = shapes.list.iter().find(|known| {
                let theirs = usize::from(known.component);
                part2.components[theirs].kernel == own.kernel
                    && image.components[theirs].quantization.is_reversible() == reversible
            });
            shape.filter = match known {
                Some(known) => known.filter,
                None => {
                    let (filter, peak) = Filter::new(own.kernel.as_ref(), reversible, execution)?;
                    shapes.peak = shapes.peak.max(peak);
                    filter
                }
            };
            // The inverse of a reversible kernel passes the integers that its
            // forward direction did, so nothing of it can overflow.
            let is_real = own.kernel.is_some_and(|kernel| !kernel.is_reversible());
            if is_real && !shape.filter.is_bounded(&shape.bands) {
                return Err(GeneralEncodeError::InvalidParameter {
                    parameter: "kernel",
                    component: Some(*index),
                    message: "the lifting steps and the scale of a kernel must not make numbers far beyond the samples",
                });
            }
            shape.excess = shape
                .bands
                .iter()
                .map(|band| shape.filter.excess(band))
                .fold(0.0, f64::max);
            shapes.list.push(shape);
        }
        shapes.kept = execution.held() - before;
        Ok(shapes)
    }

    /// The indices of the marker segments for `own`, new ones where no earlier
    /// component has the like.
    fn name(
        &self,
        own: &super::GeneralEncodePart2Component<'_>,
        used: &mut [u8; 3],
        component: u16,
    ) -> Result<Names> {
        let earlier = |same: &dyn Fn(&super::GeneralEncodePart2Component<'_>) -> bool,
                       index: &dyn Fn(&Names) -> Option<u8>| {
            self.list
                .iter()
                .filter(|shape| same(&self.requests[usize::from(shape.component)]))
                .find_map(|shape| index(&shape.names))
        };
        let mut next = |segment: usize, most: u8, first: u8, message| {
            if used[segment] == most {
                return Err(GeneralEncodeError::InvalidParameter {
                    parameter: if segment == 2 {
                        "kernel"
                    } else {
                        "decomposition"
                    },
                    component: Some(component),
                    message,
                });
            }
            used[segment] += 1;
            Ok(Some(first + used[segment] - 1))
        };
        let mut names = Names::default();
        if let Some(decomposition) = own.decomposition {
            let splits = decomposition.splits;
            if splits
                .iter()
                .any(|split| *split != GeneralEncodeSplit::Both)
            {
                let same = |other: &super::GeneralEncodePart2Component<'_>| {
                    other
                        .decomposition
                        .is_some_and(|other| other.splits == splits)
                };
                names.dfs = match earlier(&same, &|names| names.dfs) {
                    None => next(
                        0,
                        MAX_DFS,
                        1,
                        "a codestream can describe 15 different lists of first splits",
                    )?,
                    known => known,
                };
            }
            if decomposition.has_sub_levels() {
                let same = |other: &super::GeneralEncodePart2Component<'_>| {
                    other.decomposition.is_some_and(|other| {
                        (other.depths, other.structure)
                            == (decomposition.depths, decomposition.structure)
                    })
                };
                names.ads = match earlier(&same, &|names| names.ads) {
                    None => next(
                        1,
                        MAX_ADS,
                        1,
                        "a codestream can describe 127 different structures of sub-levels",
                    )?,
                    known => known,
                };
            }
        }
        if own.kernel.is_some() {
            let same = |other: &super::GeneralEncodePart2Component<'_>| other.kernel == own.kernel;
            names.atk = match earlier(&same, &|names| names.atk) {
                None => next(
                    2,
                    MAX_ATK,
                    FIRST_ATK,
                    "a codestream can describe 254 different kernels",
                )?,
                known => known,
            };
        }
        Ok(names)
    }

    /// That of component `index`, or nothing where it is transformed as under
    /// Part 1.
    pub(super) fn of(&self, index: u16) -> Option<&Shape<'e>> {
        let number = *self.of.get(usize::from(index))?;
        self.list.get(usize::from(number))
    }

    /// The marker segments that component `index` names.
    pub(super) fn names(&self, index: u16) -> Names {
        self.of(index).map(|shape| shape.names).unwrap_or_default()
    }

    /// Whether any tile-part header names a decomposition.
    pub(super) fn has_tile_styles(&self) -> bool {
        self.list.iter().any(|shape| shape.names.ads.is_some())
    }

    /// Each kind of marker segment once for each of its indices, which rise in
    /// the order of the shapes, with the component that describes it.
    fn segments(
        &self,
        index: impl Fn(&Names) -> Option<u8>,
    ) -> impl Iterator<Item = (u8, &'e super::GeneralEncodePart2Component<'e>)> {
        let requests = self.requests;
        self.list
            .iter()
            .scan(0, move |last, shape| {
                let new = index(&shape.names).filter(|index| *index > *last);
                *last = new.unwrap_or(*last);
                Some(new.map(|index| (index, &requests[usize::from(shape.component)])))
            })
            .flatten()
    }

    /// The bytes that [`put_segments`](Self::put_segments) writes.
    pub(super) fn segment_bytes(&self) -> usize {
        let decomposition =
            |own: &super::GeneralEncodePart2Component<'e>| own.decomposition.unwrap_or_default();
        let splits = self
            .segments(|names| names.dfs)
            .map(|(_, own)| 6 + decomposition(own).splits.len().div_ceil(4));
        let sub_levels = self.segments(|names| names.ads).map(|(_, own)| {
            let own = decomposition(own);
            7 + own.depths.len().div_ceil(4) + own.structure.len().div_ceil(4)
        });
        let kernels = self
            .segments(|names| names.atk)
            .filter_map(|(_, own)| own.kernel)
            .map(|kernel| 2 + kernel.segment_length());
        splits.chain(sub_levels).chain(kernels).sum()
    }

    /// Write DFS, ADS and ATK for the main header (A.3.3 to A.3.5, pages 36 to
    /// 40).
    pub(super) fn put_segments(&self, output: &mut Vec<u8>) {
        for (index, own) in self.segments(|names| names.dfs) {
            let splits = own.decomposition.unwrap_or_default().splits;
            put_u16(output, DFS);
            put_u16(output, 4 + splits.len().div_ceil(4) as u16);
            output.push(index);
            put_elements(output, splits.iter().map(|split| split.element()));
        }
        for (index, own) in self.segments(|names| names.ads) {
            let own = own.decomposition.unwrap_or_default();
            let bytes = own.depths.len().div_ceil(4) + own.structure.len().div_ceil(4);
            put_u16(output, ADS);
            put_u16(output, 5 + bytes as u16);
            output.push(index);
            put_elements(output, own.depths.iter().copied());
            put_elements(output, own.structure.iter().map(|split| split.element()));
        }
        for (index, own) in self.segments(|names| names.atk) {
            if let Some(kernel) = &own.kernel {
                kernel.put(output, index);
            }
        }
    }
}

/// Write how many `elements` there are and then the elements, of two bits each
/// from the highest of a byte down.
fn put_elements(output: &mut Vec<u8>, elements: impl ExactSizeIterator<Item = u8>) {
    output.push(elements.len() as u8);
    let start = output.len();
    for (place, element) in elements.enumerate() {
        if place % 4 == 0 {
            output.push(0);
        }
        output[start + place / 4] |= element << (6 - 2 * (place % 4));
    }
}

/// Check what one component asks of its wavelet transform, by itself and
/// beside its coding and quantisation.
fn check(
    own: &super::GeneralEncodePart2Component<'_>,
    coding: &GeneralEncodeCoding,
    quantization: GeneralEncodeQuantization<'_>,
) -> core::result::Result<(), (&'static str, &'static str)> {
    if let Some(kernel) = &own.kernel {
        kernel.check().map_err(|message| ("kernel", message))?;
        if kernel.is_reversible() != quantization.is_reversible() {
            return Err((
                "kernel",
                "a reversible kernel goes without quantisation, and an irreversible one with it",
            ));
        }
    }
    let Some(decomposition) = &own.decomposition else {
        return Ok(());
    };
    let refused = |message| ("decomposition", message);
    let tree = Tree::new(decomposition).map_err(refused)?;
    if tree.levels != coding.decomposition_levels {
        return Err(refused(
            "a decomposition has one first split for each of the component's decomposition levels",
        ));
    }
    if !decomposition.is_used() {
        return Ok(());
    }
    let block = coding.code_block_exponents;
    for resolution in 1..=tree.levels {
        let level = usize::from(tree.levels - resolution);
        let (x, y) = coding.precinct_exponents[usize::from(resolution)];
        // F.2.4 (page 75), which keeps every sub-band's precinct whole.
        if x.min(y) < tree.depths[level] {
            return Err(refused(
                "a precinct exponent is below the depth of its decomposition level",
            ));
        }
        // Part 1 halves the precinct before it bounds the code-block, and
        // Part 2 does not say whether it still does where nothing is split.
        let (across, down) = tree.splits[level].first().halves();
        if (!across && block.0 >= x) || (!down && block.1 >= y) {
            return Err(refused(
                "a code-block must be smaller than its precinct in a direction that a decomposition level leaves whole",
            ));
        }
    }
    if let GeneralEncodeQuantization::ScalarDerived(_) = quantization {
        // Equation E-5 counts whole levels, from a lowest band that is as many
        // deep as there are.
        let mut defined = true;
        tree.each_band(&mut |band| {
            let halvings = band.halvings();
            defined &= halvings % 2 == 0 && (band.number > 0 || halvings == 2 * tree.levels);
        });
        if !defined {
            return Err(refused(
                "a derived step has no meaning for a sub-band that a split of one direction makes",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "decomposition/tests.rs"]
mod tests;
