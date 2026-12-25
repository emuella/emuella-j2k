//! Synthesis of a band that an arbitrary decomposition splits across or down
//! alone (ISO/IEC 15444-2 Annex F).

use super::Level;
use crate::part2::decomposition::Split;
use crate::transform::{TransformBand, TransformError};
use alloc::vec::Vec;

/// Columns synthesised together, so that each cache line of the plane is read
/// once for all of them.
const COLUMNS: usize = 16;

/// Synthesise the rows or the columns of `level`, in place, whichever `split`
/// divides. `line` synthesises one line of two or more samples, and `halve`
/// takes the place of it for a lone high-pass sample (ISO/IEC 15444-1 F.3.6).
/// Every sample must satisfy `finite` before and after.
pub(super) fn synthesise<T: Copy + Default>(
    plane: &mut [T],
    level: Level,
    split: Split,
    line: impl Fn(&mut [T], usize, TransformBand, &mut [T]) -> Result<(), TransformError>,
    halve: impl Fn(T) -> T,
    finite: Option<fn(&T) -> bool>,
    scratch: &mut Vec<T>,
) -> Result<(), TransformError> {
    let Level {
        width,
        height,
        stride,
        horizontal,
        vertical,
    } = level;
    if width == 0 || height == 0 {
        return Ok(());
    }
    let (length, (low_samples, first)) = if split == Split::Horizontal {
        (width, horizontal)
    } else {
        (height, vertical)
    };
    let run = |samples: &mut [T], work: &mut [T]| {
        let check = |samples: &[T]| match finite {
            Some(finite) if !samples.iter().all(finite) => {
                Err(TransformError::NonFiniteSample { index: 0 })
            }
            _ => Ok(()),
        };
        check(samples)?;
        if let [sample] = samples {
            if low_samples == 0 {
                *sample = halve(*sample);
            }
            return Ok(());
        }
        line(samples, low_samples, first, work)?;
        check(samples)
    };
    scratch.clear();
    if split == Split::Horizontal {
        crate::resize_transform_scratch(scratch, length)?;
        return plane
            .chunks_mut(stride)
            .take(height)
            .try_for_each(|row| run(&mut row[..width], scratch));
    }
    let samples = length
        .checked_mul(COLUMNS + 1)
        .ok_or(TransformError::SizeOverflow)?;
    crate::resize_transform_scratch(scratch, samples)?;
    let (work, columns) = scratch.split_at_mut(length);
    for left in (0..width).step_by(COLUMNS) {
        let count = COLUMNS.min(width - left);
        for (y, row) in plane.chunks(stride).take(height).enumerate() {
            for (x, sample) in row[left..left + count].iter().enumerate() {
                columns[x * length + y] = *sample;
            }
        }
        for column in columns.chunks_mut(length).take(count) {
            run(column, work)?;
        }
        for (y, row) in plane.chunks_mut(stride).take(height).enumerate() {
            for (x, sample) in row[left..left + count].iter_mut().enumerate() {
                *sample = columns[x * length + y];
            }
        }
    }
    Ok(())
}
