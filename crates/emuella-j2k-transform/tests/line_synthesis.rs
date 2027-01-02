//! The public line forms of the inverse wavelet transforms, applied to every
//! row and then every column in any order, equal the plane forms exactly.

use emuella_j2k_transform::{
    ComponentSampleRange, Irreversible97Config, Irreversible97Edges, Reversible53Config,
    Reversible53Edges, TransformBand, TransformError, WindowSynthesisStageTimings,
    inverse_irreversible_9_7, inverse_irreversible_9_7_f32_line, inverse_irreversible_9_7_f64,
    inverse_irreversible_9_7_f64_line, inverse_irreversible_9_7_with_stage_timings,
    inverse_reversible_5_3, inverse_reversible_5_3_bounded, inverse_reversible_5_3_line,
    inverse_reversible_5_3_line_bounded,
};

/// A small deterministic generator, so failures reproduce.
struct Samples(u64);

impl Samples {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn signed(&mut self, magnitude: i64) -> i64 {
        let span = u64::try_from(2 * magnitude + 1).unwrap();
        i64::try_from(self.next() % span).unwrap() - magnitude
    }
}

/// Every width, height, origin parity and stride padding exercised.
fn shapes() -> impl Iterator<Item = (usize, usize, usize, usize, usize)> {
    let small = (1..=9).flat_map(|width| (1..=9).map(move |height| (width, height)));
    // Include both sides of the vector cut-off, first and last row pairs
    // and both one-pair and two-pair finishes on longer planes.
    let larger = [
        (31, 4),
        (32, 2),
        (32, 4),
        (33, 4),
        (64, 6),
        (64, 8),
        (64, 10),
        (96, 62),
        (96, 63),
        (96, 64),
        (96, 65),
        (96, 66),
        (128, 68),
        (160, 128),
        (192, 130),
        (4096, 8),
    ];
    small.chain(larger).flat_map(|(width, height)| {
        (0..2).flat_map(move |x0| {
            (0..2).flat_map(move |y0| (0..2).map(move |pad| (width, height, x0, y0, pad)))
        })
    })
}

/// Apply `line` to the rows of one level in reverse order and then to its
/// columns in reverse order, the opposite of the plane forms' order.
fn by_lines<T: Copy + Default>(
    plane: &mut [T],
    width: usize,
    height: usize,
    stride: usize,
    horizontal: (usize, TransformBand),
    vertical: (usize, TransformBand),
    line: impl Fn(&mut [T], usize, TransformBand, &mut [T]) -> Result<(), TransformError>,
) -> Result<(), TransformError> {
    let mut scratch = vec![T::default(); width.max(height)];
    for y in (0..height).rev() {
        let row = &mut plane[y * stride..y * stride + width];
        line(row, horizontal.0, horizontal.1, &mut scratch)?;
    }
    let mut column = vec![T::default(); height];
    for x in (0..width).rev() {
        for (y, sample) in column.iter_mut().enumerate() {
            *sample = plane[y * stride + x];
        }
        line(&mut column, vertical.0, vertical.1, &mut scratch)?;
        for (y, sample) in column.iter().enumerate() {
            plane[y * stride + x] = *sample;
        }
    }
    Ok(())
}

#[test]
fn reversible_lines_equal_the_plane_form_and_fail_where_it_fails() {
    let mut samples = Samples(1);
    for (width, height, x0, y0, pad) in shapes() {
        // Small magnitudes synthesise; those near the limit of `i32`
        // overflow on most shapes, and both forms must agree on which.
        for magnitude in [1_000, i64::from(i32::MAX)] {
            let stride = width + pad;
            let plane: Vec<i32> = (0..stride * height)
                .map(|_| i32::try_from(samples.signed(magnitude)).unwrap())
                .collect();
            let config = Reversible53Config {
                width,
                height,
                stride,
                edges: Reversible53Edges::from_tile_origin(x0, y0, width, height),
                sample_range: ComponentSampleRange::signed(32),
            };
            let mut whole = plane.clone();
            let mut scratch = vec![0; config.scratch_len()];
            let expected = inverse_reversible_5_3(&mut whole, config, &mut scratch);
            let horizontal = (
                config.edges.horizontal_low_samples,
                config.edges.horizontal_first,
            );
            let vertical = (
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
            );
            let shape = (width, height, x0, y0, pad, magnitude);
            if magnitude == 1_000 {
                // No sum leaves `i32`, so the unchecked forms agree too.
                let mut bounded = plane.clone();
                inverse_reversible_5_3_bounded(&mut bounded, config, &mut scratch).unwrap();
                assert_eq!(bounded, whole, "{shape:?}");
                let mut bounded = plane.clone();
                by_lines(
                    &mut bounded,
                    width,
                    height,
                    stride,
                    horizontal,
                    vertical,
                    inverse_reversible_5_3_line_bounded,
                )
                .unwrap();
                assert_eq!(bounded, whole, "{shape:?}");
            }
            let mut lines = plane;
            let actual = by_lines(
                &mut lines,
                width,
                height,
                stride,
                horizontal,
                vertical,
                inverse_reversible_5_3_line,
            );
            assert_eq!(actual.is_ok(), expected.is_ok(), "{shape:?}");
            if let (Err(actual), Err(expected)) = (actual, expected) {
                assert_eq!(actual, expected, "{shape:?}");
            } else {
                assert_eq!(lines, whole, "{shape:?}");
            }
        }
    }
}

#[test]
fn irreversible_lines_equal_the_plane_forms_bit_for_bit() {
    let mut samples = Samples(2);
    for (width, height, x0, y0, pad) in shapes() {
        let stride = width + pad;
        let values: Vec<i64> = (0..stride * height)
            .map(|_| samples.signed(1 << 20))
            .collect();
        let config = Irreversible97Config {
            width,
            height,
            stride,
            edges: Irreversible97Edges::from_tile_origin(x0, y0, width, height),
        };
        let horizontal = (
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
        );
        let vertical = (
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
        );
        let shape = (width, height, x0, y0, pad);

        #[allow(clippy::cast_precision_loss)]
        let narrow: Vec<f32> = values.iter().map(|value| *value as f32 / 7.0).collect();
        let mut whole = narrow.clone();
        let mut scratch = vec![0.0; config.scratch_len()];
        inverse_irreversible_9_7(&mut whole, config, &mut scratch).unwrap();
        let mut lines = narrow;
        by_lines(
            &mut lines,
            width,
            height,
            stride,
            horizontal,
            vertical,
            inverse_irreversible_9_7_f32_line,
        )
        .unwrap();
        let bits = |plane: &[f32]| {
            plane
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(&lines), bits(&whole), "{shape:?}");

        #[allow(clippy::cast_precision_loss)]
        let wide: Vec<f64> = values.iter().map(|value| *value as f64 / 7.0).collect();
        let mut whole = wide.clone();
        let mut scratch = vec![0.0; config.scratch_len()];
        inverse_irreversible_9_7_f64(&mut whole, config, &mut scratch).unwrap();
        let mut lines = wide;
        by_lines(
            &mut lines,
            width,
            height,
            stride,
            horizontal,
            vertical,
            inverse_irreversible_9_7_f64_line,
        )
        .unwrap();
        let bits = |plane: &[f64]| {
            plane
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(&lines), bits(&whole), "{shape:?}");
    }
}

#[test]
fn lines_refuse_inconsistent_edges_and_short_scratch() {
    let mut line = [1, 2, 3];
    assert_eq!(
        inverse_reversible_5_3_line_bounded(&mut line, 1, TransformBand::Low, &mut [0; 3]),
        Err(TransformError::InvalidEdges)
    );
    assert_eq!(
        inverse_reversible_5_3_line(&mut line, 1, TransformBand::Low, &mut [0; 3]),
        Err(TransformError::InvalidEdges)
    );
    assert_eq!(
        inverse_reversible_5_3_line(&mut line, 2, TransformBand::Low, &mut [0; 2]),
        Err(TransformError::ScratchTooSmall {
            required: 3,
            actual: 2
        })
    );
    assert_eq!(
        inverse_irreversible_9_7_f32_line(&mut [], 0, TransformBand::Low, &mut []),
        Err(TransformError::EmptyPlane)
    );
    assert_eq!(
        inverse_irreversible_9_7_f64_line(&mut [0.0; 2], 2, TransformBand::High, &mut [0.0; 2]),
        Err(TransformError::InvalidEdges)
    );
}

#[test]
fn inverse_planes_check_storage_before_mutation_and_preserve_padding_and_guards() {
    let (width, height, stride) = (96, 66, 103);
    let len = (height - 1) * stride + width;
    let cfg = Irreversible97Config {
        width,
        height,
        stride,
        edges: Irreversible97Edges::from_tile_origin(0, 0, width, height),
    };
    let mut values = vec![f32::NAN; len + 2];
    let input = &mut values[1..=len];
    for row in input.chunks_mut(stride) {
        for (x, v) in row[..width].iter_mut().enumerate() {
            *v = [
                -0.0,
                0.0,
                1.125,
                f32::from_bits(5),
                -f32::MIN_POSITIVE,
                -1.0e-18,
                101.625,
            ][x % 7];
        }
    }
    let bits = |input: &[f32]| input.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let mut scratch = vec![-1.0; cfg.scratch_len() + 2];
    let original = input.to_vec();
    assert!(matches!(
        inverse_irreversible_9_7(input, cfg, &mut scratch[3..]),
        Err(TransformError::ScratchTooSmall { .. })
    ));
    assert_eq!(bits(input), bits(&original));
    input[len - 1] = f32::INFINITY;
    let invalid = bits(input);
    assert_eq!(
        inverse_irreversible_9_7(input, cfg, &mut scratch),
        Err(TransformError::NonFiniteSample { index: len - 1 })
    );
    assert_eq!(bits(input), invalid);
    input.copy_from_slice(&original);
    let mut reference = original;
    by_lines(
        &mut reference,
        width,
        height,
        stride,
        (width / 2, TransformBand::Low),
        (height / 2, TransformBand::Low),
        inverse_irreversible_9_7_f32_line,
    )
    .unwrap();
    let timings = inverse_irreversible_9_7_with_stage_timings(
        input,
        cfg,
        &mut scratch[1..=cfg.scratch_len()],
        false,
    )
    .unwrap();
    assert_eq!(timings, WindowSynthesisStageTimings::default());
    assert_eq!(bits(input), bits(&reference));
    assert_eq!(scratch[0], -1.0);
    assert_eq!(scratch[cfg.scratch_len() + 1], -1.0);
    assert!(values[0].is_nan() && values[len + 1].is_nan());
}

#[test]
fn inverse_planes_report_the_first_invalid_output_in_row_order() {
    let (width, height, stride) = (64, 130, 67);
    let len = (height - 1) * stride + width;
    let cfg = Irreversible97Config {
        width,
        height,
        stride,
        edges: Irreversible97Edges::from_tile_origin(0, 0, width, height),
    };
    let mut scratch = vec![0.0; cfg.scratch_len()];
    // Excite both ends and interior rows in each of the two bands.
    for y in [0, 31, 32, 64, 65, 129] {
        let mut plane = vec![0.0; len];
        plane[y * stride + width - 1] = f32::MAX;
        plane[(height - 1) * stride] = -f32::MAX;
        let mut reference = plane.clone();
        by_lines(
            &mut reference,
            width,
            height,
            stride,
            (width / 2, TransformBand::Low),
            (height / 2, TransformBand::Low),
            inverse_irreversible_9_7_f32_line,
        )
        .unwrap();
        let index = reference.iter().position(|v| !v.is_finite()).unwrap();
        assert_eq!(
            inverse_irreversible_9_7_with_stage_timings(&mut plane, cfg, &mut scratch, true),
            Err(TransformError::NonFiniteSample { index })
        );
    }
}
