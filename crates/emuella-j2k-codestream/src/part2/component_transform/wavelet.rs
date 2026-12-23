//! The wavelet-based transform across the components of a collection
//! (J.3.2).
//!
//! The inputs of a collection are the one-dimensional sub-bands of a signal
//! whose samples are its outputs, output `j` at coordinate `j + Omcc`. The
//! synthesis here works in place: coefficient `k` of the low band of level `l`
//! lies at coordinate `2^l * k`, and that of its high band at `2^l * k +
//! 2^(l - 1)`, so a level lifts the coordinates that are multiples of
//! `2^(l - 1)`.

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use super::selection::Bits;
use super::{largest_magnitude, reversible_overflow, zeros};
use crate::Result;
use crate::part2::kernel::{Kernel, Lift, RoundedStep, Steps, reflect};

/// The lifting steps and scaling of the 9-7 irreversible filter (ISO/IEC
/// 15444-1 Table F.4).
const ALPHA: f64 = -1.586_134_342_059_924;
const BETA: f64 = -0.052_980_118_572_961;
const GAMMA: f64 = 0.882_911_075_530_934;
const DELTA: f64 = 0.443_506_852_043_971;
const K: f64 = 1.230_174_104_914_001;

/// The rank of a position that no output needs.
const UNNEEDED: u16 = u16::MAX;
/// Samples whose sums a reversible step of a kernel forms together.
const BLOCK: usize = 64;

/// The passes that one level of synthesis takes for two or more samples.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Filter {
    pub(super) reversible: bool,
    actions: Vec<Action>,
    /// The steps that [`Action::Round`] applies.
    steps: Vec<RoundedStep>,
}

/// Every number of a filter is finite, so equality is total.
impl Eq for Filter {}

impl Filter {
    /// A filter of Part 1: 5-3 when `reversible`, and otherwise 9-7.
    pub(super) fn part1(reversible: bool) -> Self {
        let actions = if reversible {
            vec![Action::LowPass, Action::HighPass]
        } else {
            let steps = [(false, DELTA), (true, GAMMA), (false, BETA), (true, ALPHA)];
            let lifts = steps.map(|(odd, factor)| Lift {
                odd,
                distance: 1,
                factor,
            });
            scaled(K, &lifts)
        };
        Self {
            reversible,
            actions,
            steps: Vec::new(),
        }
    }

    /// A kernel that ATK defines.
    pub(super) fn new(kernel: &Kernel) -> Self {
        let (actions, steps) = match kernel.steps() {
            Steps::Irreversible { scale, lifts } => (scaled(*scale, lifts), Vec::new()),
            Steps::Reversible(steps) => {
                let actions = steps.iter().enumerate().map(|(index, step)| Action::Round {
                    odd: step.odd,
                    step: index,
                    terms: step.coefficients.len(),
                });
                (actions.collect(), steps.clone())
            }
        };
        Self {
            reversible: kernel.is_reversible(),
            actions,
            steps,
        }
    }
}

/// Scaling by `scale` and then `lifts`.
fn scaled(scale: f64, lifts: &[Lift]) -> Vec<Action> {
    let factors = [(false, scale), (true, 1.0 / scale)];
    factors
        .into_iter()
        .map(|(odd, factor)| Action::Scale { odd, factor })
        .chain(lifts.iter().map(|lift| Action::Lift {
            odd: lift.odd,
            factor: -lift.factor,
            distance: lift.distance,
        }))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wavelet {
    filter: Arc<Filter>,
    levels: u8,
    origin: u32,
    /// For each input, the output position that its coefficient lies at.
    order: Vec<u16>,
}

/// The parts of a transform that some outputs need.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Ranks {
    /// For each position, how many passes follow the last one whose result
    /// there is needed.
    ranks: Vec<u16>,
    /// For each level, the first and the last position that its passes need.
    spans: Vec<Span>,
}

/// The positions between two, both included.
type Span = (usize, usize);

/// What a pass does to the positions that it changes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    /// Halve the one sample of a level that lies at an odd coordinate
    /// (ISO/IEC 15444-1 F.3.6).
    Halve,
    /// Scale the positions of one parity.
    Scale {
        odd: bool,
        factor: f64,
    },
    /// Add `factor` times the sum of the two positions `distance` away to the
    /// positions of one parity.
    Lift {
        odd: bool,
        factor: f64,
        distance: usize,
    },
    /// The two steps of the 5-3 reversible filter.
    LowPass,
    HighPass,
    /// One of the steps of [`Filter::steps`], with its count of coefficients.
    Round {
        odd: bool,
        step: usize,
        terms: usize,
    },
}

/// One pass over the multiples of `spacing` from `first` to `last` times it.
#[derive(Debug, Clone, Copy)]
struct Pass {
    level: u8,
    spacing: u64,
    first: u64,
    last: u64,
    action: Action,
}

impl Pass {
    /// The multiples that the pass changes, among those from `from` to `to`.
    fn targets(&self, from: u64, to: u64) -> impl Iterator<Item = u64> + use<> {
        let (parity, step) = match self.action {
            Action::Halve => (self.first % 2, 1),
            Action::LowPass => (0, 2),
            Action::HighPass => (1, 2),
            Action::Scale { odd, .. } | Action::Lift { odd, .. } | Action::Round { odd, .. } => {
                (u64::from(odd), 2)
            }
        };
        let start = from.max(self.first);
        (start + (start + parity) % 2..=to.min(self.last)).step_by(step)
    }

    /// The distances to the pairs of neighbours that the pass reads.
    fn distances(&self) -> impl Iterator<Item = usize> + use<> {
        let (first, count) = match self.action {
            Action::Halve | Action::Scale { .. } => (0, 0),
            Action::LowPass | Action::HighPass => (1, 1),
            Action::Lift { distance, .. } => (distance, 1),
            Action::Round { terms, .. } => (1, terms),
        };
        (0..count).map(move |index| first + 2 * index)
    }

    /// The neighbours of `target` at `distance`, reflected at the ends of the
    /// signal.
    fn neighbours(&self, target: u64, distance: usize) -> [u64; 2] {
        let length = (self.last - self.first + 1) as usize;
        let at = (target - self.first) as i64;
        let distance = distance as i64;
        [at - distance, at + distance].map(|index| {
            let inside = usize::try_from(index).ok().filter(|index| *index < length);
            self.first + inside.unwrap_or_else(|| reflect(index, length)) as u64
        })
    }
}

impl Wavelet {
    /// The transform of `components` coefficients over `levels`, whose
    /// outputs start at coordinate `origin`.
    pub(super) fn new(
        filter: Arc<Filter>,
        levels: u8,
        origin: u32,
        components: usize,
    ) -> Result<Self> {
        let mut order = zeros::<u16>(components)?;
        let start = u64::from(origin);
        let end = start + components as u64;
        let mut next = 0;
        // The low band of the last level, then the high bands down to the
        // first (Equation J-20).
        let bands = core::iter::once((0, 1_u64 << levels)).chain(
            (1..=levels)
                .rev()
                .map(|level| (1_u64 << (level - 1), 1_u64 << level)),
        );
        for (offset, spacing) in bands {
            // The coefficients of the band whose coordinates lie in the signal.
            let index = |edge: u64| edge.saturating_sub(offset).div_ceil(spacing);
            for coefficient in index(start)..index(end) {
                order[next] = (coefficient * spacing + offset - start) as u16;
                next += 1;
            }
        }
        Ok(Self {
            filter,
            levels,
            origin,
            order,
        })
    }

    pub(super) fn reversible(&self) -> bool {
        self.filter.reversible
    }

    /// The output position that the coefficient of input `input` lies at.
    pub(super) fn position(&self, input: usize) -> usize {
        usize::from(self.order[input])
    }

    /// The passes of the inverse transform, from the last level to the first.
    fn passes(&self) -> impl DoubleEndedIterator<Item = Pass> {
        let start = u64::from(self.origin);
        let end = start + self.order.len() as u64;
        (0..self.levels).rev().flat_map(move |level| {
            let spacing = 1_u64 << level;
            let first = start.div_ceil(spacing);
            let past = end.div_ceil(spacing);
            let actions = match past - first {
                0 => &[],
                1 if first % 2 == 0 => &[],
                1 => &[Action::Halve][..],
                _ => &self.filter.actions,
            };
            actions.iter().map(move |action| Pass {
                level,
                spacing,
                first,
                last: past.saturating_sub(1),
                action: *action,
            })
        })
    }

    fn at(&self, pass: &Pass, multiple: u64) -> usize {
        (multiple * pass.spacing - u64::from(self.origin)) as usize
    }

    /// The multiples of the spacing of `pass` that lie in `span`.
    fn within(&self, pass: &Pass, (lowest, highest): Span) -> (u64, u64) {
        let origin = u64::from(self.origin);
        (
            (origin + lowest as u64).div_ceil(pass.spacing),
            (origin + highest as u64) / pass.spacing,
        )
    }

    /// Extend `needed`, the outputs wanted from the transform, by the
    /// positions whose coefficients they depend on. Return what tells
    /// [`Self::apply_real`] and [`Self::apply_integer`] the passes that each
    /// position needs, and the operations that those passes cost.
    pub(super) fn select(&self, needed: &mut Bits) -> Result<(Ranks, u64)> {
        let count = self.order.len();
        let mut ranks = zeros::<u16>(count)?;
        let mut wanted = None;
        for (position, rank) in ranks.iter_mut().enumerate() {
            if needed.contains(position) {
                let (first, _) = *wanted.get_or_insert((position, position));
                wanted = Some((first, position));
            } else {
                *rank = UNNEEDED;
            }
        }
        let mut spans = vec![(0, 0); usize::from(self.levels)];
        let mut cost = 0;
        // Without an output there is no position to start from.
        let passes = self.passes().rev().take_while(|_| wanted.is_some());
        let mut span = wanted.unwrap_or_default();
        // At most 66 passes in each of 32 levels, so a rank fits.
        for (after, pass) in (1..).zip(passes) {
            let (from, to) = self.within(&pass, span);
            for target in pass.targets(from, to) {
                if ranks[self.at(&pass, target)] == UNNEEDED {
                    continue;
                }
                cost += 1;
                for distance in pass.distances() {
                    for neighbour in pass.neighbours(target, distance) {
                        cost += 1;
                        let position = self.at(&pass, neighbour);
                        if ranks[position] == UNNEEDED {
                            ranks[position] = after;
                            needed.insert(position);
                            span = (span.0.min(position), span.1.max(position));
                        }
                    }
                }
            }
            spans[usize::from(pass.level)] = span;
        }
        Ok((Ranks { ranks, spans }, cost))
    }

    /// The passes and the targets of each that `ranks` leaves.
    fn selected<'a>(&'a self, ranks: &'a Ranks) -> impl Iterator<Item = (Pass, u64)> + 'a {
        let count = self.passes().count();
        self.passes().enumerate().flat_map(move |(index, pass)| {
            // The passes that follow this one.
            let after = count - 1 - index;
            let (from, to) = self.within(&pass, ranks.spans[usize::from(pass.level)]);
            pass.targets(from, to)
                .filter(move |target| usize::from(ranks.ranks[self.at(&pass, *target)]) <= after)
                .map(move |target| (pass, target))
        })
    }

    /// The inverse transform of `run` samples in rows of `stride` with an
    /// irreversible filter.
    pub(super) fn apply_real(&self, ranks: &Ranks, rows: &mut [f64], stride: usize, run: usize) {
        for (pass, target) in self.selected(ranks) {
            let position = self.at(&pass, target);
            let factor = match pass.action {
                Action::Lift {
                    factor, distance, ..
                } => {
                    let neighbours = pass
                        .neighbours(target, distance)
                        .map(|neighbour| self.at(&pass, neighbour));
                    let (row, left, right) = around(rows, stride, run, position, neighbours);
                    for ((sample, left), right) in row.iter_mut().zip(left).zip(right) {
                        *sample += factor * (left + right);
                    }
                    continue;
                }
                Action::Scale { factor, .. } => factor,
                _ => 0.5,
            };
            for sample in &mut rows[position * stride..][..run] {
                *sample *= factor;
            }
        }
    }

    /// The inverse transform of `run` samples in rows of `stride`, whose
    /// magnitudes [`largest_magnitude`] admits, with a reversible filter.
    pub(super) fn apply_integer(
        &self,
        ranks: &Ranks,
        rows: &mut [i64],
        stride: usize,
        run: usize,
    ) -> Result<()> {
        for (pass, target) in self.selected(ranks) {
            let position = self.at(&pass, target);
            let neighbours = |distance| {
                pass.neighbours(target, distance)
                    .map(|neighbour| self.at(&pass, neighbour))
            };
            match pass.action {
                Action::Round { step, .. } => {
                    let step = &self.filter.steps[step];
                    for start in (0..run).step_by(BLOCK) {
                        let block = BLOCK.min(run - start);
                        let row = |position: usize| position * stride + start;
                        // The coefficients sum to less than 2^30 and the
                        // samples are at most 2^61, so nothing overflows.
                        let mut sums = [i128::from(step.residue); BLOCK];
                        for (coefficient, distance) in
                            step.coefficients.iter().zip(pass.distances())
                        {
                            let [left, right] =
                                neighbours(distance).map(|at| &rows[row(at)..][..block]);
                            for ((sum, left), right) in sums.iter_mut().zip(left).zip(right) {
                                *sum += i128::from(*coefficient) * i128::from(left + right);
                            }
                        }
                        for (sample, sum) in rows[row(position)..][..block].iter_mut().zip(sums) {
                            *sample = i64::try_from(i128::from(*sample) - (sum >> step.shift))
                                .map_err(|_| reversible_overflow())?;
                        }
                    }
                }
                Action::LowPass | Action::HighPass => {
                    let (row, left, right) = around(rows, stride, run, position, neighbours(1));
                    let samples = row.iter_mut().zip(left).zip(right);
                    if pass.action == Action::LowPass {
                        for ((sample, left), right) in samples {
                            *sample -= (left + right + 2) >> 2;
                        }
                    } else {
                        for ((sample, left), right) in samples {
                            *sample += (left + right) >> 1;
                        }
                    }
                }
                _ => {
                    for sample in &mut rows[position * stride..][..run] {
                        *sample >>= 1;
                    }
                    continue;
                }
            }
            largest_magnitude(&rows[position * stride..][..run])?;
        }
        Ok(())
    }
}

/// The samples of row `target`, and those of its two neighbours, neither of
/// which is that row.
fn around<T>(
    rows: &mut [T],
    stride: usize,
    run: usize,
    target: usize,
    neighbours: [usize; 2],
) -> (&mut [T], &[T], &[T]) {
    let (before, rest) = rows.split_at_mut(target * stride);
    let (row, after) = rest.split_at_mut(stride);
    let (before, after) = (&*before, &*after);
    let [left, right] = neighbours.map(|neighbour| {
        if neighbour < target {
            &before[neighbour * stride..][..run]
        } else {
            &after[(neighbour - target - 1) * stride..][..run]
        }
    });
    (&mut row[..run], left, right)
}
