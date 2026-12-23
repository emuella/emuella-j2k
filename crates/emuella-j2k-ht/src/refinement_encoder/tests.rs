//! Refinement segments worked by hand from the clauses, and read back by the
//! crate's decoder, which is written apart from the encoder.

use super::*;
use crate::{
    HtSetDecodeRequest, HtSetScratch, decode_ht_set, encode_ht_cleanup_block,
    validate_ht_refinement_segment,
};

fn encode(
    coefficients: &[i32],
    width: usize,
    magnitude_refinement: bool,
    vertically_causal: bool,
) -> (Vec<u8>, bool) {
    let encoded = encode_ht_refinement_segment(&HtRefinementEncodeRequest {
        coefficients,
        width: width as u16,
        height: (coefficients.len() / width) as u16,
        stride: width,
        magnitude_refinement,
        vertically_causal,
    })
    .unwrap();
    (encoded.segment, encoded.exact)
}

/// One stripe of one group: magnitude bits and then signs, least significant
/// bit first, and the byte that both byte-streams may end in.
#[test]
fn passes_follow_the_scan_and_share_a_last_byte() {
    // Magnitude bits 1, 1 and 0, and signs 0 and 1. The bit of the first
    // sample is unknown without the MagRef pass.
    let row = [2, 1, -1, 0];
    assert_eq!(encode(&row, 4, false, false), (vec![0b1_0011], false));
    // The MagRef bit is 0 where the SigProp byte-stream has 1.
    assert_eq!(encode(&row, 4, true, false), (vec![0b1_0011, 0], true));
    // Here it is 1, and one byte serves both.
    let row = [3, 1, -1, 0];
    assert_eq!(encode(&row, 4, true, false), (vec![0b1_0011], true));

    // The third sample has no significant neighbour when the scan is there.
    assert_eq!(encode(&[2, 0, 1, 0], 4, true, false).1, false);
    assert_eq!(encode(&[2, 0, 0, 1], 4, true, false).1, false);
    // A bit of a sample already coded reaches the next one, one still to
    // come does not.
    assert_eq!(encode(&[1, 1, 2, 0], 4, true, false).1, false);
    assert_eq!(encode(&[0, 1, 2, 0], 4, true, false).1, true);

    // In the second group the fifth sample follows the first group's signs:
    // 1, 1, 1 and 0, 1, 0, and then 1 and 1.
    let row = [2, 1, -1, 1, -1];
    assert_eq!(encode(&row, 5, false, false), (vec![0b1101_0111], false));
}

/// A stripe is four lines, and the vertically causal style keeps significance
/// from reaching up into the last of them.
#[test]
fn propagation_crosses_stripes_unless_causal() {
    let column = [0, 0, 0, -1, 3];
    assert_eq!(encode(&column, 1, true, false), (vec![0b11], true));
    // The MagRef bit alone.
    assert_eq!(encode(&column, 1, true, true), (vec![1], false));
    // Downwards it always does.
    let column = [0, 0, 0, 3, -1];
    for causal in [false, true] {
        // Bits 0 for the third sample, and then 1 and 1; MagRef 1 differs.
        assert_eq!(encode(&column, 1, true, causal), (vec![0b110, 1], true));
    }
}

/// Seven bits after 0xFF going forwards; backwards, seven ones after a byte
/// above 0x8F, as before the first.
#[test]
fn bytes_are_stuffed_where_the_readers_expect_it() {
    // Fifteen ones and fifteen zeros.
    let mut block = [1; 16];
    block[0] = 2;
    assert_eq!(
        encode(&block, 4, false, false),
        (vec![0xff, 0x7f, 0], false)
    );
    assert_eq!(
        encode(&block, 4, true, false),
        (vec![0xff, 0x7f, 0, 0], true)
    );
    // Eight ones fill a byte, which may not be the last.
    let column = [-1, 2, -1, -1, -1];
    assert_eq!(encode(&column, 1, false, false), (vec![0xff, 0], false));
    assert_eq!(encode(&column, 1, true, false), (vec![0xff, 0], true));
    let column = [-1, 3, -1, -1, -1];
    assert_eq!(encode(&column, 1, true, false), (vec![0xff, 1], true));

    let ones = |count: usize| encode(&vec![3; count], count, true, false);
    assert_eq!(ones(6), (vec![0x3f], true));
    assert_eq!(ones(7), (vec![0x7f], true));
    assert_eq!(ones(8), (vec![1, 0x7f], true));
    assert_eq!(ones(16), (vec![1, 0xff, 0x7f], true));
    assert_eq!(ones(22), (vec![0x7f, 0xff, 0x7f], true));
}

/// Zeros at the end of a SigProp pass alone need no bytes.
#[test]
fn a_pass_of_zeros_leaves_an_empty_segment() {
    assert_eq!(encode(&[4, 0, 0, 0], 4, false, false), (vec![], false));
    assert_eq!(encode(&[0; 4], 4, true, false), (vec![], true));
}

#[test]
fn blocks_outside_the_bounds_are_refused() {
    let coefficients = [0; 16];
    let request = HtRefinementEncodeRequest {
        coefficients: &coefficients,
        width: 4,
        height: 4,
        stride: 4,
        magnitude_refinement: true,
        vertically_causal: false,
    };
    let refusal = |request: HtRefinementEncodeRequest<'_>| {
        encode_ht_refinement_segment(&request).unwrap_err()
    };
    for (width, height) in [(0, 4), (4, 0), (1025, 1), (1, 1025), (65, 64)] {
        assert_eq!(
            refusal(HtRefinementEncodeRequest {
                width,
                height,
                ..request
            }),
            HtRefinementEncodeError::InvalidDimensions
        );
    }
    assert_eq!(
        refusal(HtRefinementEncodeRequest {
            stride: 3,
            ..request
        }),
        HtRefinementEncodeError::InvalidStride
    );
    for stride in [5, usize::MAX] {
        assert_eq!(
            refusal(HtRefinementEncodeRequest { stride, ..request }),
            HtRefinementEncodeError::CoefficientBufferTooSmall
        );
    }
}

/// Blocks of every shape class and density, with padding between rows. The
/// decoder gives each coefficient back but for what `exact` says is lost, and
/// each segment meets the constraints of clause 7.1.1.
#[test]
fn refinement_segments_round_trip_through_the_decoder() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |bound: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 8) % bound
    };
    let mut exact_blocks = [0; 2];
    for (width, height) in [
        (1, 1),
        (1, 9),
        (7, 1),
        (4, 4),
        (5, 9),
        (13, 6),
        (32, 32),
        (64, 64),
        (1024, 4),
        (4, 1024),
    ] {
        // Out of 64, how many are zero and how many of magnitude 1. Ones
        // and threes alone make the longest runs of stuffed bytes.
        for (zeros, ones) in [(0, 0), (0, 32), (0, 63), (8, 48), (32, 20), (60, 2)] {
            for signs in [1, 2] {
                for case in 0..8_usize {
                    let stride = width + case % 3;
                    let mut coefficients = vec![i32::MIN; stride * height];
                    for row in coefficients.chunks_mut(stride) {
                        for value in &mut row[..width] {
                            let magnitude = match below(64) {
                                kind if kind < zeros => 0,
                                kind if kind < zeros + ones => 1,
                                _ if case < 4 => 3,
                                _ => 2 + below(510) as i32,
                            };
                            *value = if below(2) < signs - 1 {
                                magnitude
                            } else {
                                -magnitude
                            };
                        }
                    }
                    let magnitude_refinement = case % 2 == 0;
                    let vertically_causal = case / 2 % 2 == 1;
                    let refined = encode_ht_refinement_segment(&HtRefinementEncodeRequest {
                        coefficients: &coefficients,
                        width: width as u16,
                        height: height as u16,
                        stride,
                        magnitude_refinement,
                        vertically_causal,
                    })
                    .unwrap();
                    validate_ht_refinement_segment(&refined.segment).unwrap();
                    let halved: Vec<_> = coefficients.iter().map(|value| value / 2).collect();
                    let cleanup =
                        encode_ht_cleanup_block(&halved, width as u16, height as u16, stride, 30);
                    let Some(cleanup) = cleanup.unwrap() else {
                        continue;
                    };
                    let mut decoded = vec![0; width * height];
                    decode_ht_set(
                        &HtSetDecodeRequest {
                            width: width as u16,
                            height: height as u16,
                            cleanup: &cleanup.segment,
                            refinement: &refined.segment,
                            coding_passes: 2 + u16::from(magnitude_refinement),
                            skipped_bitplanes: 8,
                            magnitude_bitplanes: 10,
                            vertically_causal,
                        },
                        &mut decoded,
                        &mut HtSetScratch::new(),
                    )
                    .unwrap();
                    // The doubled form of each coefficient whose last bit is
                    // known is odd, and that of zero is zero.
                    let mut exact = true;
                    for (row, decoded) in coefficients.chunks(stride).zip(decoded.chunks(width)) {
                        for (value, decoded) in row.iter().zip(decoded) {
                            if *decoded == 2 * value + value.signum() {
                                continue;
                            }
                            exact = false;
                            let expected = match value.abs() {
                                1 => 0,
                                magnitude => {
                                    assert!(!magnitude_refinement);
                                    2 * (magnitude & !1) + 2
                                }
                            };
                            assert_eq!(*decoded, value.signum() * expected);
                        }
                    }
                    assert_eq!(exact, refined.exact, "{width} by {height}, {zeros} {ones}");
                    exact_blocks[usize::from(exact)] += 1;
                }
            }
        }
    }
    assert!(
        exact_blocks.iter().all(|count| *count > 100),
        "{exact_blocks:?}"
    );
}
