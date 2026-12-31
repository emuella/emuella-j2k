//! Refuse every reservation in each transform workspace. At the facade, use
//! distinctive line lengths to reach the same failures through the codec.

use super::*;
use emuella_j2k::{
    DecodeLimits, EncodeQuality, ImageViewMut, OutputFormat, Part1DecodeWorkspace,
    WaveletTransform, decode_into_with_workspace,
};
use emuella_j2k_codestream::transform::{self, TransformError};

static LINE_BYTES: AtomicUsize = AtomicUsize::new(0);

pub(super) fn counts(bytes: usize) -> bool {
    let line = LINE_BYTES.load(SeqCst);
    line == 0 || line == bytes
}

/// Refuse just one of the lines of one pass, where the caller has to
/// inspect its output or the number of workers can vary.
fn refuse_one<T>(bytes: usize, turn: usize, run: impl FnOnce() -> T) -> T {
    LINE_BYTES.store(bytes, SeqCst);
    COUNT.store(0, SeqCst);
    TURN.store(turn, SeqCst);
    COUNTED.store(0, SeqCst);
    let result = run();
    COUNTED.store(usize::MAX, SeqCst);
    TURN.store(usize::MAX, SeqCst);
    LINE_BYTES.store(0, SeqCst);
    assert!(
        COUNT.load(SeqCst) > turn,
        "{bytes} bytes, allocation {turn}"
    );
    result
}

fn refuse_line<T>(bytes: usize, turn: usize, run: impl FnOnce() -> Result<T, J2kError>) {
    assert!(
        matches!(
            refuse_one(bytes, turn, run),
            Err(J2kError::AllocationFailed { .. })
        ),
        "{bytes} bytes, allocation {turn}"
    );
}

pub(super) fn check() {
    window(
        transform::WaveletTransform::Reversible53,
        transform::inverse_reversible_5_3_window,
    );
    window(
        transform::WaveletTransform::Irreversible97,
        transform::inverse_irreversible_9_7_window,
    );
    // Probe the reservations of the parallel kernels deterministically,
    // without measuring the creation of a pool or competing with other jobs.
    #[cfg(feature = "parallel")]
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(parallel);
    whole();
    arbitrary_splits();
    optional_panels();
    shared();
    #[cfg(unix)]
    required_window();
}

fn window<T: Copy + Default>(
    wavelet: transform::WaveletTransform,
    inverse: impl Fn(
        &transform::WindowCoefficientPlane<T>,
        &transform::WindowSynthesisPlan,
        &mut transform::WindowSynthesisWorkspace<T>,
        bool,
    ) -> Result<transform::WindowSynthesisReport, TransformError>,
) {
    let region = transform::AxisAlignedRegion {
        x: 9,
        y: 11,
        width: 35,
        height: 22,
    };
    let plan = transform::plan_window_synthesis(93, 77, 2, region, wavelet).unwrap();
    every_reservation(
        "window",
        || {
            let mut coefficients = transform::WindowCoefficientPlane::<T>::new(&plan)?;
            let mut workspace = transform::WindowSynthesisWorkspace::new();
            inverse(&coefficients, &plan, &mut workspace, false)?;
            let bytes = workspace.retained_heap_bytes();
            coefficients.reset_for_plan(&plan)?;
            inverse(&coefficients, &plan, &mut workspace, false)?;
            assert_eq!(workspace.retained_heap_bytes(), bytes);
            Ok(bytes)
        },
        TransformError::is_allocation_failure,
    );
}

#[cfg(feature = "parallel")]
fn parallel() {
    use transform::*;
    window(transform::WaveletTransform::Reversible53, |c, p, w, t| {
        inverse_reversible_5_3_window_parallel(c, p, w, t, 3)
    });
    window(transform::WaveletTransform::Irreversible97, |c, p, w, t| {
        inverse_irreversible_9_7_window_parallel(c, p, w, t, 3)
    });
    let levels = [(32, 16), (64, 32)].map(|(w, h)| {
        FullSynthesisLevel::reversible(w, h, Reversible53Edges::from_tile_origin(0, 0, w, h))
    });
    let plan = FullSynthesisPlan::new(
        transform::WaveletTransform::Reversible53,
        64,
        levels.to_vec(),
    )
    .unwrap();
    for backend in [
        FullSynthesisBackend::LegacyScalar,
        FullSynthesisBackend::ParallelStriped,
        FullSynthesisBackend::ParallelTranspose,
    ] {
        every_reservation(
            backend.name(),
            || {
                let mut workspace = FullSynthesisWorkspace::<i32>::default();
                let bytes = workspace.prepare_for_execution(&plan, backend, 3)?;
                assert_eq!(workspace.prepare_for_execution(&plan, backend, 3)?, bytes);
                Ok(bytes)
            },
            TransformError::is_allocation_failure,
        );
    }
    // Even rows take the direct kernel. Odd rows use scratch stripes.
    for height in [32, 31] {
        let workers = 3;
        let mut plan = plan.clone();
        plan.levels[1].height = height;
        every_reservation(
            "direct output",
            || {
                let mut workspace = FullSynthesisWorkspace::default();
                let mut plane = [0; 64 * 32];
                let mut output = [0xa5; 64 * 32];
                let result = inverse_reversible_5_3_full_parallel_direct_unsigned_u8(
                    &mut plane,
                    &plan,
                    &mut workspace,
                    workers,
                    false,
                    &mut output,
                    64,
                );
                if result.is_err() {
                    assert_eq!(output, [0xa5; 64 * 32]);
                }
                result.map(|_| output)
            },
            TransformError::is_allocation_failure,
        );
    }
}

fn whole() {
    const WIDTH: usize = 259;
    const HEIGHT: usize = 37;
    let info = ImageInfo::new(
        WIDTH as u32,
        HEIGHT as u32,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    let samples: Vec<u8> = (0..WIDTH * HEIGHT)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).wrapping_shr(21) as u8)
        .collect();
    let image = ImageView::Interleaved {
        info: &info,
        samples: &samples,
        stride_bytes: WIDTH,
    };
    let options = EncodeOptions::default().with_format(OutputFormat::J2kCodestream);
    let lossless = options.clone().with_decomposition_levels(1);
    let lossy = options
        .with_decomposition_levels(2)
        .with_transform(WaveletTransform::Irreversible97)
        .with_quality(EncodeQuality::TargetRate {
            bits_per_pixel: 2.0,
        });
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_limits(DecodeLimits::default().with_max_threads(1));
    for (encode_options, lines) in [(lossless, 3), (lossy, 2)] {
        let bytes = WIDTH * lines * size_of::<i32>();
        LINE_BYTES.store(bytes, SeqCst);
        every_reservation(
            "encode lines",
            || encode(image, &encode_options),
            |error| matches!(error, J2kError::AllocationFailed { .. }),
        );
        LINE_BYTES.store(0, SeqCst);
        let raw = encode(image, &encode_options).unwrap();
        let decode = |workspace: &mut Part1DecodeWorkspace, output: &mut [u8]| {
            decode_into_with_workspace(
                &raw,
                &mut ImageViewMut::Interleaved {
                    info: &info,
                    samples: output,
                    stride_bytes: WIDTH,
                },
                &options,
                workspace,
            )
        };
        let mut expected = vec![0; samples.len()];
        decode(&mut Part1DecodeWorkspace::new(), &mut expected).unwrap();
        // Refuse the first reservation and each growth as synthesis works
        // up from the coarsest level. Retry with the affected workspace.
        for level in 0..encode_options.decomposition_levels {
            let length = WIDTH.div_ceil(1 << level) * lines;
            let mut workspace = Part1DecodeWorkspace::new();
            let mut output = vec![0xa5; samples.len()];
            refuse_line(length * size_of::<i32>(), 0, || {
                decode(&mut workspace, &mut output)
            });
            assert!(output.iter().all(|&value| value == 0xa5));
            decode(&mut workspace, &mut output).unwrap();
            assert_eq!(output, expected);
            assert!(workspace.transform_capacity() >= WIDTH * lines);
        }
    }
}

#[cfg(unix)]
fn required_window() {
    use emuella_j2k::{Region, decode_partial};
    let encode = GeneralEncodeOptions::default().with_decomposition_levels(3);
    let plan_bytes = 3 * size_of::<transform::ResolutionWindowPlan>();
    let options = PartialDecodeOptions::default()
        .with_limits(DecodeLimits::default().with_max_threads(1))
        .with_region(Some(Region {
            x: 80,
            y: 80,
            width: 57,
            height: 48,
        }));
    // Where a whole plane fits, a failed plan leaves the same output.
    let small = in_turn::enlarged(256, 1, 1, &encode);
    let expected = decode_partial(&small, &options).unwrap();
    assert_eq!(
        refuse_one(plan_bytes, 0, || decode_partial(&small, &options)).unwrap(),
        expected
    );

    // This plane alone is over 256 Mi samples, so planning its window is
    // mandatory. The final horizontal line needs both halves of the width
    // and a two-sample halo on each side of each half.
    let raw = in_turn::enlarged(16_385, 1, 40, &encode);
    for bytes in [plan_bytes, 66 * size_of::<i32>()] {
        LINE_BYTES.store(bytes, SeqCst);
        every_reservation(
            "required window",
            || decode_partial(&raw, &options),
            |error| matches!(error, J2kError::AllocationFailed { .. }),
        );
        LINE_BYTES.store(0, SeqCst);
    }
}

fn arbitrary_splits() {
    use emuella_j2k::{
        GeneralEncodeDecomposition, GeneralEncodeKernel, GeneralEncodePart2,
        GeneralEncodePart2Component, GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep,
        GeneralEncodeSplit,
    };
    let steps = [
        GeneralEncodeReversibleStep::new(3, 0, &[-7, 3]),
        GeneralEncodeReversibleStep::new(3, 4, &[1, 1]),
    ];
    let kernel = GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(false, &steps));
    let components = [GeneralEncodeComponent::new(8, false, &PLANE, 259)];
    let image = GeneralEncodeImage::new(259, 37, &components);
    let encode = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_limits(DecodeLimits::default().with_max_threads(1));
    for (split, length) in [
        (GeneralEncodeSplit::Horizontal, 259),
        (GeneralEncodeSplit::Vertical, 17 * 37),
    ] {
        let splits = [split];
        let own = [GeneralEncodePart2Component::default()
            .with_decomposition(GeneralEncodeDecomposition::new(&splits))
            .with_kernel(kernel)];
        let markers = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_components(&own));
        let raw = encode_general_with(
            &image,
            &encode,
            &markers,
            &GeneralEncodeControl::default().with_max_threads(1),
        )
        .unwrap();
        LINE_BYTES.store(length * size_of::<i32>(), SeqCst);
        every_reservation(
            "Part 2 line",
            || decode(&raw, &options),
            |error| matches!(error, J2kError::AllocationFailed { .. }),
        );
        LINE_BYTES.store(0, SeqCst);
    }
}

/// Refuse the shared transform's two allocations separately. An encode must
/// still return the serial bytes, even when it already has the first buffer.
fn optional_panels() {
    use emuella_j2k::{GeneralEncodeQuantization, GeneralEncodeStep};

    // A single level with two workers at the production grain. The samples
    // cross a panel boundary and reach the short panel at the right edge.
    let (width, height) = (521, 277);
    let mut samples = vec![128; width * height];
    samples[width + 15..width + 17].copy_from_slice(&[0, 255]);
    samples[width * height - 1] = 1;
    let component = GeneralEncodeComponent::new(8, false, &samples, width);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let markers = GeneralEncodeMarkers::default();
    let step = GeneralEncodeStep::new(8, 0).unwrap();
    for (quantization, lines, bytes) in [
        (GeneralEncodeQuantization::Reversible, 2, size_of::<i32>()),
        (
            GeneralEncodeQuantization::ScalarDerived(step),
            1,
            size_of::<f64>(),
        ),
    ] {
        let components = [component.with_quantization(quantization)];
        let image = GeneralEncodeImage::new(width as u32, height as u32, &components);
        let encode = |threads| {
            let control = GeneralEncodeControl::default().with_max_threads(threads);
            encode_general_with(&image, &options, &markers, &control)
        };
        let expected = encode(1).unwrap();
        // Each worker has a panel, scratch shared between passes, and one
        // mutable slice descriptor for each row.
        let scratch = 2 * (16 * height + ((lines + 1) * height).max(lines * width)) * bytes;
        let rows = 2 * height * size_of::<&mut [i32]>();
        for size in [scratch, rows] {
            assert_eq!(refuse_one(size, 0, || encode(2)).unwrap(), expected);
        }
        assert_eq!(encode(2).unwrap(), expected);
    }
}

fn shared() {
    // One level above the two-worker threshold. Either worker may take both
    // groups. Cross strip and group boundaries and reach both short tails.
    let (width, height) = (521, 277);
    let mut samples = vec![128; width * height];
    for x in [15, 16, 260, 261, 520] {
        samples[width + x] = 0;
        samples[(height - 1) * width + x] = 255;
    }
    let components = [GeneralEncodeComponent::new(8, false, &samples, width)];
    let image = GeneralEncodeImage::new(width as u32, height as u32, &components);
    let raw = encode_general_with(
        &image,
        &GeneralEncodeOptions::default().with_decomposition_levels(1),
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default().with_max_threads(1),
    )
    .unwrap();
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Interleaved)
        .with_limits(DecodeLimits::default().with_max_threads(2));
    let expected = decode(&raw, &options).unwrap();
    let stride = width + 3;
    let mut padded = vec![0xa5; height * stride];
    for (row, source) in padded.chunks_mut(stride).zip(samples.chunks(width)) {
        row[..width].copy_from_slice(source);
    }
    let write = |workspace: &mut Part1DecodeWorkspace, output: &mut [u8]| {
        decode_into_with_workspace(
            &raw,
            &mut ImageViewMut::Interleaved {
                info: &expected.info,
                samples: output,
                stride_bytes: stride,
            },
            &options,
            workspace,
        )
    };
    // Even a worker that takes both groups needs a column and a work
    // line. Refuse each in turn and recover with the same workspace.
    for (length, turn) in [(width, 0), (height, 0), (height, 1)] {
        let bytes = length * size_of::<i32>();
        refuse_line(bytes, turn, || decode(&raw, &options));
        let mut workspace = Part1DecodeWorkspace::new();
        let mut output = vec![0xa5; padded.len()];
        refuse_line(bytes, turn, || write(&mut workspace, &mut output));
        assert!(output.iter().all(|&value| value == 0xa5));
        write(&mut workspace, &mut output).unwrap();
        assert_eq!(output, padded);
    }
    // Only the growth to 16 columns is optional. A refusal must still
    // give the correct samples and leave the row padding untouched.
    let mut output = vec![0xa5; padded.len()];
    refuse_one(16 * height * size_of::<i32>(), 0, || {
        write(&mut Part1DecodeWorkspace::new(), &mut output)
    })
    .unwrap();
    assert_eq!(output, padded);
    assert_eq!(decode(&raw, &options).unwrap(), expected);
}
