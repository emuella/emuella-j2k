#![no_main]

use emuella_j2k_codestream::part2::parse_part2_signalling;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = emuella_j2k_codestream::parse(data);
    if let Ok(Some(signalling)) = parse_part2_signalling(data) {
        let _ = signalling.describe(16);
        let _ = signalling.decoded_depths();
    }
});
