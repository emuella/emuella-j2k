//! Applying the Part 2 component transforms of a tile (ISO/IEC 15444-2:2021
//! Annex J) to its reconstructed codestream components.

use super::*;
use crate::part2::component_transform::{ImageRun, Selection, Selections, Storage};

/// The transform of one tile, and the part of it that a request needs.
#[derive(Clone, Copy)]
pub(super) struct TileTransform<'a> {
    pub(super) transforms: &'a ComponentTransforms,
    pub(super) plan: &'a TransformPlan,
    pub(super) selections: &'a Selections,
    pub(super) selection: &'a Selection,
}

impl<'a> TileTransform<'a> {
    pub(super) fn new(
        transforms: &'a ComponentTransforms,
        selections: &'a Selections,
        plan: u32,
    ) -> Result<Self> {
        Ok(Self {
            transforms,
            plan: transforms.plan(plan)?,
            selections,
            selection: selections.selection(plan)?,
        })
    }

    /// The packed samples of the image components of the request, by index,
    /// from the reconstructed codestream components `coded` of one tile.
    /// `samples` counts the samples of the tile on a grid. Runs of samples are
    /// shared among `threads`, and `stop` is checked before each short run.
    pub(super) fn apply(
        self,
        coded: CodedPlanes<'_>,
        samples: impl Fn((u8, u8)) -> Result<usize>,
        threads: &Threads,
        stop: &Stop<'_>,
    ) -> Result<Vec<(u16, Vec<u8>)>> {
        let grids = self
            .selections
            .outputs()
            .iter()
            .map(|(sampling, outputs)| Ok((*sampling, outputs, samples(*sampling)?)))
            .collect::<Result<Vec<_>>>()?;
        let mut packed = Vec::new();
        packed
            .try_reserve_exact(grids.iter().map(|(_, outputs, _)| outputs.len()).sum())
            .map_err(|_| CodestreamError::allocation_failed())?;
        // One thread keeps its storage from grid to grid.
        let most = grids.iter().map(|(.., samples)| *samples).max();
        let mut kept = None;
        for (sampling, outputs, samples) in grids {
            let first = packed.len();
            for index in outputs {
                let len = samples
                    .checked_mul(sample_bytes(self.component(*index)?))
                    .ok_or(CodestreamError::SizeOverflow)?;
                packed.push((*index, zeroed_plane(len)?));
            }
            if samples == 0 {
                continue;
            }
            // A thread has at least as many samples to transform as storage to
            // clear.
            let work = self
                .selection
                .coded_on(sampling)
                .max(outputs.len())
                .saturating_mul(samples);
            let storage = self.plan.storage_samples(samples).max(1);
            let wanted = threads.for_samples(work).min(work / storage).max(1);
            let run = samples.div_ceil(wanted).max(1);
            let mut parts = (0..samples)
                .step_by(run)
                .map(|start| (start, Vec::new()))
                .collect::<Vec<(usize, Vec<ImageRun<'_>>)>>();
            for (index, storage) in &mut packed[first..] {
                let parameters = *self.component(*index)?;
                let bytes = run * sample_bytes(&parameters);
                for ((_, outputs), samples) in parts.iter_mut().zip(storage.chunks_mut(bytes)) {
                    outputs.push(ImageRun {
                        component: *index,
                        parameters,
                        samples,
                    });
                }
            }
            let evaluate = |(start, mut outputs): (usize, Vec<ImageRun<'_>>),
                            storage: &mut Storage| {
                self.plan.evaluate(
                    self.selection,
                    sampling,
                    coded,
                    start,
                    run.min(samples - start),
                    &mut outputs,
                    storage,
                    &|| stop.check(),
                )
            };
            if parts.len() == 1 {
                let storage = match &mut kept {
                    Some(storage) => storage,
                    None => kept.insert(self.plan.storage(most.unwrap_or(samples))?),
                };
                for part in parts {
                    evaluate(part, storage)?;
                }
            } else {
                threads.for_each_part(wanted, parts.into_iter(), |part| {
                    evaluate(part, &mut self.plan.storage(run)?)
                })?;
            }
        }
        packed.sort_unstable_by_key(|(index, _)| *index);
        Ok(packed)
    }

    fn component(self, index: u16) -> Result<&'a ComponentParameters> {
        self.transforms
            .image_siz()
            .components
            .get(usize::from(index))
            .ok_or(CodestreamError::SizeOverflow)
    }
}

/// Refuse a request whose Part 2 component transforms would cost more than
/// [`MAX_COMPONENT_TRANSFORM_OPERATIONS`].
pub(super) fn check_operations(
    codestream: &Codestream,
    transforms: &ComponentTransforms,
    resolved: &ResolvedRequest,
    discard_levels: u8,
) -> Result<()> {
    let mut operations = 0_u64;
    let windows = resolved
        .selections
        .outputs()
        .keys()
        .map(|sampling| {
            let window =
                ReducedWindow::new(resolved.region, sampling.0, sampling.1, discard_levels)?;
            Ok((*sampling, window))
        })
        .collect::<Result<Vec<_>>>()?;
    for tile in &resolved.needed {
        let Some(plan) = tile.array_transform else {
            continue;
        };
        let selection = resolved.selections.selection(plan)?;
        let mut most = 0;
        for (sampling, window) in &windows {
            let samples = grid_samples(
                &codestream.siz,
                tile.rect,
                window,
                *sampling,
                discard_levels,
            )?;
            operations = operations.saturating_add(selection.operations(*sampling, samples));
            most = most.max(samples);
        }
        // A tile clears its storage once.
        let most = usize::try_from(most).map_err(|_| CodestreamError::SizeOverflow)?;
        let storage = transforms.plan(plan)?.storage_samples(most);
        operations = operations.saturating_add(storage as u64);
    }
    if operations > MAX_COMPONENT_TRANSFORM_OPERATIONS {
        return Err(general_unsupported(
            None,
            UnsupportedConstruct::PacketDecode,
            "the Part 2 component transforms of the request exceed the bounded number of operations",
        ));
    }
    Ok(())
}

/// The samples of `tile` inside `window` for a component with `sampling`.
pub(super) fn grid_samples(
    siz: &SizMarker,
    tile: TileRect,
    window: &ReducedWindow,
    sampling: (u8, u8),
    discard_levels: u8,
) -> Result<u64> {
    let grid = ComponentParameters {
        bits_per_sample: 1,
        signed: false,
        horizontal_separation: sampling.0,
        vertical_separation: sampling.1,
    };
    Ok(window
        .placement(siz, tile, &grid, discard_levels)?
        .map_or(0, |placement| {
            u64::from(placement.width) * u64::from(placement.height)
        }))
}
