//! HT cleanup MEL reads at the end of the cleanup segment.
//!
//! ISO/IEC 15444-15:2019 | ITU-T T.814, 7.1.3 (physical page 14; retrieval
//! 10baf9472429d52f5d6b5f9b7a892dbed395b1db) reads the MEL byte-stream through
//! the modified segment view of 7.1.1 (physical page 12): byte `Lcup-2` has its
//! low nibble set, and every read beyond it yields `0xFF`. An encoder may
//! therefore end the MEL byte-stream early and rely on the decoder for the
//! remaining one bits.
//!
//! Each synthetic segment below holds no MagSgn or VLC data. Its whole MEL
//! byte-stream is byte `Lcup-2`, `0xF2`, whose low nibble is the low half of
//! `Scup = 2`. Seen as `0xFF` followed by fill, the MEL yields only zero
//! events, so every quad is insignificant. Read as stored, its fifth bit
//! yields a one event and a significant quad with no VLC data to describe it.
//! The decoder must give the all-zero block.

use emuella_j2k_ht::*;

/// `Lcup = Scup = 2`: one stored MEL byte, `Lcup-2`, then the `Scup` byte.
const SEGMENT: [u8; 2] = [0xf2, 0x00];

/// Decode the segment as the only coding pass of a `width` by `height` block
/// whose cleanup pass codes the least significant magnitude bit-plane.
fn assert_all_zero_block(width: u16, height: u16) {
    let request = HtSetDecodeRequest {
        width,
        height,
        cleanup: &SEGMENT,
        refinement: &[],
        coding_passes: 1,
        skipped_bitplanes: 7,
        magnitude_bitplanes: 8,
        vertically_causal: false,
    };
    let len = usize::from(width) * usize::from(height);
    let mut output = vec![i32::MIN; len];
    decode_ht_set(&request, &mut output, &mut HtSetScratch::new())
        .expect("the MEL must be read per T.814 7.1.3");
    assert_eq!(output, vec![0; len]);
}

#[test]
fn mel_reads_byte_lcup_minus_2_with_its_low_nibble_set() {
    // Eight quads take eight zero events, which six one bits supply. As
    // stored, the fifth MEL bit of 0xF2 is zero.
    assert_all_zero_block(8, 4);
}

#[test]
fn mel_reads_ff_fill_after_the_segment() {
    // Sixty-four quads need more one bits than byte `Lcup-2` holds, so the
    // MEL continues into fill.
    assert_all_zero_block(16, 16);
}
