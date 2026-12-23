//! Cutting a code-block after any pass, in every style, and what each cut costs.

use super::*;
use alloc::vec;

struct Block {
    name: &'static str,
    width: u16,
    height: u16,
    coefficients: Vec<i32>,
}

fn noise(seed: u32) -> impl FnMut() -> u32 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    }
}

fn blocks() -> Vec<Block> {
    let mut random = noise(0x9e37_79b9);
    let mut block = |name, width: u16, height: u16, value: &mut dyn FnMut(u32, usize) -> i32| {
        let count = usize::from(width) * usize::from(height);
        Block {
            name,
            width,
            height,
            coefficients: (0..count).map(|index| value(random(), index)).collect(),
        }
    };
    vec![
        // Every bit-plane dense: long raw and arithmetic passes.
        block("dense", 18, 17, &mut |r, _| (r as i32) >> 19),
        // Magnitudes that fall off, as wavelet coefficients do.
        block("sparse", 33, 24, &mut |r, _| {
            let magnitude = (r & 0x3ff) >> (r >> 28).min(10);
            if r & 0x400 == 0 {
                magnitude as i32
            } else {
                -(magnitude as i32)
            }
        }),
        // One coefficient: many passes add no byte at all.
        block("single", 16, 16, &mut |_, i| {
            if i == 37 { -0x5a5 } else { 0 }
        }),
        // All ones, which make the raw coder stuff bytes.
        block("ones", 13, 7, &mut |_, _| -0x7ff),
        block("tall", 1, 37, &mut |r, _| (r as i32) >> 21),
        // The deepest block the decoder takes.
        block("deep", 5, 9, &mut |r, _| (r as i32) >> 2),
    ]
}

fn spec(block: &Block, style: u8, subband: Subband) -> (CodeBlockEncodeSpec, u8) {
    let maximum = block
        .coefficients
        .iter()
        .map(|value| value.unsigned_abs())
        .max()
        .unwrap();
    let planes = (32 - maximum.leading_zeros()) as u8;
    let spec = CodeBlockEncodeSpec {
        dimensions: CodeBlockDimensions::new(block.width, block.height).unwrap(),
        subband,
        available_bitplanes: planes,
        code_block_style: style,
    };
    (spec, planes)
}

/// The segments of the first `count` passes: the terminated ones, and the open
/// one cut after the last pass.
fn segments(passes: &[CodeBlockEncodePass], count: usize) -> Vec<CodeBlockSegment> {
    let mut segments = Vec::new();
    let (mut start, mut first) = (0, 0);
    for (index, pass) in passes[..count].iter().enumerate() {
        if pass.terminated || index + 1 == count {
            segments.push(CodeBlockSegment {
                byte_len: pass.byte_len - start,
                coding_passes: (index + 1 - first) as u16,
            });
            start = pass.byte_len;
            first = index + 1;
        }
    }
    segments
}

fn decode(
    bytes: &[u8],
    segments: &[CodeBlockSegment],
    spec: CodeBlockEncodeSpec,
    reversible: bool,
) -> Result<Vec<i32>> {
    let decode = CodeBlockDecodeSpec {
        dimensions: spec.dimensions,
        available_bitplanes: spec.available_bitplanes,
        missing_most_significant_bitplanes: 0,
        coding_passes: segments.iter().map(|segment| segment.coding_passes).sum(),
        style: CodeBlockStyle::from_bits(spec.code_block_style),
        subband: spec.subband,
    };
    let mut output = vec![0; spec.dimensions.coefficient_count()];
    let mut scratch = CodeBlockDecodeScratch::new();
    let entry = if reversible {
        decode_baseline_code_block_segments_with_scratch
    } else {
        decode_irreversible_code_block_segments_with_scratch
    };
    entry(bytes, segments, decode, &mut output, &mut scratch)?;
    Ok(output)
}

#[test]
fn every_pass_prefix_decodes_from_its_length_with_the_measured_error() {
    let mut encode_scratch = CodeBlockEncodeScratch::new();
    let mut distortion_scratch = CodeBlockDistortionScratch::new();
    for block in blocks() {
        for style in 0..64 {
            let subband =
                [Subband::LowLow, Subband::HighLow, Subband::HighHigh][usize::from(style) % 3];
            let (spec, planes) = spec(&block, style, subband);
            let stride = usize::from(block.width);
            let (mut whole, mut lengths) = (Vec::new(), Vec::new());
            encode_baseline_code_block_segments_with_strided_scratch(
                &block.coefficients,
                stride,
                spec,
                &mut whole,
                &mut lengths,
                &mut encode_scratch,
            )
            .unwrap();
            let (mut bytes, mut passes) = (Vec::new(), Vec::new());
            let summary = encode_baseline_code_block_passes_with_strided_scratch(
                &block.coefficients,
                stride,
                spec,
                &mut bytes,
                &mut passes,
                &mut encode_scratch,
            )
            .unwrap();
            let name = block.name;
            assert_eq!(bytes, whole, "{name} style {style}");
            assert_eq!(passes.len(), usize::from(summary.pass_count));
            assert_eq!(
                segments(&passes, passes.len())
                    .iter()
                    .map(|segment| segment.byte_len)
                    .collect::<Vec<_>>(),
                lengths,
                "{name} style {style}"
            );

            let mut errors = [Vec::new(), Vec::new()];
            for (errors, reversible) in errors.iter_mut().zip([true, false]) {
                code_block_pass_squared_errors(
                    &block.coefficients,
                    stride,
                    spec,
                    reversible,
                    errors,
                    &mut distortion_scratch,
                )
                .unwrap();
                assert_eq!(errors.len(), passes.len() + 1);
                assert_eq!(errors.last(), Some(&0));
            }
            let mut last = 0;
            for count in 1..=passes.len() {
                let cut = passes[count - 1].byte_len;
                assert!(cut >= last, "{name} style {style} pass {count}");
                assert_ne!(cut, 0, "{name} style {style} pass {count}");
                assert_ne!(bytes[cut - 1], 0xff, "{name} style {style} pass {count}");
                last = cut;
                let parts = segments(&passes, count);
                for (errors, reversible) in errors.iter().zip([true, false]) {
                    // The irreversible decoder keeps a bit for the half step.
                    if !reversible && planes > 29 {
                        continue;
                    }
                    let decoded =
                        decode(&bytes[..cut], &parts, spec, reversible).unwrap_or_else(|error| {
                            panic!("{name} style {style} pass {count}: {error}")
                        });
                    let error: u128 = decoded
                        .iter()
                        .zip(&block.coefficients)
                        .map(|(&got, &want)| {
                            let (got, want) = if reversible {
                                (2 * i64::from(got), 2 * i64::from(want))
                            } else {
                                let half = i64::from(want.signum());
                                (i64::from(got), 2 * i64::from(want) + half)
                            };
                            u128::from(got.abs_diff(want)).pow(2)
                        })
                        .sum();
                    assert_eq!(
                        error, errors[count],
                        "{name} style {style} pass {count} reversible {reversible}"
                    );
                }
            }
        }
    }
}

/// The reference encoder and the packed one agree on every length.
#[test]
fn both_encoders_give_the_same_lengths() {
    for block in blocks() {
        for style in [0, 1] {
            let (spec, _) = spec(&block, style, Subband::LowHigh);
            let [reference, packed] = [false, true].map(|packed| {
                let mut scratch = CodeBlockEncodeScratch::new();
                scratch.backend_override = Some(packed);
                let (mut bytes, mut passes) = (Vec::new(), Vec::new());
                encode_baseline_code_block_passes_with_strided_scratch(
                    &block.coefficients,
                    usize::from(block.width),
                    spec,
                    &mut bytes,
                    &mut passes,
                    &mut scratch,
                )
                .unwrap();
                (bytes, passes)
            });
            assert_eq!(reference, packed, "{} style {style}", block.name);
        }
    }
}

/// The error after each pass, worked by hand.
#[test]
fn distortion_follows_the_reconstruction_points() {
    // 5 and -2 in a 2 by 1 block, three planes. 5 becomes significant in the
    // cleanup pass of plane 2, -2 in the significance pass of plane 1, where 5
    // is refined. Plane 0 refines both.
    let spec = CodeBlockEncodeSpec {
        dimensions: CodeBlockDimensions::new(2, 1).unwrap(),
        subband: Subband::LowLow,
        available_bitplanes: 3,
        code_block_style: 0,
    };
    let mut scratch = CodeBlockDistortionScratch::new();
    let mut errors = Vec::new();
    let mut measure = |reversible| {
        code_block_pass_squared_errors(&[5, -2], 2, spec, reversible, &mut errors, &mut scratch)
            .unwrap();
        errors.clone()
    };
    // In half steps: values 10 and 4. After plane 2: 12 and 0. After plane 1's
    // significance pass 12 and 6, after its refinement 10 and 6.
    assert_eq!(measure(true), [100 + 16, 4 + 16, 4 + 4, 4, 4, 4, 0, 0]);
    // Values 11 and 5, so that the last plane too has a midpoint.
    assert_eq!(
        measure(false),
        [121 + 25, 1 + 25, 1 + 1, 1 + 1, 1 + 1, 1 + 1, 0, 0]
    );
}

#[test]
fn an_empty_block_has_no_passes_and_no_error() {
    let spec = CodeBlockEncodeSpec {
        dimensions: CodeBlockDimensions::new(4, 4).unwrap(),
        subband: Subband::LowLow,
        available_bitplanes: 3,
        code_block_style: 0,
    };
    let mut errors = vec![9];
    let mut scratch = CodeBlockDistortionScratch::new();
    code_block_pass_squared_errors(&[0; 16], 4, spec, true, &mut errors, &mut scratch).unwrap();
    assert_eq!(errors, [0]);
    let mut passes = vec![CodeBlockEncodePass::default()];
    encode_baseline_code_block_passes_with_strided_scratch(
        &[0; 16],
        4,
        spec,
        &mut Vec::new(),
        &mut passes,
        &mut CodeBlockEncodeScratch::new(),
    )
    .unwrap();
    assert!(passes.is_empty());
    for (stride, count) in [(3, 16), (4, 15)] {
        assert!(matches!(
            code_block_pass_squared_errors(
                &vec![1; count],
                stride,
                spec,
                true,
                &mut errors,
                &mut scratch
            ),
            Err(Tier1Error::CoefficientBufferTooSmall { .. })
        ));
    }
}
