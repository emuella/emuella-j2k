//! Selective arithmetic bypass that starts at an earlier bit-plane than that
//! of Part 1 (ISO/IEC 15444-2:2021 Annex P).

use super::*;
use alloc::{vec, vec::Vec};

const BYPASS: u8 = CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS;
const TERMINATE: u8 = CodeBlockStyle::TERMINATE_EACH_PASS;

/// The segments of `passes` coding passes whose lengths are `lengths`. With
/// the bypass from bit-plane b on, the passes up to the cleanup pass of
/// bit-plane b − 1 are the first; each later bit-plane then has a raw segment
/// of two passes and an arithmetic one of its cleanup pass.
fn segments(
    bitplane: u8,
    terminated: bool,
    passes: u16,
    lengths: &[usize],
) -> Vec<CodeBlockSegment> {
    let first = 1 + 3 * (u16::from(bitplane) - 2);
    let mut left = passes;
    let mut segments = Vec::new();
    for (index, byte_len) in lengths.iter().enumerate() {
        let coding_passes = match index {
            _ if terminated => 1,
            0 => first,
            index if index % 2 == 1 => 2,
            _ => 1,
        };
        let coding_passes = left.min(coding_passes);
        left -= coding_passes;
        segments.push(CodeBlockSegment {
            byte_len: *byte_len,
            coding_passes,
        });
    }
    assert_eq!(left, 0);
    segments
}

/// What every decoder makes of a block, which they must agree on: its
/// coefficients, and twice their midpoints.
fn decode(
    data: &[u8],
    segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
) -> Result<(Vec<i32>, Vec<i32>)> {
    let mut scratch = CodeBlockDecodeScratch::new();
    let count = spec.dimensions.coefficient_count();
    let mut agreed = None;
    for backend in 0..4 {
        let (mut reversible, mut irreversible) = (vec![0; count], vec![0; count]);
        let (out, scratch) = (&mut reversible, &mut scratch);
        match backend {
            0 => {
                decode_baseline_code_block_segments_with_scratch(data, segments, spec, out, scratch)
                    .map(drop)
            }
            1 => decode_baseline_code_block_segments_with_packed_scratch_outcome(
                data, segments, spec, out, scratch,
            )
            .map(drop),
            2 => decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                data, segments, spec, out, scratch,
            )
            .map(drop),
            _ => decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                data, segments, spec, out, scratch,
            )
            .map(drop),
        }?;
        let out = &mut irreversible;
        match backend {
            0 => decode_irreversible_code_block_segments_with_scratch(
                data, segments, spec, out, scratch,
            )
            .map(drop),
            1 => decode_irreversible_code_block_segments_with_packed_scratch_outcome(
                data, segments, spec, out, scratch,
            )
            .map(drop),
            2 => decode_irreversible_code_block_segments_with_sparse_scratch_outcome(
                data, segments, spec, out, scratch,
            )
            .map(drop),
            _ => decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
                data, segments, spec, out, scratch,
            )
            .map(drop),
        }?;
        let decoded = (reversible, irreversible);
        assert_eq!(agreed.get_or_insert_with(|| decoded.clone()), &decoded);
    }
    Ok(agreed.unwrap())
}

/// A row of 11 and −3, worked by hand from D.3 and D.6 of ISO/IEC 15444-1.
///
/// Four bit-planes hold 1011 and 0011. The cleanup pass of the first is
/// arithmetic, and codes 11 as significant beside a zero, as it codes a row
/// of 8 and 0. From the second bit-plane on the other passes are raw.
///
/// - Second: significance propagation takes −3, whose neighbour is
///   significant, as 0. Refinement takes 0 of 11. The bits are 00.
/// - Third: −3 becomes significant, 1, with a negative sign, 1. Refinement
///   takes 1 of 11 alone, for −3 joined in this bit-plane. The bits are 111.
/// - Fourth: refinement takes 1 of each. The bits are 11.
///
/// No cleanup pass has a coefficient left, and so none has a byte.
#[test]
fn raw_passes_from_the_second_bitplane_match_bits_worked_by_hand() {
    let dimensions = CodeBlockDimensions::new(2, 1).unwrap();
    let (mut first, mut lengths) = (Vec::new(), Vec::new());
    encode_baseline_code_block_segments_with_scratch(
        &[8, 0],
        CodeBlockEncodeSpec {
            dimensions,
            subband: Subband::LowLow,
            available_bitplanes: 4,
            code_block_style: TERMINATE,
        },
        &mut first,
        &mut lengths,
        &mut CodeBlockEncodeScratch::new(),
    )
    .unwrap();
    first.truncate(lengths[0]);
    let style = |bitplane| {
        CodeBlockStyle::from_bits(BYPASS)
            .with_bypass_from_bitplane(bitplane)
            .unwrap()
    };
    let spec = |passes, bitplane| CodeBlockDecodeSpec {
        dimensions,
        available_bitplanes: 4,
        missing_most_significant_bitplanes: 0,
        coding_passes: passes,
        style: style(bitplane),
        subband: Subband::LowLow,
    };
    let mut data = first.clone();
    data.extend([0b0000_0000, 0b1110_0000, 0b1100_0000]);
    let lengths = [first.len(), 1, 0, 1, 0, 1, 0];
    assert_eq!(
        decode(&data, &segments(2, false, 10, &lengths), spec(10, 2)),
        Ok((vec![11, -3], vec![23, -7]))
    );
    // Without the last bit-plane: 101 and 001, and the middle of the halves.
    let cut = &data[..data.len() - 1];
    assert_eq!(
        decode(cut, &segments(2, false, 7, &lengths[..5]), spec(7, 2))
            .unwrap()
            .1,
        [22, -6]
    );
    // The same bytes with a termination at each pass, each raw one its own.
    let mut data = first.clone();
    data.extend([0, 0, 0b1100_0000, 0b1000_0000, 0b1100_0000]);
    let lengths = [first.len(), 1, 1, 0, 1, 1, 0, 0, 1, 0];
    let mut terminated = spec(10, 2);
    terminated.style = CodeBlockStyle::from_bits(BYPASS | TERMINATE)
        .with_bypass_from_bitplane(2)
        .unwrap();
    assert_eq!(
        decode(&data, &segments(2, true, 10, &lengths), terminated),
        Ok((vec![11, -3], vec![23, -7]))
    );
}

/// Every start and style returns the coefficients, and the segments have the
/// passes that the start gives them.
#[test]
fn blocks_return_from_every_start_and_style() {
    let mut state = 0x2545_f491_u32;
    let mut scratch = CodeBlockEncodeScratch::new();
    for (width, height, shift) in [(18, 17, 20), (1, 37, 22), (64, 5, 17), (3, 3, 24)] {
        let coefficients = (0..width * height)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state as i32) >> shift
            })
            .collect::<Vec<_>>();
        let largest = coefficients
            .iter()
            .map(|value| value.unsigned_abs())
            .max()
            .unwrap();
        let planes = (32 - largest.leading_zeros()) as u8;
        let dimensions = CodeBlockDimensions::new(width, height).unwrap();
        for code_block_style in 0..64 {
            let encoded = CodeBlockEncodeSpec {
                dimensions,
                subband: Subband::HighLow,
                available_bitplanes: planes,
                code_block_style,
            };
            let mut starts = Vec::new();
            for bitplane in 2..=5 {
                let (mut data, mut lengths) = (Vec::new(), Vec::new());
                let block = encode_code_block_segments_with_bypass_from(
                    &coefficients,
                    encoded,
                    bitplane,
                    &mut data,
                    &mut lengths,
                    &mut scratch,
                )
                .unwrap();
                let terminated = code_block_style & TERMINATE != 0;
                let segments = if code_block_style & (BYPASS | TERMINATE) == 0 {
                    vec![CodeBlockSegment {
                        byte_len: data.len(),
                        coding_passes: block.pass_count,
                    }]
                } else {
                    segments(bitplane, terminated, block.pass_count, &lengths)
                };
                let style = CodeBlockStyle::from_bits(code_block_style)
                    .with_bypass_from_bitplane(bitplane)
                    .unwrap();
                let spec = CodeBlockDecodeSpec {
                    dimensions,
                    available_bitplanes: planes,
                    missing_most_significant_bitplanes: 0,
                    coding_passes: block.pass_count,
                    style,
                    subband: Subband::HighLow,
                };
                let decoded = decode(&data, &segments, spec).unwrap();
                assert_eq!(decoded.0, coefficients, "{code_block_style} {bitplane}");
                starts.push(data);
            }
            // The start counts only where the style selects the bypass, and
            // the fifth is that of Part 1.
            let mut data = Vec::new();
            encode_baseline_code_block_segments_with_scratch(
                &coefficients,
                encoded,
                &mut data,
                &mut Vec::new(),
                &mut scratch,
            )
            .unwrap();
            assert_eq!(data, starts[3]);
            if code_block_style & BYPASS == 0 {
                assert!(starts.iter().all(|start| *start == data));
            } else {
                assert!(starts.windows(2).all(|pair| pair[0] != pair[1]));
            }
        }
    }
}

#[test]
fn other_starts_do_not_exist() {
    for bitplane in [0, 1, 6, 255] {
        assert_eq!(
            CodeBlockStyle::NONE.with_bypass_from_bitplane(bitplane),
            None
        );
    }
    assert_eq!(
        CodeBlockStyle::NONE.with_bypass_from_bitplane(5),
        Some(CodeBlockStyle::NONE)
    );
}
