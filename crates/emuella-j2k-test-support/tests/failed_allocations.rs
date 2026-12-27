//! What encoding and decoding report when the system refuses them storage.
//!
//! The allocator of this test refuses every allocation of at least as many
//! bytes as the largest that a call makes. The call must then say that storage
//! was the cause, and succeed again once the storage is there.
//!
//! It also refuses one allocation after another, so that no step between takes
//! the refusal for a property of the input. All header checks run in this
//! process, so an unchecked allocation fails the test outright. The broader
//! sweeps use child processes for paths with known unchecked allocations.
#![allow(unsafe_code)]

use emuella_j2k::{
    ColorModel, ComponentLayout, DecodeMode, DecodeOptions, EncodeOptions, FileChannelSource,
    FileColor, FileFormat, FilePalette, FileWriteOptions, GeneralEncodeBlockCoder,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeMarkers, GeneralEncodeOptions, Image, ImageInfo, ImageView, InspectOptions,
    J2kError, JpxCodestreamSource, JpxColorSpecification, JpxComposition, JpxContents,
    JpxInstruction, JpxInstructionSet, JpxLimits, JpxMetadata, JpxMetadataBox, JpxMetadataPlace,
    Metadata, Mj2AudioEncoding, Mj2AudioOptions, Mj2Edit, Mj2EditContent, Mj2FieldCoding,
    Mj2FieldOrder, Mj2Movie, Mj2Picture, Mj2VideoOptions, Mj2WriteOptions, Mj2Writer,
    PartialDecodeOptions, SampleFormat, SliceSource, SourceDecoder, SourceFileDecoder, decode,
    decode_jpx_layer, encode, encode_general_file, encode_general_with, inspect, read_jpx,
    write_jpx,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

#[path = "failed_allocations/lines.rs"]
mod lines;

struct Refusing;

/// The least number of bytes that is refused, and the most that was asked for.
static REFUSED: AtomicUsize = AtomicUsize::new(usize::MAX);
static LARGEST: AtomicUsize = AtomicUsize::new(0);

/// Inclusive byte range, allocations counted, and the one to refuse.
static COUNTED: AtomicUsize = AtomicUsize::new(usize::MAX);
static COUNTED_MAX: AtomicUsize = AtomicUsize::new(usize::MAX);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static TURN: AtomicUsize = AtomicUsize::new(usize::MAX);

fn refuses(bytes: usize) -> bool {
    LARGEST.fetch_max(bytes, SeqCst);
    let turn = bytes >= COUNTED.load(SeqCst)
        && bytes <= COUNTED_MAX.load(SeqCst)
        && lines::counts(bytes)
        && COUNT.fetch_add(1, SeqCst) == TURN.load(SeqCst);
    turn || bytes >= REFUSED.load(SeqCst)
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

#[path = "failed_allocations/blocks.rs"]
mod blocks;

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

/// The samples of one component. Not allocated, so that a call may use them.
static PLANE: [u8; (SIDE * SIDE) as usize] = {
    let mut samples = [0; (SIDE * SIDE) as usize];
    let mut index = 0;
    while index < samples.len() {
        samples[index] = (index % 251) as u8;
        index += 1;
    }
    samples
};

/// A JPX file of two pictures that are shown in turn, the second in two pieces
/// out of their order, with an XML box.
fn jpx(codestream: &[u8]) -> Result<Vec<u8>, J2kError> {
    let color = JpxColorSpecification::enumerated(16);
    let pieces = vec![100, codestream.len() as u32 - 100];
    let sources = [vec![], pieces]
        .map(|pieces| JpxCodestreamSource::new(codestream).with_pieces(pieces))
        .to_vec();
    let mut contents = JpxContents::new(sources, color);
    contents.piece_order = vec![(1, 1), (1, 0)];
    let shown = JpxInstruction::default()
        .with_offset((0, 0))
        .with_size((SIDE, SIDE))
        .with_life(Some(5));
    let set = JpxInstructionSet::new(&[shown]).unwrap().with_repeats(None);
    contents.composition = Some(JpxComposition::new(SIDE, SIDE, vec![set]));
    let document = vec![b' '; 3000];
    let document = JpxMetadata::Contents(document.into());
    contents.metadata = vec![JpxMetadataBox::new(
        JpxMetadataPlace::File,
        *b"xml ",
        document,
    )];
    write_jpx(&contents)
}

/// `file` with an XML box at its end that is larger than its picture.
fn with_large_box(mut file: Vec<u8>) -> Vec<u8> {
    file.extend((1_000_008_u32).to_be_bytes());
    file.extend(b"xml ");
    file.resize(file.len() + 1_000_000, b' ');
    file
}

/// What inspecting such a file copies of it, and its picture.
fn inspected(file: &[u8]) -> Result<(Metadata, Image), J2kError> {
    let options = InspectOptions::default().with_preserve_raw_metadata(true);
    let metadata = inspect(file, &options)?;
    Ok((metadata, decode(file, &DecodeOptions::default())?))
}

/// `codestream` with comments in its main header that are larger than its
/// picture.
fn with_comments(mut codestream: Vec<u8>) -> Vec<u8> {
    let mut comment = [&[0xff, 0x64][..], &65_002_u16.to_be_bytes(), &[0, 0]].concat();
    comment.resize(65_004, b' ');
    let tile = codestream.windows(2).position(|two| two == [0xff, 0x90]);
    let tile = tile.unwrap();
    codestream.splice(tile..tile, comment.repeat(20));
    codestream
}

/// The picture in pieces of such a file.
fn layer(file: &[u8], options: &DecodeOptions) -> Result<Image, J2kError> {
    decode_jpx_layer(&read_jpx(file, &JpxLimits::default())?, 1, options)
}

/// A movie of a track of frames in two fields, with a palette and edits, one of
/// whole frames and one of audio.
fn movie(codestream: &[u8]) -> Result<Vec<u8>, J2kError> {
    let mut file = Vec::new();
    let mut writer = Mj2Writer::new(&mut file, &Mj2WriteOptions::new(600))?;
    let grey = [GeneralEncodeComponent::new(8, false, &PLANE, SIDE as usize)];
    let grey = GeneralEncodeImage::new(SIDE, SIDE, &grey);

    let columns = [SampleFormat::U8; 3];
    let values: Vec<i64> = (0..256 * 3).map(|index| index / 3).collect();
    let mapping = [0, 1, 2].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    let fields = Mj2VideoOptions::new(24_000, FileColor::Srgb)
        .with_palette(FilePalette::new(&columns, &values, &mapping))
        .with_fields(Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst));
    let fields = writer.add_video_track_owned(&fields)?;
    let whole = writer.add_video_track(&Mj2VideoOptions::new(24_000, FileColor::Srgb))?;
    let audio = Mj2AudioOptions::new(Mj2AudioEncoding::TwosComplement, 2, 16, 32_000);
    let audio = writer.add_audio_track(&audio)?;
    for _ in 0..2 {
        writer.encode_frame(
            &mut file,
            fields,
            &grey,
            &GeneralEncodeOptions::default(),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default().with_max_threads(1),
            1001,
        )?;
        writer.write_frame(&mut file, whole, &[codestream], 1001)?;
        writer.write_audio(&mut file, audio, &PLANE[..4096])?;
    }
    let edits = [Mj2Edit::new(10, Mj2EditContent::Media(0)); 200];
    writer.set_edits(fields, &edits)?;
    writer.finish(&mut file)?;
    Ok(file)
}

/// The second frame of a track of a movie.
fn frame(file: &[u8], track: u32, options: &DecodeOptions) -> Result<Image, J2kError> {
    let movie = Mj2Movie::read(file)?;
    let track = movie.track(track).unwrap();
    let frame = track.frame(1)?.unwrap();
    frame.decode(Mj2Picture::Frame, options)
}

/// Each tile has two components and two parts with one empty packet apiece.
/// Tile-part order differs from tile order. Both headers give overrides.
fn tiled_header() -> Vec<u8> {
    fn segment(bytes: &mut Vec<u8>, marker: u8, data: &[u8]) {
        bytes.extend([0xff, marker]);
        bytes.extend((2 + data.len() as u16).to_be_bytes());
        bytes.extend(data);
    }

    let mut bytes = vec![0xff, 0x4f];
    let mut siz = vec![0, 0];
    for word in [4_u32, 2, 0, 0, 2, 2, 0, 0] {
        siz.extend(word.to_be_bytes());
    }
    siz.extend([0, 2, 7, 1, 1, 7, 1, 1]);
    segment(&mut bytes, 0x51, &siz);
    segment(&mut bytes, 0x52, &[0, 0, 0, 1, 0, 0, 4, 4, 0, 1]);
    segment(&mut bytes, 0x5c, &[0x40, 64]);
    let overrides = |bytes: &mut Vec<u8>, component| {
        segment(bytes, 0x53, &[component, 0, 0, 4, 4, 0, 1]);
        segment(bytes, 0x5d, &[component, 0x40, 64]);
    };
    overrides(&mut bytes, 0);
    segment(&mut bytes, 0x5e, &[0, 0, 1]);
    segment(&mut bytes, 0x5f, &[0, 0, 0, 1, 1, 2, 0]);
    segment(&mut bytes, 0x57, &[0, 1, 1, 1, 1, 1, 1, 1, 1]);
    let mut tlm = vec![0, 0x10];
    let mut parts = Vec::new();
    for part in 0..2 {
        for tile in [1, 0] {
            let start = parts.len();
            segment(&mut parts, 0x90, &[0, tile, 0, 0, 0, 0, part, 2]);
            if part == 0 {
                overrides(&mut parts, 1);
                segment(&mut parts, 0x5e, &[1, 0, 2]);
            }
            segment(&mut parts, 0x58, &[0, 1]);
            parts.extend([0xff, 0x93, 0]);
            let len = (parts.len() - start) as u32;
            parts[start + 6..start + 10].copy_from_slice(&len.to_be_bytes());
            tlm.push(tile);
            tlm.extend((len as u16).to_be_bytes());
        }
    }
    segment(&mut bytes, 0x55, &tlm);
    bytes.extend(parts);
    bytes.extend([0xff, 0xd9]);
    bytes
}

/// Refuse each counted allocation in turn. Any abort fails the test outright.
fn every_reservation<T: PartialEq, E: std::fmt::Debug>(
    name: &str,
    call: impl Fn() -> Result<T, E>,
    allocation_failed: impl Fn(&E) -> bool,
) {
    COUNT.store(0, SeqCst);
    COUNTED.store(0, SeqCst);
    let expected = call();
    COUNTED.store(usize::MAX, SeqCst);
    let expected = expected.unwrap_or_else(|error| panic!("{name}: {error:?}"));
    let count = COUNT.load(SeqCst);
    assert_ne!(count, 0, "{name}");
    for turn in 0..count {
        COUNT.store(0, SeqCst);
        TURN.store(turn, SeqCst);
        COUNTED.store(0, SeqCst);
        let result = call();
        COUNTED.store(usize::MAX, SeqCst);
        TURN.store(usize::MAX, SeqCst);
        match result {
            Err(error) if allocation_failed(&error) => {}
            Err(error) => panic!("{name}, allocation {turn}: {error:?}"),
            Ok(_) => panic!("{name}, allocation {turn} succeeded"),
        }
    }
    assert!(call().is_ok_and(|again| again == expected), "{name}");
    eprintln!("{name} checked {count} individual refusals");
}

fn check_unchanged_output(bytes: &[u8]) {
    use emuella_j2k::{ImageViewMut, decode_into};
    let info = ImageInfo::new(
        8,
        8,
        2,
        SampleFormat::U8,
        ColorModel::Unknown,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    let options = DecodeOptions::default().with_mode(DecodeMode::Components);
    let decode = |samples: &mut [u8]| {
        decode_into(
            bytes,
            &mut ImageViewMut::Interleaved {
                info: &info,
                samples,
                stride_bytes: 16,
            },
            &options,
        )
    };
    let mut samples = [0xa5; 128];
    COUNT.store(0, SeqCst);
    TURN.store(0, SeqCst);
    COUNTED.store(0, SeqCst);
    let result = decode(&mut samples);
    COUNTED.store(usize::MAX, SeqCst);
    TURN.store(usize::MAX, SeqCst);
    assert!(matches!(result, Err(J2kError::AllocationFailed { .. })));
    assert_eq!(samples, [0xa5; 128]);
    decode(&mut samples).unwrap();
    assert_eq!(samples, [128; 128]);
}

fn check_header() {
    use emuella_j2k::{GeneralEncodePacketHeaders, GeneralEncodeTileParts, Part1SourceIndex};
    use emuella_j2k_codestream::{CodestreamError, parse, part2::parse_part2_signalling};

    let bytes = tiled_header();
    let refused = |error: &J2kError| matches!(error, J2kError::AllocationFailed { .. });
    every_reservation(
        "slice header",
        || parse(&bytes),
        CodestreamError::is_allocation_failure,
    );
    every_reservation(
        "positioned header",
        || SourceDecoder::open(SliceSource::new(&bytes)).map(|source| source.header_bytes()),
        refused,
    );
    every_reservation(
        "source index",
        || Part1SourceIndex::new(SliceSource::new(&bytes))?.inspect(),
        refused,
    );
    let components = [GeneralEncodeComponent::new(8, false, &[128; 64], 8); 2];
    let image = GeneralEncodeImage::new(8, 8, &components);
    let options = GeneralEncodeOptions::default()
        .with_tile_size(4, 4)
        .with_decomposition_levels(1)
        .with_tile_parts(GeneralEncodeTileParts::ByResolution);
    for headers in [
        GeneralEncodePacketHeaders::MainHeader,
        GeneralEncodePacketHeaders::TilePartHeaders,
    ] {
        let markers = GeneralEncodeMarkers::default()
            .with_tile_part_lengths(true)
            .with_packet_lengths(true)
            .with_packet_headers(headers);
        let raw = encode_general_with(
            &image,
            &options,
            &markers,
            &GeneralEncodeControl::default().with_max_threads(1),
        )
        .unwrap();
        check_unchanged_output(&raw);
        every_reservation(
            if headers == GeneralEncodePacketHeaders::MainHeader {
                "PPM headers"
            } else {
                "PPT headers"
            },
            || parse(&raw),
            CodestreamError::is_allocation_failure,
        );
    }
    let ht = options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
        GeneralEncodeHtPasses::Cleanup,
    ));
    let raw = encode_general_with(
        &image,
        &ht,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default().with_max_threads(1),
    )
    .unwrap();
    every_reservation(
        "HT headers",
        || parse(&raw),
        CodestreamError::is_allocation_failure,
    );
    let mut part2 = bytes;
    part2[6] = 0x80;
    part2[7] = 0x20;
    // A DFS definition the Part 1 styles do not select.
    let sot = part2
        .windows(2)
        .position(|pair| pair == [0xff, 0x90])
        .unwrap();
    part2.splice(sot..sot, [0xff, 0x72, 0, 5, 1, 1, 0x80]);
    every_reservation(
        "Part 2 signalling",
        || parse_part2_signalling(&part2),
        CodestreamError::is_allocation_failure,
    );
    every_reservation(
        "Part 2 index",
        || Part1SourceIndex::new(SliceSource::new(&part2))?.inspect(),
        refused,
    );
}

// With multiple test threads, libtest can still be allocating its timeout
// queue after the test has started. A refusal meant for the codec can then
// abort the harness. Run each sweep with a serial harness, keeping allocation
// counting and refusal process-wide so they still cover codec workers.
const SERIAL: &str = "--test-threads=1";

fn serial_test() -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args([
        SERIAL,
        "--exact",
        "storage_that_is_refused_is_told_from_damage",
        "--nocapture",
    ]);
    command
}

#[test]
fn storage_that_is_refused_is_told_from_damage() {
    if !std::env::args_os().any(|arg| arg == SERIAL) {
        let result = serial_test().output().unwrap();
        let out = String::from_utf8_lossy(&result.stdout);
        let error = String::from_utf8_lossy(&result.stderr);
        print!("{out}");
        eprint!("{error}");
        assert!(result.status.success() && out.contains("1 passed"));
        return;
    }
    if std::env::var_os(blocks::CHILD).is_some() {
        return blocks::check_prepared();
    }
    #[cfg(unix)]
    if let Ok(turn) = std::env::var(in_turn::VARIABLE) {
        return in_turn::child(&turn);
    }
    check_header();
    blocks::check();
    lines::check();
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

        let large = with_large_box(file.clone());
        refused(&format!("{name}: metadata"), || inspected(&large));
        let large = with_comments(codestream.clone());
        refused(&format!("{name}: comments"), || {
            SourceDecoder::open(SliceSource::new(&large))?.decode(&whole)
        });

        let pictures = refused(&format!("{name}: JPX"), || jpx(&codestream));
        refused(&format!("{name}: layer"), || layer(&pictures, &rendered));
        let film = refused(&format!("{name}: movie"), || movie(&codestream));
        refused(&format!("{name}: fields"), || frame(&film, 1, &rendered));
        refused(&format!("{name}: frame"), || frame(&film, 2, &rendered));

        // Damage of the same file is another error.
        for result in [
            decode(&codestream[..60], &parts),
            decode(&file[..60], &parts),
            frame(&film[..film.len() - 60], 1, &rendered),
        ] {
            assert!(matches!(
                result,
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

    #[cfg(unix)]
    in_turn::check();
}

#[cfg(unix)]
mod in_turn {
    use super::*;
    use emuella_j2k::{
        ComponentLayout, ComponentSelection, GeneralEncodePacketHeaders, Region, ResolutionLevel,
        decode_component_info, decode_partial,
    };

    /// Holds the scenario of a child process and the allocation it refuses.
    pub(super) const VARIABLE: &str = "EMUELLA_TEST_REFUSED_ALLOCATION";
    /// The calls, and the fewest bytes that are refused to each. Smaller
    /// allocations are let through, to keep the processes few.
    const SCENARIOS: [(&str, usize); 16] = [
        ("a window of a tile above the coefficient bound", 1 << 14),
        ("the components of a large lossless HT tile", 1 << 10),
        ("inspection of a tiled HT codestream", 1 << 8),
        ("components", 1 << 10),
        ("components without coefficients", 1 << 10),
        ("rendered", 1 << 10),
        ("a source", 1 << 10),
        ("a source with large comments", 1 << 16),
        ("a file with a large box", 1 << 16),
        ("one reduced component with packed headers", 1 << 8),
        ("a file with packed headers", 1 << 8),
        ("writing a JPX file", 1 << 8),
        ("a layer of a JPX file", 1 << 10),
        ("writing a movie", 1 << 9),
        ("opening a movie", 0),
        ("a frame of two fields", 1 << 10),
    ];

    unsafe extern "C" {
        fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
        fn _exit(status: i32) -> !;
    }

    /// Ends a child whose unchecked allocation was refused, without a core file.
    extern "C" fn aborted(_: i32) {
        // SAFETY: `_exit` may be called from a signal handler.
        unsafe { _exit(77) }
    }

    fn encoded(side: u32, count: usize, flat: bool, options: &GeneralEncodeOptions) -> Vec<u8> {
        let markers = GeneralEncodeMarkers::default();
        with_image(side, count, flat, |image, control| {
            encode_general_with(image, options, &markers, control).unwrap()
        })
    }

    fn with_image<T>(
        side: u32,
        count: usize,
        flat: bool,
        call: impl FnOnce(&GeneralEncodeImage<'_>, &GeneralEncodeControl<'_>) -> T,
    ) -> T {
        let samples: Vec<u8> = (0..side * side)
            .map(|index| (index.wrapping_mul(2_654_435_761) >> 21) as u8)
            .map(|sample| if flat { 128 } else { sample })
            .collect();
        let components =
            vec![GeneralEncodeComponent::new(8, false, &samples, side as usize); count];
        let control = GeneralEncodeControl::default().with_max_threads(1);
        let image = GeneralEncodeImage::new(side, side, &components);
        call(&image, &control)
    }

    /// One flat tile whose packets are empty, so that a larger image and tile
    /// in SIZ still agree with them. Comments keep the state of the packets in
    /// proportion to the bytes.
    pub(super) fn enlarged(
        side: u32,
        count: usize,
        comments: usize,
        options: &GeneralEncodeOptions,
    ) -> Vec<u8> {
        let mut codestream = encoded(256, count, true, options);
        for at in [8, 12, 24, 28] {
            assert_eq!(codestream[at..at + 4], 256_u32.to_be_bytes());
            codestream[at..at + 4].copy_from_slice(&side.to_be_bytes());
        }
        let tile_part = codestream
            .windows(4)
            .position(|marker| marker == [0xff, 0x90, 0, 10])
            .unwrap();
        let mut comment = vec![0xff, 0x64, 0xff, 0xf0, 0, 0];
        comment.resize(2 + 0xfff0, 0);
        codestream.splice(tile_part..tile_part, comment.repeat(comments));
        codestream
    }

    /// Runs `call` with one allocation refused, or none, and prints how many it
    /// made and what came of it.
    fn report<T: std::fmt::Debug>(
        (turn, least): (usize, usize),
        call: impl FnOnce() -> Result<T, J2kError>,
    ) {
        TURN.store(turn, SeqCst);
        COUNTED.store(least, SeqCst);
        let result = call();
        COUNTED.store(usize::MAX, SeqCst);
        let outcome = match result {
            Ok(value) => {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                format!("{value:?}").hash(&mut hasher);
                format!("gave {:x}", hasher.finish())
            }
            Err(J2kError::AllocationFailed { .. }) => "refused".to_owned(),
            Err(error) => format!("{error:?}"),
        };
        println!("\noutcome {} {outcome}", COUNT.load(SeqCst));
    }

    pub(super) fn child(turn: &str) {
        // SAFETY: The handler calls nothing but `_exit`. 6 is SIGABRT.
        unsafe { signal(6, aborted) };
        let (scenario, turn) = turn.split_once(' ').unwrap();
        let (name, least) = SCENARIOS[scenario.parse::<usize>().unwrap()];
        let turn = (turn.parse().unwrap(), least);
        let cleanup = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);
        let base = GeneralEncodeOptions::default();
        let ht = base.with_block_coder(cleanup);
        let packed = GeneralEncodeMarkers::default()
            .with_packet_headers(GeneralEncodePacketHeaders::MainHeader);
        let parts = DecodeOptions::default().with_mode(DecodeMode::Components);
        let window = |x, y, width, height| {
            PartialDecodeOptions::default().with_region(Some(Region {
                x,
                y,
                width,
                height,
            }))
        };
        match name {
            "a window of a tile above the coefficient bound" => {
                let codestream = enlarged(8192, 5, 40, &base);
                report(turn, || {
                    decode_partial(&codestream, &window(3000, 3000, 300, 300))
                });
            }
            "the components of a large lossless HT tile" => {
                let codestream = enlarged(9000, 1, 8, &ht.with_decomposition_levels(3));
                report(turn, || decode_component_info(&codestream, &parts));
            }
            "inspection of a tiled HT codestream" => {
                let codestream = encoded(SIDE, 3, false, &ht.with_tile_size(150, 150));
                let options = InspectOptions::default().with_classify_support(true);
                report(turn, || inspect(&codestream, &options));
            }
            "components" => {
                let codestream = encoded(SIDE, 3, false, &ht);
                report(turn, || decode(&codestream, &parts));
            }
            "components without coefficients" => {
                let codestream = encoded(SIDE, 3, true, &base);
                report(turn, || decode(&codestream, &parts));
            }
            "rendered" => {
                let codestream = encoded(SIDE, 3, false, &base);
                report(turn, || decode(&codestream, &DecodeOptions::default()));
            }
            "a source" => {
                let codestream = encoded(SIDE, 3, false, &base);
                let options = window(60, 50, 150, 140);
                report(turn, || {
                    SourceDecoder::open(SliceSource::new(&codestream))?.decode(&options)
                });
            }
            "a source with large comments" => {
                let codestream = with_comments(encoded(SIDE, 3, false, &base));
                let options = window(60, 50, 150, 140);
                report(turn, || {
                    SourceDecoder::open(SliceSource::new(&codestream))?.decode(&options)
                });
            }
            "a file with a large box" => {
                let file = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);
                with_image(SIDE, 3, false, |image, control| {
                    let file = encode_general_file(
                        image,
                        &base,
                        &GeneralEncodeMarkers::default(),
                        control,
                        &file,
                    );
                    let file = with_large_box(file.unwrap());
                    report(turn, || inspected(&file));
                });
            }
            // A parse reserves storage for packet headers in the main header.
            "one reduced component with packed headers" => {
                let codestream = with_image(SIDE, 3, false, |image, control| {
                    encode_general_with(image, &ht, &packed, control).unwrap()
                });
                let options = PartialDecodeOptions::default()
                    .with_components(ComponentSelection::Indices(vec![0]))
                    .with_target_layout(ComponentLayout::Planar)
                    .with_resolution(ResolutionLevel::Reduced { discard_levels: 5 });
                report(turn, || decode_partial(&codestream, &options));
            }
            "a file with packed headers" => {
                let file = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);
                with_image(SIDE, 3, false, |image, control| {
                    report(turn, || {
                        encode_general_file(image, &base, &packed, control, &file)
                    });
                });
            }
            "writing a JPX file" => {
                let codestream = encoded(SIDE, 3, false, &base);
                report(turn, || jpx(&codestream));
            }
            "a layer of a JPX file" => {
                let file = jpx(&encoded(SIDE, 3, false, &base)).unwrap();
                report(turn, || layer(&file, &DecodeOptions::default()));
            }
            "writing a movie" => {
                let codestream = encoded(SIDE, 3, false, &base);
                report(turn, || movie(&codestream));
            }
            "opening a movie" => {
                let file = movie(&encoded(SIDE, 3, false, &base)).unwrap();
                report(turn, || Mj2Movie::read(&file));
            }
            "a frame of two fields" => {
                let file = movie(&encoded(SIDE, 3, false, &base)).unwrap();
                report(turn, || frame(&file, 1, &DecodeOptions::default()));
            }
            unknown => panic!("{unknown}"),
        }
    }

    /// The allocations that a child made and its outcome, or the size of the
    /// unchecked allocation that ended it.
    fn run(scenario: usize, turn: usize) -> Result<(usize, String), usize> {
        let output = serial_test()
            .env(VARIABLE, format!("{scenario} {turn}"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        let failure = String::from_utf8_lossy(&output.stderr);
        if output.status.code() == Some(77) {
            let size = failure
                .split("memory allocation of ")
                .nth(1)
                .and_then(|text| text.split(' ').next()?.parse().ok());
            return Err(size.unwrap_or_else(|| panic!("{failure}")));
        }
        let context = || {
            format!(
                "{}, allocation {turn}: {text}{failure}",
                SCENARIOS[scenario].0
            )
        };
        assert!(output.status.success(), "{}", context());
        let outcome = text.lines().find_map(|line| line.strip_prefix("outcome "));
        let (count, outcome) = outcome
            .and_then(|line| line.split_once(' '))
            .unwrap_or_else(|| panic!("{}", context()));
        Ok((count.parse().unwrap(), outcome.to_owned()))
    }

    pub(super) fn check() {
        for (scenario, (name, _)) in SCENARIOS.into_iter().enumerate() {
            let (count, whole) = run(scenario, usize::MAX).unwrap();
            assert!(whole.starts_with("gave "), "{name}: {whole}");
            let next = AtomicUsize::new(0);
            let refused = AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        loop {
                            let turn = next.fetch_add(1, SeqCst);
                            if turn >= count {
                                break;
                            }
                            // A refusal that a fallback makes good is none.
                            match run(scenario, turn) {
                                Ok((_, outcome)) if outcome == "refused" => {
                                    refused.fetch_add(1, SeqCst);
                                }
                                Ok((_, outcome)) => {
                                    assert_eq!(outcome, whole, "{name}, allocation {turn}");
                                }
                                // Those of the headers and boxes, and of one block.
                                Err(size) => assert!(
                                    size < PLANE.len() || name.starts_with("a window"),
                                    "{name}, allocation {turn}: {size} bytes"
                                ),
                            }
                        }
                    });
                }
            });
            // A file's description is a list for each kind of box, none checked.
            let checked = name != "opening a movie";
            assert_eq!(refused.into_inner() != 0, checked, "{name}: {count}");
        }
    }
}
