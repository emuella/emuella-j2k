//! What a [`crate::GeneralPart1Source`] keeps between requests: a plan of
//! each tile's packets and code-blocks, learned as requests decode the tile,
//! and the storage a decode allocates, kept for the next request. Both are
//! bounded by retained bytes. A request decoded from what was kept computes
//! every sample exactly as a fresh decode does: the plan holds the outcome of
//! the same parse of the same, unchanged source bytes, and kept storage is
//! cleared to the state fresh storage starts in before each use.
//!
//! Without the `std` feature nothing is kept and every request decodes
//! afresh.

#![cfg_attr(not(feature = "std"), allow(dead_code))]

use super::*;
use alloc::sync::Arc;

/// Most bytes of tile plans a [`crate::GeneralPart1Source`] keeps between
/// requests, counted by the capacity of their storage. A plan larger than
/// this is used for its request and not kept; otherwise the least recently
/// used plans make room for it.
pub const GENERAL_PART1_RETAINED_PLAN_BYTES: u64 = 16 << 20;

/// Most bytes of decode storage, counted by capacity, that a
/// [`crate::GeneralPart1Source`] keeps between requests: coefficient planes
/// and per-thread code-block and synthesis scratch. Storage returned beyond
/// this is released.
pub const GENERAL_PART1_RETAINED_WORKSPACE_BYTES: u64 = 64 << 20;

/// What identifies a tile's plan: the tile, the layers the request consumes
/// and the components it decodes. The packet parse depends on nothing else.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct PlanKey {
    pub(super) tile: u16,
    pub(super) max_layers: Option<u16>,
    pub(super) decode_set: Vec<u16>,
}

/// A tile's coding styles, Maxshift values, precinct topologies and the
/// code-block contributions of its packets, for one [`PlanKey`].
pub(super) struct TilePlan {
    /// Whether component 0 of the tile uses the component transform.
    pub(super) component_transform: Option<bool>,
    pub(super) styles: Vec<CodingStyleMarker>,
    pub(super) kernels: Vec<Option<Arc<Kernel>>>,
    pub(super) shifts: Vec<Option<u8>>,
    pub(super) topologies: Vec<Part1PrecinctTopology>,
    pub(super) contributions: Vec<PacketCodeBlockContribution>,
    pub(super) undecided_mixed: Vec<usize>,
    pub(super) quantisers: Vec<(PacketCodeBlockKey, SubbandQuantiser)>,
    /// The bit-plane that starts the arithmetic coding bypass.
    pub(super) bypass_bitplane: u8,
}

fn capacity_bytes<T>(values: &Vec<T>) -> u64 {
    u64::try_from(values.capacity())
        .unwrap_or(u64::MAX)
        .saturating_mul(u64::try_from(size_of::<T>()).unwrap_or(u64::MAX))
}

impl TilePlan {
    /// Capacity-based bytes the plan and its key hold.
    fn retained_bytes(&self, key: &PlanKey) -> u64 {
        let contributions = self.contributions.iter().fold(
            capacity_bytes(&self.contributions),
            |bytes, contribution| {
                let sets = contribution
                    .expanded_ht_coding_sets
                    .as_ref()
                    .map_or(0, |sets| {
                        u64::try_from(sets.len() * size_of::<HtCodeBlockCodingSet>())
                            .unwrap_or(u64::MAX)
                    });
                bytes
                    .saturating_add(capacity_bytes(&contribution.segment_ranges))
                    .saturating_add(capacity_bytes(&contribution.coding_segments))
                    .saturating_add(sets)
            },
        );
        let topologies =
            self.topologies
                .iter()
                .fold(capacity_bytes(&self.topologies), |bytes, topology| {
                    bytes
                        .saturating_add(capacity_bytes(&topology.resolutions))
                        .saturating_add(topology.decomposition.as_ref().map_or(
                            0,
                            |decomposition| {
                                u64::try_from(decomposition.retained_bytes()).unwrap_or(u64::MAX)
                            },
                        ))
                });
        let kernels =
            self.kernels
                .iter()
                .flatten()
                .fold(capacity_bytes(&self.kernels), |bytes, kernel| {
                    bytes.saturating_add(u64::try_from(kernel.retained_bytes()).unwrap_or(u64::MAX))
                });
        u64::try_from(size_of::<Self>())
            .unwrap_or(u64::MAX)
            .saturating_add(capacity_bytes(&key.decode_set))
            .saturating_add(capacity_bytes(&self.styles))
            .saturating_add(kernels)
            .saturating_add(capacity_bytes(&self.shifts))
            .saturating_add(topologies)
            .saturating_add(contributions)
            .saturating_add(capacity_bytes(&self.undecided_mixed))
            .saturating_add(capacity_bytes(&self.quantisers))
    }
}

#[derive(Default)]
struct Plans {
    entries: BTreeMap<PlanKey, (Arc<TilePlan>, u64, u64)>,
    bytes: u64,
    clock: u64,
}

impl Plans {
    fn get(&mut self, key: &PlanKey) -> Option<Arc<TilePlan>> {
        self.clock = self.clock.wrapping_add(1);
        let clock = self.clock;
        self.entries.get_mut(key).map(|(plan, _, used)| {
            *used = clock;
            Arc::clone(plan)
        })
    }

    fn keep(&mut self, key: PlanKey, plan: Arc<TilePlan>) {
        let bytes = plan.retained_bytes(&key);
        if bytes > GENERAL_PART1_RETAINED_PLAN_BYTES || self.entries.contains_key(&key) {
            return;
        }
        while self.bytes.saturating_add(bytes) > GENERAL_PART1_RETAINED_PLAN_BYTES {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((_, evicted, _)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(evicted);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(key, (plan, bytes, self.clock));
        self.bytes = self.bytes.saturating_add(bytes);
    }
}

/// Kept coefficient planes by capacity. A tile of many components takes and
/// returns one for each of them.
pub(super) struct Planes<T>(BTreeMap<usize, Vec<Vec<T>>>);

impl<T> Default for Planes<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T> Planes<T> {
    /// Take the smallest plane of at least `len` samples.
    fn take(&mut self, len: usize) -> Option<Vec<T>> {
        let mut fitting = self.0.range_mut(len..);
        let (capacity, planes) = fitting.next()?;
        let capacity = *capacity;
        let plane = planes.pop();
        if planes.is_empty() {
            self.0.remove(&capacity);
        }
        plane
    }

    fn give(&mut self, plane: Vec<T>) {
        self.0.entry(plane.capacity()).or_default().push(plane);
    }

    /// The capacity of the largest plane.
    fn largest(&self) -> usize {
        self.0.last_key_value().map_or(0, |(capacity, _)| *capacity)
    }
}

/// Decode storage kept between requests.
#[derive(Default)]
pub(super) struct Storage {
    reversible: Planes<i32>,
    irreversible: Planes<f32>,
    wide_irreversible: Planes<f64>,
    workspaces: Vec<Part1ComponentDecodeWorkspace>,
    bytes: u64,
}

fn workspace_bytes(workspace: &Part1ComponentDecodeWorkspace) -> u64 {
    workspace
        .retained_heap_bytes()
        .saturating_add(u64::try_from(size_of::<Part1ComponentDecodeWorkspace>()).unwrap_or(0))
}

/// A sample type of coefficient planes, with where kept storage holds its
/// planes and where a code-block workspace holds its synthesis storage.
pub(super) trait Pooled: Copy + Default {
    fn planes(storage: &mut Storage) -> &mut Planes<Self>;

    /// The window coefficients and window synthesis storage of this type.
    fn window(
        workspace: &mut Part1ComponentDecodeWorkspace,
    ) -> Option<(
        &mut Option<transform::WindowCoefficientPlane<Self>>,
        &mut transform::WindowSynthesisWorkspace<Self>,
    )>;

    /// The line scratch of whole-plane synthesis in this type.
    fn line_scratch(workspace: &mut Part1ComponentDecodeWorkspace) -> Option<&mut Vec<Self>>;
}

impl Pooled for i32 {
    fn planes(storage: &mut Storage) -> &mut Planes<Self> {
        &mut storage.reversible
    }

    fn window(
        workspace: &mut Part1ComponentDecodeWorkspace,
    ) -> Option<(
        &mut Option<transform::WindowCoefficientPlane<Self>>,
        &mut transform::WindowSynthesisWorkspace<Self>,
    )> {
        Some((
            &mut workspace.reversible_window_coefficients,
            &mut workspace.reversible_window_synthesis,
        ))
    }

    fn line_scratch(workspace: &mut Part1ComponentDecodeWorkspace) -> Option<&mut Vec<Self>> {
        Some(&mut workspace.transform_scratch)
    }
}

impl Pooled for f32 {
    fn planes(storage: &mut Storage) -> &mut Planes<Self> {
        &mut storage.irreversible
    }

    fn window(
        workspace: &mut Part1ComponentDecodeWorkspace,
    ) -> Option<(
        &mut Option<transform::WindowCoefficientPlane<Self>>,
        &mut transform::WindowSynthesisWorkspace<Self>,
    )> {
        Some((
            &mut workspace.irreversible_window_coefficients,
            &mut workspace.irreversible_window_synthesis,
        ))
    }

    fn line_scratch(workspace: &mut Part1ComponentDecodeWorkspace) -> Option<&mut Vec<Self>> {
        Some(&mut workspace.irreversible_transform_scratch)
    }
}

impl Pooled for f64 {
    fn planes(storage: &mut Storage) -> &mut Planes<Self> {
        &mut storage.wide_irreversible
    }

    fn window(
        _workspace: &mut Part1ComponentDecodeWorkspace,
    ) -> Option<(
        &mut Option<transform::WindowCoefficientPlane<Self>>,
        &mut transform::WindowSynthesisWorkspace<Self>,
    )> {
        None
    }

    fn line_scratch(_workspace: &mut Part1ComponentDecodeWorkspace) -> Option<&mut Vec<Self>> {
        None
    }
}

/// The plans and storage one [`crate::GeneralPart1Source`] keeps. Requests
/// on several threads share it; each lock is held only to look up, take or
/// return an item, never while decoding.
#[derive(Default)]
pub(crate) struct SourceReuse {
    #[cfg(feature = "std")]
    plans: std::sync::Mutex<Plans>,
    #[cfg(feature = "std")]
    storage: std::sync::Mutex<Storage>,
    /// Keeps storage only, never a plan: a [`super::GeneralPart1Storage`]
    /// serves decodes of different codestreams, whose plans differ.
    storage_only: bool,
}

#[cfg(feature = "std")]
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl SourceReuse {
    /// Reuse that keeps decode storage but no plan.
    pub(super) fn storage_only() -> Self {
        Self {
            storage_only: true,
            ..Self::default()
        }
    }

    /// The kept plan for `key`, if any.
    pub(super) fn plan(&self, key: &PlanKey) -> Option<Arc<TilePlan>> {
        if self.storage_only {
            return None;
        }
        #[cfg(feature = "std")]
        return lock(&self.plans).get(key);
        #[cfg(not(feature = "std"))]
        {
            let _ = key;
            None
        }
    }

    /// Keep `plan` for `key` within [`GENERAL_PART1_RETAINED_PLAN_BYTES`].
    pub(super) fn keep_plan(&self, key: PlanKey, plan: Arc<TilePlan>) {
        if self.storage_only {
            return;
        }
        #[cfg(feature = "std")]
        lock(&self.plans).keep(key, plan);
        #[cfg(not(feature = "std"))]
        let _ = (key, plan);
    }

    /// A kept plane of at least `len` samples, the smallest that fits, with
    /// its contents unspecified.
    pub(super) fn take_plane<T: Pooled>(&self, len: usize) -> Option<Vec<T>> {
        #[cfg(feature = "std")]
        {
            let mut storage = lock(&self.storage);
            let plane = T::planes(&mut storage).take(len)?;
            storage.bytes = storage.bytes.saturating_sub(capacity_bytes(&plane));
            Some(plane)
        }
        #[cfg(not(feature = "std"))]
        {
            let _ = len;
            None
        }
    }

    /// Keep `plane`'s storage for a later request, if it fits the bound.
    pub(super) fn give_plane<T: Pooled>(&self, plane: Vec<T>) {
        #[cfg(feature = "std")]
        {
            let bytes = capacity_bytes(&plane);
            if bytes == 0 {
                return;
            }
            let mut storage = lock(&self.storage);
            if storage.bytes.saturating_add(bytes) <= GENERAL_PART1_RETAINED_WORKSPACE_BYTES {
                storage.bytes += bytes;
                T::planes(&mut storage).give(plane);
            }
        }
        #[cfg(not(feature = "std"))]
        let _ = plane;
    }

    fn take_workspace(&self) -> Option<Part1ComponentDecodeWorkspace> {
        #[cfg(feature = "std")]
        {
            let mut storage = lock(&self.storage);
            let workspace = storage.workspaces.pop()?;
            storage.bytes = storage.bytes.saturating_sub(workspace_bytes(&workspace));
            Some(workspace)
        }
        #[cfg(not(feature = "std"))]
        None
    }

    fn give_workspace(&self, workspace: Part1ComponentDecodeWorkspace) {
        #[cfg(feature = "std")]
        {
            let bytes = workspace_bytes(&workspace);
            let mut storage = lock(&self.storage);
            if storage.bytes.saturating_add(bytes) <= GENERAL_PART1_RETAINED_WORKSPACE_BYTES {
                storage.bytes += bytes;
                storage.workspaces.push(workspace);
            }
        }
        #[cfg(not(feature = "std"))]
        let _ = workspace;
    }

    /// The largest of `capacity` over the kept thread workspaces.
    pub(super) fn kept_workspaces(
        &self,
        capacity: impl Fn(&Part1ComponentDecodeWorkspace) -> usize,
    ) -> usize {
        #[cfg(feature = "std")]
        return lock(&self.storage)
            .workspaces
            .iter()
            .map(capacity)
            .max()
            .unwrap_or(0);
        #[cfg(not(feature = "std"))]
        {
            let _ = capacity;
            0
        }
    }

    /// The number of kept thread workspaces.
    pub(super) fn kept_workspace_count(&self) -> usize {
        #[cfg(feature = "std")]
        return lock(&self.storage).workspaces.len();
        #[cfg(not(feature = "std"))]
        0
    }

    /// The largest kept coefficient plane, in samples.
    pub(super) fn largest_kept_plane(&self) -> usize {
        #[cfg(feature = "std")]
        {
            let storage = lock(&self.storage);
            let irreversible = storage.irreversible.largest();
            (storage.reversible.largest())
                .max(irreversible)
                .max(storage.wide_irreversible.largest())
        }
        #[cfg(not(feature = "std"))]
        0
    }

    /// Bytes of kept plans and of kept storage.
    pub(crate) fn retained_bytes(&self) -> (u64, u64) {
        #[cfg(feature = "std")]
        return (lock(&self.plans).bytes, lock(&self.storage).bytes);
        #[cfg(not(feature = "std"))]
        (0, 0)
    }

    /// Release every kept plan and all kept storage.
    pub(crate) fn release(&self) {
        #[cfg(feature = "std")]
        {
            *lock(&self.plans) = Plans::default();
            *lock(&self.storage) = Storage::default();
        }
    }
}

/// A code-block and synthesis workspace for one thread of one request:
/// taken from what a source kept, or new, and returned to it when dropped.
pub(super) struct Scratch<'a> {
    workspace: Part1ComponentDecodeWorkspace,
    reuse: Option<&'a SourceReuse>,
}

impl<'a> Scratch<'a> {
    pub(super) fn new(reuse: Option<&'a SourceReuse>) -> Self {
        Self {
            workspace: reuse
                .and_then(SourceReuse::take_workspace)
                .unwrap_or_default(),
            reuse,
        }
    }
}

impl core::ops::Deref for Scratch<'_> {
    type Target = Part1ComponentDecodeWorkspace;

    fn deref(&self) -> &Self::Target {
        &self.workspace
    }
}

impl core::ops::DerefMut for Scratch<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.workspace
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if let Some(reuse) = self.reuse {
            reuse.give_workspace(core::mem::take(&mut self.workspace));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_plane_that_fits_is_taken() {
        let mut planes = Planes::<i32>::default();
        assert_eq!((planes.largest(), planes.take(0)), (0, None));
        let capacities = [40, 10, 30, 10, 20];
        for capacity in capacities {
            let plane = Vec::with_capacity(capacity);
            assert_eq!(plane.capacity(), capacity);
            planes.give(plane);
        }
        assert_eq!(planes.largest(), 40);
        let mut take = |len| planes.take(len).map(|plane| plane.capacity());
        assert_eq!(take(41), None);
        for (len, capacity) in [(11, 20), (10, 10), (1, 10), (1, 30), (31, 40)] {
            assert_eq!(take(len), Some(capacity), "{len}");
        }
        assert_eq!(take(0), None);
        assert_eq!(planes.largest(), 0);
    }
}
