//! Applying the Part 2 component transforms of a tile (ISO/IEC 15444-2:2021
//! Annex J) to its reconstructed codestream components.

use super::*;
use crate::part2::component_transform::ImageRun;

/// The packed samples of the image components `selected`, by index, from the
/// reconstructed codestream components `coded` of one tile. Runs of samples
/// are shared among `threads`, and `stop` is checked before each short run.
pub(super) fn transform(
    transforms: &ComponentTransforms,
    plan: &TransformPlan,
    coded: CodedPlanes<'_>,
    siz: &SizMarker,
    selected: &[u16],
    threads: &Threads,
    stop: &Stop<'_>,
) -> Result<Vec<(u16, Vec<u8>)>> {
    let mut packed = Vec::new();
    packed
        .try_reserve_exact(selected.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for sampling in transforms.samplings(selected) {
        let on_grid = |component: &ComponentParameters| {
            (
                component.horizontal_separation,
                component.vertical_separation,
            ) == sampling
        };
        // Components on one grid have the same samples in the tile.
        let samples = coded
            .components
            .iter()
            .position(|index| siz.components.get(usize::from(*index)).is_some_and(on_grid))
            .and_then(|slot| {
                Some(
                    coded
                        .reversible
                        .get(slot)?
                        .len()
                        .max(coded.irreversible.get(slot)?.len()),
                )
            })
            .ok_or(CodestreamError::SizeOverflow)?;
        let first = packed.len();
        for index in selected {
            let component = transforms
                .image_siz()
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            if on_grid(component) {
                let len = samples
                    .checked_mul(sample_bytes(component))
                    .ok_or(CodestreamError::SizeOverflow)?;
                let mut storage = Vec::new();
                storage
                    .try_reserve_exact(len)
                    .map_err(|_| CodestreamError::SizeOverflow)?;
                storage.resize(len, 0_u8);
                packed.push((*index, storage));
            }
        }
        if samples == 0 {
            continue;
        }
        let wanted = threads.for_samples(samples.saturating_mul(coded.components.len()));
        let run = samples.div_ceil(wanted).max(1);
        let mut parts = (0..samples)
            .step_by(run)
            .map(|start| (start, Vec::new()))
            .collect::<Vec<(usize, Vec<ImageRun<'_>>)>>();
        for (index, storage) in &mut packed[first..] {
            let parameters = transforms.image_siz().components[usize::from(*index)];
            let bytes = run * sample_bytes(&parameters);
            for ((_, outputs), samples) in parts.iter_mut().zip(storage.chunks_mut(bytes)) {
                outputs.push(ImageRun {
                    component: *index,
                    parameters,
                    samples,
                });
            }
        }
        threads.for_each_part(wanted, parts.into_iter(), |(start, mut outputs)| {
            plan.evaluate(
                sampling,
                coded,
                start,
                run.min(samples - start),
                &mut outputs,
                &|| stop.check(),
            )
        })?;
    }
    Ok(packed)
}
