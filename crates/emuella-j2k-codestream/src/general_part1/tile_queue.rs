//! The order in which the tile workers of one request take its tiles, and how
//! much packet state they hold together.

use super::*;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The tiles of one request, by position, that no worker has taken yet.
///
/// Workers take them in order. After a failure none is given out beyond the
/// earliest failing one, but every one before it still is, so the failure that
/// remains is the earliest, which is the one that a single thread finds.
///
/// A worker says how much a tile will hold before it decodes that tile. Where
/// that and what the other workers hold exceed the bound, the tile goes back,
/// for one of the others to take when it has finished, and the worker ends.
/// The work of counting is thus shared as the tiles are, no worker waits for
/// another, and a tile goes back at most once for each worker.
pub(super) struct TileQueue {
    tiles: usize,
    /// The most bytes that workers hold together, unless one tile alone holds
    /// more.
    bound: u64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The first tile that has never been taken.
    next: usize,
    /// Tiles that went back.
    returned: Vec<usize>,
    /// Bytes held for the tiles that workers have.
    held: u64,
    failure: Option<(usize, CodestreamError)>,
}

/// Bytes counted as held for one tile, until this is dropped.
pub(super) struct Held<'a> {
    queue: &'a TileQueue,
    bytes: u64,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.queue.lock().held -= self.bytes;
    }
}

impl TileQueue {
    pub(super) fn new(tiles: usize, bound: u64) -> Self {
        Self {
            tiles,
            bound,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Take the first tile left.
    pub(super) fn take(&self) -> Option<usize> {
        let mut state = self.lock();
        let last = state.failure.as_ref().map_or(self.tiles, |(at, _)| *at);
        let returned = state.returned.iter().enumerate();
        if let Some((slot, tile)) = returned.min_by_key(|(_, tile)| **tile) {
            // Every tile that went back is before `next`.
            let tile = *tile;
            return (tile < last).then(|| state.returned.swap_remove(slot));
        }
        let tile = state.next;
        (tile < last).then(|| {
            state.next += 1;
            tile
        })
    }

    /// Count `bytes` as held for `tile`, or put it back and return `None` when
    /// they do not fit beside what other workers hold. The caller then takes
    /// no further tile: a worker that holds some is still to take one.
    pub(super) fn hold(&self, tile: usize, bytes: u64) -> Option<Held<'_>> {
        let mut state = self.lock();
        let held = state.held.saturating_add(bytes);
        if state.held != 0 && held > self.bound {
            state.returned.push(tile);
            return None;
        }
        state.held = held;
        Some(Held { queue: self, bytes })
    }

    /// Record that `tile` failed with `error`.
    pub(super) fn fail(&self, tile: usize, error: CodestreamError) {
        let mut state = self.lock();
        if state.failure.as_ref().is_none_or(|(at, _)| tile < *at) {
            state.failure = Some((tile, error));
        }
    }

    /// The outcome once every worker has ended.
    pub(super) fn finish(self) -> Result<()> {
        let state = self
            .state
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        state.failure.map_or(Ok(()), |(_, error)| Err(error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_that_does_not_fit_goes_back_to_a_worker_that_holds_some() {
        let queue = TileQueue::new(4, 10);
        assert_eq!((queue.take(), queue.take()), (Some(0), Some(1)));
        let first = queue.hold(0, 6).unwrap();
        assert!(queue.hold(1, 5).is_none());
        assert_eq!(queue.take(), Some(1));
        let second = queue.hold(1, 4).unwrap();
        assert_eq!((queue.take(), queue.take()), (Some(2), Some(3)));
        // The first of those that went back comes next.
        assert!(queue.hold(3, 1).is_none());
        assert!(queue.hold(2, 1).is_none());
        // What a tile needs that its decode refuses counts for nothing.
        assert!(queue.hold(4, 0).is_some());
        drop((first, second));
        assert_eq!(queue.take(), Some(2));
        // One tile is let through alone, whatever it holds.
        let alone = queue.hold(2, 11).unwrap();
        assert_eq!(queue.take(), Some(3));
        assert!(queue.hold(3, 1).is_none());
        drop(alone);
        assert_eq!(queue.take(), Some(3));
        assert!(queue.hold(3, 1).is_some());
        assert_eq!(queue.take(), None);
        assert_eq!(queue.lock().held, 0);
        queue.finish().unwrap();
    }

    #[test]
    fn the_tiles_before_a_failure_are_still_taken() {
        let queue = TileQueue::new(9, 10);
        for tile in 0..5 {
            assert_eq!(queue.take(), Some(tile));
        }
        let held = queue.hold(0, 10).unwrap();
        for tile in [4, 1, 2] {
            assert!(queue.hold(tile, 1).is_none());
        }
        queue.fail(3, CodestreamError::SizeOverflow);
        queue.fail(5, invalid(None, None, "a later tile"));
        drop(held);
        assert_eq!((queue.take(), queue.take()), (Some(1), Some(2)));
        assert_eq!(queue.take(), None);
        queue.fail(2, invalid(None, None, "an earlier tile"));
        let failure = queue.finish().unwrap_err();
        assert!(matches!(failure, CodestreamError::InvalidMarker { .. }));
    }
}
