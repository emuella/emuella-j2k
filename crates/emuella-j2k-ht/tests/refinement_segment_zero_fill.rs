//! HT refinement segments that end before the bits their passes consume.
//!
//! ISO/IEC 15444-15:2019 | ITU-T T.814, 7.1.5 and 7.1.6 (physical pages
//! 15-17; retrieval 10baf9472429d52f5d6b5f9b7a892dbed395b1db) define SigProp
//! reads beyond the end of the HT refinement segment, and MagRef reads before
//! its start, as zero bytes. An encoder may therefore drop the trailing zero
//! bytes of either stream. These synthetic segments compare a decode of each
//! zero-padded segment with a decode of the same segment after trimming.

use emuella_j2k_ht::*;

const MAGNITUDE_BIT_DEPTH: u8 = 8;

/// Sparse cleanup content: many insignificant coefficients border a
/// significant one, so the SigProp pass reads well over one byte of bits.
fn sparse_coefficients(edge: u16) -> Vec<i32> {
    let edge = usize::from(edge);
    (0..edge * edge)
        .map(|i| {
            let (x, y) = (i % edge, i / edge);
            if (x * 3 + y * 5) % 7 == 0 {
                let magnitude = 1 + ((x * 11 + y * 7) % 90) as i32;
                if (x + y) % 2 == 0 {
                    magnitude
                } else {
                    -magnitude
                }
            } else {
                0
            }
        })
        .collect()
}

/// Dense cleanup content: every coefficient is significant, so the SigProp
/// pass reads no bits and the MagRef pass reads one bit per coefficient.
fn dense_coefficients(edge: u16) -> Vec<i32> {
    let edge = usize::from(edge);
    (0..edge * edge)
        .map(|i| {
            let magnitude = 1 + (i * 37 % 120) as i32;
            if i % 3 == 0 { -magnitude } else { magnitude }
        })
        .collect()
}

fn decode(
    edge: u16,
    coefficients: &[i32],
    coding_passes: u16,
    refinement: &[u8],
) -> Result<Vec<i32>, HtSetDecodeError> {
    let encoded = encode_ht_cleanup_block(
        coefficients,
        edge,
        edge,
        usize::from(edge),
        MAGNITUDE_BIT_DEPTH,
    )
    .unwrap()
    .unwrap();
    let request = HtSetDecodeRequest {
        width: edge,
        height: edge,
        cleanup: &encoded.segment,
        refinement,
        coding_passes,
        // One bit-plane below the cleanup pass's, which the refinement passes
        // code.
        skipped_bitplanes: encoded.missing_most_significant_bitplanes,
        magnitude_bitplanes: MAGNITUDE_BIT_DEPTH + 1,
        vertically_causal: false,
    };
    let mut output = vec![0; usize::from(edge) * usize::from(edge)];
    decode_ht_set(&request, &mut output, &mut HtSetScratch::new())?;
    Ok(output)
}

/// Zero padding long enough that no pass reads past the padded segment.
fn padding_len(edge: u16) -> usize {
    // Each coefficient costs at most one SigProp bit and one sign bit, or one
    // MagRef bit; add a byte for each stream's stuffing slack.
    usize::from(edge) * usize::from(edge) * 2 / 8 + 2
}

/// Fill that is not zero, and has no byte that would need stuffing.
const FILL: u8 = 0x55;

/// A SigProp segment `trimmed`, extended with `fill` to the padded length.
fn sigprop_segment(edge: u16, trimmed: &[u8], fill: u8) -> Vec<u8> {
    let mut segment = trimmed.to_vec();
    segment.resize(padding_len(edge), fill);
    segment
}

/// A MagRef segment `trimmed`, preceded by `fill` to the padded length:
/// MagRef reads backwards from the last byte, so its trailing zero bytes are
/// the ones at the start of the HT refinement segment.
fn magref_segment(edge: u16, trimmed: &[u8], fill: u8) -> Vec<u8> {
    let mut segment = vec![fill; padding_len(edge) - trimmed.len()];
    segment.extend_from_slice(trimmed);
    segment
}

/// The decode of `trimmed` equals that of the zero-padded segment, and the
/// pass reads beyond `trimmed`: a fill that is not zero changes the result.
fn assert_trimmed_matches_padded(
    edge: u16,
    coefficients: &[i32],
    coding_passes: u16,
    trimmed: &[u8],
    pad: fn(u16, &[u8], u8) -> Vec<u8>,
) {
    let expected = decode(edge, coefficients, coding_passes, &pad(edge, trimmed, 0)).unwrap();
    let actual = decode(edge, coefficients, coding_passes, trimmed)
        .expect("a refinement stream may end before its zero bytes");
    assert_eq!(actual, expected);
    let filled = decode(edge, coefficients, coding_passes, &pad(edge, trimmed, FILL)).unwrap();
    assert_ne!(
        filled, expected,
        "the fixture must read bits beyond the trimmed segment"
    );
}

#[test]
fn trimmed_sigprop_segment_decodes_as_zero_padded_on_generic_block() {
    assert_trimmed_matches_padded(8, &sparse_coefficients(8), 2, &[0x5a], sigprop_segment);
}

#[test]
fn trimmed_sigprop_segment_decodes_as_zero_padded_on_full_64x64_block() {
    assert_trimmed_matches_padded(64, &sparse_coefficients(64), 2, &[0x5a], sigprop_segment);
}

#[test]
fn trimmed_magref_segment_decodes_as_zero_padded_on_generic_block() {
    assert_trimmed_matches_padded(8, &dense_coefficients(8), 3, &[0xb6], magref_segment);
}

#[test]
fn trimmed_magref_segment_decodes_as_zero_padded_on_full_64x64_block() {
    assert_trimmed_matches_padded(64, &dense_coefficients(64), 3, &[0xb6], magref_segment);
}

#[test]
fn both_refinement_streams_read_zero_beyond_a_one_byte_segment() {
    // With a sparse cleanup both passes run: SigProp reads forwards past the
    // single byte and MagRef reads backwards past the same byte.
    let edge = 16;
    let coefficients = sparse_coefficients(edge);
    let output = decode(edge, &coefficients, 3, &[0x00]).unwrap();
    let padded = decode(edge, &coefficients, 3, &vec![0; padding_len(edge)]).unwrap();
    assert_eq!(output, padded);
    for pad in [sigprop_segment, magref_segment] {
        let filled = decode(edge, &coefficients, 3, &pad(edge, &[0x00], FILL)).unwrap();
        assert_ne!(filled, output, "both streams must read beyond the byte");
    }
}

#[test]
fn sigprop_stuffed_final_byte_continues_into_zero_fill() {
    // A segment cannot end in 0xFF, so a stuffed byte before the fill is the
    // next-to-last byte: the last stored byte then gives 7 bits, and the
    // zero bytes beyond the segment give 8 bits each. The stuffed bit and the
    // fill are both zero, so the boundary cannot change the decoded bits;
    // this pins that the conforming boundary is not rejected.
    let edge = 64;
    let coefficients = sparse_coefficients(edge);
    assert_trimmed_matches_padded(edge, &coefficients, 2, &[0x5a, 0xff, 0x3c], sigprop_segment);
}

#[test]
fn magref_stuffing_state_at_the_segment_start_carries_into_zero_fill() {
    // MagRef reads backwards: 0xA5 gives 8 bits, then byte 0 (0x7F) has its
    // seven LSBs set after a byte above 0x8F, so it is stuffed and gives 7
    // bits. The implied zero bytes before the segment start then give 8 bits
    // each. As for SigProp, the stuffed bit and the fill are both zero; this
    // pins that the conforming boundary is not rejected.
    let edge = 16;
    let coefficients = dense_coefficients(edge);
    assert_trimmed_matches_padded(edge, &coefficients, 3, &[0x7f, 0xa5], magref_segment);
}
