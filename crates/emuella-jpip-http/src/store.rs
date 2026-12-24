//! What all clients together may have worked out and kept.

use emuella_j2k::{J2kError, TileBins, WindowPlan};
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// Why something was not worked out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Others were in the way for too long, or the server stops.
    Busy,
    /// The image cannot be read, or needs more memory than the server may use.
    Broken,
}

impl From<J2kError> for Failure {
    fn from(_: J2kError) -> Self {
        Self::Broken
    }
}

/// The packets of tiles that were used last, and the plans that are in use.
/// Each may take half of the memory.
pub(crate) struct Store {
    state: Mutex<State>,
    changed: Condvar,
    most_bytes: usize,
    indexing: usize,
}

#[derive(Default)]
struct State {
    /// By target and tile.
    tiles: BTreeMap<(usize, u32), Kept>,
    tile_bytes: usize,
    plan_bytes: usize,
    /// How many threads look up packets, and how many make a plan. The results
    /// are not counted until they are done.
    indexing: usize,
    planning: usize,
    uses: u64,
    stopped: bool,
}

struct Kept {
    bins: Arc<TileBins>,
    bytes: usize,
    used: u64,
}

/// Which of the two kinds of work a thread is at.
#[derive(Clone, Copy)]
enum Work {
    Index,
    Plan,
}

impl State {
    fn at(&mut self, work: Work) -> &mut usize {
        match work {
            Work::Index => &mut self.indexing,
            Work::Plan => &mut self.planning,
        }
    }

    /// Forget what was used the longest ago, and by nobody now, until there is
    /// room.
    fn make_room(&mut self, bytes: usize, most: usize) -> bool {
        while self.tile_bytes + bytes > most {
            let unused = self
                .tiles
                .iter()
                .filter(|(_, kept)| Arc::strong_count(&kept.bins) == 1);
            let Some(key) = unused
                .min_by_key(|(_, kept)| kept.used)
                .map(|(key, _)| *key)
            else {
                return false;
            };
            if let Some(kept) = self.tiles.remove(&key) {
                self.tile_bytes -= kept.bytes;
            }
        }
        true
    }
}

struct Working<'a>(&'a Store, Work);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        *self.0.lock().at(self.1) -= 1;
        self.0.changed.notify_all();
    }
}

/// A plan whose memory is counted for as long as it is there.
pub(crate) struct Planned<'a> {
    pub plan: WindowPlan,
    bytes: usize,
    store: &'a Store,
}

impl Drop for Planned<'_> {
    fn drop(&mut self) {
        self.store.lock().plan_bytes -= self.bytes;
        self.store.changed.notify_all();
    }
}

impl Store {
    pub fn new(index_bytes: usize, indexing: usize) -> Self {
        Self {
            state: Mutex::default(),
            changed: Condvar::new(),
            most_bytes: index_bytes / 2,
            indexing: indexing.max(1),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// No thread waits any longer.
    pub fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    /// Wait until `ready` gives something. It hears whether time is up or the
    /// server stops, after which no more work may start.
    fn wait_for<'a, T>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        deadline: Instant,
        mut ready: impl FnMut(&mut State, bool) -> Option<T>,
    ) -> Result<(MutexGuard<'a, State>, T), Failure> {
        // Nothing tells that a tile is not in use any more.
        const LOOK_AGAIN: Duration = Duration::from_millis(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let over = state.stopped || left.is_zero();
            if let Some(result) = ready(&mut state, over) {
                return Ok((state, result));
            }
            if over {
                return Err(Failure::Busy);
            }
            let waited = self.changed.wait_timeout(state, left.min(LOOK_AGAIN));
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// The packets of a tile, which `find` finds when they are not there. A
    /// caller that has those of one tile must not ask for another.
    pub fn tile(
        &self,
        target: usize,
        tile: u32,
        deadline: Instant,
        find: impl FnOnce() -> Result<Option<TileBins>, J2kError>,
    ) -> Result<Option<Arc<TileBins>>, Failure> {
        let key = (target, tile);
        let (state, kept) = self.wait_for(self.lock(), deadline, |state, over| {
            state.uses += 1;
            if let Some(kept) = state.tiles.get_mut(&key) {
                kept.used = state.uses;
                return Some(Some(Arc::clone(&kept.bins)));
            }
            (!over && state.indexing < self.indexing).then(|| {
                state.indexing += 1;
                None
            })
        })?;
        drop(state);
        if kept.is_some() {
            return Ok(kept);
        }
        let working = Working(self, Work::Index);
        let Some(bins) = find()? else {
            return Ok(None);
        };
        // A little for the tile itself, so that not even empty ones are free.
        let bytes = 1024 + bins.packet_count().saturating_mul(16);
        if bytes > self.most_bytes {
            return Err(Failure::Broken);
        }
        let bins = Arc::new(bins);
        let (mut state, ()) = self.wait_for(self.lock(), deadline, |state, _| {
            state.make_room(bytes, self.most_bytes).then_some(())
        })?;
        let kept = Kept {
            bins: Arc::clone(&bins),
            bytes,
            used: state.uses,
        };
        state.tile_bytes += bytes;
        // Another thread may have found the same.
        if let Some(earlier) = state.tiles.insert(key, kept) {
            state.tile_bytes -= earlier.bytes;
        }
        drop(state);
        drop(working);
        Ok(Some(bins))
    }

    /// The plan that `make` makes, one at a time.
    pub fn plan(
        &self,
        deadline: Instant,
        make: impl FnOnce() -> Result<WindowPlan, J2kError>,
    ) -> Result<Planned<'_>, Failure> {
        let (state, ()) = self.wait_for(self.lock(), deadline, |state, over| {
            (!over && state.planning == 0).then(|| state.planning += 1)
        })?;
        drop(state);
        let _working = Working(self, Work::Plan);
        let plan = make()?;
        let bytes = 1024 + plan.tiles().len() * 4 + plan.run_count() * 40;
        if bytes > self.most_bytes {
            return Err(Failure::Broken);
        }
        let (mut state, ()) = self.wait_for(self.lock(), deadline, |state, _| {
            (state.plan_bytes + bytes <= self.most_bytes).then_some(())
        })?;
        state.plan_bytes += bytes;
        drop(state);
        Ok(Planned {
            plan,
            bytes,
            store: self,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_work_starts_when_time_is_up_or_the_server_stops() {
        let store = Store::new(1 << 20, 1);
        let later = Instant::now() + Duration::from_secs(600);
        let found = |deadline| {
            let (mut looked, mut planned) = (false, false);
            let tile = store.tile(0, 0, deadline, || {
                looked = true;
                Ok(None)
            });
            let plan = store.plan(deadline, || {
                planned = true;
                Err(J2kError::BufferTooSmall {
                    required: 1,
                    provided: 0,
                })
            });
            (looked, tile.err(), planned, plan.err())
        };
        let busy = (false, Some(Failure::Busy), false, Some(Failure::Busy));
        assert_eq!(found(later), (true, None, true, Some(Failure::Broken)));
        assert_eq!(found(Instant::now()), busy);
        store.stop();
        assert_eq!(found(later), busy);
    }
}
