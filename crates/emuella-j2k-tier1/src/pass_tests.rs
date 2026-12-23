//! Cutting a code-block after any pass, in every style, and what each cut costs.

use super::*;
use alloc::{format, vec};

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
        // All ones, which make the raw coder stuff bytes. A refinement pass of
        // 68 ends with a whole byte of 0xFF.
        block("ones", 17, 4, &mut |_, _| -0x7ff),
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
                u16::MAX,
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

/// Coding that stops at a pass keeps the segments before it and ends the last
/// one with the termination of the style. For arithmetic passes, stopping after
/// a bit-plane must give what the same block without its lower bit-planes does,
/// which is a whole one. For raw passes, predictable termination must change
/// nothing but the bits that fill the last byte, to 0 and 1 by turns.
#[test]
fn a_block_that_stops_at_a_pass_ends_as_its_style_says() {
    let mut scratch = CodeBlockEncodeScratch::new();
    scratch.trace.enabled = true;
    scratch.packed.trace.enabled = true;
    let mut fills = [false; 7];
    let mut stuffed = 0;
    for block in blocks() {
        for style in 0..64 {
            let (spec, planes) = spec(&block, style, Subband::HighLow);
            let mut encode = |spec, coefficients: &[i32], most| {
                let (mut bytes, mut passes) = (Vec::new(), Vec::new());
                let summary = encode_baseline_code_block_passes_with_strided_scratch(
                    coefficients,
                    usize::from(block.width),
                    spec,
                    most,
                    &mut bytes,
                    &mut passes,
                    &mut scratch,
                )
                .unwrap();
                let trace = [&scratch.trace, &scratch.packed.trace];
                let finish = trace.iter().find_map(|trace| trace.events.last()).cloned();
                (bytes, passes, summary, finish)
            };
            let (whole, all, ..) = encode(spec, &block.coefficients, u16::MAX);
            for most in 0..=all.len() {
                let name = format!("{} style {style} pass {most}", block.name);
                let (bytes, passes, summary, finish) =
                    encode(spec, &block.coefficients, most as u16);
                assert_eq!(passes.len(), most, "{name}");
                assert_eq!(usize::from(summary.pass_count), most, "{name}");
                assert_eq!(summary.included, most > 0, "{name}");
                assert_eq!(summary.missing_bitplanes, 0, "{name}");
                assert_eq!(summary.byte_len, bytes.len(), "{name}");
                let Some(last) = passes.last() else {
                    assert_eq!((bytes, finish), (Vec::new(), None));
                    continue;
                };
                assert_eq!((last.byte_len, last.terminated), (bytes.len(), true));
                let closed = passes[..most - 1].iter().rposition(|pass| pass.terminated);
                let closed = closed.map_or(0, |pass| pass + 1);
                assert_eq!(passes[..closed], all[..closed], "{name}");
                let start = closed.checked_sub(1).map_or(0, |pass| all[pass].byte_len);
                assert_eq!(bytes[..start], whole[..start], "{name}");
                assert_ne!(bytes.last(), Some(&0xff), "{name}");

                let raw = style & 1 != 0 && most > 10 && most % 3 != 1;
                let predictable = style & 0x10 != 0;
                let ending = encode_trace::Event::Finish {
                    raw,
                    predictable,
                    length: bytes.len() - start,
                };
                assert_eq!(finish, Some(ending), "{name}");

                if raw && predictable {
                    let zeros = CodeBlockEncodeSpec {
                        code_block_style: style & !0x10,
                        ..spec
                    };
                    let (zeros, ..) = encode(zeros, &block.coefficients, most as u16);
                    // The arithmetic segments before may differ in length too.
                    let zeros = &zeros[zeros.len() - (bytes.len() - start)..];
                    let own = &bytes[start..];
                    let Some(((last, zeroed), before)) = own
                        .split_last()
                        .map(|(last, before)| ((last, zeros[before.len()]), before))
                    else {
                        continue;
                    };
                    assert_eq!(before, &zeros[..before.len()], "{name}");
                    let fill = [0, 0b1, 0b10, 0b101, 0b1010, 0b1_0101, 0b10_1010]
                        .iter()
                        .position(|&fill| fill == last ^ zeroed)
                        .unwrap_or_else(|| panic!("{name}: {last:#x} {zeroed:#x}"));
                    let filled = if fill == 0 { 0 } else { (2 << fill) - 1 };
                    assert_eq!(zeroed & filled, 0, "{name}");
                    fills[fill] = true;
                    if before.last() == Some(&0xff) && *last == 0b10_1010 {
                        stuffed += 1;
                    }
                }
                if most % 3 == 1 {
                    let below = planes - 1 - (most / 3) as u8;
                    let shifted: Vec<_> = block
                        .coefficients
                        .iter()
                        .map(|&value| {
                            let magnitude = (value.unsigned_abs() >> below) as i32;
                            if value < 0 { -magnitude } else { magnitude }
                        })
                        .collect();
                    let spec = CodeBlockEncodeSpec {
                        available_bitplanes: planes - below,
                        ..spec
                    };
                    let (shifted, ends, ..) = encode(spec, &shifted, u16::MAX);
                    assert_eq!((shifted, ends), (bytes, passes), "{name}");
                }
            }
        }
    }
    assert_eq!(fills, [true; 7]);
    assert!(stuffed > 0);
}

/// The reference encoder and the packed one agree on every length.
#[test]
fn both_encoders_give_the_same_lengths() {
    for block in blocks() {
        for (style, most) in [(0, 94), (1, 94), (0, 0), (1, 0), (0, 6), (1, 11), (1, 12)] {
            let (spec, _) = spec(&block, style, Subband::LowHigh);
            let [reference, packed] = [false, true].map(|packed| {
                let mut scratch = CodeBlockEncodeScratch::new();
                scratch.backend_override = Some(packed);
                let (mut bytes, mut passes) = (Vec::new(), Vec::new());
                let summary = encode_baseline_code_block_passes_with_strided_scratch(
                    &block.coefficients,
                    usize::from(block.width),
                    spec,
                    most,
                    &mut bytes,
                    &mut passes,
                    &mut scratch,
                )
                .unwrap();
                (summary, bytes, passes)
            });
            assert_eq!(reference, packed, "{} {style} {most}", block.name);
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
    // Each coefficient alone, down to planes 2, 1 and 0.
    let alone = |index, reversible| {
        [2, 1, 0].map(|plane| coefficient_squared_error(index, plane, reversible))
    };
    assert_eq!([alone(5, true), alone(2, true)], [[4, 0, 0], [16, 4, 0]]);
    assert_eq!([alone(5, false), alone(2, false)], [[1, 1, 0], [25, 1, 0]]);
    assert_eq!([alone(0, true), alone(0, false)], [[0; 3]; 2]);
    // No bit-plane so high that it holds a bit.
    assert_eq!(coefficient_squared_error(5, 40, true), 100);
}

/// The error of a coefficient of the region, scaled up by three bit-planes, is
/// that of its own size at three bit-planes less, and that of any other is as
/// ever.
#[test]
fn a_regions_errors_are_those_before_its_scaling() {
    for reversible in [true, false] {
        for plane in 0..8 {
            for index in 1..8 {
                let scaled =
                    coefficient_squared_error_with_region(index << 3, plane, reversible, 3);
                let own = coefficient_squared_error(index, plane.saturating_sub(3), reversible);
                assert_eq!(scaled, own, "{index} {plane} {reversible}");
                let other = coefficient_squared_error_with_region(index, plane, reversible, 3);
                let own = coefficient_squared_error(index, plane, reversible);
                assert_eq!(other, own, "{index} {plane} {reversible}");
            }
        }
    }

    // Every pass of a block of both kinds leaves the sum of what one of each
    // kind leaves, once both have the same passes.
    let spec = |bitplanes| CodeBlockEncodeSpec {
        dimensions: CodeBlockDimensions::new(5, 5).unwrap(),
        subband: Subband::LowHigh,
        available_bitplanes: bitplanes,
        code_block_style: 0,
    };
    let errors = |coefficients: &[i32], shift, reversible| {
        let mut errors = Vec::new();
        code_block_pass_squared_errors_with_region(
            coefficients,
            5,
            spec(9),
            reversible,
            shift,
            &mut errors,
            &mut CodeBlockDistortionScratch::new(),
        )
        .unwrap();
        errors
    };
    // Coefficients below 16, of which every third is of the region.
    let plain: Vec<i32> = (0..25).map(|at| (at * 7 % 31) - 15).collect();
    let is_region = |at: &usize| at.is_multiple_of(3);
    let region: Vec<i32> = (0..25)
        .map(|at| if is_region(&at) { plain[at] } else { 0 })
        .collect();
    let mixed: Vec<i32> = (0..25)
        .map(|at| plain[at] << if is_region(&at) { 4 } else { 0 })
        .collect();
    let background: u128 = (0..25)
        .filter(|at| !is_region(at))
        .map(|at| coefficient_squared_error(plain[at].unsigned_abs(), 31, true))
        .sum();
    let alone = errors(&region, 0, true);
    let both = errors(&mixed, 4, true);
    // Four bit-planes of the region and then four of the background.
    assert_eq!((alone.len(), both.len()), (1 + 10, 1 + 22));
    for (passes, error) in alone.iter().enumerate() {
        assert_eq!(both[passes], error + background, "{passes}");
    }
    assert_eq!(both.last(), Some(&0));
    // Without the shift the same numbers are far larger errors.
    assert!(errors(&mixed, 0, true)[0] > both[0]);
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
        94,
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

/// Ending a block after coding must give, for every number of passes, the
/// bytes and lengths of coding that stops there, also when it was ended after
/// more passes before.
#[test]
fn a_block_ended_after_coding_is_one_that_stopped_there() {
    let mut scratch = CodeBlockEncodeScratch::new();
    let mut cut_inside = 0;
    for block in blocks() {
        for style in 0..64 {
            let (spec, _) = spec(&block, style, Subband::LowHigh);
            let stride = usize::from(block.width);
            // Bytes before the block's own have no say.
            let mut whole = vec![0xff; usize::from(style) % 3];
            let before = whole.len();
            let mut cuts = Vec::new();
            let summary = encode_baseline_code_block_cuts_with_strided_scratch(
                &block.coefficients,
                stride,
                spec,
                &mut whole,
                &mut cuts,
                &mut scratch,
            )
            .unwrap();
            let mut code = whole.split_off(before);
            assert_eq!(cuts.len(), usize::from(summary.pass_count));
            assert_eq!(code.len(), summary.byte_len);
            code.extend([0xaa; CodeBlockEncodeCut::MAX_TAIL_BYTES]);
            for most in (0..=cuts.len()).rev() {
                let name = format!("{} style {style} pass {most}", block.name);
                let (mut bytes, mut passes) = (Vec::new(), Vec::new());
                encode_baseline_code_block_passes_with_strided_scratch(
                    &block.coefficients,
                    stride,
                    spec,
                    most as u16,
                    &mut bytes,
                    &mut passes,
                    &mut scratch,
                )
                .unwrap();
                let mut ended = Vec::new();
                let before = code.clone();
                end_code_block_after_cut(&mut code, &cuts[..most], |pass| ended.push(pass))
                    .unwrap();
                assert_eq!(ended, passes, "{name}");
                assert_eq!(code[..bytes.len()], bytes, "{name}");
                let same = bytes
                    .len()
                    .saturating_sub(CodeBlockEncodeCut::MAX_TAIL_BYTES);
                assert_eq!(code[..same], before[..same], "{name}");
                assert_eq!(code[bytes.len()..], before[bytes.len()..], "{name}");
                if let Some(last) = most.checked_sub(1).map(|last| cuts[last]) {
                    assert_eq!(last.ended_len(), bytes.len(), "{name}");
                    cut_inside += usize::from(!last.is_terminated());
                }
            }
            assert!(cuts.is_empty() || end_code_block_after_cut(&mut [], &cuts, |_| ()).is_err());
        }
    }
    assert!(cut_inside > 1000, "{cut_inside}");
}
