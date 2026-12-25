//! Header and encode lists report storage that they cannot have.
//! One allocation after another is refused. One that is not
//! checked ends the process, and so this test.

use emuella_j2k_capi::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Refusing;

/// The least number of bytes that is counted, the allocations counted, and the
/// one of them that is refused.
static LEAST: AtomicUsize = AtomicUsize::new(usize::MAX);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static TURN: AtomicUsize = AtomicUsize::new(usize::MAX);

fn refuses(bytes: usize) -> bool {
    bytes >= LEAST.load(SeqCst) && COUNT.fetch_add(1, SeqCst) == TURN.load(SeqCst)
}

// SAFETY: Every pointer and layout goes to `System` unchanged, and a null
// pointer is how an allocator refuses. The other methods end in these.
unsafe impl GlobalAlloc for Refusing {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if refuses(layout.size()) {
            return null_mut();
        }
        // SAFETY: The caller keeps the contract of this method.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: As above.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Refusing = Refusing;

/// How many structures each list has.
const MANY: u32 = 5000;

/// A structure of zeros and its size, which every structure of an encode admits.
macro_rules! structure {
    ($name:ty) => {{
        // SAFETY: Every field is a number or a pointer.
        let mut value: $name = unsafe { std::mem::zeroed() };
        value.struct_size = size_of::<$name>().try_into().unwrap();
        value
    }};
}

/// The status of an encode, whether it failed for want of storage, and how many
/// allocations of at least `least` bytes it made; `turn` is refused.
fn encode(
    image: &EmuellaJ2kEncodeImageV0,
    markers: &EmuellaJ2kEncodeMarkersV0,
    file: *const EmuellaJ2kFileOptionsV0,
    least: usize,
    turn: usize,
) -> (EmuellaJ2kStatus, u8, usize) {
    let (mut encoded, mut error) = (null_mut(), null_mut());
    TURN.store(turn, SeqCst);
    COUNT.store(0, SeqCst);
    LEAST.store(least, SeqCst);
    // SAFETY: Every structure and what it names lives for the call.
    let status = unsafe {
        emuella_j2k_encode(
            image,
            null(),
            markers,
            null(),
            file,
            &mut encoded,
            &mut error,
        )
    };
    LEAST.store(usize::MAX, SeqCst);
    let mut storage = 0;
    // SAFETY: The handles are those that the call gave, or null.
    unsafe {
        if !error.is_null() {
            emuella_j2k_error_allocation_failed(error, &mut storage);
        }
        emuella_j2k_error_destroy(error);
        emuella_j2k_encoded_destroy(encoded);
    }
    (status, storage, COUNT.load(SeqCst))
}

#[test]
fn header_and_encode_lists_report_refused_storage() {
    check_header();
    static SAMPLES: [u8; 64] = [0; 64];
    let many = MANY as usize;

    let mut component = structure!(EmuellaJ2kEncodeComponentV0);
    component.samples = SAMPLES.as_ptr();
    component.sample_bytes = SAMPLES.len();
    component.stride_bytes = 8;
    component.step_bytes = 1;
    component.bits_per_sample = 8;
    component.horizontal_separation = 1;
    component.vertical_separation = 1;
    let components = vec![component; many];
    let mut one = structure!(EmuellaJ2kEncodeImageV0);
    (one.width, one.height) = (8, 8);
    one.components = components.as_ptr();
    one.component_count = 1;
    let mut wide = one;
    wide.component_count = MANY;

    let none = structure!(EmuellaJ2kEncodeMarkersV0);

    // SAFETY: Every field is a number or a pointer.
    let mut comment: EmuellaJ2kEncodeCommentV0 = unsafe { std::mem::zeroed() };
    (comment.data, comment.data_bytes) = (SAMPLES.as_ptr(), 1);
    comment.kind = EMUELLA_J2K_COMMENT_BINARY;
    let comments = vec![comment; many];
    let mut commented = none;
    (commented.comments, commented.comment_count) = (comments.as_ptr(), MANY);

    // SAFETY: As above.
    let mut volume: EmuellaJ2kEncodeVolumeV0 = unsafe { std::mem::zeroed() };
    (
        volume.end_resolution,
        volume.end_component,
        volume.end_layer,
    ) = (1, 1, 1);
    let volumes = vec![volume; many];
    let mut ordered = none;
    ordered.progression_volumes = volumes.as_ptr();
    ordered.progression_volume_count = MANY;

    // SAFETY: As above.
    let mut entry: EmuellaJ2kEncodeTileProgressionV0 = unsafe { std::mem::zeroed() };
    (entry.volumes, entry.volume_count) = (volumes.as_ptr(), 1);
    let entries = vec![entry; many];
    let mut tiled = none;
    (tiled.tile_progressions, tiled.tile_progression_count) = (entries.as_ptr(), MANY);

    let values: Vec<u64> = (1..=MANY.into()).collect();
    let mut layered = none;
    layered.layers = EMUELLA_J2K_LAYERS_MILLIBITS_PER_SAMPLE;
    (layered.layer_values, layered.layer_count) = (values.as_ptr(), MANY);

    let extensions = vec![structure!(EmuellaJ2kEncodePart2ComponentV0); many];
    let mut part2 = structure!(EmuellaJ2kEncodePart2V0);
    (part2.components, part2.component_count) = (extensions.as_ptr(), MANY);
    let mut extended = none;
    extended.part2 = &part2;

    // SAFETY: As above.
    let collection: EmuellaJ2kEncodeComponentCollectionV0 = unsafe { std::mem::zeroed() };
    let collections = vec![collection; many];
    // SAFETY: As above.
    let mut stage: EmuellaJ2kEncodeComponentStageV0 = unsafe { std::mem::zeroed() };
    (stage.collections, stage.collection_count) = (collections.as_ptr(), MANY);
    let mut staging = structure!(EmuellaJ2kEncodePart2V0);
    (staging.component_stages, staging.component_stage_count) = (&stage, 1);
    let mut staged = none;
    staged.part2 = &staging;

    // SAFETY: As above.
    let mut xml: EmuellaJ2kFileMetadataV0 = unsafe { std::mem::zeroed() };
    (xml.data, xml.data_bytes) = (c"<a/>".as_ptr().cast(), 4);
    xml.kind = EMUELLA_J2K_METADATA_XML;
    let boxes = vec![xml; many];
    let mut file = structure!(EmuellaJ2kFileOptionsV0);
    (file.metadata, file.metadata_count) = (boxes.as_ptr(), MANY);

    for (name, image, markers, file, least) in [
        ("components", &wide, &none, null(), 16),
        ("comments", &one, &commented, null(), 16),
        ("volumes", &one, &ordered, null(), 8),
        ("tile progressions", &one, &tiled, null(), 16),
        ("layers", &one, &layered, null(), 4),
        ("Part 2 components", &wide, &extended, null(), 16),
        ("collections", &one, &staged, null(), 16),
        ("metadata", &one, &none, &raw const file, 16),
    ] {
        let least = least * many;
        let (whole, storage, count) = encode(image, markers, file, least, usize::MAX);
        println!("{name}: status {whole}, {count} allocations");
        assert_eq!(storage, 0, "{name}");
        let refused = (0..count).filter(|turn| {
            let (status, storage, _) = encode(image, markers, file, least, *turn);
            let refused = (status, storage) == (EMUELLA_J2K_STATUS_RESOURCE_LIMIT, 1);
            // A refusal that a fallback makes good is none.
            assert!(
                refused || (status, storage) == (whole, 0),
                "{name}, allocation {turn}: status {status}, storage {storage}"
            );
            refused
        });
        assert_ne!(refused.count(), 0, "{name}");
        assert_eq!(encode(image, markers, file, least, usize::MAX).0, whole);
    }
}

/// Keep this in the same test as the encode sweep. They share an allocator.
fn check_header() {
    use emuella_j2k_codestream::general_part1_fixture::{
        SyntheticSpec, encode, synthetic_component,
    };

    unsafe extern "C" fn read_at(
        context: *mut std::ffi::c_void,
        offset: u64,
        destination: *mut u8,
        length: usize,
    ) -> EmuellaJ2kStatus {
        // SAFETY: The descriptor borrows this immutable vector until destroy.
        let bytes = unsafe { &*context.cast::<Vec<u8>>() };
        let Ok(start) = usize::try_from(offset) else {
            return EMUELLA_J2K_STATUS_SOURCE_IO;
        };
        let Some(data) = bytes.get(start..).and_then(|tail| tail.get(..length)) else {
            return EMUELLA_J2K_STATUS_SOURCE_IO;
        };
        if length != 0 {
            // SAFETY: The callback receives a disjoint buffer for this many bytes.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), destination, length) };
        }
        EMUELLA_J2K_STATUS_OK
    }

    let mut bytes = encode(
        &SyntheticSpec::new(8, 8),
        &[synthetic_component(8, false, 8, 8, 1)],
    );
    let sot = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0x90])
        .unwrap();
    // The marker list alone exceeds 16 KiB, even on a 32-bit host.
    bytes.splice(sot..sot, [0xff, 0x64, 0, 5, 0, 1, b'x'].repeat(1024));
    let source = EmuellaJ2kSourceV0 {
        struct_size: size_of::<EmuellaJ2kSourceV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        length: bytes.len() as u64,
        context: std::ptr::from_ref(&bytes).cast_mut().cast(),
        read_at: Some(read_at),
    };
    let open = |turn| {
        let (mut decoder, mut error) = (null_mut(), null_mut());
        TURN.store(turn, SeqCst);
        COUNT.store(0, SeqCst);
        LEAST.store(16 * 1024, SeqCst);
        // SAFETY: The source and bytes outlive the decoder. Both outputs are disjoint.
        let status = unsafe {
            emuella_j2k_general_decoder_create(&source, null(), &mut decoder, &mut error)
        };
        LEAST.store(usize::MAX, SeqCst);
        let mut storage = 0;
        // SAFETY: Both handles were returned by create or are null.
        unsafe {
            if !error.is_null() {
                emuella_j2k_error_allocation_failed(error, &mut storage);
            }
            emuella_j2k_error_destroy(error);
            emuella_j2k_general_decoder_destroy(decoder);
        }
        assert_eq!(decoder.is_null(), status != EMUELLA_J2K_STATUS_OK);
        (status, storage)
    };
    assert_eq!(open(usize::MAX), (EMUELLA_J2K_STATUS_OK, 0));
    let count = COUNT.load(SeqCst);
    assert!(count > 0);
    for turn in 0..count {
        assert_eq!(open(turn), (EMUELLA_J2K_STATUS_RESOURCE_LIMIT, 1));
    }
    assert_eq!(open(usize::MAX), (EMUELLA_J2K_STATUS_OK, 0));
}
