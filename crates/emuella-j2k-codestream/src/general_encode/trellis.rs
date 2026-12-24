//! Trellis coded quantisation of one code-block (ISO/IEC 15444-2:2021 Annex D).
//!
//! The quantiser goes through the coefficients in the scan of Part 1 D.1 from
//! state 0 (D.2, PDF page 58). A state codes with one of two union quantisers,
//! whose values lie half a signalled step apart where both are counted and a
//! whole one within either, and the parity of the index leads to the next
//! state. Of all ways through the states, the one is taken whose values are
//! nearest to the coefficients in the squared sense (D.3, PDF pages 59 and 60,
//! informative), found by keeping the best way into each state.
//!
//! All lengths here are in half signalled steps, the step of the union
//! quantisers. `docs/part2-encoding.md` has the readings chosen.

use alloc::vec::Vec;

use super::{Result, reserve};
use crate::part2::trellis::{approximate, offset_eighths};

/// States of the trellis.
const STATES: usize = 8;
/// Fractions of half a step in which errors are counted, and the squares of
/// them, as a power of two, in the square of half a step.
const FRACTIONS: i64 = 1 << 8;
pub(super) const SQUARE_BITS: i32 = 16;

/// One code-block to quantise.
#[derive(Clone, Copy)]
pub(super) struct Coefficients<'a> {
    /// The coefficients from the block's first one on.
    pub(super) values: &'a [f64],
    /// One byte for each of those, one where a region of interest is made of
    /// it, if there is a region.
    pub(super) marks: Option<&'a [u8]>,
    pub(super) stride: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    /// The step size that is signalled.
    pub(super) step: f64,
    /// Magnitude bit-planes of the sub-band, less those that a region adds.
    pub(super) bitplanes: u8,
    /// How far the marked coefficients are scaled up.
    pub(super) region_shift: u8,
    /// Whether errors will be asked for.
    pub(super) measured: bool,
}

/// A quantised code-block, whose storage is used again.
#[derive(Default)]
pub(super) struct Block {
    /// What is coded, row by row without gaps.
    indices: Vec<i32>,
    /// The better of the two ways into each state, a bit each, by coefficient
    /// in the order of the scan.
    ways: Vec<u8>,
    /// The coefficients in [`FRACTIONS`], if errors will be asked for.
    originals: Vec<i64>,
    /// The squared error that is left when every coding pass is decoded.
    complete: u128,
    region_shift: u8,
}

/// The values of the first union quantiser, A0, nearest to `value` among those
/// of an even index and among those of an odd one, whose number, halved, is at
/// most `most` (Figure D.2 and Table D.2, PDF pages 58 and 60).
///
/// The index `q` is `2q - 1` and `-q` is `-2q`. The second quantiser is the
/// mirror image of this.
fn nearest(value: f64, most: u32) -> [f64; 2] {
    // The cast truncates what is not negative, and takes the rest for zero.
    let round = |length: f64| f64::from(((length * 0.25 + 0.5) as u32).min(most));
    let even = if value >= 1.5 && most > 0 {
        4.0 * round(value + 1.0) - 1.0
    } else if value >= 0.0 {
        0.0
    } else {
        -4.0 * round(-value)
    };
    let odd = if value >= -0.5 {
        4.0 * round(value - 1.0) + 1.0
    } else {
        -4.0 * round(-value - 2.0) - 2.0
    };
    [even, odd]
}

/// The same of the second union quantiser, A1, if asked for.
fn nearest_of(second: bool, value: f64, most: u32) -> [f64; 2] {
    if second {
        nearest(-value, most).map(|value| -value)
    } else {
        nearest(value, most)
    }
}

/// The parity of the index that leads from the state `2 * (to % 4)` to `to`.
/// That from the state above it, the only other with a way there, is not the
/// same (Table D.1, PDF page 59).
const fn parity(to: usize) -> usize {
    (to >> 2) ^ (to >> 1 & 1)
}

/// Whether the ways into a state code with the second union quantiser.
const fn is_second(to: usize) -> bool {
    to & 1 != 0
}

impl Block {
    /// Quantise `block` in the place of the last one. Returns whether its
    /// coefficients fit their bit-planes, by the quantiser of Part 1.
    ///
    /// The trellis may go for an index one or two above that of Part 1. Where
    /// the bit-planes have no such index, the largest that they have serves.
    pub(super) fn quantise(&mut self, block: &Coefficients<'_>) -> Result<bool> {
        let Coefficients { width, height, .. } = *block;
        let count = width * height;
        self.indices.clear();
        reserve(&mut self.indices, count)?;
        self.indices.resize(count, 0);
        self.ways.clear();
        reserve(&mut self.ways, count)?;
        self.originals.clear();
        if block.measured {
            reserve(&mut self.originals, count)?;
            self.originals.resize(count, 0);
        }
        self.complete = 0;
        self.region_shift = block.region_shift;

        let half = block.step * 0.5;
        // Twice the number of indices of either sign, zero counted.
        let end = (2_u64 << block.bitplanes) as f64;
        // Of `2^n` magnitudes, half are even and half odd.
        let most = (1_u32 << (block.bitplanes - 1)) - 1;
        let mut costs = [f64::INFINITY; STATES];
        costs[0] = 0.0;
        for stripe in (0..height).step_by(4) {
            for column in 0..width {
                for row in stripe..height.min(stripe + 4) {
                    let value = block.values[row * block.stride + column] / half;
                    if value.abs() >= end {
                        return Ok(false);
                    }
                    let errors = [false, true].map(|second| {
                        nearest_of(second, value, most).map(|near| (value - near) * (value - near))
                    });
                    let mut ways = 0;
                    let mut next = [0.0; STATES];
                    for (to, next) in next.iter_mut().enumerate() {
                        let from = 2 * (to % 4);
                        let errors = &errors[to & 1];
                        let lower = costs[from] + errors[parity(to)];
                        let upper = costs[from + 1] + errors[parity(to) ^ 1];
                        let is_upper = upper < lower;
                        ways |= u8::from(is_upper) << to;
                        *next = if is_upper { upper } else { lower };
                    }
                    costs = next;
                    self.ways.push(ways);
                }
            }
        }

        // Back along the way to the best last state, the first of equals.
        let mut state = 0;
        for (other, cost) in costs.iter().enumerate() {
            if *cost < costs[state] {
                state = other;
            }
        }
        let mut ways = self.ways.iter().rev();
        for stripe in (0..height).step_by(4).rev() {
            for column in (0..width).rev() {
                for row in (stripe..height.min(stripe + 4)).rev() {
                    let upper = usize::from(ways.next().is_some_and(|ways| ways >> state & 1 != 0));
                    let place = row * block.stride + column;
                    let value = block.values[place] / half;
                    let second = is_second(state);
                    let near = nearest_of(second, value, most)[parity(state) ^ upper] as i64;
                    state = 2 * (state % 4) + upper;

                    let own = row * width + column;
                    if block.measured {
                        let original = value * FRACTIONS as f64;
                        let original = (original + 0.5_f64.copysign(original)) as i64;
                        self.originals[own] = original;
                        // As the full reconstruction has it (D.4.1, PDF page
                        // 61). A value is less than 2^32.
                        let eighths = match i32::try_from(near).ok().and_then(offset_eighths) {
                            Some(eighths) => eighths.into(),
                            None => 8 * near,
                        };
                        self.complete += squared(original - eighths * (FRACTIONS / 8));
                    }
                    // Values of an index and the one next to it, of the same
                    // sign, are a whole step apart. The smallest indices of the
                    // second quantiser swap their signs (Table D.2).
                    let index = near.unsigned_abs().div_ceil(2) as i32;
                    let is_negative = (near < 0) != (second && index == 1);
                    let index = if is_negative { -index } else { index };
                    let is_marked = block.marks.is_some_and(|marks| marks[place] != 0);
                    let shift = if is_marked { block.region_shift } else { 0 };
                    // An index fits the bit-planes, and those of the region too.
                    self.indices[own] = index << shift;
                }
            }
        }
        Ok(true)
    }

    /// The indices, scaled up where a region is made of them.
    pub(super) fn indices(&self) -> &[i32] {
        &self.indices
    }

    /// The squared error of all coefficients once every coding pass is decoded,
    /// in squares of [`FRACTIONS`]. Rounding a coefficient to those moves an
    /// error by less than one of them.
    pub(super) fn complete_error(&self) -> u128 {
        self.complete
    }

    /// The same of the coefficient at `place` when its index is known down to
    /// bit-plane `plane` of what is coded, or not at all, and the code-block
    /// lacks coding passes. That is the approximate reconstruction of D.4.2 (PDF
    /// pages 62 and 63).
    pub(super) fn squared_error(&self, place: usize, plane: Option<u32>) -> u128 {
        let known = match plane {
            None => 0,
            Some(plane) => {
                let index = self.indices[place];
                let (shift, magnitude) = (self.region_shift.into(), index.unsigned_abs());
                // The region is above all that is not.
                let (magnitude, plane) = match magnitude >> shift {
                    0 => (magnitude, plane),
                    scaled => (scaled, plane.saturating_sub(shift)),
                };
                match magnitude >> plane {
                    0 => 0,
                    // As a Tier-1 decoder gives it: in half steps, in the
                    // middle of what is not known.
                    known => {
                        let middle = (known << (plane + 1) | 1 << plane) as i32;
                        approximate(if index < 0 { -middle } else { middle })
                    }
                }
            }
        };
        squared(self.originals[place] - i64::from(known) * FRACTIONS)
    }
}

fn squared(error: i64) -> u128 {
    let error = u128::from(error.unsigned_abs());
    error * error
}

#[cfg(test)]
mod tests;
