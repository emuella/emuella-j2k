#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "support/mj2.rs"]
mod mj2;

// Any bytes as a Motion JPEG 2000 file: its tracks, the first samples of each
// by index, in turn and by time, and the pictures of the first frames.
fuzz_target!(|data: &[u8]| mj2::walk(data));
