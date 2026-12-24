//! The wavelet transform of a tile-component that has a [`Shape`]: any
//! whole-sample symmetric kernel (ISO/IEC 15444-2 Annex G) over any structure
//! of sub-bands (Annex F). `general_encode.rs` transforms the others.
//!
//! [`Filter`] holds the lifting steps. The two transforms of Part 1 have a
//! filter too, since a decomposition may use them. From the steps alone it
//! finds two things for every sequence of halvings along one axis:
//!
//! - the energy of the samples that a unit coefficient gives, which weighs its
//!   error in the image as `distortion.rs` does for Part 1. The two axes
//!   multiply. Rounding is left out, as it is there;
//! - the most that a coefficient can be for samples of at most one, which
//!   tells the guard bits that any image needs. It is the sum of the
//!   magnitudes of what the coefficient takes from each sample.
//!
//! Only sums and products of `f64` in a fixed order make either, so every
//! machine has the same ones.
//!
//! Clauses and PDF pages in this module are those of ISO/IEC 15444-2:2021,
//! retrieval revision `cfb91bb6371f797e23b4a589faa555746fef4be6`.

use alloc::vec::Vec;

use emuella_j2k_transform::IRREVERSIBLE_9_7_LIFTING;

use super::decomposition::{
    GeneralEncodeKernel, GeneralEncodeSplit, MAX_TERMS, Shape, negative_power_of_two,
};
use super::geometry::{Axis, Span, SubBand, TileComponent};
use super::{
    Execution, GeneralEncodeError, MAX_DECOMPOSITION_LEVELS, Result, Store, reserve, to_usize,
};

/// What [`Filter::is_bounded`] admits is for a decoder that reconstructs
/// components of up to 16 bits in single precision, as this project's does. A
/// coefficient of those is below 2^29: 16 bits, six of gain and seven guard
/// bits. All halvings but the last make at most 2^52 of one, by [`MOST_SPREAD`]
/// over the 2^64 samples that it can cover, and the last one 2^20 in either
/// direction. That is 2^121, which leaves 2^6 of the range for those that
/// overlap.
const MOST_GAIN: f64 = (1_u64 << 20) as f64;
/// The most of the energy that a unit coefficient gives the samples, for each
/// that it covers.
const MOST_SPREAD: f64 = (1_u64 << 40) as f64;
/// The most of [`Filter::excess`]. Guard bits make up for less than 2^7 of it,
/// and no sample but zero has room for the rest.
const MOST_EXCESS: f64 = (1_u64 << 62) as f64;

/// Lines transformed together.
pub(super) const LANES: usize = 16;
/// The most halvings that a sub-band has of its own.
const OWN: usize = 3;
/// The sequences of up to [`OWN`] halvings, each low-pass or high-pass.
const SEQUENCES: usize = (1 << (OWN + 1)) - 1;
/// The furthest that steps of [`MAX_TERMS`] steps and coefficients reach, in
/// samples: those of a single step.
const REACH: usize = 2 * (MAX_TERMS - 1) - 1;
/// Samples either side of the middle one in a line that holds any filter,
/// whether that one is low-pass or the next one high-pass.
const MIDDLE: usize = REACH + 3;
const LINE: usize = 2 * MIDDLE + 1;
/// Halvings over which the most that a coefficient can be is found in full.
/// The filters of more differ little in it from one to the next.
const FULL: usize = 5;

/// The bytes that [`Filter::new`] holds at most and frees again: two lines in
/// which the steps that reach furthest have room.
pub(super) const MOST_PEAK: usize = peak_bytes(radius(REACH));

/// How far a waveform reaches after [`FULL`] halvings by steps that reach as
/// far as `reach`: every halving doubles the distances and adds the reach of
/// one filter.
const fn radius(reach: usize) -> usize {
    (reach + 1) * ((1 << FULL) - 1)
}

const fn peak_bytes(radius: usize) -> usize {
    2 * (2 * radius + 1) * size_of::<f64>()
}

/// One lifting step of the forward transform: add to each sample of one parity
/// a sum over its neighbours.
#[derive(Debug, Clone, Copy)]
struct Lift {
    /// Whether it changes the samples at odd coordinates.
    odd: bool,
    /// Whether it subtracts the rounded sum instead of adding it.
    subtracts: bool,
    /// Its coefficients in the lists of [`Filter`].
    first: u8,
    count: u8,
    exponent: u8,
    residue: i16,
}

/// Lifting steps, and what follows from them.
#[derive(Clone, Copy)]
pub(super) struct Filter {
    lifts: [Lift; MAX_TERMS],
    count: usize,
    /// The coefficients of rounded steps, as the steps say to use them.
    whole: [i16; MAX_TERMS],
    /// What each sample adds, signed and scaled.
    factors: [f64; MAX_TERMS],
    /// K.
    scale: f64,
    /// The most that one inverse halving makes, on its way too, of
    /// coefficients of at most one.
    gain: f64,
    /// By the halvings before a sub-band's own, and by its own.
    energies: [[f64; SEQUENCES]; MAX_DECOMPOSITION_LEVELS as usize + 1],
    /// The same for the most that a coefficient can be, up to [`FULL`]
    /// halvings in all.
    most: [[f64; SEQUENCES]; FULL + 1],
}

/// The place of a sub-band's own halvings among the sequences.
fn sequence(own: u8, high: u8) -> usize {
    (1 << own) - 1 + usize::from(high)
}

impl Filter {
    /// One without steps.
    pub(super) const EMPTY: Self = Self {
        lifts: [Lift {
            odd: false,
            subtracts: false,
            first: 0,
            count: 0,
            exponent: 0,
            residue: 0,
        }; MAX_TERMS],
        count: 0,
        whole: [0; MAX_TERMS],
        factors: [0.0; MAX_TERMS],
        scale: 1.0,
        gain: 1.0,
        energies: [[1.0; SEQUENCES]; MAX_DECOMPOSITION_LEVELS as usize + 1],
        most: [[1.0; SEQUENCES]; FULL + 1],
    };

    /// The filter of a checked `kernel`, or that of Part 1, and the working
    /// bytes that finding it took for a time.
    pub(super) fn new(
        kernel: Option<&GeneralEncodeKernel<'_>>,
        reversible: bool,
        execution: &Execution<'_>,
    ) -> Result<(Self, usize)> {
        let mut filter = Self::EMPTY;
        match kernel {
            // Equations F-9 and F-10 of Part 1 (PDF page 151).
            None if reversible => {
                filter.rounded(true, true, (1, 0), &[1]);
                filter.rounded(false, false, (2, 2), &[1]);
            }
            // Equation F-11 of Part 1 (PDF page 152).
            None => {
                let ([steps @ .., scale], mut odd) = (IRREVERSIBLE_9_7_LIFTING, true);
                for step in steps {
                    filter.real(odd, &[step]);
                    odd = !odd;
                }
                filter.scale = scale;
            }
            // The decoder's steps in reverse (G.3, pages 99 and 100): its last
            // one, which the marker segment has first, is undone first. Their
            // parities alternate up to the last of the segment, which m_init
            // gives.
            Some(GeneralEncodeKernel::Reversible(kernel)) => {
                let mut odd = kernel.starts_odd ^ (kernel.steps.len() % 2 == 0);
                for step in kernel.steps {
                    let rounding = (step.exponent, step.residue);
                    filter.rounded(odd, false, rounding, step.coefficients);
                    odd = !odd;
                }
            }
            Some(GeneralEncodeKernel::Irreversible(kernel)) => {
                let mut odd = kernel.starts_odd ^ (kernel.steps.len() % 2 == 0);
                for step in kernel.steps {
                    filter.real(odd, step);
                    odd = !odd;
                }
                filter.scale = kernel.scale;
            }
        }
        filter.find_energies(execution)?;
        let peak = filter.find_most(execution)?;
        Ok((filter, peak))
    }

    /// Add a step of `count` coefficients.
    fn push(&mut self, odd: bool, subtracts: bool, rounding: (u8, i16), count: usize) -> usize {
        let first = match self.count {
            0 => 0,
            count => self.lifts[count - 1].first + self.lifts[count - 1].count,
        };
        self.lifts[self.count] = Lift {
            odd,
            subtracts,
            first,
            count: count as u8,
            exponent: rounding.0,
            residue: rounding.1,
        };
        self.count += 1;
        first.into()
    }

    fn rounded(&mut self, odd: bool, subtracts: bool, rounding: (u8, i16), coefficients: &[i16]) {
        let first = self.push(odd, subtracts, rounding, coefficients.len());
        let unit = negative_power_of_two(rounding.0) * if subtracts { -1.0 } else { 1.0 };
        for (place, coefficient) in (first..).zip(coefficients) {
            self.whole[place] = *coefficient;
            self.factors[place] = f64::from(*coefficient) * unit;
        }
    }

    fn real(&mut self, odd: bool, coefficients: &[f64]) {
        let first = self.push(odd, false, (0, 0), coefficients.len());
        self.factors[first..][..coefficients.len()].copy_from_slice(coefficients);
    }

    fn lifts(&self) -> &[Lift] {
        &self.lifts[..self.count]
    }

    /// The distance and place of each coefficient of a step.
    fn terms(lift: &Lift) -> impl Iterator<Item = (usize, usize)> + use<> {
        let first = usize::from(lift.first);
        (0..usize::from(lift.count)).map(move |index| (2 * index + 1, first + index))
    }

    /// How far its steps reach together.
    fn reach(&self) -> usize {
        self.lifts()
            .iter()
            .map(|lift| (2 * usize::from(lift.count)).saturating_sub(1))
            .sum()
    }

    /// What a unit low-pass coefficient at the middle of a line gives each
    /// sample of it, or a unit high-pass one just after. The second is the most
    /// that all samples together have at any step.
    fn synthesis(&self, high: bool) -> ([f64; LINE], f64) {
        let sum = |line: &[f64; LINE]| line.iter().fold(0.0, |sum, sample| sum + sample.abs());
        let mut line = [0.0; LINE];
        line[MIDDLE + usize::from(high)] = if high { 1.0 / self.scale } else { self.scale };
        let mut most = sum(&line);
        for lift in self.lifts().iter().rev() {
            for place in places(lift.odd, MIDDLE % 2 == 1, LINE) {
                line[place] -= self.sum(lift, place, &line);
            }
            // Not `f64::max`, which drops what is not a number.
            let own = sum(&line);
            most = if own <= most { most } else { own };
        }
        (line, most)
    }

    /// The weighted sum of the neighbours of `place`, with nothing beyond the
    /// ends of the line.
    fn sum(&self, lift: &Lift, place: usize, line: &[f64; LINE]) -> f64 {
        let at = |place: Option<usize>| place.and_then(|place| line.get(place)).unwrap_or(&0.0);
        Self::terms(lift).fold(0.0, |sum, (distance, index)| {
            let sides = at(place.checked_sub(distance)) + at(Some(place + distance));
            sum + self.factors[index] * sides
        })
    }

    /// What the low-pass coefficient at the middle of a line takes from each
    /// sample of it, or the high-pass one just after.
    fn analysis(&self, high: bool) -> [f64; LINE] {
        let mut line = [0.0; LINE];
        line[MIDDLE + usize::from(high)] = if high { self.scale } else { 1.0 / self.scale };
        for lift in self.lifts().iter().rev() {
            for place in places(lift.odd, MIDDLE % 2 == 1, LINE) {
                let own = line[place];
                if own != 0.0 {
                    for (distance, index) in Self::terms(lift) {
                        for side in [place.checked_sub(distance), Some(place + distance)] {
                            if let Some(taken) = side.and_then(|side| line.get_mut(side)) {
                                *taken += self.factors[index] * own;
                            }
                        }
                    }
                }
            }
        }
        line
    }

    /// The products of a waveform with itself moved by 0, 1, 2 and so on: those
    /// of the samples alone, and then of what one halving makes of them. A
    /// waveform of `c` is the sum of those of its samples, so with `P` the
    /// products of the finer ones and `a` those of the synthesis filter, the
    /// products `k` coefficients apart are the sum over `m` of `P(m)` and
    /// `a(m - 2k)`.
    fn find_energies(&mut self, execution: &Execution<'_>) -> Result<()> {
        // Waveforms of the filter do not overlap past this.
        let most = 2 * self.reach().max(1);
        self.gain = 0.0;
        let filters = [false, true].map(|high| {
            let (line, gain) = self.synthesis(high);
            self.gain += gain;
            core::array::from_fn::<f64, LINE, _>(|apart| {
                line.iter()
                    .zip(&line[apart..])
                    .fold(0.0, |sum, (own, other)| sum + own * other)
            })
        });
        let halved = |products: &[f64; LINE], high: bool| {
            let filter = &filters[usize::from(high)];
            let mut next = [0.0; LINE];
            for (apart, next) in next.iter_mut().enumerate().take(most + 1) {
                let offset = 2 * apart;
                *next = (0..=2 * most).fold(0.0, |sum, place| {
                    // From `most` before to as many after.
                    let finer = products[place.abs_diff(most)];
                    match filter.get(place.abs_diff(most + offset)) {
                        Some(factor) => sum + finer * factor,
                        None => sum,
                    }
                });
            }
            next
        };
        let mut products = [0.0; LINE];
        products[0] = 1.0;
        for finer in 0..self.energies.len() {
            let mut sequences = [[0.0; LINE]; 1 << OWN];
            sequences[0] = products;
            for own in 0..=OWN {
                let energies = &mut self.energies[finer][(1 << own) - 1..];
                for (energy, products) in energies.iter_mut().zip(&sequences[..1 << own]) {
                    *energy = products[0];
                }
                if own < OWN {
                    // From the last one back, so that none is lost.
                    for high in (0..1_usize << own).rev() {
                        execution.check()?;
                        let whole = sequences[high];
                        sequences[high | 1 << own] = halved(&whole, true);
                        sequences[high] = halved(&whole, false);
                    }
                }
                if own == 0 {
                    products = sequences[0];
                }
            }
        }
        Ok(())
    }

    /// The most that a coefficient can be: from what the coefficient of its
    /// last halving takes, the finer ones are gone through one at a time.
    fn find_most(&mut self, execution: &Execution<'_>) -> Result<usize> {
        let reach = self.reach() + 1;
        let own = [false, true].map(|high| self.analysis(high));
        let radius = radius(self.reach());
        let mut lines = [Store::new(execution), Store::new(execution)];
        for line in &mut lines {
            line.room(2 * radius + 1)?;
            line.resize(2 * radius + 1, 0.0_f64);
        }
        let [from, to] = &mut lines;
        for halvings in 1..=OWN as u8 {
            for high in 0..1_u8 << halvings {
                from.fill(0.0);
                from[radius] = 1.0;
                let mut extent = 0;
                for halving in 0..FULL {
                    execution.check()?;
                    // Its own halvings first, from the last one.
                    let is_high = usize::from(halvings)
                        .checked_sub(halving + 1)
                        .is_some_and(|place| high >> place & 1 == 1);
                    let filter = &own[usize::from(is_high)];
                    to.fill(0.0);
                    for place in 0..=2 * extent {
                        let taken = from[radius - extent + place];
                        if taken != 0.0 {
                            let start = radius + 2 * place - 2 * extent - reach;
                            let filter = &filter[MIDDLE - reach..=MIDDLE + reach];
                            for (to, factor) in to[start..].iter_mut().zip(filter) {
                                *to += taken * factor;
                            }
                        }
                    }
                    core::mem::swap(from, to);
                    extent = 2 * extent + reach;
                    if let Some(finer) = (halving + 1).checked_sub(halvings.into()) {
                        self.most[finer][sequence(halvings, high)] =
                            from.iter().fold(0.0, |sum, taken| sum + taken.abs());
                    }
                }
            }
        }
        // The lowest band before any halving of its own is that after a
        // low-pass one of the band before it.
        for finer in 1..=FULL {
            self.most[finer][0] = self.most[finer - 1][sequence(1, 0)];
        }
        Ok(peak_bytes(radius))
    }

    fn energy(&self, axis: Axis) -> f64 {
        self.energies[usize::from(axis.finer)][sequence(axis.own, axis.high)]
    }

    /// The squared error that one step in one coefficient of a sub-band gives
    /// in its tile-component, away from the edges.
    pub(super) fn band_weight(&self, band: &SubBand, step: f64) -> f64 {
        self.energy(band.across) * self.energy(band.down) * step * step
    }

    fn most(&self, axis: Axis) -> f64 {
        let place = sequence(axis.own, axis.high);
        let full = FULL - usize::from(axis.own);
        let at = |finer: usize| self.most[finer][place];
        let finer = usize::from(axis.finer);
        // The growth from one level to the next settles, at one for a filter
        // whose coefficients stay bounded.
        let growth = (at(full) / at(full - 1)).max(1.0);
        (full..finer).fold(at(finer.min(full)), |most, _| most * growth)
    }

    /// Whether arithmetic of single precision, which a decoder may use, holds
    /// everything that the inverse makes of coefficients in these sub-bands,
    /// and of errors in them. See `docs/part2-encoding.md`.
    pub(super) fn is_bounded(&self, bands: &[SubBand]) -> bool {
        self.gain <= MOST_GAIN
            && bands.iter().all(|band| {
                let halvings =
                    band.across.finer + band.across.own + band.down.finer + band.down.own;
                let spread = self.band_weight(band, 1.0) * negative_power_of_two(halvings);
                spread <= MOST_SPREAD && self.excess(band) <= MOST_EXCESS
            })
    }

    /// The most that a coefficient of the sub-band can be, by what its gain
    /// allows for the same samples.
    pub(super) fn excess(&self, band: &SubBand) -> f64 {
        self.most(band.across) * self.most(band.down) * negative_power_of_two(band.log2_gain)
    }
}

/// The places in a line of `length` samples that have odd coordinates, or even
/// ones, where the first is odd if `starts_odd`.
fn places(odd: bool, starts_odd: bool, length: usize) -> impl Iterator<Item = usize> {
    (usize::from(odd != starts_odd)..length).step_by(2)
}

/// Samples that the steps go over.
pub(super) trait Sample: Copy + Default {
    /// Transform [`LANES`] lines of two or more samples each, whose first
    /// coordinate is odd or not, unless one leaves the range.
    fn forward(filter: &Filter, lines: &mut [[Self; LANES]], starts_odd: bool) -> Option<()>;

    /// What the transform makes of the only sample of a line, at an odd
    /// coordinate (F.4.6 of Part 1, PDF page 150).
    fn alone(self) -> Option<Self>;
}

/// The two samples at `distance` from `place`, where the line goes on past its
/// ends mirrored about its first and last samples (Equation F-4 of Part 1, PDF
/// page 141).
fn sides<T: Copy>(lines: &[T], place: usize, distance: usize) -> (T, T) {
    let last = lines.len() - 1;
    let mirrored = |place: usize| {
        let place = place % (2 * last);
        place.min(2 * last - place)
    };
    let before = place
        .checked_sub(distance)
        .unwrap_or_else(|| mirrored(distance - place));
    let after = place + distance;
    let after = if after <= last {
        after
    } else {
        mirrored(after)
    };
    (lines[before], lines[after])
}

impl Sample for i32 {
    fn forward(filter: &Filter, lines: &mut [[Self; LANES]], starts_odd: bool) -> Option<()> {
        for lift in filter.lifts() {
            // A larger shift leaves the same of a sum of 64 bits.
            let shift = lift.exponent.min(63);
            for place in places(lift.odd, starts_odd, lines.len()) {
                let mut sums = [i64::from(lift.residue); LANES];
                for (distance, index) in Filter::terms(lift) {
                    let (before, after) = sides(lines, place, distance);
                    let coefficient = i64::from(filter.whole[index]);
                    for lane in 0..LANES {
                        let both = i64::from(before[lane]) + i64::from(after[lane]);
                        sums[lane] += coefficient * both;
                    }
                }
                let mut lost = 0;
                for (sample, sum) in lines[place].iter_mut().zip(sums) {
                    let change = sum >> shift;
                    let change = if lift.subtracts { -change } else { change };
                    let whole = i64::from(*sample) + change;
                    *sample = whole as Self;
                    lost |= whole ^ i64::from(*sample);
                }
                if lost != 0 {
                    return None;
                }
            }
        }
        Some(())
    }

    fn alone(self) -> Option<Self> {
        self.checked_mul(2)
    }
}

impl Sample for f64 {
    fn forward(filter: &Filter, lines: &mut [[Self; LANES]], starts_odd: bool) -> Option<()> {
        for lift in filter.lifts() {
            for place in places(lift.odd, starts_odd, lines.len()) {
                let mut own = lines[place];
                for (distance, index) in Filter::terms(lift) {
                    let (before, after) = sides(lines, place, distance);
                    let factor = filter.factors[index];
                    for lane in 0..LANES {
                        own[lane] += factor * (before[lane] + after[lane]);
                    }
                }
                lines[place] = own;
            }
        }
        for (odd, factor) in [(false, 1.0 / filter.scale), (true, filter.scale)] {
            for place in places(odd, starts_odd, lines.len()) {
                lines[place].iter_mut().for_each(|sample| *sample *= factor);
            }
        }
        Some(())
    }

    fn alone(self) -> Option<Self> {
        Some(self * 2.0)
    }
}

/// A mark that a sample matters, which becomes one that the coefficients it is
/// made of do. The decoder makes a sample that a step changes from its
/// neighbours too, and its last step is the first one here.
impl Sample for u8 {
    fn forward(filter: &Filter, lines: &mut [[Self; LANES]], starts_odd: bool) -> Option<()> {
        let last = lines.len() - 1;
        for lift in filter.lifts() {
            for place in places(lift.odd, starts_odd, lines.len()) {
                let own = lines[place];
                if own == [0; LANES] {
                    continue;
                }
                for (distance, _) in Filter::terms(lift) {
                    for side in [
                        (place as i64 - distance as i64).unsigned_abs() as usize,
                        place + distance,
                    ] {
                        let side = side % (2 * last);
                        for (mark, own) in lines[side.min(2 * last - side)].iter_mut().zip(own) {
                            *mark |= own;
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn alone(self) -> Option<Self> {
        Some(self)
    }
}

/// Working bytes of [`analyse`] for a tile-component whose longer side is
/// `longest`, whichever samples it takes.
pub(super) fn line_bytes(longest: u64) -> u64 {
    longest.saturating_mul((LANES * size_of::<f64>()) as u64)
}

/// Split the samples of a tile-component into the sub-bands of its `shape` in
/// place, the low-pass half of each split first.
pub(super) fn analyse<T: Sample>(
    plane: &mut [T],
    component: u16,
    geometry: &TileComponent<'_>,
    shape: &Shape<'_>,
    execution: &Execution<'_>,
) -> Result<()> {
    let rect = geometry.rect;
    if rect.is_empty() {
        return Ok(());
    }
    let mut lines = Vec::new();
    let longest = to_usize(rect.width().max(rect.height()))?;
    reserve(&mut lines, longest)?;
    lines.resize(longest, [T::default(); LANES]);
    let mut pass = Pass {
        plane,
        stride: to_usize(rect.width())?,
        lines,
        filter: &shape.filter,
        component,
        execution,
    };
    for level in 0..geometry.levels {
        let rect = geometry.resolution(geometry.levels - level);
        let whole = Area {
            across: Span {
                start: rect.x0,
                end: rect.x1,
                place: 0,
            },
            down: Span {
                start: rect.y0,
                end: rect.y1,
                place: 0,
            },
        };
        let splits = shape.level(level);
        let first = splits.first();
        pass.split(whole, first)?;
        for (part, high) in first.parts().iter().enumerate().skip(1) {
            let own = whole.part(first, *high);
            let split = splits.below(part, None);
            pass.split(own, split)?;
            for (inner, high) in split.parts().iter().enumerate() {
                pass.split(own.part(split, *high), splits.below(part, Some(inner)))?;
            }
        }
    }
    Ok(())
}

/// A band, or the part of a level that is to be split.
#[derive(Clone, Copy)]
struct Area {
    across: Span,
    down: Span,
}

impl Area {
    /// The part of a split that is high-pass across and down, or not.
    fn part(self, split: GeneralEncodeSplit, (x, y): (bool, bool)) -> Self {
        let (across, down) = split.halves();
        Self {
            across: if across {
                self.across.half(x)
            } else {
                self.across
            },
            down: if down { self.down.half(y) } else { self.down },
        }
    }
}

/// What the splits of one tile-component share.
struct Pass<'a, T> {
    plane: &'a mut [T],
    stride: usize,
    lines: Vec<[T; LANES]>,
    filter: &'a Filter,
    component: u16,
    execution: &'a Execution<'a>,
}

impl<T: Sample> Pass<'_, T> {
    /// Split an area: its columns and then its rows (Figure F.26, page 93), as
    /// far as each is divided.
    fn split(&mut self, area: Area, split: GeneralEncodeSplit) -> Result<()> {
        let (across, down) = split.halves();
        if down {
            self.lines(area.down, area.across, self.stride, 1)?;
        }
        if across {
            self.lines(area.across, area.down, 1, self.stride)?;
        }
        Ok(())
    }

    /// Transform the lines that run `along` one axis, `step` samples from each
    /// to the next, for every place of the `other` axis, whose places are
    /// `apart`.
    fn lines(&mut self, along: Span, other: Span, step: usize, apart: usize) -> Result<()> {
        let (length, count) = (to_usize(along.length())?, to_usize(other.length())?);
        let origin = to_usize(along.place)? * step + to_usize(other.place)? * apart;
        let starts_odd = along.start % 2 == 1;
        if length == 0 || (length == 1 && !starts_odd) {
            return Ok(());
        }
        // A coefficient does not fit its type.
        let component = self.component;
        let overflow = || GeneralEncodeError::MagnitudeOverflow { component };
        let lines = &mut self.lines[..length];
        // Where the high-pass half starts.
        let low = (length + usize::from(!starts_odd)) / 2;
        for first in (0..count).step_by(LANES) {
            self.execution.check()?;
            let lanes = LANES.min(count - first);
            let origin = origin + first * apart;
            for (place, line) in lines.iter_mut().enumerate() {
                for (lane, sample) in line[..lanes].iter_mut().enumerate() {
                    *sample = self.plane[origin + place * step + lane * apart];
                }
                line[lanes..].fill(T::default());
            }
            if length > 1 {
                T::forward(self.filter, lines, starts_odd).ok_or_else(overflow)?;
            } else {
                for sample in &mut lines[0] {
                    *sample = sample.alone().ok_or_else(overflow)?;
                }
            }
            for (place, line) in lines.iter().enumerate() {
                let coordinate = place + usize::from(starts_odd);
                let place = match coordinate % 2 {
                    0 => coordinate / 2 - usize::from(starts_odd),
                    _ => low + place / 2,
                };
                for (lane, sample) in line[..lanes].iter().enumerate() {
                    self.plane[origin + place * step + lane * apart] = *sample;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "wavelet/tests.rs"]
mod tests;
