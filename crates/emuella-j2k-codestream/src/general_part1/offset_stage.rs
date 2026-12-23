//! Applying the Part 2 variable DC offset of a component (ISO/IEC
//! 15444-2:2021 Annex B) while its reconstructed samples are packed.

use super::*;

/// The samples between two checks of the stop flag.
const CHECKED_SAMPLES: usize = 4096;

/// Offsets beyond this lie far outside every component and take its samples
/// to an end of its range, as this one does.
const LARGEST_OFFSET: f64 = (1_u64 << 42) as f64;

/// A reconstructed sample, before its DC offset.
pub(super) trait Offset: Copy + Sync {
    /// The integer nearest to the sum of the sample and `whole + part`, ties
    /// to even, where `whole` is even. `None` for a sample that is not finite.
    fn plus(self, whole: i64, part: f64) -> Option<i64>;
}

impl Offset for i32 {
    fn plus(self, whole: i64, part: f64) -> Option<i64> {
        let odd = self & 1;
        nearest(f64::from(odd) + part).map(|sum| i64::from(self - odd) + whole + sum)
    }
}

impl Offset for f32 {
    fn plus(self, whole: i64, part: f64) -> Option<i64> {
        f64::from(self).plus(whole, part)
    }
}

impl Offset for f64 {
    fn plus(self, whole: i64, part: f64) -> Option<i64> {
        if !self.is_finite() {
            return None;
        }
        let (even, rest) = split(self.clamp(-LARGEST_OFFSET, LARGEST_OFFSET));
        nearest(rest + part).map(|sum| even + whole + sum)
    }
}

/// The nearest integer to a small value, ties to even.
fn nearest(value: f64) -> Option<i64> {
    round_ties_even_f64_to_i64(value).ok()
}

/// An even integer and a rest of magnitude below two that add up to `value`.
/// Rounding the rest with another one keeps every fraction bit, which adding
/// a large integer first would not.
fn split(value: f64) -> (i64, f64) {
    let whole = value as i64;
    let even = whole - whole % 2;
    (even, value - even as f64)
}

/// The packed samples of `component` from the reconstructed `samples`, each
/// with `offset` added in place of the DC level shift (Equation B-1), then
/// rounded and clipped to the depth of the component.
pub(super) fn pack<T: Offset>(
    component: &ComponentParameters,
    offset: f64,
    samples: &[T],
    threads: &Threads,
    stop: &Stop<'_>,
) -> Result<Vec<u8>> {
    let half = 1_i64 << (component.bits_per_sample - 1);
    let (minimum, maximum) = if component.signed {
        (-half, half - 1)
    } else {
        (0, 2 * half - 1)
    };
    let (whole, part) = split(offset.clamp(-LARGEST_OFFSET, LARGEST_OFFSET));
    let width = sample_bytes(component);
    let mut output = zeroed_plane(
        samples
            .len()
            .checked_mul(width)
            .ok_or(CodestreamError::SizeOverflow)?,
    )?;
    let wanted = threads.for_samples(samples.len());
    let run = samples.len().div_ceil(wanted).max(1);
    let parts = samples.chunks(run).zip(output.chunks_mut(run * width));
    threads.for_each_part(wanted, parts, |(samples, output)| {
        for (samples, output) in samples
            .chunks(CHECKED_SAMPLES)
            .zip(output.chunks_mut(CHECKED_SAMPLES * width))
        {
            stop.check()?;
            for (sample, output) in samples.iter().zip(output.chunks_exact_mut(width)) {
                let value = sample.plus(whole, part).ok_or_else(|| {
                    invalid(
                        None,
                        None,
                        "irreversible reconstruction produced a non-finite sample",
                    )
                })?;
                let value = value.clamp(minimum, maximum);
                output.copy_from_slice(&value.to_le_bytes()[..width]);
            }
        }
        Ok::<_, CodestreamError>(())
    })?;
    Ok(output)
}
