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
    code_block_pass_squared_errors_with_region(
        coefficients,
        row_stride,
        spec,
        reversible,
        0,
        errors,
        scratch,
    )
}

/// Measure errors as [`code_block_pass_squared_errors`] does in a code-block
/// of a component whose region of interest is scaled up by `region_shift`
/// bit-planes (ISO/IEC 15444-1:2024 H.1), or by none if it is zero.
///
/// `coefficients` are the scaled ones that are coded. A decoder takes each of
/// magnitude `2^region_shift` or more for one of the region and scales it down
/// again, so its error is that of the scaled-down coefficient, in the same
/// quarters of a squared step as the rest. The passes of the last
/// `region_shift` bit-planes tell nothing more of it.
pub fn code_block_pass_squared_errors_with_region(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    reversible: bool,
    region_shift: u8,
    errors: &mut Vec<u128>,
    scratch: &mut CodeBlockDistortionScratch,
) -> Result<()> {
    let of_index = |(_, magnitude): (usize, u32), plane: Option<u32>| {
        let (index, last) = scaled_down(magnitude, plane.unwrap_or(0), region_shift);
        let position = position(index, reversible);
        match plane {
            None => squared(position),
            Some(_) => squared(position.abs_diff(reconstruction(index, last, reversible))),
        }
    };
    code_block_pass_squared_errors_by(coefficients, row_stride, spec, of_index, errors, scratch)
}

/// Measure errors as [`code_block_pass_squared_errors`] does, by a measure of
/// the caller's.
///
/// `squared_error` gives that of the coefficient at an index of `coefficients`,
/// which it has with its magnitude, when that is known down to a bit-plane,
/// where it is significant, or that of a zero for `None`. All of them together must fit a `u128`.
pub fn code_block_pass_squared_errors_by(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    squared_error: impl Fn((usize, u32), Option<u32>) -> u128,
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
            let magnitude = magnitude(x, y);
            maximum = maximum.max(magnitude);
            error += squared_error((y * row_stride + x, magnitude), None);
        }
    }
    let planes = 32 - maximum.leading_zeros() as u16;
    let passes = super::maximum_coding_passes(planes as u8);
    super::reserve(errors, 1 + usize::from(passes))?;
    errors.push(error);
    if maximum == 0 {
        return Ok(());
    }

    let causal = CodeBlockStyle::from_bits(spec.code_block_style).is_vertically_causal();
    let padded = width + 2;
    scratch.flags.clear();
    super::resize(&mut scratch.flags, padded * (height + 2), 0)?;
    let flags = &mut scratch.flags;
    for pass in 0..passes {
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
                    let before = (state & SIGNIFICANT != 0).then_some(plane + 1);
                    flags[index] |= VISITED;
                    let coded = magnitude(x, y);
                    if coded >> plane != 0 {
                        flags[index] |= SIGNIFICANT;
                        let of = |plane| squared_error((y * row_stride + x, coded), plane);
                        // The sum over all coefficients holds `before`'s term.
                        error = error - of(before) + of(Some(plane));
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
    coefficient_squared_error_with_region(index, plane, reversible, 0)
}

/// The same by the measure of [`code_block_pass_squared_errors_with_region`],
/// of a coefficient as it is coded.
pub fn coefficient_squared_error_with_region(
    index: u32,
    plane: u32,
    reversible: bool,
    region_shift: u8,
) -> u128 {
    let (index, plane) = scaled_down(index, plane, region_shift);
    let position = position(index, reversible);
    if index.checked_shr(plane).unwrap_or(0) == 0 {
        squared(position)
    } else {
        squared(position.abs_diff(reconstruction(index, plane, reversible)))
    }
}

/// What a coded magnitude known down to bit-plane `plane` is, and the bit-plane
/// it is known to, once a coefficient of the region is scaled down.
fn scaled_down(index: u32, plane: u32, region_shift: u8) -> (u32, u32) {
    let shift = region_shift.into();
    match index.checked_shr(shift) {
        Some(scaled @ 1..) => (scaled, plane.saturating_sub(shift)),
        _ => (index, plane),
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
#[inline(always)]
fn has_significant_neighbour(flags: &[u8], index: usize, padded: usize, causal: bool) -> bool {
    let row = |middle: usize| flags[middle - 1] | flags[middle] | flags[middle + 1];
    let below = if causal { 0 } else { row(index + padded) };
    (row(index - padded) | row(index) | below) & SIGNIFICANT != 0
}
