//! Applying the Part 2 non-linear point transforms of a tile (ISO/IEC
//! 15444-2:2021 Annex K) to its packed image components.

use super::*;
use crate::part2::point_transform::{Curve, PointTransforms};

/// The samples between two checks of the stop flag.
const CHECKED_SAMPLES: usize = 4096;

/// The deepest components whose transform may be tabulated, in at most
/// 256 KiB.
const MAX_TABLE_BITS: u8 = 16;

/// Transform the components of tile `tile_index` in `samples`, which hold the
/// samples that decoding and any component transform leave.
pub(super) fn apply(
    points: &PointTransforms,
    tile_index: u16,
    samples: &mut [(u16, Vec<u8>)],
    threads: &Threads,
    stop: &Stop<'_>,
) -> Result<()> {
    for (component, packed) in samples {
        if let Some(curve) = points.curve(tile_index, *component) {
            stop.check()?;
            *packed = transform(curve, packed, threads, stop)?;
        }
    }
    Ok(())
}

fn transform(
    curve: Curve<'_>,
    packed: &[u8],
    threads: &Threads,
    stop: &Stop<'_>,
) -> Result<Vec<u8>> {
    let bits = curve.input.bits_per_sample;
    let width = usize::from(bits.div_ceil(8));
    let output_width = usize::from(curve.output.bits_per_sample.div_ceil(8));
    let samples = packed.len() / width;
    // The decoded sample for the low bits of a packed one.
    let sign = if curve.input.signed {
        1_u32 << (bits - 1)
    } else {
        0
    };
    let mask = u32::MAX >> (32 - bits);
    let at = |low: u32| curve.at(i64::from(low ^ sign) - i64::from(sign)) as u32;
    // A table costs no more than it saves where the component has at least as
    // many samples as the table.
    let table = if bits <= MAX_TABLE_BITS && samples > mask as usize {
        (0..=mask).map(at).collect()
    } else {
        Vec::new()
    };
    let mut output = zeroed_plane(
        samples
            .checked_mul(output_width)
            .ok_or(CodestreamError::SizeOverflow)?,
    )?;
    if samples == 0 {
        return Ok(output);
    }
    let wanted = threads.for_samples(samples);
    let run = samples.div_ceil(wanted);
    let parts = packed
        .chunks(run * width)
        .zip(output.chunks_mut(run * output_width));
    threads.for_each_part(wanted, parts, |(packed, output)| {
        for (packed, output) in packed
            .chunks(CHECKED_SAMPLES * width)
            .zip(output.chunks_mut(CHECKED_SAMPLES * output_width))
        {
            stop.check()?;
            for (sample, output) in packed
                .chunks_exact(width)
                .zip(output.chunks_exact_mut(output_width))
            {
                let mut bytes = [0; 4];
                bytes[..width].copy_from_slice(sample);
                let low = u32::from_le_bytes(bytes) & mask;
                let value = match table.get(low as usize) {
                    Some(value) => *value,
                    None => at(low),
                };
                output.copy_from_slice(&value.to_le_bytes()[..output_width]);
            }
        }
        Ok::<_, CodestreamError>(())
    })?;
    Ok(output)
}
