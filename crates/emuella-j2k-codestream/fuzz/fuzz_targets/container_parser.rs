#![no_main]

use emuella_j2k_container::{FileMetadataLimits, parse, read_file_metadata};
use libfuzzer_sys::fuzz_target;

// The metadata of a file is read only where its boxes parse.
fuzz_target!(|data: &[u8]| {
    let parsed = parse(data);
    let limits = FileMetadataLimits::default().with_max_boxes(64);
    if let Ok(metadata) = read_file_metadata(data, &limits) {
        assert!(parsed.is_ok() && metadata.len() <= 64);
    }
});
