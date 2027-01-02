//! Inverse synthesis with horizontal results written in spatial row order.

use super::*;
use emuella_j2k_accel::synthesis::{Lifting97, Synthesis};
use std::time::Instant;

const FACTORS: Lifting97 = Lifting97 {
    scale_low: IRREVERSIBLE_97_K,
    scale_high: IRREVERSIBLE_97_INV_K,
    delta: IRREVERSIBLE_97_DELTA,
    gamma: IRREVERSIBLE_97_GAMMA,
    beta: IRREVERSIBLE_97_BETA,
    alpha: IRREVERSIBLE_97_ALPHA,
};

pub(super) fn select(
    width: usize,
    height: usize,
    stride: usize,
    horizontal: TransformBand,
    vertical: TransformBand,
) -> Option<Synthesis> {
    if horizontal != TransformBand::Low
        || vertical != TransformBand::Low
        || height > MAX_ROW_MAJOR_VERTICAL_HEIGHT
    {
        return None;
    }
    Synthesis::select(width, height, stride)
}

pub(super) fn run(
    kernel: Synthesis,
    plane: &mut [f32],
    row: &mut [f32],
    config: Irreversible97Config,
    timings: &mut WindowSynthesisStageTimings,
    horizontal_started: Option<Instant>,
) -> Result<bool, TransformError> {
    map_rows_in_place::<_, false>(
        plane,
        config.height,
        config.stride,
        &mut row[..config.width],
        |dst| interleaved_source_row(dst, config.edges.vertical_low_samples, TransformBand::Low),
        |src, dst| kernel.row97(src, dst, FACTORS),
    )
    .ok_or(TransformError::PlaneTooSmall)?;
    if let Some(start) = horizontal_started {
        timings.horizontal_ns = start.elapsed().as_nanos();
    }
    let vertical_started = horizontal_started.map(|_| Instant::now());
    let result = kernel
        .columns97(plane, FACTORS)
        .ok_or(TransformError::PlaneTooSmall)?;
    if let Some(start) = vertical_started {
        timings.vertical_ns = start.elapsed().as_nanos();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TransformBand::{High, Low};

    #[test]
    fn only_low_first_even_planes_within_the_row_bitset_can_use_the_kernel() {
        for (horizontal, vertical) in [(High, Low), (Low, High), (High, High)] {
            assert!(select(32, 4, 32, horizontal, vertical).is_none());
        }
        assert!(select(32, MAX_ROW_MAJOR_VERTICAL_HEIGHT + 2, 32, Low, Low).is_none());
        assert_eq!(
            select(32, MAX_ROW_MAJOR_VERTICAL_HEIGHT, 32, Low, Low).is_some(),
            std::is_x86_feature_detected!("avx512f")
        );
    }
}
