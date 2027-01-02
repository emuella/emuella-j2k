//! The threads one general Part 1 decode shares among its tiles, its
//! code-blocks and its wavelet synthesis.
//!
//! A decode may use [`GeneralPart1Control::threads`] threads, counting the
//! calling thread. [`Threads`] holds the ones not yet in use. Tile workers
//! take them first; a tile decoded while some are free decodes its
//! code-blocks, and synthesises each large level of its planes, on them as
//! well. Every thread returns its place as soon as its work ends, so the
//! threads working at once never exceed the limit. Work is split into items
//! that every thread takes in order, and each item's result is independent
//! of the thread and of the order in which items finish, so the output
//! equals the serial output bit for bit, and a failing decode reports the
//! error of its earliest failing item, which is the one the serial decode
//! reports.
//!
//! Tile workers are scoped threads of the decode's own. The threads that
//! join the work of a tile decoded on the calling thread are jobs of rayon's
//! current pool in a build with the `parallel` feature, whenever the pool
//! has room for them beside the calling thread, so that a decode starts no
//! thread for each pass it shares; otherwise, and for a tile decoded by a
//! tile worker, they are scoped threads too. The budget counts both alike.

use super::*;
#[cfg(feature = "std")]
use core::sync::atomic::AtomicUsize;
#[cfg(feature = "std")]
use std::sync::{Mutex, PoisonError};

#[cfg(all(test, feature = "std"))]
std::thread_local! {
    /// Split work into items however little there is, so that small test
    /// images take every parallel path.
    pub(super) static FINE_GRAIN: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Threads granted before every further one is refused, as an operating
    /// system may refuse them.
    pub(super) static GRANTED_THREADS: core::cell::Cell<usize> =
        const { core::cell::Cell::new(usize::MAX) };
    /// Threads refused by the last decode on this thread.
    pub(super) static REFUSED_THREADS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// The most threads that worked at once in the last decode on this
    /// thread, counting the calling thread.
    pub(super) static PEAK_THREADS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Code-block passes of one transform in a tile, and whole-plane
    /// synthesis levels, that this thread shared with other threads.
    pub(super) static SHARED_CODE_BLOCK_PASSES: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
    pub(super) static SHARED_LEVELS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Component transforms and packed components of a tile's samples that
    /// this thread shared with other threads.
    pub(super) static SHARED_SAMPLE_PASSES: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
}

/// Fewest code-blocks worth a thread of their own.
const MIN_CODE_BLOCKS_PER_THREAD: usize = 8;

/// Fewest samples of one synthesis level worth a thread of their own.
const MIN_SAMPLES_PER_THREAD: usize = 1 << 16;

/// Fewest columns each thread of a parallel column pass takes. The pass
/// holds one reference, of two words, to each thread's part of each row,
/// so its references come to at most two words per 64 samples: a sixteenth
/// of the level's samples in bytes when they are four bytes wide, and a
/// thirty-second when they are eight.
const MIN_COLUMNS_PER_THREAD: usize = 64;

/// How finely work is split among threads.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "std"), allow(dead_code))]
struct Grain {
    code_blocks: usize,
    samples: usize,
    columns: usize,
}

impl Grain {
    fn new() -> Self {
        #[cfg(all(test, feature = "std"))]
        if FINE_GRAIN.with(core::cell::Cell::get) {
            return Self {
                code_blocks: 1,
                samples: 1,
                columns: 1,
            };
        }
        Self {
            code_blocks: MIN_CODE_BLOCKS_PER_THREAD,
            samples: MIN_SAMPLES_PER_THREAD,
            columns: MIN_COLUMNS_PER_THREAD,
        }
    }
}

/// The threads of one decode not yet in use, beyond the calling thread.
pub(super) struct Threads {
    #[cfg(feature = "std")]
    spare: AtomicUsize,
    /// Set once the operating system refuses a thread; no further thread is
    /// then requested.
    #[cfg(feature = "std")]
    refused: AtomicBool,
    grain: Grain,
    /// The thread that made the budget: the decode's calling thread, the
    /// only one whose shared work joins rayon's pool.
    #[cfg(feature = "parallel")]
    caller: std::thread::ThreadId,
    #[cfg(all(test, feature = "std"))]
    test: TestThreads,
}

/// What tests observe of a decode's threads.
#[cfg(all(test, feature = "std"))]
struct TestThreads {
    granted: AtomicUsize,
    refused: AtomicUsize,
    working: AtomicUsize,
    peak: AtomicUsize,
}

impl Threads {
    /// The threads of a decode that may use `threads` threads, counting the
    /// calling thread. Zero and one use the calling thread alone, as does
    /// every decode without the `std` feature.
    pub(super) fn new(threads: usize) -> Self {
        #[cfg(not(feature = "std"))]
        let _ = threads;
        Self {
            #[cfg(feature = "std")]
            spare: AtomicUsize::new(threads.saturating_sub(1)),
            #[cfg(feature = "std")]
            refused: AtomicBool::new(false),
            grain: Grain::new(),
            #[cfg(feature = "parallel")]
            caller: std::thread::current().id(),
            #[cfg(all(test, feature = "std"))]
            test: TestThreads {
                granted: AtomicUsize::new(GRANTED_THREADS.with(core::cell::Cell::get)),
                refused: AtomicUsize::new(0),
                working: AtomicUsize::new(1),
                peak: AtomicUsize::new(1),
            },
        }
    }

    /// Record what tests observe of this decode on the calling thread.
    pub(super) fn finish(&self) {
        #[cfg(all(test, feature = "std"))]
        {
            REFUSED_THREADS.with(|refused| refused.set(self.test.refused.load(Ordering::SeqCst)));
            PEAK_THREADS.with(|peak| peak.set(self.test.peak.load(Ordering::SeqCst)));
        }
    }

    /// Take up to `wanted` spare threads, returning how many were taken.
    #[cfg(feature = "std")]
    pub(super) fn acquire(&self, wanted: usize) -> usize {
        if wanted == 0 || self.refused.load(Ordering::SeqCst) {
            return 0;
        }
        take(&self.spare, wanted)
    }

    /// Return `count` threads taken by [`Self::acquire`].
    #[cfg(feature = "std")]
    pub(super) fn release(&self, count: usize) {
        if count > 0 {
            self.spare.fetch_add(count, Ordering::SeqCst);
        }
    }

    /// Return the place of the calling thread, which only waits for others from
    /// now on.
    #[cfg(feature = "std")]
    pub(super) fn release_caller(&self) {
        #[cfg(test)]
        self.test.working.fetch_sub(1, Ordering::SeqCst);
        self.release(1);
    }

    /// Start `work` on a new thread of `scope`, for one thread taken by
    /// [`Self::acquire`], or return `false` when the operating system
    /// refuses the thread. After a refusal no further thread is requested,
    /// so a refusal lowers the parallelism rather than failing the decode.
    #[cfg(feature = "std")]
    pub(super) fn spawn<'scope>(
        &'scope self,
        scope: &'scope std::thread::Scope<'scope, '_>,
        work: impl FnOnce() + Send + 'scope,
    ) -> bool {
        self.spawn_releasing(scope, work, false)
    }

    /// [`Self::spawn`] for a thread that returns its place with
    /// [`Self::release`] as soon as `work` ends, so that threads still
    /// working may take it.
    #[cfg(feature = "std")]
    pub(super) fn spawn_returning<'scope>(
        &'scope self,
        scope: &'scope std::thread::Scope<'scope, '_>,
        work: impl FnOnce() + Send + 'scope,
    ) -> bool {
        self.spawn_releasing(scope, work, true)
    }

    #[cfg(feature = "std")]
    fn spawn_releasing<'scope>(
        &'scope self,
        scope: &'scope std::thread::Scope<'scope, '_>,
        work: impl FnOnce() + Send + 'scope,
        release: bool,
    ) -> bool {
        if !self.admit() {
            return false;
        }
        let spawned = std::thread::Builder::new().spawn_scoped(scope, move || {
            self.working(work);
            if release {
                self.release(1);
            }
        });
        if spawned.is_err() {
            self.refused.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }

    /// Whether a thread taken by [`Self::acquire`] may start. Tests refuse
    /// threads beyond [`GRANTED_THREADS`] here, as an operating system may
    /// refuse them, and a refusal ends the requests.
    #[cfg(feature = "std")]
    fn admit(&self) -> bool {
        #[cfg(test)]
        if take(&self.test.granted, 1) == 0 {
            self.test.refused.fetch_add(1, Ordering::SeqCst);
            self.refused.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }

    /// Run `work` as one of this decode's threads.
    #[cfg(feature = "std")]
    fn working(&self, work: impl FnOnce()) {
        #[cfg(test)]
        {
            let working = self.test.working.fetch_add(1, Ordering::SeqCst) + 1;
            self.test.peak.fetch_max(working, Ordering::SeqCst);
        }
        work();
        // The thread stops counting as working before it returns its place,
        // so a thread started on that place never counts beside it.
        #[cfg(test)]
        self.test.working.fetch_sub(1, Ordering::SeqCst);
    }

    /// [`Self::for_each`] for the code-blocks of one pass, `code_blocks` of
    /// them, on as many threads as they are worth.
    #[cfg(feature = "std")]
    pub(super) fn for_each_code_block<C: Send, S, E: Send>(
        &self,
        code_blocks: usize,
        items: impl ExactSizeIterator<Item = C> + Send,
        state: impl Fn() -> S + Sync,
        work: impl Fn(&mut S, usize, C) -> core::result::Result<(), E> + Sync,
    ) -> core::result::Result<(), E> {
        let wanted = (code_blocks / self.grain.code_blocks).max(1);
        let (_shared, result) = self.for_each(wanted, items, state, work);
        #[cfg(test)]
        if _shared {
            SHARED_CODE_BLOCK_PASSES.with(|passes| passes.set(passes.get() + 1));
        }
        result
    }

    /// [`Self::for_each_code_block`] without threads.
    #[cfg(not(feature = "std"))]
    pub(super) fn for_each_code_block<C, S, E>(
        &self,
        _code_blocks: usize,
        items: impl ExactSizeIterator<Item = C>,
        state: impl Fn() -> S,
        work: impl Fn(&mut S, usize, C) -> core::result::Result<(), E>,
    ) -> core::result::Result<(), E> {
        serial(items, state, work)
    }

    /// [`Self::for_each`] for parts of a tile's decoded samples, on up to
    /// `wanted` threads counting the calling thread.
    #[cfg(feature = "std")]
    pub(super) fn for_each_part<C: Send, E: Send>(
        &self,
        wanted: usize,
        parts: impl ExactSizeIterator<Item = C> + Send,
        work: impl Fn(C) -> core::result::Result<(), E> + Sync,
    ) -> core::result::Result<(), E> {
        let (_shared, result) = self.for_each(wanted, parts, || (), |(), _, part| work(part));
        #[cfg(test)]
        if _shared {
            SHARED_SAMPLE_PASSES.with(|passes| passes.set(passes.get() + 1));
        }
        result
    }

    /// [`Self::for_each_part`] without threads.
    #[cfg(not(feature = "std"))]
    pub(super) fn for_each_part<C, E>(
        &self,
        _wanted: usize,
        mut parts: impl ExactSizeIterator<Item = C>,
        work: impl Fn(C) -> core::result::Result<(), E>,
    ) -> core::result::Result<(), E> {
        parts.try_for_each(work)
    }

    /// The threads worth giving `samples` samples of work done once for each
    /// sample, counting the calling thread.
    pub(super) fn for_samples(&self, samples: usize) -> usize {
        (samples / self.grain.samples).max(1)
    }

    /// Run `work` on every item of `items` in order, with its index, on the
    /// calling thread and on up to `wanted - 1` spare threads, each holding
    /// the state `state` makes. Threads take items in order, and after a
    /// failure none takes an item beyond the earliest failing one, while
    /// every item before it still runs; the error returned is that of the
    /// earliest failing item, as the serial loop returns. Also returns
    /// whether a spare thread was taken.
    #[cfg(feature = "std")]
    fn for_each<C: Send, S, E: Send>(
        &self,
        wanted: usize,
        items: impl ExactSizeIterator<Item = C> + Send,
        state: impl Fn() -> S + Sync,
        work: impl Fn(&mut S, usize, C) -> core::result::Result<(), E> + Sync,
    ) -> (bool, core::result::Result<(), E>) {
        let helpers = self.acquire(wanted.min(items.len()).saturating_sub(1));
        let result = self.run(helpers, items, state, work);
        self.release(helpers);
        (helpers > 0, result)
    }

    /// Run `work` as [`Self::for_each`] does, on `helpers` threads already
    /// taken.
    #[cfg(feature = "std")]
    fn run<C: Send, S, E: Send>(
        &self,
        helpers: usize,
        items: impl ExactSizeIterator<Item = C> + Send,
        state: impl Fn() -> S + Sync,
        work: impl Fn(&mut S, usize, C) -> core::result::Result<(), E> + Sync,
    ) -> core::result::Result<(), E> {
        let helpers = helpers.min(items.len().saturating_sub(1));
        if helpers == 0 {
            return serial(items, state, work);
        }
        let queue = Queue::new(items);
        let earliest_failure = AtomicUsize::new(usize::MAX);
        let failure = Mutex::new(None::<(usize, E)>);
        let worker = || {
            let mut state = state();
            loop {
                let Some((index, item)) = queue.next() else {
                    break;
                };
                if index > earliest_failure.load(Ordering::SeqCst) {
                    break;
                }
                if let Err(error) = work(&mut state, index, item) {
                    let mut failure = failure.lock().unwrap_or_else(PoisonError::into_inner);
                    if failure
                        .as_ref()
                        .is_none_or(|(earliest, _)| index < *earliest)
                    {
                        *failure = Some((index, error));
                    }
                    earliest_failure.fetch_min(index, Ordering::SeqCst);
                }
            }
        };
        #[cfg(test)]
        let counts = Mutex::new(TestCounts::default());
        let helper = || {
            // A job of rayon's pool may run on a thread that is itself in
            // the middle of other counted work, so it keeps only its own
            // counts and leaves the thread's as it found them.
            #[cfg(test)]
            let before = TestCounts::take();
            worker();
            #[cfg(test)]
            {
                let own = TestCounts::take();
                before.give();
                counts
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .add(own);
            }
        };
        // A tile worker never joins the pool: the decode's calling thread
        // may itself be one of the pool's threads, waiting for its tile
        // workers where it cannot run the pool's jobs, so a tile worker
        // waiting for jobs of that pool could wait for ever.
        #[cfg(feature = "parallel")]
        let pooled = std::thread::current().id() == self.caller && pool_holds(helpers);
        #[cfg(not(feature = "parallel"))]
        let pooled = false;
        if pooled {
            #[cfg(feature = "parallel")]
            rayon::in_place_scope(|scope| {
                for _ in 0..helpers {
                    if !self.admit() {
                        break;
                    }
                    scope.spawn(|_| self.working(helper));
                }
                worker();
            });
        } else {
            std::thread::scope(|scope| {
                for _ in 0..helpers {
                    if !self.spawn(scope, helper) {
                        break;
                    }
                }
                worker();
            });
        }
        #[cfg(test)]
        counts
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .give();
        match failure.into_inner().unwrap_or_else(PoisonError::into_inner) {
            Some((_, error)) => Err(error),
            None => Ok(()),
        }
    }

    /// Share a level with a custom line kernel and its sample predicate.
    pub(super) fn synthesise_level<T: Copy + Default + Send + Sync>(
        &self,
        plane: &mut [T],
        level: Level,
        line: impl Fn(
            &mut [T],
            usize,
            transform::TransformBand,
            &mut [T],
        ) -> core::result::Result<(), transform::TransformError>
        + Sync,
        finite: Option<fn(&T) -> bool>,
    ) -> Option<core::result::Result<(), transform::TransformError>> {
        self.synthesise_level_with(
            plane,
            level,
            line,
            |samples| finite.is_none_or(|test| samples.iter().all(test)),
            None,
        )
    }

    /// Apply one level of whole-plane synthesis to `plane` on the calling
    /// thread and spare threads, as the transform crate's plane forms
    /// apply it, or return `None`, leaving `plane` unchanged, when the level
    /// is too small to share or no thread is spare. `line` synthesises one
    /// line exactly as the plane form synthesises each row and column; rows
    /// go first, shared among threads in bands, and then columns, shared in
    /// groups. Each line's result depends on that line alone, so the samples
    /// equal the plane form's whatever thread synthesises each line.
    /// `valid` checks each input row and each output column, as the 9-7
    /// plane forms require. Once synthesis starts, storage failures are
    /// errors too, as a retry would transform some rows twice.
    #[cfg(feature = "std")]
    pub(super) fn synthesise_level_with<T: Copy + Default + Send + Sync>(
        &self,
        plane: &mut [T],
        level: Level,
        line: impl Fn(
            &mut [T],
            usize,
            transform::TransformBand,
            &mut [T],
        ) -> core::result::Result<(), transform::TransformError>
        + Sync,
        valid: impl Fn(&[T]) -> bool + Sync,
        transpose: Option<Transpose<T>>,
    ) -> Option<core::result::Result<(), transform::TransformError>> {
        let Level {
            width,
            height,
            stride,
            ..
        } = level;
        let wanted = width
            .checked_mul(height)?
            .checked_div(self.grain.samples)?
            .min(width / self.grain.columns)
            .min(height);
        if wanted < 2 || stride < width {
            return None;
        }
        let end = height
            .checked_sub(1)?
            .checked_mul(stride)?
            .checked_add(width)?;
        let plane = plane.get_mut(..end)?;
        let helpers = self.acquire(wanted - 1);
        if helpers == 0 {
            return None;
        }
        #[cfg(test)]
        SHARED_LEVELS.with(|levels| levels.set(levels.get() + 1));
        let result = synthesise_shared(self, plane, level, helpers + 1, &line, valid, transpose);
        self.release(helpers);
        result
    }

    /// [`Self::synthesise_level_with`] without threads: the caller synthesises
    /// every level serially.
    #[cfg(not(feature = "std"))]
    pub(super) fn synthesise_level_with<T>(
        &self,
        _plane: &mut [T],
        _level: Level,
        _line: impl Fn(
            &mut [T],
            usize,
            transform::TransformBand,
            &mut [T],
        ) -> core::result::Result<(), transform::TransformError>,
        _valid: impl Fn(&[T]) -> bool,
        _transpose: Option<Transpose<T>>,
    ) -> Option<core::result::Result<(), transform::TransformError>> {
        None
    }
}

/// The acceleration crate's checked stripe transpose for a sample type.
pub(super) type Transpose<T> = fn(
    &[T],
    usize,
    usize,
    usize,
    usize,
    usize,
    &mut [T],
    usize,
) -> core::result::Result<(), emuella_j2k_accel::TransposeError>;

/// [`Threads::synthesise_level_with`] on `threads` threads, counting the calling
/// thread, of which all but the calling thread are taken.
#[cfg(feature = "std")]
fn synthesise_shared<T, L>(
    threads_of: &Threads,
    plane: &mut [T],
    level: Level,
    threads: usize,
    line: &L,
    valid: impl Fn(&[T]) -> bool + Sync,
    transpose: Option<Transpose<T>>,
) -> Option<core::result::Result<(), transform::TransformError>>
where
    T: Copy + Default + Send + Sync,
    L: Fn(
            &mut [T],
            usize,
            transform::TransformBand,
            &mut [T],
        ) -> core::result::Result<(), transform::TransformError>
        + Sync,
{
    let Level {
        width,
        height,
        stride,
        horizontal,
        vertical,
    } = level;
    let non_finite = transform::TransformError::NonFiniteSample { index: 0 };
    let helpers = threads - 1;
    // The column groups' row references are reserved before any sample
    // changes, so that a failed reservation leaves the plane to the
    // serial synthesis.
    let columns = width.div_ceil(threads);
    let mut groups: Vec<Vec<&mut [T]>> = Vec::new();
    groups.try_reserve_exact(width.div_ceil(columns)).ok()?;
    for _ in 0..width.div_ceil(columns) {
        let mut group = Vec::new();
        group.try_reserve_exact(height).ok()?;
        groups.push(group);
    }

    let rows = threads_of.run(
        helpers,
        plane.chunks_mut(height.div_ceil(threads) * stride),
        Vec::new,
        |read, _, band| {
            resize_transform_scratch(read, width)?;
            for row in band.chunks_mut(stride) {
                let row = &mut row[..width];
                if !valid(row) {
                    return Err(non_finite);
                }
                line(row, horizontal.0, horizontal.1, read)?;
            }
            Ok(())
        },
    );
    if let Err(error) = rows {
        return Some(Err(error));
    }

    for row in plane.chunks_mut(stride) {
        let mut rest = &mut row[..width];
        for group in &mut groups {
            let split = columns.min(rest.len());
            let (part, tail) = core::mem::take(&mut rest).split_at_mut(split);
            group.push(part);
            rest = tail;
        }
    }
    // Gather adjacent columns on each visit to a row. Each worker keeps
    // the same two buffers for every group it takes at this level.
    let transpose = transpose.filter(|_| {
        emuella_j2k_accel::transpose_backend() != emuella_j2k_accel::TransposeBackend::Scalar
    });
    let columns = threads_of.run(
        helpers,
        groups.into_iter(),
        || (Vec::new(), Vec::new()),
        |(strip, work), _, mut group| {
            let group_width = group.first().map_or(0, |part| part.len());
            if group_width == 0 {
                return Ok(());
            }
            resize_transform_scratch(work, height)?;
            let (strip_width, pitch) = prepare_column_strip(strip, height, group_width)?;
            let mut x_base = 0;
            while x_base < group_width {
                let n = strip_width.min(group_width - x_base);
                let columns = x_base..x_base + n;
                transfer_strip::<true, _>(
                    &mut group,
                    columns.clone(),
                    strip,
                    pitch,
                    work,
                    transpose,
                )?;
                for lane in 0..n {
                    let column = &mut strip[lane * pitch..lane * pitch + height];
                    line(column, vertical.0, vertical.1, work)?;
                    if !valid(column) {
                        return Err(non_finite);
                    }
                }
                transfer_strip::<false, _>(&mut group, columns, strip, pitch, work, transpose)?;
                x_base += n;
            }
            Ok(())
        },
    );
    Some(columns)
}

/// Gather into the strip or scatter back to the disjoint parts of each row.
/// Between line transforms, the work line can stage a small contiguous tile
/// for the checked transpose kernel. Short strips and shorter work lines use
/// the direct copy, including the single column after a refused strip growth.
#[cfg(feature = "std")]
fn transfer_strip<const GATHER: bool, T: Copy>(
    group: &mut [&mut [T]],
    columns: core::ops::Range<usize>,
    strip: &mut [T],
    pitch: usize,
    work: &mut [T],
    transpose: Option<Transpose<T>>,
) -> core::result::Result<(), transform::TransformError> {
    const WIDTH: usize = 16;
    const ROWS: usize = 32;
    if let Some(transpose) = transpose
        && columns.len() == WIDTH
        && work.len() >= WIDTH * ROWS
    {
        let tile = &mut work[..WIDTH * ROWS];
        for (index, rows) in group.chunks_mut(ROWS).enumerate() {
            let height = rows.len();
            let strip = &mut strip[index * ROWS..];
            if GATHER {
                for (row, target) in rows.iter().zip(tile.as_chunks_mut::<WIDTH>().0) {
                    target.copy_from_slice(&row[columns.clone()]);
                }
                transpose(tile, WIDTH, WIDTH, height, 0, WIDTH, strip, pitch)
                    .map_err(|_| transform::TransformError::SizeOverflow)?;
            } else {
                transpose(strip, pitch, height, WIDTH, 0, height, tile, WIDTH)
                    .map_err(|_| transform::TransformError::SizeOverflow)?;
                for (row, source) in rows.iter_mut().zip(tile.as_chunks::<WIDTH>().0) {
                    row[columns.clone()].copy_from_slice(source);
                }
            }
        }
    } else {
        for (y, row) in group.iter_mut().enumerate() {
            for (lane, sample) in row[columns.clone()].iter_mut().enumerate() {
                let slot = &mut strip[lane * pitch + y];
                if GATHER {
                    *slot = *sample;
                } else {
                    *sample = *slot;
                }
            }
        }
    }
    Ok(())
}

/// Reserve one column before attempting to grow it into a strip. A failed
/// growth leaves that column usable, even after the row pass has run.
#[cfg(feature = "std")]
fn prepare_column_strip<T: Copy + Default>(
    strip: &mut Vec<T>,
    height: usize,
    columns: usize,
) -> core::result::Result<(usize, usize), transform::TransformError> {
    if strip.is_empty() {
        resize_transform_scratch(strip, height)?;
    }
    let width = columns.min(match height {
        ..=16_384 => 16,
        16_385..=65_536 => 4,
        _ => 1,
    });
    if width > 1 {
        // Pad aligned columns to reduce cache conflicts. The two height
        // caps bound the product, including padding, to 262,160 samples.
        let pitch = height + usize::from(height.is_multiple_of(8));
        if resize_transform_scratch(strip, width * pitch).is_ok() {
            return Ok((width, pitch));
        }
    }
    Ok((1, height))
}

/// One level of whole-plane synthesis: the plane's leading `width` by
/// `height` samples at row stride `stride`, with each row's and each
/// column's low-pass sample count and first band.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(super) struct Level {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) stride: usize,
    pub(super) horizontal: (usize, transform::TransformBand),
    pub(super) vertical: (usize, transform::TransformBand),
}

/// Whether rayon's current pool can run `helpers` jobs beside the calling
/// thread, which, when it is one of the pool's threads, works on its own
/// share. Otherwise the decode starts its own threads, so that a budget
/// above the pool's size is still honoured.
#[cfg(feature = "parallel")]
fn pool_holds(helpers: usize) -> bool {
    let pool = rayon::current_num_threads();
    let others = if rayon::current_thread_index().is_some() {
        pool.saturating_sub(1)
    } else {
        pool
    };
    helpers <= others
}

/// Take up to `wanted` from `count`, returning how many were taken.
#[cfg(feature = "std")]
fn take(count: &AtomicUsize, wanted: usize) -> usize {
    let mut current = count.load(Ordering::SeqCst);
    loop {
        let taken = current.min(wanted);
        if taken == 0 {
            return 0;
        }
        match count.compare_exchange_weak(
            current,
            current - taken,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => return taken,
            Err(actual) => current = actual,
        }
    }
}

/// Run `work` on every item of `items` in order on the calling thread,
/// stopping at the first failure.
fn serial<C, S, E>(
    items: impl Iterator<Item = C>,
    state: impl Fn() -> S,
    work: impl Fn(&mut S, usize, C) -> core::result::Result<(), E>,
) -> core::result::Result<(), E> {
    let mut state = state();
    for (index, item) in items.enumerate() {
        work(&mut state, index, item)?;
    }
    Ok(())
}

/// A decode's shared state, which every thread of the decode may update.
pub(super) struct Shared<D>(
    #[cfg(feature = "std")] Mutex<D>,
    #[cfg(not(feature = "std"))] core::cell::RefCell<D>,
);

impl<D> Shared<D> {
    pub(super) fn new(data: D) -> Self {
        #[cfg(feature = "std")]
        return Self(Mutex::new(data));
        #[cfg(not(feature = "std"))]
        return Self(core::cell::RefCell::new(data));
    }

    /// Run `update` on the state while no other thread does.
    pub(super) fn with<R>(&self, update: impl FnOnce(&mut D) -> R) -> R {
        #[cfg(feature = "std")]
        return update(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
        #[cfg(not(feature = "std"))]
        return update(&mut self.0.borrow_mut());
    }
}

/// The items of [`Threads::run`], which threads take in order: each from a
/// slot of its own, by a count they share, so that a thread taking an item
/// seldom waits for another, or, when the slots cannot be reserved, from the
/// items themselves under a lock.
#[cfg(feature = "std")]
enum Queue<I: Iterator> {
    Slots {
        taken: AtomicUsize,
        slots: Vec<Mutex<Option<I::Item>>>,
    },
    Items(Mutex<core::iter::Enumerate<I>>),
}

#[cfg(feature = "std")]
impl<I: ExactSizeIterator> Queue<I> {
    fn new(items: I) -> Self {
        let mut slots = Vec::new();
        if slots.try_reserve_exact(items.len()).is_err() {
            return Self::Items(Mutex::new(items.enumerate()));
        }
        slots.extend(items.map(|item| Mutex::new(Some(item))));
        Self::Slots {
            taken: AtomicUsize::new(0),
            slots,
        }
    }

    /// The next item not yet taken, with its index.
    fn next(&self) -> Option<(usize, I::Item)> {
        match self {
            Self::Slots { taken, slots } => {
                let index = taken.fetch_add(1, Ordering::Relaxed);
                let item = slots
                    .get(index)?
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take()?;
                Some((index, item))
            }
            Self::Items(items) => items.lock().unwrap_or_else(PoisonError::into_inner).next(),
        }
    }
}

/// The per-thread test counters of [`super`] that a thread sharing a tile's
/// work adds to, handed back to the thread that shared it.
#[cfg(all(test, feature = "std"))]
#[derive(Default)]
struct TestCounts {
    code_blocks: usize,
    ht_code_blocks: usize,
    empty_segment_code_blocks: usize,
}

#[cfg(all(test, feature = "std"))]
impl TestCounts {
    /// Take this thread's counts.
    fn take() -> Self {
        Self {
            code_blocks: DECODED_CODE_BLOCKS.with(|count| count.replace(0)),
            ht_code_blocks: DECODED_HT_CODE_BLOCKS.with(|count| count.replace(0)),
            empty_segment_code_blocks: EMPTY_SEGMENT_CODE_BLOCKS.with(|count| count.replace(0)),
        }
    }

    fn add(&mut self, other: Self) {
        self.code_blocks += other.code_blocks;
        self.ht_code_blocks += other.ht_code_blocks;
        self.empty_segment_code_blocks += other.empty_segment_code_blocks;
    }

    /// Add these counts to this thread's.
    fn give(self) {
        DECODED_CODE_BLOCKS.with(|count| count.set(count.get() + self.code_blocks));
        DECODED_HT_CODE_BLOCKS.with(|count| count.set(count.get() + self.ht_code_blocks));
        EMPTY_SEGMENT_CODE_BLOCKS
            .with(|count| count.set(count.get() + self.empty_segment_code_blocks));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so failures reproduce.
    struct Samples(u64);

    impl Samples {
        fn next(&mut self, magnitude: i64) -> i64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let span = u64::try_from(2 * magnitude + 1).unwrap();
            i64::try_from((self.0 >> 33) % span).unwrap() - magnitude
        }
    }

    fn level(width: usize, height: usize, stride: usize, x0: usize, y0: usize) -> Level {
        let edges = transform::Reversible53Edges::from_tile_origin(x0, y0, width, height);
        Level {
            width,
            height,
            stride,
            horizontal: (edges.horizontal_low_samples, edges.horizontal_first),
            vertical: (edges.vertical_low_samples, edges.vertical_first),
        }
    }

    /// Levels large enough to share at the built-in grain, with several
    /// column groups, and small ones shared at the finest grain, at both
    /// origin parities and with padded strides.
    fn shapes() -> Vec<(usize, usize, usize, bool)> {
        let mut shapes = vec![
            (515, 301, 515, false),
            (300, 513, 307, false),
            // A padded column pitch, full strips and one-column tails.
            (129, 32, 137, true),
        ];
        for width in 1..=9 {
            for height in 1..=9 {
                shapes.push((width, height, width + height % 2, true));
            }
        }
        shapes
    }

    fn shared<T: Copy + Default + Send + Sync>(
        threads: usize,
        fine: bool,
        plane: &mut [T],
        level: Level,
        line: impl Fn(
            &mut [T],
            usize,
            transform::TransformBand,
            &mut [T],
        ) -> core::result::Result<(), transform::TransformError>
        + Sync,
        valid: impl Fn(&[T]) -> bool + Sync,
        transpose: Option<Transpose<T>>,
    ) -> Option<core::result::Result<(), transform::TransformError>> {
        FINE_GRAIN.with(|grain| grain.set(fine));
        let threads = Threads::new(threads);
        FINE_GRAIN.with(|grain| grain.set(false));
        let result = threads.synthesise_level_with(plane, level, line, valid, transpose);
        assert_eq!(take(&threads.spare, usize::MAX) + 1, 4, "threads returned");
        result
    }

    #[test]
    fn column_strip_bounds_include_pitch_padding_and_stop_at_one_line() {
        for (height, columns, width, pitch) in [
            (8, 1, 1, 8),
            (8, 3, 3, 9),
            (16_383, 64, 16, 16_383),
            (16_384, 64, 16, 16_385),
            (16_385, 64, 4, 16_385),
            (65_536, 64, 4, 65_537),
            (65_537, 64, 1, 65_537),
            (65_544, 64, 1, 65_544),
        ] {
            let mut strip = Vec::<f64>::new();
            let shape = prepare_column_strip(&mut strip, height, columns).unwrap();
            assert_eq!(shape, (width, pitch));
            assert_eq!(strip.len(), width * pitch);
            assert!((strip.len() - height) * size_of::<f64>() < 2 * 1024 * 1024);
        }
    }

    /// Exercise both transfer directions independently of the processor's
    /// selected backend. The row and strip padding must survive short tiles.
    #[test]
    fn tiled_and_direct_transfers_preserve_sample_bits_and_padding() {
        let stride = 23;
        for (height, width) in [
            (511, 16),
            (512, 16),
            (513, 16),
            (543, 16),
            (544, 15),
            (544, 1),
        ] {
            let columns = 3..3 + width;
            let bits = |index: usize| u32::try_from(index).unwrap().wrapping_mul(0x9e37_79b9);
            for transpose in [None, f32::TRANSPOSE] {
                let mut plane: Vec<_> = (0..stride * height)
                    .map(|i| f32::from_bits(bits(i)))
                    .collect();
                let mut group: Vec<_> = plane.chunks_mut(stride).collect();
                let mut work = vec![0.0; height];
                let mut strip = Vec::new();
                let (_, pitch) = prepare_column_strip(&mut strip, height, width).unwrap();
                transfer_strip::<true, _>(
                    &mut group,
                    columns.clone(),
                    &mut strip,
                    pitch,
                    &mut work,
                    transpose,
                )
                .unwrap();
                for (x, column) in columns.clone().zip(strip.chunks_mut(pitch)) {
                    for (y, sample) in column[..height].iter_mut().enumerate() {
                        let original = bits(y * stride + x);
                        assert_eq!(sample.to_bits(), original);
                        *sample = f32::from_bits(!original);
                    }
                    assert!(column[height..].iter().all(|sample| sample.to_bits() == 0));
                }
                work.fill(f32::NAN);
                transfer_strip::<false, _>(
                    &mut group,
                    columns.clone(),
                    &mut strip,
                    pitch,
                    &mut work,
                    transpose,
                )
                .unwrap();
                for (i, sample) in plane.iter().enumerate() {
                    let expected = if columns.contains(&(i % stride)) {
                        !bits(i)
                    } else {
                        bits(i)
                    };
                    assert_eq!(sample.to_bits(), expected);
                }
            }
        }
    }

    #[test]
    fn finite_reduction_rejects_non_finite_lanes_and_tails() {
        let mut narrow = [f32::MAX; 33];
        let mut wide = [f64::MIN; 33];
        assert!(f32::all_finite(&narrow));
        assert!(f64::all_finite(&wide));
        for i in 0..narrow.len() {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                narrow[i] = bad;
                wide[i] = f64::from(bad);
                assert!(!f32::all_finite(&narrow));
                assert!(!f64::all_finite(&wide));
            }
            narrow[i] = -0.0;
            wide[i] = -0.0;
        }
    }

    /// Test both tall cases with the same padded plane geometry. With
    /// four groups of up to five columns the four-column strips have tails.
    #[test]
    fn tall_bounded_columns_equal_checked_synthesis() {
        let mut samples = Samples(7);
        let (width, stride) = (17, 19);
        for height in [16_392, 65_544] {
            let level = level(width, height, stride, 1, 1);
            let config = transform::Reversible53Config {
                width,
                height,
                stride,
                edges: transform::Reversible53Edges::from_tile_origin(1, 1, width, height),
                sample_range: transform::ComponentSampleRange::signed(32),
            };
            let mut plane: Vec<_> = (0..(height - 1) * stride + width)
                .map(|_| i32::try_from(samples.next(1 << 15)).unwrap())
                .collect();
            let mut expected = plane.clone();
            transform::inverse_reversible_5_3(
                &mut expected,
                config,
                &mut vec![0; config.scratch_len()],
            )
            .unwrap();
            assert_eq!(
                shared(
                    4,
                    true,
                    &mut plane,
                    level,
                    transform::inverse_reversible_5_3_line_bounded,
                    |_| true,
                    Some(emuella_j2k_accel::transpose_i32_stripe),
                ),
                Some(Ok(()))
            );
            assert_eq!(plane, expected);
        }
    }

    /// Each horizontal line is valid. Its reconstructed samples cause
    /// overflow only when the vertical pass combines the two bands.
    #[test]
    fn shared_columns_refuse_overflow_after_finite_rows() {
        let (width, height) = (129, 513);
        let level = level(width, height, width, 0, 0);
        let (low, first) = level.horizontal;
        let mut integers = vec![0; width * height];
        let mut reals = vec![0.0; width * height];
        let mut narrow = vec![0.0; width * height];
        for y in 0..height {
            let start = y * width;
            let upper = y < level.vertical.0;
            integers[start..start + low].fill(if upper { i32::MIN } else { 1 });
            let magnitude = f64::MAX / 5.0;
            reals[start..start + low].fill(if upper { magnitude } else { -magnitude });
            let magnitude = f32::MAX / 5.0;
            narrow[start..start + low].fill(if upper { magnitude } else { -magnitude });
        }
        for y in [0, level.vertical.0] {
            let row = y * width..(y + 1) * width;
            let mut integer = integers[row.clone()].to_vec();
            transform::inverse_reversible_5_3_line(&mut integer, low, first, &mut vec![0; width])
                .unwrap();
            let mut real = reals[row.clone()].to_vec();
            transform::inverse_irreversible_9_7_f64_line(
                &mut real,
                low,
                first,
                &mut vec![0.0; width],
            )
            .unwrap();
            assert!(real.iter().all(|v| v.is_finite()));
            let mut single = narrow[row].to_vec();
            transform::inverse_irreversible_9_7_f32_line(
                &mut single,
                low,
                first,
                &mut vec![0.0; width],
            )
            .unwrap();
            assert!(single.iter().all(|v| v.is_finite()));
        }
        assert_eq!(
            shared(
                4,
                true,
                &mut integers,
                level,
                transform::inverse_reversible_5_3_line,
                |_| true,
                Some(emuella_j2k_accel::transpose_i32_stripe),
            ),
            Some(Err(transform::TransformError::ArithmeticOverflow))
        );
        assert_eq!(
            shared(
                4,
                true,
                &mut reals,
                level,
                transform::inverse_irreversible_9_7_f64_line,
                f64::all_finite,
                f64::TRANSPOSE,
            ),
            Some(Err(transform::TransformError::NonFiniteSample { index: 0 }))
        );
        assert_eq!(
            shared(
                4,
                true,
                &mut narrow,
                level,
                transform::inverse_irreversible_9_7_f32_line,
                f32::all_finite,
                f32::TRANSPOSE,
            ),
            Some(Err(transform::TransformError::NonFiniteSample { index: 0 }))
        );
    }

    /// A shared level of 5-3 synthesis equals the plane form, and fails
    /// where it fails; levels too small to share are left to the caller.
    #[test]
    fn shared_reversible_levels_equal_the_plane_form() {
        let mut samples = Samples(3);
        let mut refusals = 0;
        for (width, height, stride, fine) in shapes() {
            for (x0, y0) in [(0, 0), (1, 1), (0, 1)] {
                for magnitude in [1 << 20, i64::from(i32::MAX)] {
                    let level = level(width, height, stride, x0, y0);
                    let plane: Vec<i32> = (0..stride * height)
                        .map(|_| i32::try_from(samples.next(magnitude)).unwrap())
                        .collect();
                    let config = transform::Reversible53Config {
                        width,
                        height,
                        stride,
                        edges: transform::Reversible53Edges::from_tile_origin(
                            x0, y0, width, height,
                        ),
                        sample_range: transform::ComponentSampleRange::signed(32),
                    };
                    let mut whole = plane.clone();
                    let mut scratch = vec![0; config.scratch_len()];
                    let expected =
                        transform::inverse_reversible_5_3(&mut whole, config, &mut scratch);
                    let mut lines = plane;
                    let context = (width, height, stride, x0, y0, magnitude);
                    let Some(actual) = shared(
                        4,
                        fine,
                        &mut lines,
                        level,
                        transform::inverse_reversible_5_3_line,
                        |_| true,
                        Some(emuella_j2k_accel::transpose_i32_stripe),
                    ) else {
                        assert!(width < 2 || height < 2, "{context:?}");
                        continue;
                    };
                    assert_eq!(actual, expected, "{context:?}");
                    if expected.is_ok() {
                        assert_eq!(lines, whole, "{context:?}");
                    } else {
                        refusals += 1;
                    }
                }
            }
        }
        assert!(refusals > 0);
    }

    /// A shared level of 9-7 synthesis equals the plane forms bit for bit
    /// in `f32` and `f64`, and fails where they fail on a non-finite sample.
    #[test]
    fn shared_irreversible_levels_equal_the_plane_forms() {
        let mut samples = Samples(4);
        let mut refusals = 0;
        for (width, height, stride, fine) in shapes() {
            for (x0, y0) in [(0, 0), (1, 1), (1, 0)] {
                for poison in [None, Some(f32::NAN), Some(f32::INFINITY)] {
                    let level = level(width, height, stride, x0, y0);
                    let config = transform::Irreversible97Config {
                        width,
                        height,
                        stride,
                        edges: transform::Irreversible97Edges::from_tile_origin(
                            x0, y0, width, height,
                        ),
                    };
                    #[allow(clippy::cast_precision_loss)]
                    let mut narrow: Vec<f32> = (0..stride * height)
                        .map(|_| samples.next(1 << 20) as f32 / 7.0)
                        .collect();
                    if let Some(poison) = poison {
                        let last = (height - 1) * stride + width - 1;
                        narrow[last / 2] = poison;
                    }
                    let wide: Vec<f64> = narrow.iter().map(|sample| f64::from(*sample)).collect();
                    let context = (width, height, stride, x0, y0, poison);

                    let mut whole = narrow.clone();
                    let mut scratch = vec![0.0; config.scratch_len()];
                    let expected =
                        transform::inverse_irreversible_9_7(&mut whole, config, &mut scratch);
                    let mut lines = narrow;
                    if let Some(actual) = shared(
                        4,
                        fine,
                        &mut lines,
                        level,
                        transform::inverse_irreversible_9_7_f32_line,
                        f32::all_finite,
                        f32::TRANSPOSE,
                    ) {
                        assert_eq!(actual.is_ok(), expected.is_ok(), "{context:?}");
                        refusals += usize::from(expected.is_err());
                        if expected.is_ok() {
                            let bits = |plane: &[f32]| {
                                plane
                                    .iter()
                                    .map(|sample| sample.to_bits())
                                    .collect::<Vec<_>>()
                            };
                            assert_eq!(bits(&lines), bits(&whole), "{context:?}");
                        }
                    } else {
                        assert!(width < 2 || height < 2, "{context:?}");
                    }

                    let mut whole = wide.clone();
                    let mut scratch = vec![0.0; config.scratch_len()];
                    let expected =
                        transform::inverse_irreversible_9_7_f64(&mut whole, config, &mut scratch);
                    let mut lines = wide;
                    if let Some(actual) = shared(
                        4,
                        fine,
                        &mut lines,
                        level,
                        transform::inverse_irreversible_9_7_f64_line,
                        f64::all_finite,
                        f64::TRANSPOSE,
                    ) {
                        assert_eq!(actual.is_ok(), expected.is_ok(), "{context:?}");
                        refusals += usize::from(expected.is_err());
                        if expected.is_ok() {
                            let bits = |plane: &[f64]| {
                                plane
                                    .iter()
                                    .map(|sample| sample.to_bits())
                                    .collect::<Vec<_>>()
                            };
                            assert_eq!(bits(&lines), bits(&whole), "{context:?}");
                        }
                    }
                }
            }
        }
        assert!(refusals > 0);
    }

    /// Shared work runs on rayon's current pool when the pool has room for
    /// every helper beside the calling thread, here one of the pool's own,
    /// and otherwise on scoped threads of the decode's own.
    #[cfg(feature = "parallel")]
    #[test]
    fn helpers_join_the_pool_only_when_it_holds_them() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .build()
            .unwrap();
        pool.install(|| {
            assert!(pool_holds(2));
            assert!(!pool_holds(3));
        });
        // The budget's own thread may join the pool; any other thread, as
        // a tile worker is, never does.
        for (budget, made_by_caller, pooled) in
            [(3, true, true), (4, true, false), (3, false, false)]
        {
            let workers = Mutex::new(Vec::new());
            let elsewhere = (!made_by_caller).then(|| Threads::new(budget));
            let caller = pool.install(|| {
                let own;
                let threads = match &elsewhere {
                    Some(threads) => threads,
                    None => {
                        own = Threads::new(budget);
                        &own
                    }
                };
                let helpers = threads.acquire(budget - 1);
                threads
                    .run(
                        helpers,
                        0..256,
                        || (),
                        |(), _, _| {
                            let worker =
                                (rayon::current_thread_index(), std::thread::current().id());
                            workers.lock().unwrap().push(worker);
                            Ok::<_, ()>(())
                        },
                    )
                    .unwrap();
                threads.release(helpers);
                std::thread::current().id()
            });
            let workers = workers.into_inner().unwrap();
            assert_eq!(workers.len(), 256);
            // Only the pool's threads have an index; of those, a decode that
            // does not join the pool runs on the calling thread alone.
            assert!(
                workers.iter().all(|(index, id)| if pooled {
                    index.is_some()
                } else {
                    index.is_none() || *id == caller
                }),
                "budget {budget}, made by the caller: {made_by_caller}"
            );
        }
    }

    /// Spare threads are shared out but never exceeded, and a refusal ends
    /// the requests.
    #[test]
    fn threads_are_never_granted_beyond_the_limit() {
        let threads = Threads::new(5);
        assert_eq!(threads.acquire(3), 3);
        assert_eq!(threads.acquire(3), 1);
        assert_eq!(threads.acquire(1), 0);
        threads.release(2);
        assert_eq!(threads.acquire(usize::MAX), 2);
        threads.release(4);
        assert_eq!(Threads::new(0).acquire(1), 0);
        assert_eq!(Threads::new(1).acquire(1), 0);
        GRANTED_THREADS.with(|granted| granted.set(0));
        let refusing = Threads::new(3);
        GRANTED_THREADS.with(|granted| granted.set(usize::MAX));
        std::thread::scope(|scope| {
            assert_eq!(refusing.acquire(1), 1);
            assert!(!refusing.spawn(scope, || {}));
        });
        assert_eq!(refusing.acquire(1), 0);
    }
}
