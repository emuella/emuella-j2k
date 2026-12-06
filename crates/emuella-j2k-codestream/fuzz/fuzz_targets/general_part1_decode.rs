#![no_main]

use libfuzzer_sys::fuzz_target;

// Admission and decode of the general Part 1 path. Damaged input must return
// a typed error; the path's sample and tile-component bounds keep each
// input's work finite.
fuzz_target!(|data: &[u8]| {
    let _ = emuella_j2k_codestream::decode_general_part1(data, None, None);
});
