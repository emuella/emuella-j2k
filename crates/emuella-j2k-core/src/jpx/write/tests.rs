//! Files that are described, against the same files made by hand, box by box
//! from the clauses that the tests name, with values of their own.

use super::super::layer::tests::{
    Stream, boxed, definitions, formats, plane, registration, samples, signed, space, words,
};
use super::*;
use crate::part2_decode_tests as part2;
use JpxMetadataPlace as Place;
use alloc::vec;

mod refusals;

fn long(fields: &[u32]) -> Vec<u8> {
    let bytes = fields.iter().flat_map(|field| field.to_be_bytes());
    bytes.collect()
}

/// The boxes before the JP2 Header box.
fn start(brands: &[&[u8; 4]], requirements: &[u8]) -> Vec<u8> {
    let mut brand = [&b"jpx "[..], &[0, 0, 0, 1], b"jpx "].concat();
    brands.iter().for_each(|one| brand.extend(*one));
    [
        boxed(b"jP  ", &[13, 10, 0x87, 10]),
        boxed(b"ftyp", &brand),
        boxed(b"rreq", requirements),
    ]
    .concat()
}

fn grey(size: (u32, u32), samples: &[i64]) -> Stream {
    Stream::new(size, &[plane(8, samples)])
}

fn source(stream: &Stream) -> JpxCodestreamSource<'_> {
    JpxCodestreamSource::new(&stream.bytes[..])
}

fn color(space: u32) -> JpxColorSpecification<'static> {
    JpxColorSpecification::enumerated(space)
}

/// A file whose layers are the codestreams, in grey.
fn greys<'a>(streams: impl IntoIterator<Item = &'a Stream>) -> JpxContents<'a> {
    JpxContents::new(streams.into_iter().map(source).collect(), color(17))
}

/// The header of a layer of whole codestreams, all at one place.
fn registered(numbers: &[u16]) -> JpxLayerHeader<'static> {
    let ones = numbers.iter();
    let ones = ones.map(|&one| JpxRegisteredCodestream::new(one, (1, 1), (0, 0)));
    let mut header = JpxLayerHeader::default();
    header.registration = Some(JpxRegistration::new((1, 1), ones.collect()));
    header
}

fn read(file: &[u8]) -> JpxFile<'_> {
    read_jpx(file, &JpxLimits::default()).unwrap()
}

/// Write `contents`, as `expected` is.
#[track_caller]
fn writes(contents: &JpxContents<'_>, expected: &[Vec<u8>]) -> Vec<u8> {
    let file = write_jpx(contents).unwrap();
    let expected = expected.concat();
    let differs = file
        .iter()
        .zip(&expected)
        .position(|(one, other)| one != other);
    assert_eq!((file.len(), differs), (expected.len(), None));
    file
}

/// The profile of [`part2::icc_profile`] with the tags that every profile has
/// (ICC.1, 8.2) and that decoding does not need.
fn icc_profile() -> Vec<u8> {
    let plain = part2::icc_profile();
    let count = u32::from_be_bytes(plain[128..132].try_into().unwrap());
    let (table, elements) = plain[132..].split_at(12 * count as usize);
    let entry = |tag: &[u8], offset: u32, length: u32| {
        [tag, &offset.to_be_bytes(), &length.to_be_bytes()].concat()
    };
    let mut profile = plain[..128].to_vec();
    profile.extend((count + 3).to_be_bytes());
    for one in table.chunks(12) {
        let field = |at: usize| u32::from_be_bytes(one[at..at + 4].try_into().unwrap());
        profile.extend(entry(&one[..4], field(4) + 36, field(8)));
    }
    let end = plain.len() as u32 + 36;
    for (tag, offset, length) in [(b"desc", 0, 12), (b"cprt", 12, 12), (b"wtpt", 24, 20)] {
        profile.extend(entry(tag, end + offset, length));
    }
    profile.extend(elements);
    profile.extend(b"desc\0\0\0\0\0\0\0\0text\0\0\0\0\0\0\0\0XYZ \0\0\0\0");
    profile.extend(&plain[68..80]);
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    profile
}

fn metadata<'a>(place: Place, kind: &[u8; 4], contents: &'a [u8]) -> JpxMetadataBox<'a> {
    JpxMetadataBox::new(place, *kind, JpxMetadata::Contents(contents.into()))
}

/// One region that the codestream has a coded one for: a rectangle of one
/// sample, two across and one down (M.11.16, pages 217 and 218).
const REGION: [u8; 20] = [1, 1, 0, 9, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1];

fn label(place: Place, text: &str) -> JpxMetadataBox<'_> {
    JpxMetadataBox::new(place, *b"lbl ", JpxMetadata::Label(text.into()))
}

/// Every byte of a file with one codestream: the signature, the File Type box
/// (M.8, page 175), the Reader Requirements box (M.11.1, pages 182 to 185) and
/// the JP2 Header box (M.11.5, pages 187 to 189).
#[test]
fn a_codestream_alone_has_the_least_that_a_file_can() {
    let stream = grey((3, 1), &[5, 6, 7]);
    // Rsiz is 0, a codestream without restriction: feature 5, which displaying
    // and understanding the file both need.
    assert_eq!(stream.bytes[6..8], [0, 0]);
    #[rustfmt::skip]
    let expected = [
        0, 0, 0, 12, b'j', b'P', b' ', b' ', 0x0d, 0x0a, 0x87, 0x0a,
        0, 0, 0, 20, b'f', b't', b'y', b'p', b'j', b'p', b'x', b' ', 0, 0, 0, 1,
        b'j', b'p', b'x', b' ',
        0, 0, 0, 18, b'r', b'r', b'e', b'q', 1, 0x80, 0x80, 0, 1, 0, 5, 0x80, 0, 0,
        0, 0, 0, 45, b'j', b'p', b'2', b'h',
        0, 0, 0, 22, b'i', b'h', b'd', b'r', 0, 0, 0, 1, 0, 0, 0, 3, 0, 1, 7, 7, 0, 0,
        0, 0, 0, 15, b'c', b'o', b'l', b'r', 1, 0, 1, 0, 0, 0, 17,
    ];
    let contents = greys([&stream]);
    let file = writes(
        &contents,
        &[expected.to_vec(), boxed(b"jp2c", &stream.bytes)],
    );
    let image = decode_jpx_layer(&read(&file), 0, &DecodeOptions::default()).unwrap();
    assert_eq!(samples(&image), [[5, 6, 7]]);

    let mut output = vec![9; file.len() + 1];
    assert_eq!(write_jpx_into(&contents, &mut output), Ok(file.len()));
    assert_eq!((&output[..file.len()], output[file.len()]), (&file[..], 9));
    let mut short = vec![9; file.len() - 1];
    let error = J2kError::BufferTooSmall {
        required: file.len(),
        provided: file.len() - 1,
    };
    assert_eq!(write_jpx_into(&contents, &mut short), Err(error));
    assert!(short.iter().all(|byte| *byte == 9));

    // Profile 0 is what every reader of JP2 files has, and Profile 1 is feature
    // 4 (Part 1, Table A.10).
    let mut stream = stream;
    for (rsiz, requirements) in [
        (1, &[1, 0, 0, 0, 0, 0, 0][..]),
        (2, &[1, 0x80, 0x80, 0, 1, 0, 4, 0x80, 0, 0]),
    ] {
        stream.bytes[7] = rsiz;
        let file = [
            start(&[], requirements),
            boxed(b"jp2h", &[&stream.image[..], &space(17)].concat()),
            boxed(b"jp2c", &stream.bytes),
        ];
        writes(&greys([&stream]), &file);
    }
}

/// One layer of two codestreams, with every box that describes a codestream or
/// a layer (M.11.5 to M.11.7, pages 187 to 207).
#[test]
fn a_layer_has_every_box_that_describes_it() {
    let indexes = grey((2, 2), &[0, 1, 1, 0]);
    let mask = Stream::new((4, 4), &[plane(4, &[9; 16])]);
    let formats_of_palette = vec![
        JpxSampleFormat::new(8, false),
        JpxSampleFormat::new(12, true),
        JpxSampleFormat::new(8, false),
    ];
    let mut contents = JpxContents::new(vec![source(&indexes), source(&mask)], color(16));
    contents.codestream_headers = vec![JpxCodestreamHeader::default(); 2];
    contents.codestream_headers[0].palette = Some(JpxPalette::new(
        2,
        formats_of_palette,
        &[1, 0x0f, 0xfe, 3, 4, 0, 5, 6][..],
    ));
    contents.codestream_headers[0].component_mapping = Some(
        (0..3)
            .map(|column| JpxChannelSource::Palette {
                component: 0,
                column,
            })
            .collect(),
    );
    let grid = |vertical| container::GridResolution {
        vertical_numerator: vertical,
        vertical_denominator: 1,
        horizontal_numerator: 30,
        horizontal_denominator: 1,
        vertical_exponent: 0,
        horizontal_exponent: 1,
    };
    let profile = icc_profile();
    let mut layer = JpxLayerHeader::default();
    layer.color_specifications = Some(vec![
        color(21).with_precedence(-3),
        JpxColorSpecification::new(JpxColorMethod::AnyIcc(profile.clone().into()))
            .with_approximation(2),
    ]);
    layer.opacity = Some(JpxOpacity::LastChannel);
    layer.registration = Some(JpxRegistration::new(
        (2, 2),
        vec![
            JpxRegisteredCodestream::new(0, (2, 2), (0, 0)),
            JpxRegisteredCodestream::new(1, (1, 1), (0, 1)),
        ],
    ));
    layer.resolution = Some(container::ResolutionBox {
        capture: Some(grid(300)),
        default_display: Some(grid(301)),
    });
    layer.pixel_formats = Some(vec![
        JpxPixelFormat::new(0, JpxChannelFormat::Integer),
        JpxPixelFormat::new(1, JpxChannelFormat::FixedPoint { fraction_bits: 11 }),
        JpxPixelFormat::new(2, JpxChannelFormat::Integer),
        JpxPixelFormat::new(3, JpxChannelFormat::Integer),
    ]);
    contents.layer_headers = vec![layer];
    contents.metadata = vec![
        metadata(Place::CodestreamHeader(0), b"roid", &REGION),
        label(Place::CodestreamHeader(0), "indexes"),
        metadata(Place::LayerHeader(0), b"xml ", b"<a/>"),
        label(Place::LayerHeader(0), "colours"),
    ];

    // Each of the features 5, 9, 21, 32, 34, 44, 61, 62 and 80 is a
    // subexpression, and the tenth is of the two colourspaces, either of which
    // is enough to display the layer: two bytes a mask. Neither 34, that there
    // is a region of interest, nor 44 or 61 alone is for display.
    let requirements = [
        &[2, 0xff, 0x80, 0b1111_0001, 0b1100_0000][..],
        &words(&[9]),
        &words(&[5, 0x8000, 9, 0x4000, 21, 0x2000, 32, 0x1000, 34, 0x0800]),
        &words(&[44, 0x0440, 61, 0x0240, 62, 0x0100, 80, 0x0080]),
        &words(&[0]),
    ]
    .concat();
    let mapping = [0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2];
    let palette = [&[0, 2, 3, 7, 0x8b, 7][..], &[1, 0x0f, 0xfe, 3, 4, 0, 5, 6]].concat();
    let specification = |method: &[u8]| boxed(b"colr", method);
    let resolutions = [
        boxed(b"resc", &[&words(&[300, 1, 30, 1])[..], &[0, 1]].concat()),
        boxed(b"resd", &[&words(&[301, 1, 30, 1])[..], &[0, 1]].concat()),
    ];
    let expected = [
        start(&[], &requirements),
        boxed(b"jp2h", &[&indexes.image[..], &space(16)].concat()),
        boxed(
            b"jpch",
            &[
                boxed(b"lbl ", b"indexes"),
                boxed(b"pclr", &palette),
                boxed(b"cmap", &mapping),
                boxed(b"roid", &REGION),
            ]
            .concat(),
        ),
        boxed(b"jpch", &mask.image),
        boxed(
            b"jplh",
            &[
                boxed(b"lbl ", b"colours"),
                boxed(
                    b"cgrp",
                    &[
                        specification(&[1, 0xfd, 1, 0, 0, 0, 21]),
                        specification(&[&[3, 0, 2][..], &profile].concat()),
                    ]
                    .concat(),
                ),
                boxed(b"opct", &[0]),
                registration((2, 2), &[(0, [2, 2, 0, 0]), (1, [1, 1, 0, 1])]),
                boxed(b"res ", &resolutions.concat()),
                formats(&[[0, 0], [1, 0x300b], [2, 0], [3, 0]]),
                boxed(b"xml ", b"<a/>"),
            ]
            .concat(),
        ),
        boxed(b"jp2c", &indexes.bytes),
        boxed(b"jp2c", &mask.bytes),
    ];
    let file = writes(&contents, &expected);
    assert_eq!(read(&file).layer_headers, contents.layer_headers);
}

/// Each method of M.11.7.2 (pages 193 to 199), and what each needs (Table M.14,
/// pages 183 to 185).
#[test]
fn a_colour_is_of_any_method() {
    let stream = Stream::new((1, 1), &[plane(8, &[1]), plane(8, &[2]), plane(8, &[3])]);
    let profile = icc_profile();
    let file = |requirements: &[u8], colors: &[Vec<u8>]| {
        [
            start(&[], requirements),
            boxed(b"jp2h", &[&stream.image[..], &colors.concat()].concat()),
            boxed(b"jp2c", &stream.bytes),
        ]
    };
    let contents = |colors: Vec<JpxColorMethod<'static>>| {
        let mut contents = JpxContents::new(vec![source(&stream)], color(16));
        contents.default_layer_header.color_specifications =
            Some(colors.into_iter().map(JpxColorSpecification::new).collect());
        contents
    };
    let mut codestream_only = vec![1, 0x80, 0x80, 0, 1, 0, 5, 0x80, 0, 0];

    // Table M.14 has no feature for a restricted profile, which JP2 has too.
    let one = JpxColorMethod::RestrictedIcc(profile.clone().into());
    let two = boxed(b"colr", &[&[2, 0, 1][..], &profile].concat());
    writes(
        &contents(vec![one]),
        &file(&codestream_only, &[two.clone()]),
    );

    // Feature 44.
    let one = JpxColorMethod::AnyIcc(profile.clone().into());
    let three = boxed(b"colr", &[&[3, 0, 1][..], &profile].concat());
    let requirements = [1, 0xc0, 0xc0, 0, 2, 0, 5, 0x80, 0, 44, 0x40, 0, 0];
    writes(
        &contents(vec![one.clone()]),
        &file(&requirements, &[three.clone()]),
    );

    // Nor has it one for code points of Rec. ITU-T H.273, which are written as
    // they are.
    let points = JpxColorMethod::Parameterized {
        primaries: 9,
        transfer: 0x1234,
        matrix: 14,
        full_range: true,
    };
    let five = boxed(b"colr", &[5, 0, 1, 0, 9, 0x12, 0x34, 0, 14, 0x80]);
    writes(
        &contents(vec![points.clone()]),
        &file(&codestream_only, &[five.clone()]),
    );

    // Lab with its parameters is feature 57, and one of it and 44 is enough.
    // Every reader of JP2 files reads a restricted profile, and then neither is
    // needed.
    let parameters = long(&[100, 0, 255, 128, 255, 96, 0x4435_3000]);
    let lab = JpxColorMethod::Enumerated {
        space: 14,
        parameters: parameters.clone().into(),
    };
    let one_of_two = [boxed(
        b"colr",
        &[&[1, 0, 1, 0, 0, 0, 14][..], &parameters].concat(),
    )];
    let both = [one_of_two[0].clone(), three.clone()];
    #[rustfmt::skip]
    let requirements = [
        1, 0b1110_0000, 0b1001_0000, 0, 3,
        0, 5, 0b1000_0000, 0, 44, 0b0101_0000, 0, 57, 0b0011_0000, 0, 0,
    ];
    writes(
        &contents(vec![lab.clone(), one.clone()]),
        &file(&requirements, &both),
    );
    let mut with_restricted = requirements;
    with_restricted[2] = 0b1000_0000;
    (with_restricted[10], with_restricted[13]) = (0b0100_0000, 0b0010_0000);
    let all = [&both[..], &[two]].concat();
    let restricted = JpxColorMethod::RestrictedIcc(profile.into());
    writes(
        &contents(vec![lab, one, restricted]),
        &file(&with_restricted, &all),
    );

    // A vendor has a feature of its own, which is for display when nothing else
    // describes the colour (M.11.7.3.3, page 198).
    let vendor = JpxColorMethod::Vendor {
        id: [7; 16],
        parameters: vec![1, 2].into(),
    };
    let four = boxed(b"colr", &[&[4, 0, 1][..], &[7; 16], &[1, 2]].concat());
    let mut contents = contents(vec![vendor]);
    contents.vendor_features = vec![JpxVendorFeature::new([8; 16], true)];
    codestream_only[1..3].copy_from_slice(&[0xc0, 0xc0]);
    codestream_only.pop();
    codestream_only.extend([&[1][..], &[8; 16], &[0x40]].concat());
    writes(&contents, &file(&codestream_only, &[four]));
}

/// Channels that are defined, and values outside of the picture that a chroma
/// key has (M.11.7.5 and M.11.7.6, pages 202 to 204).
#[test]
fn channels_have_their_meaning_and_a_colour_can_be_transparent() {
    let stream = Stream::new((2, 1), &[plane(8, &[30, 40]), signed(12, &[-1, 7])]);
    let mut contents = greys([&stream]);
    let header = &mut contents.default_layer_header;
    header.channel_definitions = Some(vec![
        JpxChannelDefinition::new(0, 0, 1),
        JpxChannelDefinition::new(1, u16::MAX, u16::MAX),
    ]);
    let plain = [1, 0x80, 0x80, 0, 1, 0, 5, 0x80, 0, 0];
    let definition = definitions(&[[0, 0, 1], [1, 0xffff, 0xffff]]);
    let file = [
        start(&[], &plain),
        boxed(
            b"jp2h",
            &[&stream.image[..], &space(17), &definition].concat(),
        ),
        boxed(b"jp2c", &stream.bytes),
    ];
    writes(&contents, &file);

    // The one layer header, which is needed as a JP2 Header box has no opacity.
    contents.default_layer_header.channel_definitions = None;
    contents.default_layer_header.color_specifications = Some(vec![color(4)]);
    let three = Stream::new((1, 1), &[plane(8, &[1]), plane(12, &[2]), plane(8, &[3])]);
    contents.codestreams = vec![source(&three)];
    let mut layer = JpxLayerHeader::default();
    layer.opacity = Some(JpxOpacity::ChromaKey {
        channels: 3,
        values: vec![1, 0, 2, 3].into(),
    });
    contents.layer_headers = vec![layer];
    #[rustfmt::skip]
    let requirements = [
        1, 0xe0, 0xe0, 0, 3, 0, 5, 0x80, 0, 11, 0x40, 0, 51, 0x20, 0, 0,
    ];
    let file = [
        start(&[], &requirements),
        boxed(b"jp2h", &[&three.image[..], &space(4)].concat()),
        boxed(b"jplh", &boxed(b"opct", &[2, 3, 1, 0, 2, 3])),
        boxed(b"jp2c", &three.bytes),
    ];
    writes(&contents, &file);
}

fn asoc<'a>(place: Place) -> JpxMetadataBox<'a> {
    JpxMetadataBox::new(place, *b"asoc", JpxMetadata::Association)
}

fn numbers<'a>(place: Place, list: &[JpxEntity]) -> JpxMetadataBox<'a> {
    JpxMetadataBox::new(place, *b"nlst", JpxMetadata::NumberList(list.to_vec()))
}

/// The seven codestreams of [`presented`].
fn seven() -> Vec<Stream> {
    (1..=7).map(|value| grey((1, 1), &[10 * value])).collect()
}

/// A composition with two layers, a first extension that repeats two threads
/// twice, and a second one that goes on without end (M.11.10, pages 208 to 212,
/// and M.11.21, pages 222 to 225), with metadata in every box that can have
/// some.
fn presented(streams: &[Stream]) -> JpxContents<'_> {
    let mut contents = greys(streams);
    contents.default_layer_header.resolution = None;
    contents.layer_headers = vec![JpxLayerHeader::default(); 2];
    let shown = |x, life| {
        JpxInstruction::default()
            .with_offset((x, 0))
            .with_life(Some(life))
    };
    let set = |instructions: &[JpxInstruction]| JpxInstructionSet::new(instructions).unwrap();
    contents.composition = Some(
        JpxComposition::new(
            3,
            1,
            vec![set(&[
                JpxInstruction::default().with_offset((0, 0)),
                shown(1, 40),
            ])],
        )
        .with_repeats(Some(0)),
    );
    let header = JpxCodestreamHeader::default;
    let layer = JpxLayerHeader::default;
    let first = JpxLayerExtension::new(
        2,
        vec![header(); 2],
        vec![
            (vec![layer()], vec![set(&[shown(2, 5)]).with_repeats(None)]),
            (
                vec![layer()],
                vec![
                    set(&[shown(0, 6).with_persist(false)]),
                    set(&[shown(2, 7)]).with_tick(2),
                ],
            ),
        ],
    )
    .with_timing(100, Some(2));
    let mut second = JpxLayerExtension::new(
        1,
        vec![header()],
        vec![(vec![layer()], vec![set(&[shown(1, 9)])])],
    )
    .with_timing(200, None);
    second.layer_headers[0].color_specifications = Some(vec![color(17).with_precedence(1)]);
    contents.extensions = vec![first, second];

    let extended = Place::LayerExtension(0);
    let of_codestream = Place::ExtensionCodestreamHeader {
        extension: 0,
        header: 1,
    };
    let of_layer = Place::ExtensionLayerHeader {
        extension: 0,
        header: 0,
    };
    contents.metadata = vec![
        asoc(Place::File),
        numbers(
            Place::File,
            &[
                JpxEntity::RenderedResult,
                JpxEntity::Codestream(6),
                JpxEntity::Layer(4),
            ],
        )
        .with_parent(0),
        JpxMetadataBox::new(Place::File, *b"grp ", JpxMetadata::Group).with_parent(0),
        metadata(Place::File, b"xml ", b"<b/>").with_parent(2),
        label(Place::File, "in a group").with_parent(2),
        JpxMetadataBox::new(
            Place::File,
            *b"bfil",
            JpxMetadata::Identified {
                id: [3; 16],
                data: vec![1].into(),
            },
        ),
        JpxMetadataBox::new(
            Place::Jp2Header,
            *b"uuid",
            JpxMetadata::Identified {
                id: [4; 16],
                data: vec![].into(),
            },
        ),
        label(Place::CodestreamHeader(1), "c1"),
        label(Place::LayerHeader(0), "l0"),
        asoc(extended),
        numbers(extended, &[JpxEntity::Codestream(3), JpxEntity::Layer(2)]).with_parent(9),
        label(extended, "again").with_parent(9),
        metadata(of_codestream, b"xml ", b"<c/>"),
        label(of_layer, "a thread"),
    ];
    contents.stated_features = vec![67, 38];
    contents
}

#[test]
fn layers_are_composed_and_extended_with_metadata_everywhere() {
    let streams = seven();
    let contents = presented(&streams);
    let label = |text: &[u8]| boxed(b"lbl ", text);
    let layer = |inside: &[u8]| boxed(b"jplh", inside);
    let codestream = |inside: &[u8]| boxed(b"jpch", inside);
    // Ityp, REPT and TICK, and then XO, YO, PERSIST with LIFE, and NEXT-USE.
    let inst = |repeats: u16, tick: u32, instructions: &[u32]| {
        boxed(
            b"inst",
            &[
                &words(&[9, repeats])[..],
                &long(&[tick]),
                &long(instructions),
            ]
            .concat(),
        )
    };
    const PERSIST: u32 = 1 << 31;
    // Seven features and all codestreams of feature 5: 2, 5, 17, 25, 30 for the
    // picture, 38 and 67 for what the metadata are. The first picture is drawn
    // by a layer that covers a third of it: 26.
    #[rustfmt::skip]
    let requirements = [
        1, 0xff, 0xfc, 0, 8,
        0, 2, 0x80, 0, 5, 0x40, 0, 17, 0x20, 0, 25, 0x10, 0, 26, 0x08, 0, 30, 0x04,
        0, 38, 0x02, 0, 67, 0x01, 0, 0,
    ];
    let numbered = |numbers: &[u32]| boxed(b"nlst", &long(numbers));
    let mut expected = vec![
        start(&[], &requirements),
        boxed(
            b"jp2h",
            &[&streams[0].image[..], &space(17), &boxed(b"uuid", &[4; 16])].concat(),
        ),
        codestream(&[]),
        codestream(&label(b"c1")),
        layer(&label(b"l0")),
        layer(&[]),
        boxed(
            b"comp",
            &[
                boxed(b"copt", &[&long(&[1, 3])[..], &[0]].concat()),
                inst(0, 1, &[0, 0, PERSIST, 0, 1, 0, PERSIST | 40, 0]),
            ]
            .concat(),
        ),
        boxed(
            b"jclx",
            &[
                // Repetitions, codestreams, layers, threads, pictures, start.
                boxed(b"jlxi", &long(&[2, 2, 2, 2, 2, 100])),
                codestream(&[]),
                codestream(&boxed(b"xml ", b"<c/>")),
                layer(&label(b"a thread")),
                inst(0xffff, 1, &[2, 0, PERSIST | 5, 0]),
                layer(&[]),
                // Nothing says where the layer is when it is at the start of
                // the picture.
                boxed(b"inst", &[&words(&[8, 0])[..], &long(&[1, 6, 0])].concat()),
                inst(0, 2, &[2, 0, PERSIST | 7, 0]),
                boxed(
                    b"asoc",
                    &[numbered(&[0x0100_0003, 0x0200_0002]), label(b"again")].concat(),
                ),
            ]
            .concat(),
        ),
        boxed(
            b"jclx",
            &[
                boxed(b"jlxi", &long(&[1, 1, 1, 1, 0, 200])),
                codestream(&[]),
                layer(&boxed(b"cgrp", &boxed(b"colr", &[1, 1, 1, 0, 0, 0, 17]))),
                inst(0, 1, &[1, 0, PERSIST | 9, 0]),
            ]
            .concat(),
        ),
        boxed(
            b"asoc",
            &[
                numbered(&[0, 0x0100_0006, 0x0200_0004]),
                boxed(
                    b"grp ",
                    &[boxed(b"xml ", b"<b/>"), label(b"in a group")].concat(),
                ),
            ]
            .concat(),
        ),
        boxed(b"bfil", &[&[3; 16][..], &[1]].concat()),
    ];
    expected.extend(streams.iter().map(|one| boxed(b"jp2c", &one.bytes)));
    let file = writes(&contents, &expected);

    let read = read(&file);
    let mut back = contents.clone();
    back.metadata = read.metadata.clone();
    assert_eq!(write_jpx(&back).as_ref(), Ok(&file));
    let pictures = |thread| {
        compose_jpx_thread(
            &read,
            thread,
            &DecodeOptions::default(),
            &JpxFrameLimits::default(),
        )
        .unwrap()
        .map(|picture| {
            let picture = picture.unwrap();
            let start = picture.start;
            (start, samples(&picture.image).swap_remove(0))
        })
        .collect::<Vec<_>>()
    };
    // The two layers of the Composition box, and then on them those of one
    // group of each extension.
    assert_eq!(pictures(0), [(Some(0), vec![10, 20, 0])]);
    assert_eq!(
        pictures(1),
        [
            (Some(0), vec![10, 20, 0]),
            (Some(100), vec![10, 20, 30]),
            (Some(105), vec![10, 20, 50]),
            (Some(200), vec![10, 70, 0]),
        ]
    );
    assert_eq!(
        pictures(2)[1..3],
        [(Some(100), vec![40, 20, 0]), (Some(106), vec![10, 20, 60]),]
    );
}

/// M.11.3 (pages 186 and 187), M.11.23 and M.11.24 (pages 225 to 227).
#[test]
fn codestreams_are_in_pieces_and_in_groups() {
    let alike = grey((2, 1), &[1, 2]);
    let split = grey((3, 1), &[7, 8, 9]);
    let length = split.bytes.len() as u32;
    let item = |stream| JpxCodestreamItem::Codestream(source(stream));
    let mut contents = greys([&alike, &split]);
    contents.codestreams[1].pieces = vec![10, length - 10];
    let mut last = source(&split);
    last.pieces = vec![length];
    let pair = || JpxCodestreamItem::Group(JpxCodestreamGroup::new(vec![item(&alike); 2]));
    contents.codestream_groups = vec![
        JpxCodestreamGroup::new(vec![item(&alike), item(&alike), item(&split)]),
        JpxCodestreamGroup::new(vec![pair(), pair(), JpxCodestreamItem::Codestream(last)]),
    ];
    contents.piece_order = vec![(9, 0), (1, 1), (1, 0)];
    // Two layers, as only codestreams at the top level can be layers here.
    contents.layer_headers = vec![registered(&[0]), registered(&[1])];

    let whole = |stream: &Stream| boxed(b"jp2c", &stream.bytes);
    let table = |pieces: &[(u64, u32)]| {
        let mut list = words(&[pieces.len() as u16]);
        for (offset, length) in pieces {
            list.extend(offset.to_be_bytes());
            list.extend(long(&[*length]));
            list.extend(words(&[0]));
        }
        boxed(b"ftbl", &boxed(b"flst", &list))
    };
    let info = |count, lengths| boxed(b"j2ci", &long(&[count, lengths]));
    let one = whole(&alike).len() as u32;
    // Of two such boxes, each with its header of 24 bytes.
    let two = 24 + 2 * one;
    let two_alike = [info(2, one), whole(&alike), whole(&alike)].concat();
    let build = |at: u64| {
        let (first, second) = (at + u64::from(length), at + 2 * u64::from(length) - 10);
        let header = [&alike.image[..], &space(17)].concat();
        // Features 2, 5, 13 and 14: the last codestream has its pieces in
        // order, and no layer is of it. The second one does not.
        #[rustfmt::skip]
        let requirements = [
            1, 0xf0, 0xd0, 0, 4,
            0, 2, 0x80, 0, 5, 0x40, 0, 13, 0x20, 0, 14, 0x10, 0, 0,
        ];
        let own = |stream: &Stream, differs: bool| {
            boxed(b"jpch", if differs { &stream.image } else { &[] })
        };
        let mut file = vec![start(&[], &requirements), boxed(b"jp2h", &header)];
        let differs = [0, 1, 0, 0, 1, 0, 0, 0, 0, 1].map(|one| one == 1);
        file.extend(differs.map(|differs| own(&split, differs)));
        file.extend([0, 1].map(|codestream| {
            let registration = [0, 1, 0, 1, 0, codestream, 1, 1, 0, 0];
            boxed(b"jplh", &boxed(b"creg", &registration))
        }));
        file.extend([
            whole(&alike),
            table(&[(second, 10), (first, length - 10)]),
            boxed(
                b"j2cx",
                &[info(3, one), whole(&alike), whole(&alike), whole(&split)].concat(),
            ),
            boxed(
                b"j2cx",
                &[
                    // Two codestreams a box, the first power of two.
                    info(5, 1 << 26 | two),
                    boxed(b"j2cx", &two_alike),
                    boxed(b"j2cx", &two_alike),
                    table(&[(at, length)]),
                ]
                .concat(),
            ),
        ]);
        file
    };
    let at = build(0).concat().len() as u64 + 8;
    let mut expected = build(at);
    let (head, tail) = split.bytes.split_at(10);
    expected.push(boxed(b"mdat", &[&split.bytes[..], tail, head].concat()));
    let file = writes(&contents, &expected);
    let read = read(&file);
    assert_eq!(
        (read.codestreams.len(), read.top_level_codestreams),
        (10, 2)
    );
    for (index, one) in boxes::all_codestreams(&contents)
        .unwrap()
        .iter()
        .enumerate()
    {
        assert_eq!(read_jpx_codestream(&read, index).unwrap(), one.bytes);
    }

    // Without an order the pieces are in theirs: feature 13.
    contents.piece_order.clear();
    let file = write_jpx(&contents).unwrap();
    let listed = self::read(&file).requirements.standard;
    let listed: Vec<_> = listed.iter().map(|one| one.feature).collect();
    assert_eq!(listed, [2, 5, 13]);
}

/// M.9.2 (pages 175 to 177).
#[test]
fn a_file_can_claim_the_baseline() {
    let stream = grey((1, 1), &[3]);
    let plain = [1, 0x80, 0x80, 0, 1, 0, 5, 0x80, 0, 0];
    let mut contents = greys([&stream]);
    contents.baseline = true;
    let header = boxed(b"jp2h", &[&stream.image[..], &space(17)].concat());
    let codestream = boxed(b"jp2c", &stream.bytes);
    let file = [start(&[b"jpxb"], &plain), header, codestream];
    writes(&contents, &file);

    // One of high-throughput code-blocks alone has a brand of its own, and is
    // feature 86.
    let options = GeneralEncodeOptions::default().with_block_coder(
        GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    );
    let stream = Stream::coded((1, 1), &[plane(8, &[3])], |image| image, &options);
    contents.codestreams = vec![source(&stream)];
    let ht = [1, 0x80, 0x80, 0, 1, 0, 86, 0x80, 0, 0];
    let file = [
        start(&[b"jhxb"], &ht),
        boxed(b"jp2h", &[&stream.image[..], &space(17)].concat()),
        boxed(b"jp2c", &stream.bytes),
    ];
    writes(&contents, &file);

    // A nonlinear point transformation is within it, as feature 72.
    let (bytes, planes) = part2::point_stream(false);
    let mut contents = JpxContents::new(vec![JpxCodestreamSource::new(bytes)], color(16));
    contents.baseline = true;
    let file = write_jpx(&contents).unwrap();
    let read = read(&file);
    let listed = read.requirements.standard.iter().map(|one| one.feature);
    assert_eq!(listed.collect::<Vec<_>>(), [72]);
    assert_eq!(read.compatible_brands[1], *b"jpxb");
    let codestream = read_jpx_codestream(&read, 0).unwrap();
    let decoded = decode(&codestream, &part2::components()).unwrap();
    assert_eq!(part2::planes(&decoded), planes);
}
