//! Regions of interest by the maximum shift method of ISO/IEC 15444-1:2024
//! Annex H (PDF pages 156 to 159).
//!
//! The coefficients that a region's samples are made of, its mask, are scaled
//! up past every other one, so that their bit-planes come first in every
//! code-block. A decoder tells them by their size alone, and scales them down.
//!
//! The mask is found by going back through the inverse wavelet transform
//! (H.3.1). Its lifting steps make each sample of one parity from itself and
//! its two neighbours of the other (F.3.8, PDF pages 142 and 143), so going
//! back over a step marks the neighbours of every mark of that parity. That is
//! two steps for the 5-3 transform and four for the 9-7, and as many as any
//! other kernel has (`wavelet.rs`). A neighbour beyond an
//! end of the line mirrors the one on the other side (F.3.7), which is marked
//! already.

use alloc::vec::Vec;

use super::geometry::{Rect, TileComponent};
use super::{
    Execution, GeneralEncodeError, MAX_MAGNITUDE_BITPLANES, Part, Result, level_areas, reserve,
    to_usize, wavelet,
};

/// The most magnitude bit-planes of a sub-band in a component with a region:
/// the region's are to lie above as many of the background.
pub(super) const MAX_BITPLANES: u8 = MAX_MAGNITUDE_BITPLANES / 2;

/// Working bytes that a mask takes for each sample of a tile-component.
pub(super) const MASK_BYTES: u64 = 2;

/// Rows between two looks at the stop flag.
const ROWS_PER_CHECK: usize = 64;

/// The samples of a component that matter most, in its own columns and rows
/// counted from its first sample.
///
/// Every coding pass that refines them comes before those that refine only the
/// rest, in each code-block and in the quality layers of a target size or
/// ratio. The samples of the region decode exactly under the reversible
/// transform, and as well as quantisation allows under the other, once those
/// passes are decoded, and the whole image once all are.
///
/// Under the component transform a sample of the image is made of three
/// components, so a region of the image must be set in all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeRegion<'a> {
    /// A rectangle that has samples, all of them the component's.
    Rectangle {
        /// Columns left of it.
        x: u32,
        /// Rows above it.
        y: u32,
        /// Its columns.
        width: u32,
        /// Its rows.
        height: u32,
    },
    /// Any samples: those whose byte is not zero, of one byte for each sample
    /// of the component. There may be none.
    Mask {
        /// The bytes, row by row.
        samples: &'a [u8],
        /// Bytes from the start of one row to the next.
        stride_bytes: usize,
    },
}

impl GeneralEncodeRegion<'_> {
    /// Check the description against a component of `area`, or say what is
    /// wrong with it.
    pub(super) fn check(&self, area: Rect) -> core::result::Result<(), &'static str> {
        let fits =
            |start: u32, length: u32, whole: u64| u64::from(start) + u64::from(length) <= whole;
        match *self {
            Self::Rectangle { width: 0, .. } | Self::Rectangle { height: 0, .. } => {
                Err("the rectangle has no samples")
            }
            Self::Rectangle {
                x,
                y,
                width,
                height,
            } if !fits(x, width, area.width()) || !fits(y, height, area.height()) => {
                Err("the rectangle reaches out of the component")
            }
            Self::Mask { stride_bytes, .. } if (stride_bytes as u64) < area.width() => {
                Err("the mask's stride is shorter than a row")
            }
            _ => Ok(()),
        }
    }

    /// Check that a checked mask has a byte for every sample.
    pub(super) fn check_samples(&self, area: Rect) -> Result<bool> {
        let &Self::Mask {
            samples,
            stride_bytes,
        } = self
        else {
            return Ok(true);
        };
        let needed = to_usize(area.height() - 1)?
            .checked_mul(stride_bytes)
            .and_then(|bytes| bytes.checked_add(to_usize(area.width()).ok()?))
            .ok_or(GeneralEncodeError::SizeOverflow)?;
        Ok(samples.len() >= needed)
    }

    /// Mark the region's samples in the `tile` of a component of `area`, one
    /// byte each. Returns nothing if it has none.
    fn mark(&self, area: Rect, tile: Rect) -> Result<Option<Vec<u8>>> {
        let (width, height) = (to_usize(tile.width())?, to_usize(tile.height())?);
        // Where the tile starts in the component.
        let (left, top) = (to_usize(tile.x0 - area.x0)?, to_usize(tile.y0 - area.y0)?);
        let mut marks = Vec::new();
        let mut room = || {
            reserve(&mut marks, width.saturating_mul(height))?;
            marks.resize(width * height, 0);
            Ok::<_, GeneralEncodeError>(())
        };
        match *self {
            Self::Rectangle {
                x,
                y,
                width: columns,
                height: rows,
            } => {
                let within = |start: u32, length: u32, first: usize, count: usize| {
                    let start = start as usize;
                    let end = (start + length as usize).saturating_sub(first).min(count);
                    start.saturating_sub(first).min(end)..end
                };
                let columns = within(x, columns, left, width);
                let rows = within(y, rows, top, height);
                if columns.is_empty() || rows.is_empty() {
                    return Ok(None);
                }
                room()?;
                for row in marks.chunks_mut(width).take(rows.end).skip(rows.start) {
                    row[columns.clone()].fill(1);
                }
            }
            Self::Mask {
                samples,
                stride_bytes,
            } => {
                let rows = || {
                    let rows = samples.chunks(stride_bytes).skip(top).take(height);
                    rows.map(|row| &row[left..left + width])
                };
                if rows().flatten().all(|sample| *sample == 0) {
                    return Ok(None);
                }
                room()?;
                for (marks, samples) in marks.chunks_mut(width).zip(rows()) {
                    for (mark, sample) in marks.iter_mut().zip(samples) {
                        *mark = u8::from(*sample != 0);
                    }
                }
            }
        }
        Ok(Some(marks))
    }
}

/// Scale the coefficients of a tile-component that its region is made of up by
/// as many bit-planes as the RGN marker segment says (equations H-3 and H-4).
/// The rest stay as they are, which leaves them with as many zero bit-planes
/// more (equation H-5).
pub(super) fn scale(part: &Part<'_>, plane: &mut [i32], execution: &Execution<'_>) -> Result<()> {
    let Some(marks) = marks(part, execution)? else {
        return Ok(());
    };
    let shift = part.quantization.region_shift;
    for (coefficient, mark) in plane.iter_mut().zip(&marks) {
        *coefficient <<= shift * *mark;
    }
    Ok(())
}

/// The coefficients of a tile-component that its region is made of: one for
/// each of them and zero for the rest, or nothing if it has none.
pub(super) fn marks(part: &Part<'_>, execution: &Execution<'_>) -> Result<Option<Vec<u8>>> {
    let tile = part.geometry.rect;
    let Some(region) = part.component.region.filter(|_| !tile.is_empty()) else {
        return Ok(None);
    };
    let Some(mut marks) = region.mark(part.whole, tile)? else {
        return Ok(None);
    };
    if let Some(shape) = part.geometry.shape {
        wavelet::analyse(&mut marks, part.index, &part.geometry, shape, execution)?;
        return Ok(Some(marks));
    }
    let steps = if part.component.quantization.is_reversible() {
        2
    } else {
        4
    };
    trace_back(&part.geometry, &mut marks, steps, execution)?;
    Ok(Some(marks))
}

/// Turn marks of samples into those of the coefficients they are made of,
/// placed as the in-place transform places them.
fn trace_back(
    geometry: &TileComponent<'_>,
    marks: &mut [u8],
    steps: usize,
    execution: &Execution<'_>,
) -> Result<()> {
    let stride = to_usize(geometry.rect.width())?;
    let mut split = Vec::new();
    reserve(&mut split, marks.len())?;
    split.resize(marks.len(), 0);
    for area in level_areas(geometry) {
        let [x0, y0, width, height] = area?;
        // The last lifting step makes the odd coordinates, the one before the
        // even ones, and so on.
        let first = |origin: usize, step: usize| usize::from(origin % 2 == step % 2);
        // Which direction goes first makes no difference to the marks.
        for step in 0..steps {
            for row in (first(y0, step)..height).step_by(2) {
                if row % ROWS_PER_CHECK < 2 {
                    execution.check()?;
                }
                let (above, rest) = marks.split_at_mut(row * stride);
                let (own, below) = rest.split_at_mut(stride.min(rest.len()));
                let own = &own[..width];
                if row > 0 {
                    mark(&mut above[(row - 1) * stride..], own);
                }
                if row + 1 < height {
                    mark(below, own);
                }
            }
        }
        // The low-pass half of the rows and of each row comes first.
        let odd_rows = y0 % 2;
        let low_rows = (height + 1 - odd_rows) / 2;
        for (row, marks) in marks.chunks_mut(stride).take(height).enumerate() {
            if row % ROWS_PER_CHECK == 0 {
                execution.check()?;
            }
            let marks = &mut marks[..width];
            for step in 0..steps {
                trace_line(marks, first(x0, step));
            }
            let row = match (row + odd_rows) % 2 {
                0 => (row + odd_rows) / 2 - odd_rows,
                _ => low_rows + row / 2,
            };
            split_line(marks, x0 % 2, &mut split[row * stride..][..width]);
        }
        for (marks, split) in marks
            .chunks_mut(stride)
            .zip(split.chunks(stride))
            .take(height)
        {
            marks[..width].copy_from_slice(&split[..width]);
        }
    }
    Ok(())
}

/// Mark what `from` marks in `marks` too.
fn mark(marks: &mut [u8], from: &[u8]) {
    for (mark, from) in marks.iter_mut().zip(from) {
        *mark |= from;
    }
}

/// Mark the neighbours of every other mark of a line, from the one at `start`
/// on.
fn trace_line(marks: &mut [u8], start: usize) {
    for place in (start..marks.len()).step_by(2) {
        let own = marks[place];
        if place > 0 {
            marks[place - 1] |= own;
        }
        if let Some(next) = marks.get_mut(place + 1) {
            *next |= own;
        }
    }
}

/// Put the even coordinates of a line that starts at an odd one, or not, first.
fn split_line(line: &[u8], odd: usize, split: &mut [u8]) {
    let (low, high) = split.split_at_mut((line.len() + 1 - odd) / 2);
    let evens = line.iter().skip(odd).step_by(2);
    let odds = line.iter().skip(1 - odd).step_by(2);
    low.iter_mut().zip(evens).for_each(|(to, from)| *to = *from);
    high.iter_mut().zip(odds).for_each(|(to, from)| *to = *from);
}

#[cfg(test)]
mod tests;
