//! What encoding and decoding report when the system refuses them storage.
//!
//! The allocator of this test refuses every allocation of at least as many
//! bytes as the largest that a call makes. The call must then say that storage
//! was the cause, and succeed again once the storage is there.
#![allow(unsafe_code)]

use emuella_j2k::{
    ColorModel, ComponentLayout, DecodeMode, DecodeOptions, EncodeOptions, FileColor, FileFormat,
    FileWriteOptions, GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeControl,
    GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions,
    ImageInfo, ImageView, J2kError, PartialDecodeOptions, SampleFormat, SliceSource, SourceDecoder,
    SourceFileDecoder, decode, encode, encode_general_file, encode_general_with,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Refusing;

/// The least number of bytes that is refused, and the most that was asked for.
static REFUSED: AtomicUsize = AtomicUsize::new(usize::MAX);
static LARGEST: AtomicUsize = AtomicUsize::new(0);

fn refuses(bytes: usize) -> bool {
    LARGEST.fetch_max(bytes, SeqCst);
    bytes >= REFUSED.load(SeqCst)
}

// SAFETY: Every pointer and layout goes to `System` unchanged, and a null
// pointer is how an allocator refuses.
unsafe impl GlobalAlloc for Refusing {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if refuses(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: The caller keeps the contract of this method.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if refuses(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: As above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: As above.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if refuses(size) {
            return std::ptr::null_mut();
        }
        // SAFETY: As above.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Refusing = Refusing;

const SIDE: u32 = 300;

/// `call` fails for want of storage when its largest allocation is refused, and
/// gives the same as before when it is not.
#[track_caller]
fn refused<T: PartialEq>(name: &str, call: impl Fn() -> Result<T, J2kError>) -> T {
    LARGEST.store(0, SeqCst);
    let expected = call().unwrap_or_else(|error| panic!("{name}: {error}"));
    REFUSED.store(LARGEST.load(SeqCst), SeqCst);
    let refusal = call();
    REFUSED.store(usize::MAX, SeqCst);
    match refusal {
        Err(J2kError::AllocationFailed { .. }) => {}
        Err(error) => panic!("{name}: {error:?}"),
        Ok(_) => panic!("{name} succeeded"),
    }
    assert!(call().is_ok_and(|again| again == expected), "{name}");
    expected
}

// One test, because the allocator serves the whole process.
#[test]
fn storage_that_is_refused_is_told_from_damage() {
    let samples: Vec<u8> = (0..SIDE * SIDE)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 21) as u8)
        .collect();
    let components = [GeneralEncodeComponent::new(8, false, &samples, SIDE as usize); 3];
    let image = GeneralEncodeImage::new(SIDE, SIDE, &components);
    let control = GeneralEncodeControl::default().with_max_threads(1);
    let markers = GeneralEncodeMarkers::default();
    let parts = DecodeOptions::default().with_mode(DecodeMode::Components);
    let ht = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement);
    let base = GeneralEncodeOptions::default().with_component_transform(true);
    for (name, options, format) in [
        ("classic", base, FileFormat::Jp2),
        ("ht", base.with_block_coder(ht), FileFormat::Jph),
    ] {
        let codestream = refused(&format!("{name}: encode"), || {
            encode_general_with(&image, &options, &markers, &control)
        });
        refused(&format!("{name}: components"), || {
            decode(&codestream, &parts)
        });
        // A decoder keeps storage for its next request, so each is new.
        let whole = PartialDecodeOptions::default();
        refused(&format!("{name}: source"), || {
            SourceDecoder::open(SliceSource::new(&codestream))?.decode(&whole)
        });

        let described = FileWriteOptions::new(format, FileColor::Srgb);
        let file = refused(&format!("{name}: file"), || {
            encode_general_file(&image, &options, &markers, &control, &described)
        });
        let rendered = DecodeOptions::default();
        refused(&format!("{name}: rendered"), || decode(&file, &rendered));
        refused(&format!("{name}: rendered from a source"), || {
            SourceFileDecoder::open(SliceSource::new(&file))?.decode_rendered(&rendered)
        });

        // Damage of the same file is another error.
        for bytes in [&codestream[..60], &file[..60]] {
            assert!(matches!(
                decode(bytes, &parts),
                Err(J2kError::InvalidInput { .. } | J2kError::TruncatedInput { .. })
            ));
        }
    }

    let info = ImageInfo::new(
        SIDE,
        SIDE,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    // This encoder does not check every allocation, but its files are decoded by
    // routes of their own.
    let image = ImageView::Interleaved {
        info: &info,
        samples: &samples,
        stride_bytes: SIDE as usize,
    };
    let file = encode(image, &EncodeOptions::default()).unwrap();
    refused("grey: rendered", || {
        decode(&file, &DecodeOptions::default())
    });
}
