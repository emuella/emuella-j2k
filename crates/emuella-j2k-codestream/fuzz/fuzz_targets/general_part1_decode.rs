#![no_main]

use emuella_j2k_codestream::part2::parse_part2_signalling;
use emuella_j2k_core::{DecodeLimits, DecodeOptions};
use libfuzzer_sys::fuzz_target;

// Admission and decode of the general Part 1 path. Damaged input must return
// a typed error; the path's sample and tile-component bounds keep each
// input's work finite.
fuzz_target!(|data: &[u8]| {
    let _ = emuella_j2k_codestream::decode_general_part1(data, None, None);
    // That entry point refuses every use of ISO/IEC 15444-2.
    if let Ok(Some(_)) = parse_part2_signalling(data) {
        let mut limits = DecodeLimits::default().with_max_threads(1);
        limits.max_output_samples = 1 << 20;
        let _ = emuella_j2k_core::decode(data, &DecodeOptions::default().with_limits(limits));
    }
});
