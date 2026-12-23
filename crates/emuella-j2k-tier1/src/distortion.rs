//! What each coding pass of a code-block is worth.
//!
//! The measure is the squared error of the reconstruction from a prefix of the
//! passes, in the squared-error sense of ISO/IEC 15444-1:2024 J.13.4. It is
//! computed from the coefficients alone, apart from the entropy coders, in
//! integers: neither the coder in use nor the order of the sums can move it.

use super::{
    CodeBlockEncodeSpec, CodeBlockStyle, CodingPass, Result, Tier1Error, Vec, coding_pass_for_index,
};

const SIGNIFICANT: u8 = 1;
const VISITED: u8 = 2;

/// Reusable storage for [`code_block_pass_squared_errors`].
#[derive(Default)]
pub struct CodeBlockDistortionScratch {
    /// Flags of each coefficient within a border of one.
    flags: Vec<u8>,
}

impl CodeBlockDistortionScratch {
    /// Create an empty scratch object, which grows to the largest code-block.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Measure the squared error that remains after each prefix of a code-block's
/// coding passes, starting with none of them, in quarters of a squared step.
///
/// A decoder that has a coefficient's bit-planes down to plane `p` places its
/// magnitude in the middle of the interval they leave open (E.1.1.2 and
/// E.1.2.2 with r = 1/2), and gives zero to one that is not yet significant.
/// The error is taken from the middle of the quantised interval when
/// `reversible` is false, and from the index itself when it is true, where the
/// last bit-plane leaves no interval (equation E-7). All passes together
/// therefore leave no error.
///
/// `errors` is cleared first. An all-zero block leaves one entry, zero.
pub fn code_block_pass_squared_errors(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    reversible: bool,
    errors: &mut Vec<u128>,
    scratch: &mut CodeBlockDistortionScratch,
) -> Result<()> {
    errors.clear();
    spec.validate()?;
    let width = usize::from(spec.dimensions.width());
    let height = usize::from(spec.dimensions.height());
    let required = (height - 1)
        .checked_mul(row_stride)
        .and_then(|offset| offset.checked_add(width))
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "code-block coefficient view size overflows usize",
        })?;
    if row_stride < width || coefficients.len() < required {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: required.max(width),
            actual: coefficients.len().min(row_stride),
        });
    }

    let magnitude = |x: usize, y: usize| coefficients[y * row_stride + x].unsigned_abs();
    let mut maximum = 0_u32;
    let mut error = 0_u128;
    for y in 0..height {
        for x in 0..width {
            maximum = maximum.max(magnitude(x, y));
            error += squared(position(magnitude(x, y), reversible));
        }
    }
    errors.push(error);
    if maximum == 0 {
        return Ok(());
    }

    let causal = CodeBlockStyle::from_bits(spec.code_block_style).is_vertically_causal();
    let padded = width + 2;
    scratch.flags.clear();
    scratch.flags.resize(padded * (height + 2), 0);
    let flags = &mut scratch.flags;
    let planes = 32 - maximum.leading_zeros() as u16;
    for pass in 0..1 + 3 * (planes - 1) {
        let kind = coding_pass_for_index(pass);
        let plane = u32::from(planes - 1 - pass.div_ceil(3));
        for stripe in (0..height).step_by(4) {
            for x in 0..width {
                for y in stripe..(stripe + 4).min(height) {
                    let index = (y + 1) * padded + x + 1;
                    let state = flags[index];
                    let coded = match kind {
                        CodingPass::SignificancePropagation => {
                            state & SIGNIFICANT == 0
                                && has_significant_neighbour(
                                    flags,
                                    index,
                                    padded,
                                    causal && y % 4 == 3,
                                )
                        }
                        CodingPass::MagnitudeRefinement => state == SIGNIFICANT,
                        CodingPass::Cleanup => state == 0,
                    };
                    if !coded {
                        continue;
                    }
                    let value = magnitude(x, y);
                    let position = position(value, reversible);
                    let before = if state & SIGNIFICANT == 0 {
                        0
                    } else {
                        reconstruction(value, plane + 1, reversible)
                    };
                    flags[index] |= VISITED;
                    if value >> plane != 0 {
                        flags[index] |= SIGNIFICANT;
                        let after = reconstruction(value, plane, reversible);
                        // The sum over all coefficients holds `before`'s term.
                        error = error - squared(position.abs_diff(before))
                            + squared(position.abs_diff(after));
                    }
                }
            }
        }
        if kind == CodingPass::Cleanup {
            for state in flags.iter_mut() {
                *state &= !VISITED;
            }
        }
        errors.push(error);
    }
    Ok(())
}

/// The squared error of one coefficient whose magnitude is known down to
/// bit-plane `plane`, by the measure of [`code_block_pass_squared_errors`]:
/// that of a zero if it is not significant there.
pub fn coefficient_squared_error(index: u32, plane: u32, reversible: bool) -> u128 {
    let position = position(index, reversible);
    if index.checked_shr(plane).unwrap_or(0) == 0 {
        squared(position)
    } else {
        squared(position.abs_diff(reconstruction(index, plane, reversible)))
    }
}

fn squared(value: u64) -> u128 {
    u128::from(value) * u128::from(value)
}

/// Where the magnitude with this index lies, in half steps.
fn position(index: u32, reversible: bool) -> u64 {
    if index == 0 || reversible {
        2 * u64::from(index)
    } else {
        2 * u64::from(index) + 1
    }
}

/// The magnitude that bit-planes down to `plane` give a significant
/// coefficient, in half steps.
fn reconstruction(index: u32, plane: u32, reversible: bool) -> u64 {
    let known = 2 * (u64::from(index) >> plane << plane);
    if reversible && plane == 0 {
        known
    } else {
        known + (1 << plane)
    }
}

/// Whether any of the eight neighbours is significant (D.3.1). `causal` leaves
/// out the row below, which lies in the next stripe (D.7).
fn has_significant_neighbour(flags: &[u8], index: usize, padded: usize, causal: bool) -> bool {
    let row = |middle: usize| flags[middle - 1] | flags[middle] | flags[middle + 1];
    let below = if causal { 0 } else { row(index + padded) };
    (row(index - padded) | row(index) | below) & SIGNIFICANT != 0
}
