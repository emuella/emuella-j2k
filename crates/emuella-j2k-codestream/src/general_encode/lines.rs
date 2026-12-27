//! One forward level shared by complete columns, then complete rows.

use core::mem::size_of;
use std::thread;

use super::{Execution, GeneralEncodeControl, GeneralEncodeError, Result, Store, THREAD_GRAIN};
use crate::transform::{TransformBand, TransformError};

/// Gather neighbouring columns together to read and write short runs of
/// contiguous samples even when the plane's stride is large.
const PANEL: usize = 16;
const MAX_BYTES: usize = 32 << 20;

/// Each worker needs its part of every row, a panel, a column and the line
/// kernel's scratch. The rows use the same storage after the column pass.
fn layout<T>(
    width: usize,
    height: usize,
    threads: usize,
    lines: usize,
    execution: &Execution<'_>,
) -> Option<(usize, usize)> {
    let threads = threads
        .min(width.checked_mul(height)? / THREAD_GRAIN)
        .min(width / PANEL)
        .min(height);
    if threads < 2 {
        return None;
    }
    let vertical = height.checked_mul(lines.checked_add(1)?)?;
    let horizontal = width.checked_mul(lines)?;
    let samples = height
        .checked_mul(PANEL)?
        .checked_add(vertical.max(horizontal))?;
    let references = height.checked_mul(size_of::<&mut [T]>())?;
    let bytes = samples
        .checked_mul(size_of::<T>())?
        .checked_add(references)?;
    let threads = execution.affordable(bytes, threads.min(MAX_BYTES / bytes));
    (threads >= 2).then_some((threads, samples))
}

/// Reserve both buffers before initialising either. A failed second
/// reservation drops the first buffer and releases its charge.
struct Buffers<'e, 'p, T> {
    scratch: Store<'e, T>,
    columns: Store<'e, &'p mut [T]>,
}

impl<'e, T> Buffers<'e, '_, T> {
    fn reserve(execution: &'e Execution<'_>, length: usize, count: usize) -> Option<Self> {
        let mut scratch = Store::new(execution);
        let mut columns = Store::new(execution);
        scratch.room(length).ok()?;
        columns.room(count).ok()?;
        if scratch.capacity() > length || columns.capacity() > count {
            return None;
        }
        Some(Self { scratch, columns })
    }
}

/// Return `None` only before changing any samples. A singleton axis always
/// takes the serial path, which handles lone high-pass samples.
pub(super) fn split<T: Copy + Send + Default>(
    [x0, y0, width, height]: [usize; 4],
    plane: &mut [T],
    stride: usize,
    execution: &Execution<'_>,
    threads: usize,
    lines: usize,
    forward: impl Fn(&mut [T], TransformBand, &mut [T]) -> core::result::Result<(), TransformError>
    + Sync,
) -> Option<Result<()>> {
    let (threads, samples) = layout::<T>(width, height, threads, lines, execution)?;
    if stride < width {
        return None;
    }
    let extent = (height - 1).checked_mul(stride)?.checked_add(width)?;
    let plane = plane.get_mut(..extent)?;
    let row_group = height.div_ceil(threads).checked_mul(stride)?;
    let length = threads.checked_mul(samples)?;
    let count = threads.checked_mul(height)?;
    let Buffers {
        mut scratch,
        mut columns,
    } = Buffers::reserve(execution, length, count)?;
    scratch.resize(length, T::default());
    columns.resize_with(count, || &mut []);

    // Split the active part of every row at the same boundaries. Each
    // worker owns a disjoint group of columns, in row order.
    for (y, row) in plane.chunks_mut(stride).enumerate() {
        let mut rest = &mut row[..width];
        for (i, group) in columns.chunks_exact_mut(height).enumerate() {
            let n = width / threads + usize::from(i < width % threads);
            (group[y], rest) = rest.split_at_mut(n);
        }
    }

    let first = |origin: usize| {
        if origin.is_multiple_of(2) {
            TransformBand::Low
        } else {
            TransformBand::High
        }
    };
    let vertical = pass(&mut columns, height, &mut scratch, samples, |rows, work| {
        let (panel, work) = work.split_at_mut(height * PANEL);
        let (panel, _) = panel.as_chunks_mut::<PANEL>();
        let (column, work) = work.split_at_mut(height);
        let width = rows[0].len();
        for x in (0..width).step_by(PANEL) {
            execution.check()?;
            let n = PANEL.min(width - x);
            for (row, dest) in rows.iter().zip(panel.iter_mut()) {
                dest[..n].copy_from_slice(&row[x..x + n]);
            }
            for lane in 0..n {
                for (value, row) in column.iter_mut().zip(panel.iter()) {
                    *value = row[lane];
                }
                forward(column, first(y0), work)?;
                for (value, row) in column.iter().zip(panel.iter_mut()) {
                    row[lane] = *value;
                }
            }
            for (row, source) in rows.iter_mut().zip(panel.iter()) {
                row[x..x + n].copy_from_slice(&source[..n]);
            }
        }
        Ok(())
    });
    drop(columns);
    if let Err(error) = vertical {
        return Some(Err(error));
    }
    Some(pass(
        plane,
        row_group,
        &mut scratch,
        samples,
        |rows, work| {
            for row in rows.chunks_mut(stride) {
                execution.check()?;
                forward(&mut row[..width], first(x0), work)?;
            }
            Ok(())
        },
    ))
}

/// The calling thread owns the first group. Join in group order, giving
/// cancellation priority so that stopped work can never restart. If the OS
/// refuses a thread, finish the unstarted suffix on the caller after joining.
fn pass<G: Send, T: Send>(
    groups: &mut [G],
    size: usize,
    scratch: &mut [T],
    samples: usize,
    work: impl Fn(&mut [G], &mut [T]) -> Result<()> + Sync,
) -> Result<()> {
    let done = thread::scope(|scope| {
        let mut jobs = groups
            .chunks_mut(size)
            .zip(scratch.chunks_exact_mut(samples));
        let (own, local) = jobs.next().expect("a non-empty pass");
        let mut joins = [const { None }; GeneralEncodeControl::MAX_THREADS - 1];
        for (place, (group, storage)) in joins.iter_mut().zip(jobs) {
            let Ok(handle) = spawn(scope, || work(group, storage)) else {
                break;
            };
            *place = Some(handle);
        }
        let mut done = 1;
        let mut result = work(own, local);
        for handle in joins.into_iter().flatten() {
            let other = handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            done += 1;
            if result.is_ok() || other == Err(GeneralEncodeError::Cancelled) {
                result = other;
            }
        }
        #[cfg(emuella_platform_test)]
        eprintln!("wavelet participants {done}");
        result.map(|()| done)
    })?;
    for group in groups.chunks_mut(size).skip(done) {
        work(group, &mut scratch[..samples])?;
    }
    Ok(())
}

fn spawn<'scope>(
    scope: &'scope thread::Scope<'scope, '_>,
    work: impl FnOnce() -> Result<()> + Send + 'scope,
) -> std::io::Result<thread::ScopedJoinHandle<'scope, Result<()>>> {
    #[cfg(test)]
    if tests::refuse_spawn() {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    thread::Builder::new().spawn_scoped(scope, work)
}

#[cfg(test)]
mod tests;
