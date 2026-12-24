//! The memory that opening a file takes for a Bits Per Component box, which
//! `SourceFileLimits::boxes` states.
#![allow(unsafe_code)]

#[path = "../examples/support/allocation_meter.rs"]
mod allocation_meter;

use emuella_j2k::{J2kError, SliceSource, SourceFileDecoder, read_jpx};

fn boxed(name: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = contents.len() as u32 + 8;
    [&length.to_be_bytes(), &name[..], contents].concat()
}

/// A file of `components` components, whose bpcc box has `entries` and whose
/// cdef box has `channels`. It has no codestream, which is looked for after its
/// boxes are judged.
fn file(brand: &[u8; 4], components: u16, entries: usize, channels: u16) -> Vec<u8> {
    let mut image = [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 255, 7, 0, 0];
    image[8..10].copy_from_slice(&components.to_be_bytes());
    let mut definitions = channels.to_be_bytes().to_vec();
    for channel in 0..channels {
        // The first is grey, and the others are of no stated kind.
        let kind = if channel == 0 { [0, 1] } else { [u16::MAX; 2] };
        for field in [channel, kind[0], kind[1]] {
            definitions.extend(field.to_be_bytes());
        }
    }
    let header = [
        boxed(b"ihdr", &image),
        boxed(b"bpcc", &vec![7; entries]),
        boxed(b"colr", &[1, 0, 0, 0, 0, 0, 17]),
        boxed(b"cdef", &definitions),
    ];
    [
        boxed(b"jP  ", &[0x0d, 0x0a, 0x87, 0x0a]),
        boxed(b"ftyp", &[&brand[..], &[0; 4], brand].concat()),
        // Feature 5, which nothing here depends on, and no vendor feature.
        boxed(b"rreq", &[1, 0x80, 0x80, 0, 1, 0, 5, 0x80, 0, 0]),
        boxed(b"jp2h", &header.concat()),
        boxed(b"jp2c", &[]),
    ]
    .concat()
}

/// What `read` allocates at most at one time.
fn peak<T>(read: impl FnOnce() -> T) -> (T, usize) {
    let baseline = allocation_meter::reset();
    let value = read();
    (value, allocation_meter::peak_since(baseline))
}

// One test, because the meter counts the whole process.
#[test]
fn a_bits_per_component_box_takes_what_the_limits_state() {
    // Nine boxes and one compatible brand.
    const BOXES: usize = 10 * 400;
    const ENTRIES: usize = 1 << 22;
    const MOST: u16 = 16_384;

    for (components, entries) in [(1, ENTRIES), (MOST, ENTRIES), (MOST, usize::from(MOST))] {
        let file = file(b"jp2 ", components, entries, components);
        let source = SliceSource::new(&file);
        let (result, bytes) = peak(|| SourceFileDecoder::open(source).err());
        assert!(
            match &result {
                Some(J2kError::InvalidInput { message, .. }) => {
                    entries == ENTRIES && message.contains("entry count must match")
                }
                // Every box is good, and the codestream is empty.
                Some(J2kError::TruncatedInput { .. }) => entries != ENTRIES,
                _ => false,
            },
            "{result:?}"
        );
        assert!(bytes <= 2 * file.len() + 4 * usize::from(components) + BOXES);
    }

    let file = file(b"jpx ", 1, ENTRIES, 1);
    let (result, bytes) = peak(|| read_jpx(&file, &Default::default()).err());
    assert!(
        matches!(&result, Some(J2kError::InvalidInput { message, .. })
            if message.contains("more than 16384 components")),
        "{result:?}"
    );
    assert!(bytes <= BOXES);
}
