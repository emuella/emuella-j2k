//! The inverse of visual masking (ISO/IEC 15444-2 Annex E) between the
//! dequantisation and the synthesis of a tile-component.
//!
//! Beside the dequantised coefficients the stage takes a second plane, of the
//! magnitudes of Equation E-5 divided by the gain of their sub-band, which
//! depend on the step and bit-planes of each precinct. It replaces them, in
//! the raster order in which it replaces the coefficients, by the terms that
//! later coefficients sum over their neighbourhood.

use super::{IrreversibleSample, Stop};
use crate::part2::Part2VisualMasking;
use crate::part2::quantiser::Quantiser;
use crate::part2::segments::VMS;
use crate::part2::trellis;
use crate::part2::visual_masking::Expansion;
use crate::{
    CodestreamError, CodingStyleMarker, ComponentParameters, Part1PrecinctTopology, Result, invalid,
};
use alloc::vec::Vec;

/// A tile-component to expand.
pub(super) struct Run<'a, T> {
    pub(super) plane: &'a mut [T],
    /// The magnitudes of Equation E-5, divided by the gain of the sub-band.
    pub(super) masked: &'a mut [T],
    pub(super) stride: usize,
    /// The highest resolution level that the planes hold.
    pub(super) retained: u8,
    /// Checked before each row.
    pub(super) stop: &'a Stop<'a>,
}

/// The whole steps in the magnitude that `quantiser` gives `coefficient`,
/// which is in half steps. A trellis coded one is an index that
/// [`trellis::reconstruct`] has replaced when its last bit-plane is decoded,
/// as `complete` tells.
pub(super) fn whole_steps(quantiser: Quantiser, complete: bool, coefficient: i32) -> u32 {
    let magnitude = coefficient.unsigned_abs();
    match quantiser {
        Quantiser::Scalar(0) => magnitude / 2,
        Quantiser::Scalar(_) if magnitude == 0 => 0,
        // The adjustment counts parts of 2^15 of a step.
        Quantiser::Scalar(deadzone) => {
            let parts = (u64::from(magnitude) << 14).saturating_add_signed(-i64::from(deadzone));
            (parts >> 15) as u32
        }
        Quantiser::Trellis if complete => match trellis::offset_eighths(coefficient) {
            Some(eighths) => eighths.unsigned_abs() / 16,
            None => magnitude / 2,
        },
        Quantiser::Trellis => trellis::approximate(coefficient).unsigned_abs() / 2,
    }
}

/// Expand the coefficients of the masked sub-bands.
pub(super) fn expand<T: IrreversibleSample>(
    run: Run<'_, T>,
    masking: Part2VisualMasking,
    component: &ComponentParameters,
    topology: &Part1PrecinctTopology,
    style: CodingStyleMarker,
) -> Result<()> {
    let narrow = |value: u64| usize::try_from(value).map_err(|_| CodestreamError::SizeOverflow);
    let expansion = Expansion::new(masking, component.bits_per_sample);
    let mut walk = Walk {
        run,
        expansion,
        reach: usize::from(masking.window_width),
        columns: Vec::new(),
    };
    for resolution in masking.minimum_level..=walk.run.retained {
        for band in topology.subbands(resolution)? {
            let (width, height) = if masking.respect_block_boundaries {
                band.code_block_dimensions(style)?
            } else {
                (u64::MAX, u64::MAX)
            };
            let gain = f64::from(1_u32 << band.log2_gain().min(31));
            let bounds = band.bounds;
            // Code-blocks lie on multiples of their sides in the sub-band's
            // own coordinates (ISO/IEC 15444-1 B.7).
            let mut y0 = bounds.y0;
            while y0 < bounds.y1 {
                let y1 = (y0 / height + 1).saturating_mul(height).min(bounds.y1);
                let mut x0 = bounds.x0;
                while x0 < bounds.x1 {
                    let x1 = (x0 / width + 1).saturating_mul(width).min(bounds.x1);
                    walk.area(
                        (
                            narrow(u64::from(band.layout_x) + (x0 - bounds.x0))?,
                            narrow(u64::from(band.layout_y) + (y0 - bounds.y0))?,
                        ),
                        (narrow(x1 - x0)?, narrow(y1 - y0)?),
                        gain,
                    )?;
                    x0 = x1;
                }
                y0 = y1;
            }
        }
    }
    Ok(())
}

struct Walk<'a, T> {
    run: Run<'a, T>,
    expansion: Expansion,
    /// `win_width`.
    reach: usize,
    /// The sums of the terms above the current row, one for each column.
    columns: Vec<f64>,
}

impl<T: IrreversibleSample> Walk<'_, T> {
    /// Expand the coefficients of an area that no neighbourhood leaves.
    fn area(&mut self, origin: (usize, usize), size: (usize, usize), gain: f64) -> Result<()> {
        let (width, height) = size;
        let (stride, reach) = (self.run.stride, self.reach);
        let start = |row: usize| {
            origin
                .1
                .checked_add(row)
                .and_then(|row| row.checked_mul(stride))
                .and_then(|start| start.checked_add(origin.0))
                .ok_or(CodestreamError::SizeOverflow)
        };
        // What an undecoded or zero coefficient adds to a sum.
        let of_zero = self.expansion.term(0.0, 1.0);
        for row in 0..height {
            self.run.stop.check()?;
            let at = start(row)?;
            let plane = self
                .run
                .plane
                .get_mut(at..)
                .and_then(|rest| rest.get_mut(..width))
                .ok_or(CodestreamError::SizeOverflow)?;
            let above = row.min(reach);
            // The terms of the rows above, and the masked magnitudes of this.
            let (terms, masked) = self
                .run
                .masked
                .split_at_mut_checked(at)
                .ok_or(CodestreamError::SizeOverflow)?;
            let masked = masked
                .get_mut(..width)
                .ok_or(CodestreamError::SizeOverflow)?;
            // A zero coefficient stays zero whatever surrounds it.
            if plane.iter().all(|value| (*value).into() == 0.0) {
                masked.fill(T::of(of_zero));
                continue;
            }
            self.columns.clear();
            self.columns.resize(width, 0.0);
            for distance in 1..=above {
                let at = start(row - distance)?;
                let terms = terms
                    .get(at..)
                    .and_then(|rest| rest.get(..width))
                    .ok_or(CodestreamError::SizeOverflow)?;
                for (sum, term) in self.columns.iter_mut().zip(terms) {
                    *sum += (*term).into();
                }
            }
            for column in 0..width {
                let value: f64 = plane[column].into();
                if value == 0.0 {
                    masked[column] = T::of(of_zero);
                    continue;
                }
                let left = column.saturating_sub(reach);
                let right = width.min(column + reach + 1);
                let count = above * (right - left) + (column - left);
                let sum = self.columns[left..right].iter().sum::<f64>()
                    + masked[left..column]
                        .iter()
                        .map(|term| (*term).into())
                        .sum::<f64>();
                let factor = self.expansion.factor(sum, count);
                let magnitude = self.expansion.magnitude(value.abs() / gain, factor) * gain;
                let expanded = T::of(if value < 0.0 { -magnitude } else { magnitude });
                let term = T::of(self.expansion.term(masked[column].into(), factor));
                if !T::is_finite(&expanded) || !T::is_finite(&term) {
                    return Err(invalid(
                        None,
                        Some(VMS),
                        "the inverse of visual masking produced a non-finite coefficient",
                    ));
                }
                plane[column] = expanded;
                masked[column] = term;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use core::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    const MASKING: Part2VisualMasking = Part2VisualMasking {
        component: None,
        minimum_level: 0,
        respect_block_boundaries: false,
        window_width: 1,
        bits_retained: 32,
        alpha: 128,
        beta: 128,
    };

    /// The stop flag is read once before each row, of zeros or not, and a
    /// stage that finds it set changes no coefficient.
    #[test]
    fn the_stop_flag_is_read_before_each_row() {
        let flag = AtomicBool::new(false);
        let expanded = |plane: &mut [f64]| {
            let stop = Stop::new(Some(&flag));
            let mut masked = plane.to_vec();
            let mut walk = Walk {
                run: Run {
                    plane,
                    masked: &mut masked,
                    stride: 4,
                    retained: 0,
                    stop: &stop,
                },
                expansion: Expansion::new(MASKING, 8),
                reach: 1,
                columns: Vec::new(),
            };
            let result = walk.area((1, 0), (3, 5), 1.0);
            (result, stop.checks.load(Ordering::Relaxed), stop.observed())
        };
        let mut samples = vec![1.0; 20];
        samples[8..12].fill(0.0);
        let before = samples.clone();
        assert_eq!(expanded(&mut samples), (Ok(()), 5, false));
        assert_ne!(samples, before);

        flag.store(true, Ordering::Relaxed);
        let mut samples = before.clone();
        let (result, checks, observed) = expanded(&mut samples);
        assert!(result.is_err() && observed);
        assert_eq!(checks, 1);
        assert_eq!(samples, before);
    }
}
