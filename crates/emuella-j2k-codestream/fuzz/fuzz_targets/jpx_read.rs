#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "support/jpx.rs"]
mod jpx;

fuzz_target!(|data: &[u8]| jpx::walk(data));
