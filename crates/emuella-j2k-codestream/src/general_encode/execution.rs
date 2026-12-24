//! What an encode may use, and how it keeps to that: threads, working and
//! output bytes, and the caller's stop flag.
//!
//! Work is divided among threads in items that each thread takes in order, a
//! run of code-blocks or a run of tiles, and joined in that order, so the
//! codestream does not depend on the number of threads. An encode that fails
//! on several, for want of storage or through the image, starts again on one,
//! which decides: any number encodes what one can, and an error is always that
//! of one. Near a limit on storage several may succeed where one fails.

use alloc::vec::Vec;
use core::mem::size_of;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::{GeneralEncodeError, Result, invalid};

/// The least coefficients or samples worth a thread of their own.
pub(super) const THREAD_GRAIN: usize = if cfg!(any(test, fuzzing)) {
    1 << 6
} else {
    1 << 16
};

/// The threads, storage and stop flag of one encode.
///
/// The default leaves working storage and output unlimited and the number of
/// threads to the build. None of them changes the codestream.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct GeneralEncodeControl<'a> {
    /// The most threads the encode may use, counting the calling thread, or
    /// `None` for as many as rayon's current pool has in a build with the
    /// `parallel` feature and one in any other. Zero is refused, and more
    /// than [`Self::MAX_THREADS`] act as that. The threads are the encode's
    /// own, not rayon's. A thread that the operating system refuses, or that
    /// `max_working_bytes` has no room for, lowers the parallelism alone. A
    /// build without the `std` feature uses the calling thread.
    pub max_threads: Option<usize>,
    /// The most bytes of working storage held at once, besides the image and
    /// the codestream. [`requirements`](super::requirements) tells what an
    /// image needs at least, which is checked before any of it is reserved
    /// but the matrices of component stages and what decompositions and
    /// kernels come to. The main header counts too, without its comments.
    /// The coded data of a tile, whose size depends on the samples, is
    /// counted as its storage grows, and so is the old storage of the
    /// codestream while a larger one takes its place. Quality layers of a
    /// target size or quality need the coded data of every tile at once.
    pub max_working_bytes: u64,
    /// The most bytes of codestream to return. Its storage never grows past
    /// that either. Comments that alone take more are refused before any of
    /// them is copied, whether or not they share their bytes.
    pub max_output_bytes: u64,
    /// A flag that stops the encode with [`GeneralEncodeError::Cancelled`]
    /// soon after any thread sets it. It is read before each code-block, each
    /// level of a wavelet transform and each tile, and for each precinct
    /// whenever packets are planned or the search for layers of a target size
    /// measures them.
    pub stop: Option<&'a AtomicBool>,
}

impl Default for GeneralEncodeControl<'_> {
    fn default() -> Self {
        Self {
            max_threads: None,
            max_working_bytes: u64::MAX,
            max_output_bytes: u64::MAX,
            stop: None,
        }
    }
}

impl<'a> GeneralEncodeControl<'a> {
    /// The most threads that one encode uses.
    pub const MAX_THREADS: usize = 64;

    /// Returns this control with `max_threads` set.
    #[must_use]
    pub const fn with_max_threads(mut self, max_threads: usize) -> Self {
        self.max_threads = Some(max_threads);
        self
    }

    /// Returns this control with `max_working_bytes` replaced.
    #[must_use]
    pub const fn with_max_working_bytes(mut self, max_working_bytes: u64) -> Self {
        self.max_working_bytes = max_working_bytes;
        self
    }

    /// Returns this control with `max_output_bytes` replaced.
    #[must_use]
    pub const fn with_max_output_bytes(mut self, max_output_bytes: u64) -> Self {
        self.max_output_bytes = max_output_bytes;
        self
    }

    /// Returns this control with `stop` set.
    #[must_use]
    pub const fn with_stop(mut self, stop: &'a AtomicBool) -> Self {
        self.stop = Some(stop);
        self
    }

    /// The most threads, counting the calling thread, that an encode started
    /// from this thread uses. A zero budget, which an encode refuses, reports
    /// one.
    #[must_use]
    pub fn encode_threads(&self) -> usize {
        self.max_threads
            .or_else(crate::parallel_worker_count)
            .unwrap_or(1)
            .clamp(1, Self::MAX_THREADS)
    }
}

/// The state of one encode's control.
pub(super) struct Execution<'a> {
    stop: Option<&'a AtomicBool>,
    pub(super) threads: usize,
    max_working: usize,
    max_output: usize,
    /// Working bytes held at present.
    working: AtomicUsize,
    /// How many checks to pass before one that finds the encode stopped.
    #[cfg(test)]
    pub(super) checks: AtomicUsize,
}

impl<'a> Execution<'a> {
    pub(super) fn new(control: &GeneralEncodeControl<'a>) -> Result<Self> {
        if control.max_threads == Some(0) {
            return Err(invalid(
                "max_threads",
                "an encode needs at least one thread",
            ));
        }
        let addressable = |bytes: u64| usize::try_from(bytes).unwrap_or(usize::MAX);
        Ok(Self {
            stop: control.stop,
            threads: if cfg!(feature = "std") {
                control.encode_threads()
            } else {
                1
            },
            max_working: addressable(control.max_working_bytes),
            max_output: addressable(control.max_output_bytes),
            working: AtomicUsize::new(0),
            #[cfg(test)]
            checks: AtomicUsize::new(usize::MAX),
        })
    }

    /// One thread and no limits.
    #[cfg(test)]
    pub(super) fn unlimited() -> Self {
        Self::new(&GeneralEncodeControl::default().with_max_threads(1)).unwrap()
    }

    /// Refuse to go on once the caller has set the stop flag.
    pub(super) fn check(&self) -> Result<()> {
        if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return Err(GeneralEncodeError::Cancelled);
        }
        #[cfg(test)]
        if self.checks.fetch_sub(1, Ordering::Relaxed) == 0 {
            return Err(GeneralEncodeError::Cancelled);
        }
        Ok(())
    }

    /// Refuse a codestream that has `bytes` or more, if that is over the limit.
    pub(super) fn check_output(&self, bytes: u64) -> Result<()> {
        super::check_limit("output bytes", bytes, self.max_output as u64)
    }

    /// Count `bytes` of working storage as held until the charge is dropped.
    pub(super) fn hold(&self, bytes: usize) -> Result<Charge<'_>> {
        let mut held = self.working.load(Ordering::Relaxed);
        loop {
            let total = held
                .checked_add(bytes)
                .filter(|total| *total <= self.max_working)
                .ok_or(GeneralEncodeError::LimitExceeded {
                    resource: "working bytes",
                    requested: (held as u64).saturating_add(bytes as u64),
                    limit: self.max_working as u64,
                })?;
            let (success, failure) = (Ordering::Relaxed, Ordering::Relaxed);
            match self
                .working
                .compare_exchange_weak(held, total, success, failure)
            {
                Ok(_) => break,
                Err(now) => held = now,
            }
        }
        Ok(Charge {
            working: &self.working,
            bytes,
        })
    }

    /// The working bytes held at present.
    pub(super) fn held(&self) -> usize {
        self.working.load(Ordering::Relaxed)
    }

    /// How many times `bytes` more of working storage may be held, up to
    /// `most`.
    pub(super) fn affordable(&self, bytes: usize, most: usize) -> usize {
        let free = self
            .max_working
            .saturating_sub(self.working.load(Ordering::Relaxed));
        most.min(free / bytes.max(1))
    }
}

/// Working bytes that are counted as held.
pub(super) struct Charge<'e> {
    working: &'e AtomicUsize,
    bytes: usize,
}

impl Drop for Charge<'_> {
    fn drop(&mut self) {
        self.working.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// A vector that grows through [`Store::room`] alone, which counts it as
/// working storage or as the codestream and fails where there is no room.
pub(super) struct Store<'e, T> {
    items: Vec<T>,
    execution: &'e Execution<'e>,
    kind: Kind<'e>,
}

enum Kind<'e> {
    Working(Option<Charge<'e>>),
    /// The codestream, and the length it may reach.
    Output(usize),
}

impl<'e, T> Store<'e, T> {
    pub(super) fn new(execution: &'e Execution<'e>) -> Self {
        Self {
            items: Vec::new(),
            execution,
            kind: Kind::Working(None),
        }
    }

    pub(super) fn execution(&self) -> &'e Execution<'e> {
        self.execution
    }

    /// Make room for `additional` more items.
    pub(super) fn room(&mut self, additional: usize) -> Result<()> {
        let needed = self
            .items
            .len()
            .checked_add(additional)
            .ok_or(GeneralEncodeError::SizeOverflow)?;
        if let Kind::Output(most) = self.kind
            && needed > most
        {
            let limit = self.execution.max_output;
            return Err(GeneralEncodeError::LimitExceeded {
                resource: "output bytes",
                requested: (needed - (most - limit)) as u64,
                limit: limit as u64,
            });
        }
        if needed <= self.items.capacity() {
            return Ok(());
        }
        // Growth by doubling keeps the copying linear, but what is needed
        // will do where there is no room to double.
        let doubled = needed.max(self.items.capacity().saturating_mul(2));
        self.grow(doubled).or_else(|error| {
            if doubled == needed {
                Err(error)
            } else {
                self.grow(needed)
            }
        })
    }

    /// Move to storage of `capacity` items, holding the old until the move is
    /// done.
    fn grow(&mut self, capacity: usize) -> Result<()> {
        let bytes = |items: usize| {
            items
                .checked_mul(size_of::<T>())
                .ok_or(GeneralEncodeError::SizeOverflow)
        };
        let (capacity, moving) = match self.kind {
            Kind::Working(_) => (capacity, bytes(capacity)?),
            Kind::Output(most) => (capacity.min(most), self.items.capacity()),
        };
        let charge = self.execution.hold(moving)?;
        self.items
            .try_reserve_exact(capacity - self.items.len())
            .map_err(|_| GeneralEncodeError::AllocationFailed {
                bytes: capacity.saturating_mul(size_of::<T>()),
            })?;
        if let Kind::Working(held) = &mut self.kind {
            *held = Some(charge);
        }
        Ok(())
    }
}

impl<'e> Store<'e, u8> {
    /// Storage that appends a codestream to `output`.
    pub(super) fn output(execution: &'e Execution<'e>, output: Vec<u8>) -> Self {
        let most = output.len().saturating_add(execution.max_output);
        Self {
            items: output,
            execution,
            kind: Kind::Output(most),
        }
    }

    pub(super) fn into_vec(self) -> Vec<u8> {
        self.items
    }
}

impl<T: Copy> Store<'_, T> {
    /// Append `items`.
    pub(super) fn append(&mut self, items: &[T]) -> Result<()> {
        self.room(items.len())?;
        self.items.extend_from_slice(items);
        Ok(())
    }
}

impl<T> Deref for Store<'_, T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Vec<T> {
        &self.items
    }
}

impl<T> DerefMut for Store<'_, T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.items
    }
}

/// The items of shared work not yet taken.
pub(super) struct Queue {
    next: AtomicUsize,
    items: usize,
    failed: AtomicBool,
}

impl Queue {
    /// Take the next item, unless the work has already failed.
    pub(super) fn take(&self) -> Option<usize> {
        if self.failed.load(Ordering::Relaxed) {
            return None;
        }
        let item = self.next.fetch_add(1, Ordering::Relaxed);
        (item < self.items).then_some(item)
    }
}

/// Do `items` of work on a thread for each of `workers`, the calling thread
/// among them. Every worker takes items until none are left, so fewer threads
/// than that do the same work.
///
/// # Errors
/// [`GeneralEncodeError::Cancelled`] if any worker met it, or else the error
/// of any worker, not always the same one.
#[cfg(feature = "std")]
pub(super) fn share<W: Send>(
    workers: &mut [W],
    items: usize,
    work: impl Fn(&mut W, &Queue) -> Result<()> + Sync,
) -> Result<()> {
    let queue = Queue {
        next: AtomicUsize::new(0),
        items,
        failed: AtomicBool::new(false),
    };
    let work = |worker: &mut W| {
        let result = work(worker, &queue);
        if result.is_err() {
            queue.failed.store(true, Ordering::Relaxed);
        }
        result
    };
    let Some((own, others)) = workers.split_first_mut() else {
        return Ok(());
    };
    std::thread::scope(|scope| {
        let work = &work;
        // A thread that cannot be started leaves its share to the others.
        let mut threads = Vec::new();
        for worker in others {
            if threads.try_reserve(1).is_err() {
                break;
            }
            let Ok(thread) = std::thread::Builder::new().spawn_scoped(scope, move || work(worker))
            else {
                break;
            };
            threads.push(thread);
        }
        let mut result = work(own);
        for thread in threads {
            let other = thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            if result.is_ok() || other == Err(GeneralEncodeError::Cancelled) {
                result = other;
            }
        }
        result
    })
}

/// Without `std` there is one thread, and the work is not shared.
#[cfg(not(feature = "std"))]
pub(super) fn share<W>(
    workers: &mut [W],
    items: usize,
    work: impl Fn(&mut W, &Queue) -> Result<()>,
) -> Result<()> {
    let queue = Queue {
        next: AtomicUsize::new(0),
        items,
        failed: AtomicBool::new(false),
    };
    workers
        .first_mut()
        .map_or(Ok(()), |worker| work(worker, &queue))
}

#[cfg(test)]
mod tests;
