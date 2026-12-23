//! The wavelet-based transform across the components of a collection
//! (J.3.2).
//!
//! The inputs of a collection are the one-dimensional sub-bands of a signal
//! whose samples are its outputs, output `j` at coordinate `j + Omcc`. The
//! synthesis here works in place: coefficient `k` of the low band of level `l`
//! lies at coordinate `2^l * k`, and that of its high band at `2^l * k +
//! 2^(l - 1)`, so a level lifts the coordinates that are multiples of
//! `2^(l - 1)`.

use alloc::vec::Vec;

use super::selection::Bits;
use super::{largest_magnitude, zeros};
use crate::Result;

/// The lifting steps and scaling of the 9-7 irreversible filter (ISO/IEC
/// 15444-1 Table F.4).
const ALPHA: f64 = -1.586_134_342_059_924;
const BETA: f64 = -0.052_980_118_572_961;
const GAMMA: f64 = 0.882_911_075_530_934;
const DELTA: f64 = 0.443_506_852_043_971;
const K: f64 = 1.230_174_104_914_001;

/// The rank of a position that no output needs.
const UNNEEDED: u8 = u8::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wavelet {
    pub(super) reversible: bool,
    levels: u8,
    origin: u32,
    /// For each input, the output position that its coefficient lies at.
    order: Vec<u16>,
}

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
    /// Add `factor` times the sum of the two neighbours to the positions of
    /// one parity.
    Lift {
        odd: bool,
        factor: f64,
    },
    /// The two steps of the 5-3 reversible filter.
    LowPass,
    HighPass,
}

/// One pass over the multiples of `spacing` from `first` to `last` times it.
#[derive(Debug, Clone, Copy)]
struct Pass {
    spacing: u64,
    first: u64,
    last: u64,
    action: Action,
}

impl Pass {
    /// The multiples that the pass changes.
    fn targets(&self) -> impl Iterator<Item = u64> + use<> {
        let (skip, step) = match self.action {
            Action::Halve => (0, 1),
            Action::LowPass => (self.first % 2, 2),
            Action::HighPass => (1 - self.first % 2, 2),
            Action::Scale { odd, .. } | Action::Lift { odd, .. } => {
                ((self.first + u64::from(odd)) % 2, 2)
            }
        };
        (self.first + skip..=self.last).step_by(step)
    }

    /// The neighbours of `target`, reflected at the ends of the signal.
    fn neighbours(&self, target: u64) -> Option<[u64; 2]> {
        if matches!(self.action, Action::Halve | Action::Scale { .. }) {
            return None;
        }
        Some([
            if target > self.first {
                target - 1
            } else {
                target + 1
            },
            if target < self.last {
                target + 1
            } else {
                target - 1
            },
        ])
    }
}

impl Wavelet {
    /// The transform of `components` coefficients over `levels`, whose
    /// outputs start at coordinate `origin`.
    pub(super) fn new(
        reversible: bool,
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
            reversible,
            levels,
            origin,
            order,
        })
    }

    /// The output position that the coefficient of input `input` lies at.
    pub(super) fn position(&self, input: usize) -> usize {
        usize::from(self.order[input])
    }

    /// The passes of the inverse transform, from the last level to the first.
    fn passes(&self) -> impl DoubleEndedIterator<Item = Pass> {
        const REVERSIBLE: &[Action] = &[Action::LowPass, Action::HighPass];
        const IRREVERSIBLE: &[Action] = &[
            Action::Scale {
                odd: false,
                factor: K,
            },
            Action::Scale {
                odd: true,
                factor: 1.0 / K,
            },
            Action::Lift {
                odd: false,
                factor: -DELTA,
            },
            Action::Lift {
                odd: true,
                factor: -GAMMA,
            },
            Action::Lift {
                odd: false,
                factor: -BETA,
            },
            Action::Lift {
                odd: true,
                factor: -ALPHA,
            },
        ];
        let start = u64::from(self.origin);
        let end = start + self.order.len() as u64;
        let filter = if self.reversible {
            REVERSIBLE
        } else {
            IRREVERSIBLE
        };
        (0..self.levels).rev().flat_map(move |level| {
            let spacing = 1_u64 << level;
            let first = start.div_ceil(spacing);
            let past = end.div_ceil(spacing);
            let actions = match past - first {
                0 => &[],
                1 if first % 2 == 0 => &[],
                1 => &[Action::Halve][..],
                _ => filter,
            };
            actions.iter().map(move |action| Pass {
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

    /// Extend `needed`, the outputs wanted from the transform, by the
    /// positions whose coefficients they depend on. Return the rank of every
    /// position, which tells [`Self::apply`] the passes that need it, and the
    /// operations that those passes cost.
    pub(super) fn select(&self, needed: &mut Bits) -> Result<(Vec<u8>, u64)> {
        let mut ranks = zeros::<u8>(self.order.len())?;
        for (position, rank) in ranks.iter_mut().enumerate() {
            *rank = if needed.contains(position) {
                0
            } else {
                UNNEEDED
            };
        }
        let mut cost = 0;
        // At most six passes in each of 32 levels, so a rank fits.
        for (after, pass) in (1..).zip(self.passes().rev()) {
            for target in pass.targets() {
                if ranks[self.at(&pass, target)] == UNNEEDED {
                    continue;
                }
                cost += 1;
                for neighbour in pass.neighbours(target).into_iter().flatten() {
                    cost += 1;
                    let position = self.at(&pass, neighbour);
                    if ranks[position] == UNNEEDED {
                        ranks[position] = after;
                        needed.insert(position);
                    }
                }
            }
        }
        Ok((ranks, cost))
    }

    /// The passes and the targets of each that `ranks` leaves.
    fn selected<'a>(
        &'a self,
        ranks: &'a [u8],
    ) -> impl Iterator<Item = (Action, usize, Option<[usize; 2]>)> + 'a {
        let count = self.passes().count();
        self.passes().enumerate().flat_map(move |(index, pass)| {
            // The passes that follow this one.
            let after = count - 1 - index;
            pass.targets()
                .map(move |target| (target, self.at(&pass, target)))
                .filter(move |(_, position)| usize::from(ranks[*position]) <= after)
                .map(move |(target, position)| {
                    let neighbours = pass
                        .neighbours(target)
                        .map(|both| both.map(|neighbour| self.at(&pass, neighbour)));
                    (pass.action, position, neighbours)
                })
        })
    }

    /// The inverse 9-7 transform of `run` samples in rows of `stride`.
    pub(super) fn apply_real(&self, ranks: &[u8], rows: &mut [f64], stride: usize, run: usize) {
        for (action, target, neighbours) in self.selected(ranks) {
            match (action, neighbours) {
                (Action::Lift { factor, .. }, Some(neighbours)) => {
                    let (row, left, right) = around(rows, stride, run, target, neighbours);
                    for ((sample, left), right) in row.iter_mut().zip(left).zip(right) {
                        *sample += factor * (left + right);
                    }
                }
                (action, _) => {
                    let factor = match action {
                        Action::Scale { factor, .. } => factor,
                        _ => 0.5,
                    };
                    for sample in &mut rows[target * stride..][..run] {
                        *sample *= factor;
                    }
                }
            }
        }
    }

    /// The inverse 5-3 transform of `run` samples in rows of `stride`, whose
    /// magnitudes [`largest_magnitude`] admits.
    pub(super) fn apply_integer(
        &self,
        ranks: &[u8],
        rows: &mut [i64],
        stride: usize,
        run: usize,
    ) -> Result<()> {
        for (action, target, neighbours) in self.selected(ranks) {
            let Some(neighbours) = neighbours else {
                for sample in &mut rows[target * stride..][..run] {
                    *sample >>= 1;
                }
                continue;
            };
            let (row, left, right) = around(rows, stride, run, target, neighbours);
            let samples = row.iter_mut().zip(left).zip(right);
            if action == Action::LowPass {
                for ((sample, left), right) in samples {
                    *sample -= (left + right + 2) >> 2;
                }
            } else {
                for ((sample, left), right) in samples {
                    *sample += (left + right) >> 1;
                }
            }
            largest_magnitude(row)?;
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
