//! Refuse every allocation of one block, including growth of a byte stream.
//! No abort is acceptable. Reuse the same scratch after each refusal.

use super::*;
use emuella_j2k::{
    GeneralEncodeLayers, ImageViewMut, Part1DecodeWorkspace, decode_into_with_workspace,
    encode_general_into,
};
use emuella_j2k_codestream as stream;
use emuella_j2k_codestream::general_encode::GeneralEncodeError;
use emuella_j2k_ht as ht;
use emuella_j2k_tier1 as t1;

fn observe<T>(turn: usize, call: impl FnOnce() -> T) -> (usize, T) {
    COUNT.store(0, SeqCst);
    TURN.store(turn, SeqCst);
    // A facade call selects one allocation size. The direct block
    // probes cover every size.
    let max = COUNTED_MAX.load(SeqCst);
    COUNTED.store(if max == usize::MAX { 0 } else { max }, SeqCst);
    let result = call();
    COUNTED.store(usize::MAX, SeqCst);
    TURN.store(usize::MAX, SeqCst);
    (COUNT.load(SeqCst), result)
}

fn sweep<S: Default, T: PartialEq + std::fmt::Debug, E: std::fmt::Debug>(
    mut call: impl FnMut(&mut S) -> Result<T, E>,
    storage: impl Fn(E) -> bool,
) {
    let mut scratch = S::default();
    let (count, expected) = observe(usize::MAX, || call(&mut scratch));
    let expected = expected.unwrap();
    assert!(
        count > 0,
        "no allocation of {} bytes",
        COUNTED_MAX.load(SeqCst)
    );
    for turn in 0..count {
        let mut scratch = S::default();
        let (_, refusal) = observe(turn, || call(&mut scratch));
        assert!(
            storage(refusal.unwrap_err()),
            "allocation {turn} of {count}"
        );
        assert_eq!(call(&mut scratch).unwrap(), expected);
    }
}

fn classic(error: t1::Tier1Error) -> bool {
    assert!(error.is_allocation_failure());
    assert!(error.to_string().contains("allocate"));
    matches!(GeneralEncodeError::from(error), GeneralEncodeError::AllocationFailed { bytes } if bytes > 0)
}

fn tier1() {
    let samples = std::array::from_fn::<_, 256, _>(|i| (i * 37 % 253) as i32 - 126);
    let spec = t1::CodeBlockEncodeSpec {
        dimensions: t1::CodeBlockDimensions::new(16, 16).unwrap(),
        subband: t1::Subband::LowLow,
        available_bitplanes: 8,
        code_block_style: 0,
    };
    let mut bytes = vec![];
    let block = t1::encode_baseline_code_block(&samples, spec, &mut bytes).unwrap();
    let decode = t1::CodeBlockDecodeSpec {
        dimensions: spec.dimensions,
        subband: spec.subband,
        available_bitplanes: spec.available_bitplanes,
        missing_most_significant_bitplanes: block.missing_bitplanes,
        coding_passes: block.pass_count,
        style: t1::CodeBlockStyle::NONE,
    };
    let segments = [t1::CodeBlockSegment {
        byte_len: bytes.len(),
        coding_passes: block.pass_count,
    }];
    let short = t1::decode_baseline_code_block(&bytes, decode, &mut []).unwrap_err();
    assert!(!short.is_allocation_failure());
    assert!(matches!(
        short,
        t1::Tier1Error::CoefficientBufferTooSmall { .. }
    ));
    sweep(
        |_: &mut ()| t1::baseline_pass_prefix_lengths_test_fixture(&bytes, decode),
        classic,
    );
    for backend in 0..3 {
        sweep(
            |scratch| {
                let mut output = [777; 256];
                let result = match backend {
                    0 => t1::decode_baseline_code_block_segments_with_scratch(
                        &bytes,
                        &segments,
                        decode,
                        &mut output,
                        scratch,
                    )
                    .map(|_| ()),
                    1 => t1::decode_baseline_code_block_segments_with_packed_scratch_outcome(
                        &bytes,
                        &segments,
                        decode,
                        &mut output,
                        scratch,
                    )
                    .map(|_| ()),
                    _ => t1::decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                        &bytes,
                        &segments,
                        decode,
                        &mut output,
                        scratch,
                    )
                    .map(|_| ()),
                };
                if result.is_err() {
                    assert_eq!(output, [777; 256]);
                }
                result?;
                assert_eq!(output, samples);
                Ok(output)
            },
            classic,
        );
    }
    for code_block_style in [1, 5] {
        let spec = t1::CodeBlockEncodeSpec {
            code_block_style,
            ..spec
        };
        sweep(
            |scratch| {
                let mut bytes = Vec::new();
                let mut cuts = Vec::new();
                let result = t1::encode_baseline_code_block_cuts_with_strided_scratch(
                    &samples, 16, spec, &mut bytes, &mut cuts, scratch,
                );
                if result.is_err() {
                    assert!(bytes.is_empty());
                }
                result?;
                Ok((bytes, cuts))
            },
            classic,
        );
        sweep(
            |scratch| {
                let mut bytes = Vec::new();
                let mut passes = Vec::new();
                t1::encode_baseline_code_block_passes_with_strided_scratch(
                    &samples,
                    16,
                    spec,
                    11,
                    &mut bytes,
                    &mut passes,
                    scratch,
                )?;
                Ok((bytes, passes))
            },
            classic,
        );
        sweep(
            |scratch| {
                let mut bytes = Vec::new();
                let mut lengths = Vec::new();
                t1::encode_baseline_code_block_segments_with_scratch(
                    &samples,
                    spec,
                    &mut bytes,
                    &mut lengths,
                    scratch,
                )?;
                Ok((bytes, lengths))
            },
            classic,
        );
    }
    sweep(
        |scratch| {
            let mut errors = Vec::new();
            t1::code_block_pass_squared_errors(&samples, 16, spec, true, &mut errors, scratch)?;
            Ok(errors)
        },
        classic,
    );
}

fn high_throughput() {
    let mut samples = [1; 256];
    samples[128..].fill(3);
    let cleanup = ht::encode_ht_cleanup_block(&samples, 16, 16, 16, 8)
        .unwrap()
        .unwrap();
    let request = ht::HtSetDecodeRequest {
        width: 16,
        height: 16,
        cleanup: &cleanup.segment,
        refinement: &[],
        coding_passes: 1,
        skipped_bitplanes: cleanup.missing_most_significant_bitplanes,
        magnitude_bitplanes: 8,
        vertically_causal: false,
    };
    let decode = |scratch: &mut ht::HtSetScratch| {
        let mut output = [777; 256];
        let result = ht::decode_ht_set(&request, &mut output, scratch);
        if result.is_err() {
            assert_eq!(output, [777; 256]);
        }
        result.map(|_| output)
    };
    // Select the process's backend before measuring per-block storage.
    decode(&mut ht::HtSetScratch::default()).unwrap();
    let refused = |error: ht::HtSetDecodeError| {
        assert!(error.to_string().contains("allocate"));
        error.is_allocation_failure()
    };
    let damaged = ht::validate_ht_refinement_segment(&[0xff]).unwrap_err();
    assert!(!damaged.is_allocation_failure());
    sweep(decode, refused);
    sweep(
        |scratch| {
            ht::trace_ht_cleanup(
                16,
                16,
                &cleanup.segment,
                request.skipped_bitplanes,
                scratch,
                |_| {},
            )
        },
        refused,
    );
    for magnitude_refinement in [false, true] {
        sweep(
            |_: &mut ()| {
                ht::encode_ht_refinement_segment(&ht::HtRefinementEncodeRequest {
                    width: 16,
                    height: 16,
                    coefficients: &samples,
                    stride: 16,
                    magnitude_refinement,
                    vertically_causal: false,
                })
            },
            |error| {
                matches!(
                    GeneralEncodeError::from(error),
                    GeneralEncodeError::AllocationFailed { .. }
                )
            },
        );
    }
}

// Distinct odd dimensions let these calls single out the code-block
// allocations among those of the rest of a decode or encode.
fn facade() {
    const WIDTH: usize = 29;
    const HEIGHT: usize = 31;
    const AREA: usize = WIDTH * HEIGHT;
    const PADDED: usize = (WIDTH + 2) * (HEIGHT + 2);
    const HT_PADDED: usize = (WIDTH + 1) * (HEIGHT + 1);
    let samples = std::array::from_fn::<_, AREA, _>(|i| (i * 37 % 253) as u8);
    let components = [GeneralEncodeComponent::new(8, false, &samples, WIDTH)];
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    let control = GeneralEncodeControl::default().with_max_threads(1);
    let classic = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let ht = classic.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
        GeneralEncodeHtPasses::Refinement,
    ));
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Interleaved);
    let storage = |e| matches!(e, J2kError::AllocationFailed { .. });
    // The packed neighbourhood and sign contexts each use eight bytes
    // per padded sample. HT magnitudes take four bytes per rounded sample.
    for (encode, dec_size, split) in [(classic, PADDED * 8, true), (ht, HT_PADDED * 4, false)] {
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[7, 255]));
        let codestream = encode_general_with(&image, &encode, &markers, &control).unwrap();
        // The encoder's padded signs or HT significance flags, and the
        // HT cleanup encoder's two rows of contexts.
        for size in [Some(PADDED), (!split).then_some(WIDTH.div_ceil(2) + 2)]
            .into_iter()
            .flatten()
        {
            COUNTED_MAX.store(size, SeqCst);
            sweep(
                |_: &mut ()| {
                    let mut output = Vec::new();
                    let result =
                        encode_general_into(&image, &mut output, &encode, &markers, &control);
                    if result.is_err() {
                        assert!(output.is_empty());
                    }
                    result.map(|_| output)
                },
                storage,
            );
        }
        let info = decode(&codestream, &options).unwrap().info;
        let decode = |workspace: &mut Part1DecodeWorkspace| {
            let mut output = [0xa5; AREA];
            let result = decode_into_with_workspace(
                &codestream,
                &mut ImageViewMut::Interleaved {
                    info: &info,
                    samples: &mut output,
                    stride_bytes: WIDTH,
                },
                &options,
                workspace,
            );
            if result.is_err() {
                assert_eq!(output, [0xa5; AREA]);
            }
            result.map(|_| output)
        };
        let mut workspace = Part1DecodeWorkspace::new();
        assert_eq!(decode(&mut workspace).unwrap(), samples);
        if split {
            // The two classic layers split a codeword across packets.
            assert!(workspace.segment_capacity() > 0);
        }
        for size in [4 * AREA, dec_size, workspace.segment_capacity()] {
            if size != 0 {
                COUNTED_MAX.store(size, SeqCst);
                sweep(decode, storage);
            }
        }
        COUNTED_MAX.store(usize::MAX, SeqCst);
    }
}

fn profile() {
    let (width, height) = (29_u32, 31_u32);
    let input = stream::GrayscaleU8Encode {
        width,
        height,
        samples: &PLANE,
        stride_bytes: width as usize,
    };
    // The encoder's two rows of cleanup contexts.
    COUNTED_MAX.store(29_usize.div_ceil(2) + 2, SeqCst);
    sweep(
        |_: &mut ()| stream::encode_htj2k_grayscale_u8_no_decomp(input),
        |error| error.is_allocation_failure(),
    );
    COUNTED_MAX.store(usize::MAX, SeqCst);
    let file = stream::encode_htj2k_grayscale_u8_no_decomp(input).unwrap();
    // Samples, magnitudes, flags and the rows of predictors, octets and
    // quads. The tuples have the fields of the per-octet and per-quad
    // accumulators so the sizes account for platform alignment.
    for size in [
        29 * 31 * size_of::<ht::HtCleanupSample>(),
        30 * 32 * 4,
        30 * 32,
        16 * 16 * 4,
        16 * 8 * size_of::<(u8, u16, u64)>(),
        16 * 15 * size_of::<(u8, Option<u16>)>(),
    ] {
        COUNTED_MAX.store(size, SeqCst);
        sweep(
            |_: &mut ()| stream::htj2k_lossless_no_decomp_workload_profile(&file),
            |error| error.is_allocation_failure(),
        );
    }
    COUNTED_MAX.store(usize::MAX, SeqCst);
}

pub(super) fn check() {
    tier1();
    high_throughput();
    cleanup();
    words();
    // Backend selection is process-wide. Exercise the backends that
    // actually prepare a MagSgn byte stream on the available hardware.
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("bmi2") {
        prepared("avx2-bmi2");
    }
    #[cfg(target_arch = "aarch64")]
    prepared("neon");
    facade();
    profile();
}

const DENSE: [i32; 4096] = {
    let mut values = [0; 4096];
    let mut i = 0;
    while i < values.len() {
        values[i] = ((i as u32).wrapping_mul(2_654_435_761) >> 17) as i32 - 16384;
        i += 1;
    }
    values
};

pub(super) const CHILD: &str = "EMUELLA_TEST_HT_PREPARED_STORAGE";

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn prepared(backend: &str) {
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "storage_that_is_refused_is_told_from_damage",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("EMUELLA_J2K_HT_BACKEND", backend)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&result.stdout);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success() && out.contains("1 passed"),
        "{backend} {out}{error}"
    );
}

pub(super) fn check_prepared() {
    let cleanup = ht::encode_ht_cleanup_block(&DENSE, 64, 64, 64, 16)
        .unwrap()
        .unwrap();
    let refinement = [1];
    for refinement in [&[][..], refinement.as_slice()] {
        let request = ht::HtSetDecodeRequest {
            width: 64,
            height: 64,
            cleanup: &cleanup.segment,
            refinement,
            coding_passes: if refinement.is_empty() { 1 } else { 2 },
            skipped_bitplanes: 14,
            magnitude_bitplanes: 16,
            vertically_causal: false,
        };
        let decode = |scratch: &mut ht::HtSetScratch| {
            let mut output = [777; 4096];
            let result = ht::decode_ht_set(&request, &mut output, scratch);
            if result.is_err() {
                assert_eq!(output, [777; 4096]);
            }
            result.map(|_| output)
        };
        decode(&mut ht::HtSetScratch::default()).unwrap();
        let (count, _) = observe(usize::MAX, || decode(&mut ht::HtSetScratch::default()));
        assert!(
            count >= 5,
            "expected prepared bytes and stuffing offsets, got {count} allocations"
        );
        sweep(decode, |error| error.is_allocation_failure());
    }
    sweep(
        |_: &mut ()| ht::fast_magsgn_reader_workload_for_bench(&[0xff, 12, 0xff, 3], &[4, 8]),
        layout_refusal,
    );
}

fn cleanup() {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (coefficients, width, height) in [
        (&DENSE[..], 64, 64),
        (&DENSE[..], 53, 37),
        (&[1; 23][..], 23, 1),
    ] {
        let block =
            ht::encode_ht_cleanup_block(coefficients, width, height, usize::from(width), 16)
                .unwrap()
                .unwrap();
        let checked =
            ht::try_encode_ht_cleanup_block(coefficients, width, height, usize::from(width), 16)
                .unwrap()
                .unwrap();
        assert_eq!(checked, block);
        hash.update(&block.segment);
    }
    // Cleanup segments from the encoder before storage refusal was handled.
    assert_eq!(
        hash.finalize().as_slice(),
        &[
            7, 148, 125, 18, 42, 47, 11, 225, 110, 242, 163, 59, 10, 27, 137, 32, 171, 178, 132,
            82, 128, 196, 85, 131, 131, 238, 221, 83, 188, 99, 252, 165
        ]
    );
    assert_eq!(ht::try_encode_ht_cleanup_block(&[0], 1, 1, 1, 2), Ok(None));
    assert_eq!(
        ht::try_encode_ht_cleanup_block(&[], 1, 1, 1, 2),
        Err(ht::HtCleanupBlockError::Coding(
            ht::HtCleanupEncodeError::CoefficientBufferTooSmall
        ))
    );
    // A dense block grows its streams many times. A short one can
    // first need storage when terminating the streams and joining them.
    for (coefficients, side) in [(&DENSE[..], 64), (&[1][..], 1)] {
        sweep(
            |_: &mut ()| {
                ht::try_encode_ht_cleanup_block(coefficients, side, side, usize::from(side), 16)
            },
            |error| {
                assert!(error.to_string().contains("allocate"));
                matches!(GeneralEncodeError::from(error), GeneralEncodeError::AllocationFailed {bytes} if bytes > 0)
            },
        );
    }
    sweep(
        |_: &mut ()| ht::encode_ht_cleanup_block(&DENSE, 64, 64, 64, 16),
        |error| {
            assert!(error.to_string().contains("allocate"));
            error == ht::HtCleanupEncodeError::UvlcValueTooLarge
        },
    );
}

fn layout_refusal(error: ht::HtLayoutError) -> bool {
    assert!(error.to_string().contains("allocate"));
    error.is_allocation_failure()
}

fn words() {
    let short = ht::HtCleanupPassSegmentLayout::from_cleanup_pass_bytes(&[]).unwrap_err();
    assert!(!short.is_allocation_failure());
    sweep(
        |scratch| {
            ht::predestuffed_magsgn_reader_workload_for_bench(scratch, &[0xff, 1, 2], &[3, 7])
        },
        layout_refusal,
    );
    sweep(
        |scratch| ht::predestuffed_vlc_reader_workload_for_bench(scratch, &[1, 2, 3, 4], &[3, 7]),
        layout_refusal,
    );
}
