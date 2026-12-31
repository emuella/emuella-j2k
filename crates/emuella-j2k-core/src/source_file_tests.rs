//! Files read through positioned reads must give what the same files give in
//! memory: the same description, samples and refusals.

use crate::jp2_header_validation_tests::rendered_partial_fixture;
use crate::part2_decode_tests::icc_profile;
use crate::*;
use alloc::string::ToString;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

const WIDTH: u32 = 40;
const HEIGHT: u32 = 24;

/// A source that counts what is read from it, and that sets a flag at one
/// read and fails at another.
struct Watched<'a> {
    bytes: &'a [u8],
    read: AtomicU64,
    reads: AtomicUsize,
    fail_at: usize,
    stop_at: usize,
    stop: AtomicBool,
}

impl<'a> Watched<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            read: AtomicU64::new(0),
            reads: AtomicUsize::new(0),
            fail_at: usize::MAX,
            stop_at: usize::MAX,
            stop: AtomicBool::new(false),
        }
    }
}

impl CodestreamSource for Watched<'_> {
    fn len(&self) -> core::result::Result<u64, SourceError> {
        Ok(self.bytes.len() as u64)
    }

    fn read_exact_at(
        &self,
        offset: u64,
        output: &mut [u8],
    ) -> core::result::Result<(), SourceError> {
        let reads = self.reads.fetch_add(1, Ordering::Relaxed);
        if reads == self.stop_at {
            self.stop.store(true, Ordering::Relaxed);
        }
        if reads == self.fail_at {
            return Err(SourceError::new(
                SourceErrorKind::Io,
                offset,
                output.len() as u64,
                0,
                "the medium failed",
            ));
        }
        self.read.fetch_add(output.len() as u64, Ordering::Relaxed);
        SliceSource::new(self.bytes).read_exact_at(offset, output)
    }
}

fn boxed(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
    [&(content.len() as u32 + 8).to_be_bytes()[..], kind, content].concat()
}

/// Where the first codestream box of `file` starts, and its contents.
fn codestream(file: &[u8]) -> (usize, &[u8]) {
    let at = file.windows(4).position(|name| name == b"jp2c").unwrap() - 4;
    let length = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    (at, &file[at + 8..at + length])
}

/// A file of `channels` 8-bit channels in tiles of 16 by 16.
fn file(channels: usize, options: &FileWriteOptions<'_>, ht: bool, sampling: u8) -> Vec<u8> {
    let planes: Vec<(u8, usize, Vec<u8>)> = (0..channels)
        .map(|channel| {
            let separation = if channel == 0 { 1 } else { sampling };
            let width = WIDTH.div_ceil(separation.into());
            let height = HEIGHT.div_ceil(separation.into());
            let samples = (0..width * height)
                .map(|index| {
                    let (x, y) = (index % width, index / width);
                    ((x * 5) ^ (y * 3 + 40 * channel as u32)) as u8
                })
                .collect();
            (separation, width as usize, samples)
        })
        .collect();
    let components: Vec<_> = planes
        .iter()
        .map(|(separation, stride, samples)| {
            GeneralEncodeComponent::new(8, false, samples, *stride)
                .with_separation(*separation, *separation)
        })
        .collect();
    let mut encode = GeneralEncodeOptions::default()
        .with_tile_size(16, 16)
        .with_decomposition_levels(2);
    if ht {
        encode = encode.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        ));
    }
    let image = GeneralEncodeImage::new(WIDTH, HEIGHT, &components);
    encode_general_file(
        &image,
        &encode,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        options,
    )
    .unwrap()
}

const METADATA: [FileMetadata<'static>; 4] = [
    FileMetadata::Xml(b"<note>before</note>"),
    FileMetadata::Uuid {
        id: [7; 16],
        data: b"payload",
    },
    FileMetadata::UuidInfo {
        ids: &[[1; 16], [2; 16]],
        url: "https://example.invalid/",
    },
    FileMetadata::IntellectualProperty(b"rights"),
];

/// Files of each presentation the reader has.
fn files() -> Vec<(&'static str, Vec<u8>)> {
    let jp2 = |color| FileWriteOptions::new(FileFormat::Jp2, color);
    let profile = icc_profile();
    let columns = [SampleFormat {
        bits_per_sample: 8,
        signed: false,
        byte_order: None,
    }; 3];
    let entries: Vec<i64> = (0..256 * 3).map(|value| value * 7 % 256).collect();
    let mapping = [0, 1, 2].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    let color = |channel, color| {
        FileChannelDefinition::new(
            channel,
            FileChannelKind::Color,
            FileChannelAssociation::Color(color),
        )
    };
    let opacity = [
        color(0, 3),
        color(1, 2),
        color(2, 1),
        FileChannelDefinition::new(3, FileChannelKind::Opacity, FileChannelAssociation::Image),
    ];
    let greyscale = file(
        1,
        &jp2(FileColor::Grayscale)
            .with_metadata(&METADATA)
            .with_resolution(ResolutionInfo::new(
                Some(GridResolution::new((3000, 1, 0), (3000, 1, 0))),
                None,
            )),
        false,
        1,
    );
    // Box lengths of the two extended forms (I.4), and a box that no reader
    // knows, larger than the rest of the file.
    let (at, contents) = codestream(&greyscale);
    let long = [
        &greyscale[..at],
        &[0, 0, 0, 1],
        b"jp2c",
        &(contents.len() as u64 + 16).to_be_bytes(),
        contents,
        &boxed(b"free", &vec![9; 100_000]),
        &greyscale[at + 8 + contents.len()..],
    ]
    .concat();
    let open = [&greyscale[..at], &[0; 4], b"jp2c", contents].concat();
    vec![
        ("greyscale", greyscale),
        ("extended length", long),
        ("length to the end", open),
        ("sRGB", file(3, &jp2(FileColor::Srgb), false, 1)),
        ("sYCC", file(3, &jp2(FileColor::Sycc), false, 1)),
        ("sYCC 4:2:0", file(3, &jp2(FileColor::Sycc), false, 2)),
        ("bounded sYCC", rendered_partial_fixture().0),
        (
            "palette",
            file(
                1,
                &jp2(FileColor::Srgb).with_palette(FilePalette::new(&columns, &entries, &mapping)),
                false,
                1,
            ),
        ),
        (
            "channels",
            file(4, &jp2(FileColor::Srgb).with_channels(&opacity), false, 1),
        ),
        (
            "restricted profile",
            file(3, &jp2(FileColor::RestrictedIccProfile(&profile)), false, 1),
        ),
        (
            "JPH",
            file(
                3,
                &FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb).with_metadata(&METADATA),
                true,
                1,
            ),
        ),
        (
            "JPH sYCC 4:2:0",
            file(
                3,
                &FileWriteOptions::new(FileFormat::Jph, FileColor::Sycc),
                true,
                2,
            ),
        ),
        (
            "any profile",
            file(
                3,
                &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&profile)),
                true,
                1,
            ),
        ),
    ]
}

/// What a file's description says, but for the kind of a refusal and what
/// only inspection in memory gives.
fn described(metadata: &Metadata) -> Metadata {
    let mut metadata = metadata.clone();
    metadata.records.clear();
    metadata.codestream.as_mut().unwrap().part2 = None;
    if !metadata.support.permits_decode() {
        metadata.support = SupportStatus::Unknown {
            detail: String::new(),
        };
    }
    metadata
}

/// Check that two readings give the same, or refuse for the same reason in
/// whatever words.
fn assert_alike<T: core::fmt::Debug + PartialEq>(
    ours: Result<T>,
    theirs: Result<T>,
    context: &str,
) {
    match (ours, theirs) {
        (
            Err(J2kError::InvalidParameter {
                parameter: ours, ..
            }),
            Err(J2kError::InvalidParameter {
                parameter: theirs, ..
            }),
        ) => assert_eq!(ours, theirs, "{context}"),
        (Err(J2kError::Unsupported { .. }), Err(J2kError::Unsupported { .. })) => {}
        (ours, theirs) => assert_eq!(ours, theirs, "{context}"),
    }
}

fn named(name: &str) -> Vec<u8> {
    let mut files = files();
    let at = files.iter().position(|(found, _)| *found == name).unwrap();
    files.swap_remove(at).1
}

fn rendered() -> DecodeOptions {
    DecodeOptions {
        mode: DecodeMode::Rendered,
        ..DecodeOptions::default()
    }
}

fn window(x: u32, y: u32, width: u32, height: u32) -> PartialDecodeOptions {
    PartialDecodeOptions {
        region: Some(Region {
            x,
            y,
            width,
            height,
        }),
        ..PartialDecodeOptions::default()
    }
}

#[test]
fn a_file_gives_what_it_gives_in_memory() {
    let any = Some(IccRenderingIntent::Perceptual);
    for (name, file) in files() {
        let decoder = SourceFileDecoder::open(SliceSource::new(&file)).unwrap();
        let inspected = inspect(&file, &InspectOptions::default()).unwrap();
        assert_eq!(
            described(decoder.metadata()),
            described(&inspected),
            "{name}"
        );
        for target_layout in [ComponentLayout::Interleaved, ComponentLayout::Planar] {
            for (any_icc_profile, icc_black_point_compensation) in [
                (None, false),
                (any, false),
                (Some(IccRenderingIntent::MediaRelativeColorimetric), true),
            ] {
                let options = DecodeOptions {
                    target_layout,
                    any_icc_profile,
                    icc_black_point_compensation,
                    ..rendered()
                };
                let context = format!("{name}: {options:?}");
                let image = decoder.decode_rendered(&options);

                let shape = decoder.rendered_shape(&options);
                let description = decoder.rendered_description(&options);
                assert_alike(
                    description.clone(),
                    decode_rendered_description(&file, &options),
                    &context,
                );
                assert_eq!(
                    description
                        .as_ref()
                        .map(|output| (&output.image, &output.channels)),
                    image
                        .as_ref()
                        .map(|image| (&image.info, &image.component_info)),
                    "{context}"
                );

                // The comparison is of samples, and not of refusals alone.
                let served = name != "any profile" || any_icc_profile.is_some();
                assert_eq!(image.is_ok(), served, "{context}: {:?}", image.err());
                assert_alike(image, decode(&file, &options), &context);
                assert_alike(shape, decode_shape(&file, &options), &context);
            }
            for options in [
                PartialDecodeOptions::default(),
                window(5, 3, 21, 14),
                window(0, 0, 16, 16),
                window(30, 3, 21, 14),
                PartialDecodeOptions {
                    resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                    ..PartialDecodeOptions::default()
                },
            ] {
                let options = PartialDecodeOptions {
                    target_layout,
                    ..options
                };
                let context = format!("{name}: {options:?}");
                assert_alike(
                    decoder.decode_partial(&options),
                    decode_partial(&file, &options),
                    &context,
                );
                assert_alike(
                    decoder.partial_info(&options),
                    decode_partial_info(&file, &options),
                    &context,
                );
                // In memory only planar requests have descriptors.
                if target_layout == ComponentLayout::Planar {
                    assert_alike(
                        decoder.partial_component_info(&options),
                        decode_partial_component_info(&file, &options),
                        &context,
                    );
                }
                assert_alike(
                    decoder.decode_rendered_partial(&options),
                    decode_rendered_partial(&file, &options),
                    &context,
                );
                assert_alike(
                    decoder.rendered_partial_info(&options),
                    decode_rendered_partial_info(&file, &options),
                    &context,
                );
            }
        }
        let limits = FileMetadataLimits::default();
        let read = read_source_file_metadata(&SliceSource::new(&file), &limits).unwrap();
        assert_eq!(
            read.boxes().unwrap(),
            read_file_metadata(&file, &limits).unwrap(),
            "{name}"
        );
        let read = read_source_file_icc_profiles(&SliceSource::new(&file), &limits).unwrap();
        assert_eq!(
            read.profiles().unwrap(),
            read_file_icc_profiles(&file, &limits).unwrap(),
            "{name}"
        );
    }
}

/// The error of opening `file`, if any.
fn refusal(file: &[u8]) -> Option<J2kError> {
    SourceFileDecoder::open(SliceSource::new(file)).err()
}

/// What reading the metadata of `file` gives, over a source and in memory.
fn metadata(file: &[u8]) -> [core::result::Result<String, J2kError>; 2] {
    let limits = FileMetadataLimits::default();
    [
        read_source_file_metadata(&SliceSource::new(file), &limits)
            .map(|read| format!("{:?}", read.boxes().unwrap())),
        read_file_metadata(file, &limits).map(|boxes| format!("{boxes:?}")),
    ]
}

#[test]
fn every_truncation_fails_closed() {
    for (name, file) in files() {
        if file.len() > 20_000 {
            continue;
        }
        let start = file.windows(4).position(|name| name == b"jp2c").unwrap() - 4;
        for length in 0..file.len() {
            let cut = &file[..length];
            let ours = refusal(cut);
            let theirs = inspect(cut, &InspectOptions::default()).err();
            let context = format!("{name}: {length}: {ours:?} {theirs:?}");
            if let Some(theirs) = &theirs {
                let ours = ours.as_ref().expect(&context);
                // A codestream that runs to the end of its file is cut within
                // a tile-part, and each reading finds that in its own way.
                if name != "length to the end" {
                    assert_eq!(
                        core::mem::discriminant(ours),
                        core::mem::discriminant(theirs),
                        "{context}"
                    );
                }
            } else {
                // The file is cut after its codestream, at the end of a box.
                // One that says no length may also lack its EOC marker, which
                // inspection does not look for.
                assert!(length > start, "{context}");
                assert!(ours.is_none() || name == "length to the end", "{context}");
            }
            let [ours, theirs] = metadata(cut);
            assert_eq!(ours, theirs, "{name}: {length}");
        }
    }
}

#[test]
fn every_damaged_header_byte_fails_closed_as_in_memory() {
    for (name, file) in files() {
        // The first bytes of the codestream are of its SIZ marker segment.
        let end = file.windows(4).position(|name| name == b"jp2c").unwrap() + 50;
        if end > 2_000 {
            continue;
        }
        for index in 0..end {
            for flip in [0x01, 0x80, 0xff] {
                let mut damaged = file.clone();
                damaged[index] ^= flip;
                let ours = SourceFileDecoder::open(SliceSource::new(&damaged));
                let theirs = inspect(&damaged, &InspectOptions::default());
                let context = format!("{name}: {index} ^ {flip}");
                match (ours, theirs) {
                    (Ok(ours), Ok(theirs)) => {
                        assert_eq!(described(ours.metadata()), described(&theirs), "{context}");
                    }
                    // The two find a codestream's faults in different orders.
                    (Err(ours), Err(theirs)) => assert!(
                        index + 46 >= end
                            || core::mem::discriminant(&ours) == core::mem::discriminant(&theirs),
                        "{context}: {ours:?} {theirs:?}"
                    ),
                    // Without a codestream that the general path admits, no
                    // request can be served.
                    (Err(ours), Ok(theirs)) => {
                        assert!(
                            decode_partial(&damaged, &PartialDecodeOptions::default()).is_err(),
                            "{context}: {ours:?} {theirs:?}"
                        );
                    }
                    (Ok(_), Err(theirs)) => panic!("{context}: {theirs:?}"),
                }
                // Every box header is read before the contents of any, so a
                // file with two faults may be refused for the other.
                let [ours, theirs] = metadata(&damaged);
                assert_eq!(ours.as_ref().ok(), theirs.as_ref().ok(), "{context}");
            }
        }
    }
}

#[test]
fn a_request_reads_only_the_tiles_it_needs() {
    let file = named("extended length");
    let decoder = SourceFileDecoder::open(Watched::new(&file)).unwrap();
    let opened = decoder.source().read.load(Ordering::Relaxed);
    let packets = file.len() as u64 - 100_000;
    assert!(opened < 1_000, "{opened} {packets}");
    decoder.decode_partial(&window(0, 0, 8, 8)).unwrap();
    let read = decoder.source().read.load(Ordering::Relaxed) - opened;
    // One tile of six.
    assert!(read > 0 && read < packets / 3, "{read} {packets}");
    let before = opened + read;
    decoder
        .decode_rendered_partial(&window(0, 0, 8, 8))
        .unwrap();
    let rendered_part = decoder.source().read.load(Ordering::Relaxed) - before;
    assert_eq!(rendered_part, read);
    let before = before + read;
    decoder.decode_rendered(&rendered()).unwrap();
    assert!(decoder.source().read.load(Ordering::Relaxed) - before < 2 * packets);

    let source = Watched::new(&file);
    read_source_file_metadata(&source, &FileMetadataLimits::default()).unwrap();
    assert!(source.read.load(Ordering::Relaxed) < 1_000);
    let source = Watched::new(&file);
    read_source_file_icc_profiles(&source, &FileMetadataLimits::default()).unwrap();
    assert!(source.read.load(Ordering::Relaxed) < 1_000);
    // A read that fails is the source's fault, wherever it comes.
    for fail_at in 0..source.reads.load(Ordering::Relaxed) {
        let mut source = Watched::new(&file);
        source.fail_at = fail_at;
        let failed = read_source_file_icc_profiles(&source, &FileMetadataLimits::default());
        assert!(matches!(failed, Err(J2kError::Source { .. })), "{fail_at}");
    }
}

/// Rendered parts at each quality that the files have, and in each layout.
fn rendered_parts() -> Vec<PartialDecodeOptions> {
    let reduced = |options, discard_levels| PartialDecodeOptions {
        resolution: ResolutionLevel::Reduced { discard_levels },
        ..options
    };
    let parts = [
        PartialDecodeOptions::default(),
        window(5, 3, 21, 14),
        // Across the edges of the tiles, and at the end of the image.
        window(15, 15, 2, 2),
        window(39, 23, 1, 1),
        PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 2,
                tile_y: 1,
            }),
            ..PartialDecodeOptions::default()
        },
        reduced(PartialDecodeOptions::default(), 1),
        reduced(window(5, 3, 21, 14), 1),
        reduced(window(16, 0, 24, 16), 2),
        PartialDecodeOptions {
            max_quality_layers: Some(1),
            ..window(3, 7, 30, 11)
        },
    ];
    parts
        .into_iter()
        .flat_map(|options| {
            [ComponentLayout::Interleaved, ComponentLayout::Planar].map(|target_layout| {
                PartialDecodeOptions {
                    target_layout,
                    any_icc_profile: Some(IccRenderingIntent::MediaRelativeColorimetric),
                    icc_black_point_compensation: true,
                    ..options.clone()
                }
            })
        })
        .collect()
}

#[test]
fn every_rendered_file_gives_its_rendered_parts() {
    let unset = AtomicBool::new(false);
    let set = AtomicBool::new(true);
    for (name, file) in files() {
        let source = Watched::new(&file);
        let decoder = SourceFileDecoder::open(&source).unwrap();
        let mut given = 0;
        for options in rendered_parts() {
            let context = format!("{name}: {options:?}");
            let image = decoder.decode_rendered_partial(&options);
            assert_alike(
                image.clone(),
                decode_rendered_partial(&file, &options),
                &context,
            );
            // The bounded file has another size, so some parts are not in it.
            let image = match image {
                Ok(image) => image,
                Err(_) if name == "bounded sYCC" => continue,
                Err(error) => panic!("{context}: {error:?}"),
            };
            given += 1;
            let before = source.reads.load(Ordering::Relaxed);
            let info = decoder.rendered_partial_info(&options).unwrap();
            assert_eq!(info, image.info, "{context}");
            for stopped in [
                decoder.decode_rendered_partial_with_stop(&options, &set),
                decode_rendered_partial_with_stop(&file, &options, &set),
            ] {
                assert_eq!(stopped, Err(J2kError::Cancelled), "{context}");
            }
            assert_eq!(source.reads.load(Ordering::Relaxed), before, "{context}");
            for finished in [
                decoder.decode_rendered_partial_with_stop(&options, &unset),
                decode_rendered_partial_with_stop(&file, &options, &unset),
            ] {
                assert_eq!(finished.as_ref(), Ok(&image), "{context}");
            }
        }
        assert!(given > 0, "{name}");
    }
}

/// A flag stops a part in the stages in which it stops the whole image: at
/// each tile, and once more when all are decoded.
#[test]
fn a_flag_stops_a_rendered_part_in_every_stage() {
    let file = named("sYCC 4:2:0");
    let part = window(5, 3, 21, 14);
    let expected = decode_rendered_partial(&file, &part);
    assert!(expected.is_ok());
    let opening = Watched::new(&file);
    let decoder = SourceFileDecoder::open(&opening).unwrap();
    let opened = opening.reads.load(Ordering::Relaxed);
    decoder.decode_rendered_partial(&part).unwrap();
    let reads = opening.reads.load(Ordering::Relaxed);
    // The part lies in four tiles.
    assert!(reads >= opened + 4, "{opened} {reads}");
    for stop_at in opened..reads {
        let mut source = Watched::new(&file);
        source.stop_at = stop_at;
        let decoder = SourceFileDecoder::open(&source).unwrap();
        assert_eq!(
            decoder.decode_rendered_partial_with_stop(&part, &source.stop),
            Err(J2kError::Cancelled),
            "{stop_at}"
        );
        // The decoder is ready for more.
        source.stop.store(false, Ordering::Relaxed);
        assert_eq!(
            decoder.decode_rendered_partial_with_stop(&part, &source.stop),
            expected
        );
    }

    // In memory, and with every component decoded before the flag is set.
    let (_, contents) = codestream(&file);
    let parsed = emuella_j2k_codestream::parse(contents).unwrap();
    let admission =
        emuella_j2k_codestream::plan_general_part1_codestream(contents, &parsed).unwrap();
    let render = |sets: bool| {
        let stop = AtomicBool::new(false);
        plan_rendered_partial(&file, &part)
            .unwrap()
            .render(Some(&stop), |request, control| {
                let decoded = emuella_j2k_codestream::decode_general_part1_controlled_with_work(
                    contents, &parsed, &admission, request, control,
                );
                assert!(matches!(decoded, Ok(Some(_))));
                stop.store(sets, Ordering::Relaxed);
                decoded
            })
            .map(|(image, _)| image)
    };
    assert_eq!(render(false), expected);
    assert_eq!(render(true), Err(J2kError::Cancelled));
}

#[test]
fn limits_hold_before_the_boxes_are_read() {
    let file = named("greyscale");
    let open = |boxes: FileMetadataLimits, codestream: Part1SourceIndexLimits| {
        SourceFileDecoder::open_with_limits(
            SliceSource::new(&file),
            SourceFileLimits::default()
                .with_boxes(boxes)
                .with_codestream(codestream),
        )
        .map(|_| ())
    };
    let boxes = |max_boxes, max_bytes| {
        let mut limits = FileMetadataLimits::default();
        limits.max_boxes = max_boxes;
        limits.max_bytes = max_bytes;
        limits
    };
    let defaults = Part1SourceIndexLimits::default();
    // The signature, file type, header and codestream, and four of metadata,
    // then the compatible brand, and the image header, colour specification and
    // resolution in the JP2 Header box.
    let least = 8 + 1 + 3;
    open(boxes(least, 1_000), defaults).unwrap();
    for maximum in 0..least {
        assert!(matches!(
            open(boxes(maximum, 1_000), defaults),
            Err(J2kError::LimitExceeded {
                limit: "max_boxes",
                requested,
                maximum: stated,
            }) if requested > stated && stated == maximum as u64
        ));
    }
    assert!(matches!(
        open(boxes(least, 20), defaults),
        Err(J2kError::LimitExceeded {
            limit: "max_bytes",
            maximum: 20,
            ..
        })
    ));
    assert!(open(boxes(least, 1_000), defaults.with_header_bytes(16)).is_err());
}

/// The boxes within the JP2 Header box and the compatible brands count together
/// with the boxes at the top level.
#[test]
fn boxes_in_the_header_and_brands_count_as_boxes() {
    let file = file(
        1,
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale),
        false,
        1,
    );
    // The file with `added` at the end of the contents of its box `kind`.
    let with = |kind: &[u8; 4], added: &[u8]| {
        let at = file.windows(4).position(|found| found == kind).unwrap() - 4;
        let length = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let contents = [&file[at + 8..at + length], added].concat();
        [&file[..at], &boxed(kind, &contents), &file[at + length..]].concat()
    };
    let open = |file: &[u8]| SourceFileDecoder::open(SliceSource::new(file)).map(|_| ());
    let metadata = |file: &[u8]| {
        read_source_file_metadata(&SliceSource::new(file), &FileMetadataLimits::default())
            .map(|_| ())
    };
    // The four of the top level, the brand, and the two in the header.
    let most = FileMetadataLimits::default().max_boxes - 7;
    let long = [&[0, 0, 0, 1][..], b"free", &17_u64.to_be_bytes(), &[0]].concat();
    for (kind, item) in [
        (b"jp2h", &boxed(b"free", &[])),
        (b"jp2h", &long),
        (b"ftyp", &b"jp2 ".to_vec()),
    ] {
        let whole = with(kind, &item.repeat(most));
        assert_eq!((open(&whole), metadata(&whole)), (Ok(()), Ok(())));
        for more in [1, 1 << 17] {
            let hostile = with(kind, &item.repeat(most + more));
            for refused in [open(&hostile), metadata(&hostile)] {
                assert!(matches!(
                    refused,
                    Err(J2kError::LimitExceeded {
                        limit: "max_boxes",
                        requested: 65_537..,
                        maximum: 65_536,
                    })
                ));
            }
        }
    }
    // Damage among the boxes is the parser's to refuse, as it does in memory.
    for damage in [&[0, 0, 0, 7][..], &[0; 4], &[0, 0, 0, 9], &[0, 0, 0, 1]] {
        for tail in [&b"free"[..], b"", b"free\0\0\0\0\0\0\0"] {
            let damaged = with(b"jp2h", &[damage, tail].concat());
            assert!(inspect(&damaged, &InspectOptions::default()).is_err());
            assert!(!matches!(
                open(&damaged),
                Ok(()) | Err(J2kError::LimitExceeded { .. })
            ));
        }
    }
}

#[test]
fn a_set_flag_stops_every_request() {
    let bytes = named("bounded sYCC");
    let set = AtomicBool::new(true);
    let unset = AtomicBool::new(false);
    let source = Watched::new(&bytes);
    let decoder = SourceFileDecoder::open(&source).unwrap();
    let opened = source.reads.load(Ordering::Relaxed);
    let partial = window(0, 0, 16, 16);
    for stopped in [
        decoder.decode_rendered_with_stop(&rendered(), &set),
        decoder.decode_partial_with_stop(&partial, &set),
        decoder.decode_rendered_partial_with_stop(&partial, &set),
        decode_with_stop(&bytes, &rendered(), &set),
        decode_partial_with_stop(&bytes, &partial, &set),
        decode_rendered_partial_with_stop(&bytes, &partial, &set),
    ] {
        assert_eq!(stopped, Err(J2kError::Cancelled));
    }
    assert_eq!(source.reads.load(Ordering::Relaxed), opened);

    let whole = decode(&bytes, &rendered());
    let part = decode_partial(&bytes, &partial);
    let drawn = decode_rendered_partial(&bytes, &partial);
    assert!(whole.is_ok() && part.is_ok() && drawn.is_ok());
    for (image, expected) in [
        (
            decoder.decode_rendered_with_stop(&rendered(), &unset),
            &whole,
        ),
        (decoder.decode_partial_with_stop(&partial, &unset), &part),
        (
            decoder.decode_rendered_partial_with_stop(&partial, &unset),
            &drawn,
        ),
        (decode_with_stop(&bytes, &rendered(), &unset), &whole),
        (decode_partial_with_stop(&bytes, &partial, &unset), &part),
        (
            decode_rendered_partial_with_stop(&bytes, &partial, &unset),
            &drawn,
        ),
    ] {
        assert_eq!(image, *expected);
    }

    // A flag that is set while the packets are read.
    let mut source = Watched::new(&bytes);
    source.stop_at = opened;
    let decoder = SourceFileDecoder::open(&source).unwrap();
    assert_eq!(
        decoder.decode_rendered_with_stop(&rendered(), &source.stop),
        Err(J2kError::Cancelled)
    );
    source.stop.store(false, Ordering::Relaxed);
    assert_eq!(
        decoder.decode_rendered_with_stop(&rendered(), &source.stop),
        whole
    );
}

#[test]
fn a_failed_read_is_reported_at_its_place_in_the_file() {
    let bytes = named("greyscale");
    let opening = Watched::new(&bytes);
    SourceFileDecoder::open(&opening).unwrap();
    let reads = opening.reads.load(Ordering::Relaxed);
    let start = codestream(&bytes).0 as u64;
    for fail_at in 0..reads + 6 {
        let mut source = Watched::new(&bytes);
        source.fail_at = fail_at;
        let error = SourceFileDecoder::open(&source)
            .and_then(|decoder| decoder.decode_rendered(&rendered()))
            .unwrap_err();
        let J2kError::Source {
            offset,
            requested,
            message,
            ..
        } = error
        else {
            panic!("{fail_at}: {error:?}");
        };
        assert!(message.contains("the medium failed"), "{message}");
        assert!(offset + requested <= bytes.len() as u64);
        assert!(fail_at < reads || offset > start, "{fail_at}: {offset}");
    }
}

#[test]
fn a_jph_codestream_must_be_whole_and_high_throughput() {
    let (jph, rgb) = (named("JPH"), named("sRGB"));
    let (at, ht) = codestream(&jph);
    let (_, classic) = codestream(&rgb);
    let with = |codestreams: &[&[u8]]| {
        let mut file = jph[..at].to_vec();
        for codestream in codestreams {
            file.extend(boxed(b"jp2c", codestream));
        }
        file
    };
    let padded = [ht, &[0; 3]].concat();
    for (name, file, detail) in [
        ("classic", with(&[classic]), "does not contain an HTJ2K"),
        ("padded", with(&[&padded]), "ending at EOC"),
        ("second classic", with(&[ht, classic]), "box 1 does not"),
        ("second padded", with(&[ht, &padded]), "box 1 must"),
    ] {
        let theirs = inspect(&file, &InspectOptions::default()).unwrap_err();
        let ours = refusal(&file).unwrap();
        assert!(matches!(theirs, J2kError::InvalidInput { .. }), "{name}");
        assert!(matches!(ours, J2kError::InvalidInput { .. }), "{name}");
        assert!(ours.to_string().contains(detail), "{name}: {ours}");
        assert!(theirs.to_string().contains(detail), "{name}: {theirs}");
    }
    let file = with(&[ht, ht]);
    let decoder = SourceFileDecoder::open(SliceSource::new(&file)).unwrap();
    let inspected = inspect(&file, &InspectOptions::default()).unwrap();
    assert_eq!(described(decoder.metadata()), described(&inspected));
}

#[test]
fn what_a_request_cannot_use_is_refused() {
    let file = named("greyscale");
    let decoder = SourceFileDecoder::open(SliceSource::new(&file)).unwrap();
    let components = DecodeOptions {
        mode: DecodeMode::Components,
        ..DecodeOptions::default()
    };
    for error in [
        decoder.decode_rendered(&components).unwrap_err(),
        decoder.rendered_shape(&components).unwrap_err(),
        decoder.rendered_description(&components).unwrap_err(),
        decode_rendered_description(&file, &components).unwrap_err(),
    ] {
        assert!(matches!(
            error,
            J2kError::InvalidParameter {
                parameter: "mode",
                ..
            }
        ));
    }
    // The whole-image API rejects a layer limit. A partial request over
    // the same area can apply one, even without a region or reduction.
    let layered = rendered().with_max_quality_layers(Some(1));
    let layer_refusal = decode(&file, &layered).unwrap_err();
    assert!(matches!(
        layer_refusal,
        J2kError::Unsupported {
            feature: UnsupportedFeature::ComponentLayout,
            ..
        }
    ));
    assert_eq!(
        decode_rendered_description(&file, &layered).unwrap_err(),
        layer_refusal
    );
    assert_eq!(
        decoder.rendered_description(&layered).unwrap_err(),
        layer_refusal
    );
    let part = PartialDecodeOptions::default().with_max_quality_layers(Some(1));
    let output = decode_rendered_partial_description(&file, &part).unwrap();
    assert_eq!(decoder.rendered_partial_description(&part).unwrap(), output);
    assert_eq!(
        decoder
            .decode_rendered_partial(&part)
            .unwrap()
            .component_info,
        output.channels
    );

    let mut small = rendered();
    small.limits.max_output_samples = 10;
    let ours = decoder.decode_rendered(&small);
    assert!(ours.is_err());
    assert_eq!(ours, decode(&file, &small));
    assert_eq!(
        decoder.rendered_description(&small).unwrap_err(),
        ours.unwrap_err()
    );

    // A raw codestream, and a file without one.
    let (at, raw) = codestream(&file);
    assert!(matches!(
        refusal(raw),
        Some(J2kError::Unsupported {
            feature: UnsupportedFeature::InputFormat,
            ..
        })
    ));
    assert_eq!(
        refusal(&file[..at]),
        inspect(&file[..at], &InspectOptions::default()).err()
    );
}

/// A file of `boxes` boxes that are all alike: each takes `size` bytes and
/// starts with `header`. No more of them than their headers can be read.
#[cfg(target_pointer_width = "64")]
struct Alike {
    header: [u8; 16],
    size: u64,
    boxes: u64,
}

#[cfg(target_pointer_width = "64")]
impl CodestreamSource for Alike {
    fn len(&self) -> core::result::Result<u64, SourceError> {
        Ok(self.size * self.boxes)
    }

    fn read_exact_at(
        &self,
        offset: u64,
        output: &mut [u8],
    ) -> core::result::Result<(), SourceError> {
        let start = (offset % self.size) as usize;
        output.copy_from_slice(&self.header[start..start + output.len()]);
        Ok(())
    }
}

/// No machine of 64 bits has an address space of 2^48 bytes to give, so the
/// storage for these headers cannot be had, whatever its memory.
#[cfg(target_pointer_width = "64")]
#[test]
fn storage_is_told_from_an_overflow_and_from_damage() {
    let open = |header: [u8; 16], size, boxes| {
        let limits = FileMetadataLimits::default()
            .with_max_bytes(u64::MAX)
            .with_max_boxes(usize::MAX);
        let limits = SourceFileLimits::default().with_boxes(limits);
        let source = Alike {
            header,
            size,
            boxes,
        };
        SourceFileDecoder::open_with_limits(source, limits)
            .err()
            .unwrap()
    };
    let size = 0xffff_fff8_u32;
    let mut header = *b"....jp2h........";
    header[..4].copy_from_slice(&size.to_be_bytes());
    let bytes = u64::from(size) << 16;
    assert_eq!(
        open(header, size.into(), 1 << 16),
        J2kError::AllocationFailed { bytes: Some(bytes) }
    );

    header[..4].copy_from_slice(&1_u32.to_be_bytes());
    header[8..].copy_from_slice(&(1_u64 << 40).to_be_bytes());
    let overflow = open(header, 1 << 40, 1);
    assert!(
        matches!(&overflow, J2kError::InvalidInput { offset: None, message }
            if message.contains("overflowed")),
        "{overflow:?}"
    );

    header[..4].copy_from_slice(&7_u32.to_be_bytes());
    let damage = open(header, 1 << 40, 1);
    assert!(
        matches!(
            damage,
            J2kError::InvalidInput {
                offset: Some(0),
                ..
            }
        ),
        "{damage:?}"
    );
}

#[test]
fn icc_default_rendered_refusal_names_any_icc_profile_option() {
    let profile = icc_profile();
    let any_icc = file(
        3,
        &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&profile)),
        true,
        1,
    );
    let metadata = inspect(&any_icc, &InspectOptions::default()).unwrap();
    assert!(
        matches!(
            &metadata.support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::ColorModel,
                detail,
            } if detail.contains("DecodeOptions::any_icc_profile")
        ),
        "{:?}",
        metadata.support
    );
    let refusal = decode(&any_icc, &DecodeOptions::default()).unwrap_err();
    assert!(
        matches!(
            &refusal,
            J2kError::Unsupported {
                feature: UnsupportedFeature::ColorModel,
                detail,
            } if detail.contains("DecodeOptions::any_icc_profile")
        ),
        "{refusal:?}"
    );
    let rendered = decode(
        &any_icc,
        &DecodeOptions::default().with_any_icc_profile(Some(IccRenderingIntent::Perceptual)),
    )
    .unwrap();
    assert_eq!(rendered.info.width, WIDTH);
    assert_eq!(rendered.info.height, HEIGHT);
}
