//! Palettes, component mapping, channel definitions, resolutions and files
//! without a colour. The expected boxes are worked by hand from ISO/IEC
//! 15444-1 I.5.3.4 to I.5.3.7 and ISO/IEC 15444-15 D.2 and D.6.

use super::*;
use emuella_j2k::{
    FileChannelAssociation as Association, FileChannelDefinition as Definition,
    FileChannelKind as Kind, FileChannelSource as Source, FilePalette, GeneralEncodeLayers,
    GridResolution, IccRenderingIntent, InspectOptions, ResolutionInfo, encode_general_with,
    inspect,
};

const RELATIVE: IccRenderingIntent = IccRenderingIntent::MediaRelativeColorimetric;

/// An image header box of `components` unsigned components of 8 bits.
fn ihdr(width: u8, height: u8, components: u8, unknown: u8) -> Vec<u8> {
    boxed(
        b"ihdr",
        &[
            0, 0, 0, height, 0, 0, 0, width, 0, components, 7, 7, unknown, 0,
        ],
    )
}

/// A colour specification box of an enumerated colour space.
fn colr(space: u8) -> Vec<u8> {
    boxed(b"colr", &[1, 0, 0, 0, 0, 0, space])
}

fn jp2(color: FileColor<'_>) -> FileWriteOptions<'_> {
    FileWriteOptions::new(FileFormat::Jp2, color)
}

fn jph(color: FileColor<'_>) -> FileWriteOptions<'_> {
    FileWriteOptions::new(FileFormat::Jph, color)
}

fn format(bits_per_sample: u8, signed: bool) -> SampleFormat {
    SampleFormat {
        bits_per_sample,
        signed,
        byte_order: None,
    }
}

const fn column(column: u8) -> Source {
    Source::Palette {
        component: 0,
        column,
    }
}

/// The samples of a palette, an opacity channel beside it and every optional
/// box, each byte of the header written out.
#[test]
fn every_box_of_a_header_is_in_its_place() {
    let mut picture = Picture::new(3, 1, &[2, 8]);
    picture.channels[0].samples = vec![2, 0, 1];
    picture.channels[1].samples = vec![0, 90, 255];
    let columns = [
        format(5, false),
        format(12, false),
        format(8, false),
        format(11, true),
    ];
    let values = [
        31, 4095, 1, -1, //
        0, 256, 128, -1024, //
        7, 10, 255, 1023,
    ];
    let mapping = [
        column(2),
        column(0),
        column(1),
        Source::Component(1),
        column(3),
    ];
    let channels = [
        Definition::color(0, 3),
        Definition::color(1, 1),
        Definition::color(2, 2),
        Definition::opacity(3),
        Definition::new(4, Kind::Unspecified, Association::None),
    ];
    let options = jp2(FileColor::Srgb)
        .with_palette(FilePalette::new(&columns, &values, &mapping))
        .with_channels(&channels)
        .with_resolution(ResolutionInfo::new(
            Some(GridResolution::new((3, 2, -1), (500, 7, 4))),
            Some(GridResolution::new((65_535, 1, 127), (1, 65_535, -128))),
        ));
    let header: &[&[u8]] = &[
        // Two components of unlike depth, so BPC is 255 and bpcc has them.
        &[0, 0, 0, 22],
        b"ihdr",
        &[0, 0, 0, 1, 0, 0, 0, 3, 0, 2, 255, 7, 0, 0],
        &[0, 0, 0, 10],
        b"bpcc",
        &[1, 7],
        &[0, 0, 0, 15],
        b"colr",
        &[1, 0, 0, 0, 0, 0, 16],
        // NE 3, NPC 4 and four depths, then three entries of 1, 2, 1 and 2
        // bytes. Eleven bits of -1 are 0x7ff, and of -1024 are 0x400.
        &[0, 0, 0, 33],
        b"pclr",
        &[0, 3, 4, 4, 11, 7, 0x8a],
        &[31, 0x0f, 0xff, 1, 0x07, 0xff],
        &[0, 0x01, 0x00, 128, 0x04, 0x00],
        &[7, 0x00, 0x0a, 255, 0x03, 0xff],
        // CMP, MTYP and PCOL of five channels.
        &[0, 0, 0, 28],
        b"cmap",
        &[0, 0, 1, 2, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 0, 0, 0, 0, 1, 3],
        // N, then Cn, Typ and Asoc of each.
        &[0, 0, 0, 40],
        b"cdef",
        &[0, 5],
        &[0, 0, 0, 0, 0, 3],
        &[0, 1, 0, 0, 0, 1],
        &[0, 2, 0, 0, 0, 2],
        &[0, 3, 0, 1, 0, 0],
        &[0, 4, 255, 255, 255, 255],
        // The numerators and denominators, vertical first, then the
        // exponents.
        &[0, 0, 0, 44],
        b"res ",
        &[0, 0, 0, 18],
        b"resc",
        &[0, 3, 0, 2, 1, 0xf4, 0, 7, 0xff, 4],
        &[0, 0, 0, 18],
        b"resd",
        &[255, 255, 0, 1, 0, 1, 255, 255, 127, 0x80],
    ];
    let file = writes(&picture, &classic(), &options, JP2_START, &header.concat());

    // The samples 2, 0 and 1 choose the third, first and second entries.
    // Green has two bytes a sample, the low one first.
    let expected = vec![
        vec![7, 31, 0],
        vec![10, 0, 0xff, 0x0f, 0x00, 0x01],
        vec![255, 1, 128],
        vec![0, 90, 255],
    ];
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgba, expected.clone())
    );

    // The same boxes serve a JPH file.
    let mut options = options;
    options.format = FileFormat::Jph;
    let file = writes(
        &picture,
        &high_throughput(),
        &options,
        JPH_START,
        &header.concat(),
    );
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgba, expected)
    );
}

#[test]
fn opacity_follows_the_colours_or_has_been_multiplied_into_them() {
    let grey = Picture::new(5, 3, &[8, 8]);
    let [luma, alpha] = [0, 1].map(|index| grey.channels[index].samples.clone());
    let planes = vec![luma.clone(), luma.clone(), luma, alpha];
    for (kind, code, model) in [
        (Kind::Opacity, 1, ColorModel::Rgba),
        (Kind::PremultipliedOpacity, 2, ColorModel::RgbaPremultiplied),
    ] {
        for (association, of) in [
            (Association::Image, 0),
            // The one colour of a greyscale image.
            (Association::Color(1), 1),
        ] {
            let channels = [
                Definition::color(0, 1),
                Definition::new(1, kind, association),
            ];
            let cdef = boxed(b"cdef", &[0, 2, 0, 0, 0, 0, 0, 1, 0, 1, 0, code, 0, of]);
            let header = [ihdr(5, 3, 2, 0), colr(17), cdef].concat();
            let options = jp2(FileColor::Grayscale).with_channels(&channels);
            let file = writes(&grey, &classic(), &options, JP2_START, &header);
            assert_eq!(
                rendered(&file, &DecodeOptions::default()),
                (model, planes.clone())
            );
            let options = jph(FileColor::Grayscale).with_channels(&channels);
            if association == Association::Image {
                let file = writes(&grey, &high_throughput(), &options, JPH_START, &header);
                assert_eq!(
                    rendered(&file, &DecodeOptions::default()),
                    (model, planes.clone())
                );
            } else {
                refuses(
                    &grey,
                    &high_throughput(),
                    &options,
                    ("channels", "at most one definition of opacity"),
                );
            }
        }
    }

    // A profile's colours take opacity too, and a component transform leaves
    // the fourth component alone.
    let rgb_profile = profile(b"mntr", b"RGB ", &rgb_tags());
    let mut picture = Picture::new(2, 1, &[8; 4]);
    for channel in &mut picture.channels {
        channel.samples = vec![0, 255];
    }
    let channels = [
        Definition::color(0, 1),
        Definition::color(1, 2),
        Definition::color(2, 3),
        Definition::opacity(3),
    ];
    let options = jp2(FileColor::RestrictedIccProfile(&rgb_profile)).with_channels(&channels);
    let transformed = classic().with_component_transform(true);
    let file = picture.file(&transformed, &options).unwrap();
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgba, picture.samples())
    );
}

/// Quality layers are the codestream's and channels are the header's, so that
/// a file takes both.
#[test]
fn a_file_of_defined_channels_holds_quality_layers() {
    let picture = Picture::new(16, 16, &[8, 8]);
    let channels = [Definition::color(0, 1), Definition::opacity(1)];
    let file = jp2(FileColor::Grayscale).with_channels(&channels);
    let components = picture.components();
    let image = GeneralEncodeImage::new(picture.width, picture.height, &components);
    let markers =
        GeneralEncodeMarkers::default().with_quality_layers(GeneralEncodeLayers::Passes(&[4, 255]));
    let control = GeneralEncodeControl::default();
    let encoded = encode_general_file(&image, &classic(), &markers, &control, &file).unwrap();
    let codestream = encode_general_with(&image, &classic(), &markers, &control).unwrap();
    assert_eq!(encoded, wrap_codestream(&codestream, &file).unwrap());

    // SGcod starts with the progression order and two bytes of layers, after
    // the marker, Lcod and Scod.
    let cod = codestream
        .windows(2)
        .position(|marker| marker == [0xff, 0x52])
        .unwrap();
    assert_eq!(codestream[cod + 6..cod + 8], [0, 2]);
    let [luma, alpha] = [0, 1].map(|index| picture.channels[index].samples.clone());
    assert_eq!(
        rendered(&encoded, &DecodeOptions::default()),
        (
            ColorModel::Rgba,
            vec![luma.clone(), luma.clone(), luma, alpha]
        )
    );
}

/// Four inks with opacity, of which the last colour comes first.
#[test]
fn a_profile_of_four_inks_has_four_colours() {
    let tables = [common_tags(), vec![(b"A2B0", element(b"mft2", &[0; 40]))]].concat();
    let mut inks = profile(b"prtr", b"CMYK", &tables);
    inks[20..24].copy_from_slice(b"Lab ");
    let picture = Picture::new(5, 3, &[8; 5]);
    let mut channels = [
        Definition::color(0, 4),
        Definition::color(1, 1),
        Definition::color(2, 2),
        Definition::color(3, 3),
        Definition::opacity(4),
    ];
    let header = [
        ihdr(5, 3, 5, 0),
        boxed(b"colr", &[&[3, 0, 0], &inks[..]].concat()),
        boxed(
            b"cdef",
            &[
                0, 5, 0, 0, 0, 0, 0, 4, 0, 1, 0, 0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 3, 0, 0, 0, 3, 0, 4,
                0, 1, 0, 0,
            ],
        ),
    ];
    writes(
        &picture,
        &high_throughput(),
        &jph(FileColor::AnyIccProfile(&inks)).with_channels(&channels),
        JPH_START,
        &header.concat(),
    );
    channels[3] = Definition::color(3, 5);
    refuses(
        &picture,
        &high_throughput(),
        &jph(FileColor::AnyIccProfile(&inks)).with_channels(&channels),
        ("channels", "count from 1"),
    );
}

/// The profile that the writer embeds is the one that the reader takes the black
/// point from.
#[test]
fn an_embedded_profile_is_compensated_for_its_black_point() {
    // A curve of two entries, 1/15 and 1, gives a device value d the luminance
    // (1 + 14 d) / 15, and so black 1/15: below that of L* 50, at which ISO
    // 18619:2015 limits it. Scaling black to 0 and leaving white (4.2.6 and
    // 4.2.7) gives d itself.
    let curve = element(b"curv", &[0, 0, 0, 2, 0x11, 0x11, 0xff, 0xff]);
    let tags = [common_tags(), vec![(b"kTRC", curve)]].concat();
    let profile = profile(b"scnr", b"GRAY", &tags);
    let mut picture = Picture::new(3, 1, &[8, 8]);
    picture.channels[0].samples = vec![0, 51, 255];
    let alpha = picture.channels[1].samples.clone();
    let channels = [Definition::color(0, 1), Definition::opacity(1)];
    // The sRGB curve 1.055 v^(1 / 2.4) - 0.055 of 1/15, 19/75 and 1 is 0.2864,
    // 0.5404 and 1, and of 1/5 is 0.4845.
    let plain = vec![73, 138, 255];
    let compensated = vec![0, 124, 255];
    let asked = DecodeOptions::default().with_any_icc_profile(Some(RELATIVE));
    let asked_for_black = asked.clone().with_icc_black_point_compensation(true);
    let render = |file: &[u8], options, grey: &Vec<u8>| {
        assert_eq!(
            rendered(file, options),
            (
                ColorModel::Rgba,
                vec![grey.clone(), grey.clone(), grey.clone(), alpha.clone()]
            )
        );
    };
    let options = jph(FileColor::AnyIccProfile(&profile)).with_channels(&channels);
    let file = picture.file(&high_throughput(), &options).unwrap();
    render(&file, &asked, &plain);
    render(&file, &asked_for_black, &compensated);

    // Part 1 states how a restricted profile renders, so there the request
    // changes nothing.
    let options = jp2(FileColor::RestrictedIccProfile(&profile)).with_channels(&channels);
    let file = picture.file(&classic(), &options).unwrap();
    render(&file, &asked_for_black, &plain);
}

#[test]
fn channels_may_be_in_any_order_and_serve_several_colours() {
    let picture = Picture::new(5, 3, &[8, 8, 8]);
    let channels = [
        Definition::color(0, 2),
        Definition::color(1, 3),
        Definition::color(2, 1),
    ];
    let cdef = boxed(
        b"cdef",
        &[0, 3, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 3, 0, 2, 0, 0, 0, 1],
    );
    let file = writes(
        &picture,
        &classic(),
        &jp2(FileColor::Srgb).with_channels(&channels),
        JP2_START,
        &[ihdr(5, 3, 3, 0), colr(16), cdef].concat(),
    );
    let samples = picture.samples();
    let expected = vec![samples[2].clone(), samples[0].clone(), samples[1].clone()];
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgb, expected)
    );

    // One component for all three colours.
    let picture = Picture::new(5, 3, &[8]);
    let channels = [1, 2, 3].map(|color| Definition::color(0, color));
    let file = picture
        .file(&classic(), &jp2(FileColor::Srgb).with_channels(&channels))
        .unwrap();
    let luma = picture.channels[0].samples.clone();
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgb, vec![luma.clone(), luma.clone(), luma])
    );
}

/// Without definitions, the mapped channels are the colours in their order.
#[test]
fn a_palette_alone_gives_the_colours() {
    let mut picture = Picture::new(4, 1, &[1]);
    picture.channels[0].samples = vec![0, 1, 1, 0];
    let columns = [SampleFormat::U8; 3];
    let values = [10, 20, 30, 200, 100, 0];
    let mapping = [0, 1, 2].map(column);
    let options = jp2(FileColor::Srgb).with_palette(FilePalette::new(&columns, &values, &mapping));
    let mut header = ihdr(4, 1, 1, 0);
    header[18] = 0;
    header.extend(colr(16));
    header.extend(boxed(b"pclr", &[0, 2, 3, 7, 7, 7, 10, 20, 30, 200, 100, 0]));
    header.extend(boxed(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2]));
    let file = writes(&picture, &classic(), &options, JP2_START, &header);
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (
            ColorModel::Rgb,
            vec![
                vec![10, 200, 200, 10],
                vec![20, 100, 100, 20],
                vec![30, 0, 0, 30]
            ]
        )
    );

    // A signed component may index a palette, but may not make opacity.
    let mut signed = Picture::new(4, 1, &[2]);
    signed.channels[0].signed = true;
    signed.channels[0].samples = vec![0, 1, 1, 0];
    signed.file(&classic(), &options).unwrap();
    let mapping = [0, 1].map(column);
    let channels = [Definition::color(0, 1), Definition::opacity(1)];
    let options = jp2(FileColor::Grayscale)
        .with_palette(FilePalette::new(&columns, &values, &mapping))
        .with_channels(&channels);
    picture.file(&classic(), &options).unwrap();
    refuses(
        &signed,
        &classic(),
        &options,
        ("channels", "unsigned component"),
    );
}

/// The greatest and least values of 38 bits, in five bytes each.
#[test]
fn palette_columns_reach_38_bits() {
    let picture = Picture::new(2, 1, &[1]);
    let columns = [format(38, true), format(38, false), format(1, true)];
    let values = [-(1 << 37), (1 << 38) - 1, -1, (1 << 37) - 1, 0, 0];
    let mapping = [Source::Component(0), column(0), column(1), column(2)];
    let channels = [
        Definition::color(0, 1),
        Definition::new(1, Kind::Unspecified, Association::None),
        Definition::new(2, Kind::Unspecified, Association::None),
        Definition::new(3, Kind::Unspecified, Association::Image),
    ];
    let options = jp2(FileColor::Grayscale)
        .with_palette(FilePalette::new(&columns, &values, &mapping))
        .with_channels(&channels);
    let file = picture.file(&classic(), &options).unwrap();
    let pclr = boxed(
        b"pclr",
        &[
            0, 2, 3, 0xa5, 0x25, 0x80, //
            0x20, 0, 0, 0, 0, 0x3f, 255, 255, 255, 255, 1, //
            0x1f, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0,
        ],
    );
    assert!(file.windows(pclr.len()).any(|bytes| bytes == pclr));
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Grayscale, picture.samples())
    );
}

#[test]
fn resolutions_are_read_back_as_given() {
    let picture = Picture::new(5, 3, &[8]);
    let capture = GridResolution::new((30_000, 254, 2), (15_000, 254, 2));
    let display = GridResolution::new((1, 9, -3), (2, 1, 5));
    let resc = boxed(b"resc", &[0x75, 0x30, 0, 254, 0x3a, 0x98, 0, 254, 2, 2]);
    let resd = boxed(b"resd", &[0, 1, 0, 9, 0, 2, 0, 1, 0xfd, 5]);
    for (resolution, contents) in [
        (ResolutionInfo::new(Some(capture), None), resc.clone()),
        (ResolutionInfo::new(None, Some(display)), resd.clone()),
        (
            ResolutionInfo::new(Some(capture), Some(display)),
            [resc, resd].concat(),
        ),
    ] {
        let file = writes(
            &picture,
            &classic(),
            &jp2(FileColor::Grayscale).with_resolution(resolution),
            JP2_START,
            &[ihdr(5, 3, 1, 0), colr(17), boxed(b"res ", &contents)].concat(),
        );
        let container = inspect(&file, &InspectOptions::default())
            .unwrap()
            .container
            .unwrap();
        assert_eq!(container.resolution, Some(resolution));
    }

    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Grayscale).with_resolution(ResolutionInfo::new(None, None)),
        ("resolution", "or both"),
    );
    for zero in [
        GridResolution::new((0, 1, 0), (1, 1, 0)),
        GridResolution::new((1, 0, 0), (1, 1, 0)),
        GridResolution::new((1, 1, 0), (0, 1, 0)),
        GridResolution::new((1, 1, 0), (1, 0, 0)),
    ] {
        for resolution in [
            ResolutionInfo::new(Some(zero), None),
            ResolutionInfo::new(Some(capture), Some(zero)),
        ] {
            refuses(
                &picture,
                &classic(),
                &jp2(FileColor::Grayscale).with_resolution(resolution),
                ("resolution", "zero"),
            );
        }
    }
}

/// `UnkC` 1 and no colour specification box (ISO/IEC 15444-15 D.2).
#[test]
fn a_jph_file_may_leave_its_colour_unspecified() {
    let picture = Picture::new(5, 3, &[8, 8]);
    let options = jph(FileColor::Unspecified);
    writes(
        &picture,
        &high_throughput(),
        &options,
        JPH_START,
        &ihdr(5, 3, 2, 1),
    );

    // Opacity, an application's colour and an unspecified channel, of which
    // the second is signed.
    let mut picture = Picture::new(5, 3, &[8, 8, 8]);
    picture.channels[1].signed = true;
    picture.fill(1);
    let channels = [
        Definition::opacity(0),
        Definition::new(1, Kind::ApplicationDefined, Association::Color(700)),
        Definition::new(2, Kind::Unspecified, Association::None),
    ];
    let mut header = ihdr(5, 3, 3, 1);
    header[18] = 255;
    header.extend(boxed(b"bpcc", &[7, 0x87, 7]));
    header.extend(boxed(
        b"cdef",
        &[
            0, 3, 0, 0, 0, 1, 0, 0, 0, 1, 0, 3, 2, 0xbc, 0, 2, 255, 255, 255, 255,
        ],
    ));
    writes(
        &picture,
        &high_throughput(),
        &options.with_channels(&channels),
        JPH_START,
        &header,
    );

    let picture = Picture::new(5, 3, &[8, 8, 8]);
    refuses(
        &picture,
        &high_throughput(),
        &options.with_channels(&[1, 2, 3].map(|color| Definition::color(color - 1, color))),
        ("channels", "does not have"),
    );
    refuses(
        &picture,
        &high_throughput().with_component_transform(true),
        &options,
        ("color", "component transform"),
    );
    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Unspecified),
        ("color", "must have a colour specification"),
    );
}

/// Several channels of one colour, and colours that an application defines,
/// are for JPH files (ISO/IEC 15444-15 D.6.2 and D.6.3).
#[test]
fn a_jph_file_may_repeat_colours() {
    let picture = Picture::new(5, 3, &[8; 5]);
    let channels = [
        Definition::color(0, 1),
        Definition::color(1, 2),
        Definition::color(2, 3),
        Definition::color(3, 2),
        Definition::new(4, Kind::ApplicationDefined, Association::Image),
    ];
    for channels in [&channels[..], &channels[..4]] {
        let picture = Picture::new(5, 3, &[8; 5][..channels.len()]);
        let count = channels.len() as u8;
        // N, then Cn, Typ and Asoc of each: two channels are green, and the
        // last of five is of type 3 with association 0.
        let mut cdef = vec![0, count];
        for entry in [[0, 0, 1], [1, 0, 2], [2, 0, 3], [3, 0, 2], [4, 3, 0]] {
            cdef.extend(entry.into_iter().flat_map(u16::to_be_bytes));
        }
        cdef.truncate(2 + 6 * channels.len());
        // Reads the components back too, which is what the reader does with
        // such a file: it has no one green to render.
        let file = writes(
            &picture,
            &high_throughput().with_component_transform(true),
            &jph(FileColor::Srgb).with_channels(channels),
            JPH_START,
            &[ihdr(5, 3, count, 0), colr(16), boxed(b"cdef", &cdef)].concat(),
        );
        assert!(inspect(&file, &InspectOptions::default()).is_ok());
        assert!(matches!(
            decode(&file, &DecodeOptions::default()),
            Err(J2kError::Unsupported { .. })
        ));
    }
    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Srgb).with_channels(&channels),
        ("channels", "same type and association"),
    );
    let channels = [
        Definition::color(0, 1),
        Definition::color(1, 2),
        Definition::color(2, 3),
        Definition::new(3, Kind::Unspecified, Association::None),
        Definition::new(4, Kind::ApplicationDefined, Association::Image),
    ];
    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Srgb).with_channels(&channels),
        ("channels", "application-defined"),
    );
}

#[test]
fn channel_definitions_that_say_too_little_or_too_much_are_refused() {
    let four = Picture::new(5, 3, &[8; 4]);
    let rgb = [1, 2, 3].map(|color| Definition::color(color - 1, color));
    let opacity = |channel, association| Definition::new(channel, Kind::Opacity, association);
    let premultiplied =
        |channel, association| Definition::new(channel, Kind::PremultipliedOpacity, association);
    let none = |channel| Definition::new(channel, Kind::Unspecified, Association::None);
    let cases: &[(&[Definition], &str)] = &[
        (&[Definition::opacity(3)], "every channel"),
        (&[none(0), none(1), none(2), none(3)], "every colour"),
        (&[rgb[0], rgb[1], none(2), none(3)], "every colour"),
        (&[none(3), none(4)], "does not have"),
        (&[none(3), Definition::color(3, 4)], "count from 1"),
        (&[Definition::color(0, 0)], "count from 1"),
        (&[Definition::color(0, 65_535)], "count from 1"),
        (&[opacity(3, Association::Color(4))], "count from 1"),
        (
            &[Definition::new(0, Kind::Color, Association::Image)],
            "associated with that colour",
        ),
        (
            &[Definition::new(0, Kind::Color, Association::None)],
            "associated with that colour",
        ),
        (&[none(3), none(3)], "repeated"),
        (&[rgb[0], Definition::color(1, 1)], "same type"),
        (
            &[opacity(2, Association::None), opacity(3, Association::None)],
            "same type",
        ),
        (
            &[
                opacity(2, Association::Image),
                opacity(3, Association::Image),
            ],
            "one opacity channel",
        ),
        (
            &[
                opacity(3, Association::Color(1)),
                premultiplied(3, Association::Color(1)),
            ],
            "one opacity channel",
        ),
        (
            &[
                opacity(3, Association::Color(2)),
                premultiplied(3, Association::Image),
            ],
            "one opacity channel",
        ),
        (
            &[
                opacity(3, Association::Image),
                opacity(2, Association::Color(2)),
            ],
            "one opacity channel",
        ),
    ];
    for &(channels, name) in cases {
        refuses(
            &four,
            &classic(),
            &jp2(FileColor::Srgb).with_channels(channels),
            ("channels", name),
        );
    }

    // Colours in their order need no box, and so may not have one, whatever
    // else is said that adds nothing.
    let three = Picture::new(5, 3, &[8; 3]);
    for channels in [
        &rgb[..],
        &[rgb[2], rgb[0], rgb[1]],
        &[rgb[0], none(0), rgb[1], rgb[2]],
    ] {
        refuses(
            &three,
            &classic(),
            &jp2(FileColor::Srgb).with_channels(channels),
            ("channels", "may not have channel definitions"),
        );
    }

    // A signed channel may not be a colour or opacity, but may be anything
    // else.
    let mut signed = Picture::new(5, 3, &[8; 4]);
    signed.channels[3].signed = true;
    signed.fill(3);
    let with = |last| [rgb[0], rgb[1], rgb[2], last];
    signed
        .file(
            &classic(),
            &jp2(FileColor::Srgb).with_channels(&with(none(3))),
        )
        .unwrap();
    refuses(
        &signed,
        &classic(),
        &jp2(FileColor::Srgb).with_channels(&with(Definition::opacity(3))),
        ("channels", "unsigned"),
    );
    refuses(
        &signed,
        &classic(),
        &jp2(FileColor::Srgb).with_channels(&[rgb[0], rgb[1], none(2), Definition::color(3, 3)]),
        ("color", "unsigned"),
    );
}

/// The file that the writer makes of `picture` without a component transform,
/// around the codestream that has one. The reader takes it, and reads the same.
#[track_caller]
fn the_reader_takes_the_transform(picture: &Picture, options: &FileWriteOptions<'_>) {
    let plain = picture.file(&classic(), options).unwrap();
    let codestream = picture.codestream(&classic());
    let transformed = picture.codestream(&classic().with_component_transform(true));
    assert_ne!(transformed, codestream);
    let header = plain
        .strip_suffix(&boxed(b"jp2c", &codestream)[..])
        .unwrap();
    let file = [header, &boxed(b"jp2c", &transformed)].concat();
    inspect(&file, &InspectOptions::default()).unwrap();
    let components = DecodeOptions::default().with_mode(DecodeMode::Components);
    assert_eq!(rendered(&file, &components).1, picture.samples());
    let options = DecodeOptions::default();
    assert_eq!(rendered(&file, &options), rendered(&plain, &options));
}

/// The component transform is of components 0, 1 and 2, which must be red,
/// green and blue (ISO/IEC 15444-1 I.5.3.6). The writer holds to that, and the
/// reader undoes the transform whatever the channels are.
#[test]
fn a_component_transform_fixes_the_first_three_channels() {
    let transformed = classic().with_component_transform(true);
    let picture = Picture::new(5, 3, &[8; 4]);
    let bgra = [
        Definition::color(0, 3),
        Definition::color(1, 2),
        Definition::color(2, 1),
        Definition::opacity(3),
    ];
    let options = jp2(FileColor::Srgb).with_channels(&bgra);
    picture.file(&classic(), &options).unwrap();
    refuses(
        &picture,
        &transformed,
        &options,
        ("channels", "channels 0, 1 and 2"),
    );
    the_reader_takes_the_transform(&picture, &options);

    let picture = Picture::new(5, 3, &[8; 3]);
    let columns = [SampleFormat::U8];
    let values: Vec<i64> = (0..256).rev().collect();
    let in_place = [0, 1, 2].map(Source::Component);
    let swapped = [1, 0, 2].map(Source::Component);
    let through = [
        in_place[0],
        in_place[1],
        Source::Palette {
            component: 2,
            column: 0,
        },
    ];
    for (mapping, allowed) in [(&in_place, true), (&swapped, false), (&through, false)] {
        let palette = FilePalette::new(&columns, &values, mapping);
        let options = jp2(FileColor::Srgb).with_palette(palette);
        picture.file(&classic(), &options).unwrap();
        if allowed {
            picture.file(&transformed, &options).unwrap();
        } else {
            refuses(
                &picture,
                &transformed,
                &options,
                ("palette", "components 0, 1 and 2"),
            );
            the_reader_takes_the_transform(&picture, &options);
        }
    }
}

#[test]
fn a_palette_that_its_box_cannot_hold_is_refused() {
    let picture = Picture::new(5, 3, &[8]);
    let u8s = [SampleFormat::U8; 256];
    let zeros = vec![0; 1025];
    let one = [column(0)];
    // As many entries, columns and channels as there may be.
    let largest = vec![column(254); 65_536];
    let most_columns = vec![0; 255];
    for palette in [
        FilePalette::new(&u8s[..1], &zeros[..1024], &one),
        FilePalette::new(&u8s[..255], &most_columns, &[column(254)]),
    ] {
        picture
            .file(&classic(), &jp2(FileColor::Grayscale).with_palette(palette))
            .unwrap();
    }
    let options = jph(FileColor::Unspecified);
    let palette = FilePalette::new(&u8s[..255], &most_columns, &largest);
    let file = picture
        .file(&high_throughput(), &options.with_palette(palette))
        .unwrap();
    inspect(&file, &InspectOptions::default()).unwrap();
    // One definition too many for its count.
    let definitions: Vec<_> = (0..=u16::MAX)
        .map(|channel| Definition::new(channel, Kind::Unspecified, Association::None))
        .collect();
    refuses(
        &picture,
        &high_throughput(),
        &options.with_palette(palette).with_channels(&definitions),
        ("channels", "65535"),
    );

    let too_many = vec![column(0); 65_537];
    type Case<'a> = (&'a [SampleFormat], &'a [i64], &'a [Source], &'a str);
    let cases: &[Case<'_>] = &[
        (&[], &zeros[..1], &one, "columns"),
        (&u8s, &zeros[..256], &one, "columns"),
        (&[format(0, false)], &zeros[..1], &one, "bits"),
        (&[format(39, false)], &zeros[..1], &one, "bits"),
        (&u8s[..1], &[], &one, "entries"),
        (&u8s[..1], &zeros, &one, "entries"),
        (&u8s[..2], &zeros[..3], &one, "entries"),
        (&u8s[..1], &[256], &one, "fit"),
        (&u8s[..1], &[-1], &one, "fit"),
        (&[format(8, true)], &[128], &one, "fit"),
        (&[format(8, true)], &[-129], &one, "fit"),
        (&[format(38, false)], &[1 << 38], &one, "fit"),
        (&[format(38, true)], &[i64::MIN], &one, "fit"),
        (&u8s[..1], &zeros[..1], &[], "65536 channels"),
        (&u8s[..1], &zeros[..1], &too_many, "65536 channels"),
        (&u8s[..1], &zeros[..1], &[column(1)], "column"),
        (&u8s[..1], &zeros[..1], &[Source::Component(1)], "component"),
        (
            &u8s[..1],
            &zeros[..1],
            &[Source::Palette {
                component: 1,
                column: 0,
            }],
            "component",
        ),
    ];
    for &(columns, values, mapping, name) in cases {
        let palette = FilePalette::new(columns, values, mapping);
        refuses(
            &picture,
            &classic(),
            &jp2(FileColor::Grayscale).with_palette(palette),
            ("palette", name),
        );
    }

    // The mapping makes the channels that the colour counts.
    let two = [column(0), Source::Component(0)];
    let palette = FilePalette::new(&u8s[..1], &zeros[..1], &two);
    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Grayscale).with_palette(palette),
        ("channels", "channel definition"),
    );
    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Srgb).with_palette(palette),
        ("color", "more channels"),
    );
    let signed = [format(8, true)];
    refuses(
        &picture,
        &classic(),
        &jp2(FileColor::Grayscale).with_palette(FilePalette::new(&signed, &zeros[..1], &one)),
        ("color", "unsigned"),
    );
}

/// Definitions, each with the `Cn`, `Typ` and `Asoc` that code it.
type Coded = (Definition, [u16; 3]);

fn coded(
    channels: &[u16],
    kinds: &[(Kind, u16)],
    associations: &[(Association, u16)],
) -> Vec<Coded> {
    let mut definitions = Vec::new();
    for &channel in channels {
        for &(kind, typ) in kinds {
            for &(association, asoc) in associations {
                definitions.push((
                    Definition::new(channel, kind, association),
                    [channel, typ, asoc],
                ));
            }
        }
    }
    definitions
}

/// Every choice of up to three of `definitions` after those of `always`, in
/// one order since no rule is of their order. The writer and the reader derive
/// their rules from the same clauses in separate code, and agree on each file
/// but where docs/file-writing.md says that the writer is stricter. Returns
/// how many the writer takes.
fn compare_with_the_reader(
    options: FileWriteOptions<'_>,
    components: u8,
    always: &[Coded],
    definitions: &[Coded],
) -> usize {
    let (start, encoding) = match options.format {
        FileFormat::Jph => (JPH_START, high_throughput()),
        _ => (JP2_START, classic()),
    };
    let (colours, unknown, colr) = match options.color {
        FileColor::Srgb => (3, 0, colr(16)),
        FileColor::Grayscale => (1, 0, colr(17)),
        _ => (0, 1, Vec::new()),
    };
    let header = [ihdr(1, 1, components, unknown), colr].concat();
    let codestream = Picture::new(1, 1, &vec![8; usize::from(components)]).codestream(&encoding);

    let count = definitions.len();
    let mut lists = vec![vec![]];
    for first in 0..count {
        lists.push(vec![first]);
        for second in first..count {
            lists.push(vec![first, second]);
            lists.extend((second..count).map(|third| vec![first, second, third]));
        }
    }
    let mut taken = 0;
    for list in &lists {
        let list: Vec<Coded> = always
            .iter()
            .copied()
            .chain(list.iter().map(|&index| definitions[index]))
            .collect();
        if list.is_empty() {
            continue;
        }
        let channels: Vec<_> = list.iter().map(|each| each.0).collect();
        let mut cdef = (list.len() as u16).to_be_bytes().to_vec();
        cdef.extend(
            list.iter()
                .flat_map(|each| each.1)
                .flat_map(u16::to_be_bytes),
        );
        let header = [&header[..], &boxed(b"cdef", &cdef)].concat();
        let file = [
            start,
            &boxed(b"jp2h", &header),
            &boxed(b"jp2c", &codestream),
        ]
        .concat();
        let read = inspect(&file, &InspectOptions::default()).is_ok();
        match wrap_codestream(&codestream, &options.with_channels(&channels)) {
            Ok(written) => {
                assert_eq!(written, file, "{channels:?}");
                assert!(read, "{channels:?}");
                taken += 1;
            }
            Err(error) => {
                let repeated = (1..channels.len()).any(|at| channels[..at].contains(&channels[at]));
                let absent_colour = channels.iter().any(|definition| {
                    definition.kind == Kind::Unspecified
                        && matches!(definition.association, Association::Color(colour) if colour > colours)
                });
                assert!(
                    !read || repeated || absent_colour,
                    "{channels:?}: {error:?}"
                );
            }
        }
    }
    taken
}

#[test]
fn the_reader_takes_the_definitions_that_the_writer_does() {
    let definitions = coded(
        &[0, 1],
        &[
            (Kind::Color, 0),
            (Kind::Opacity, 1),
            (Kind::PremultipliedOpacity, 2),
            (Kind::ApplicationDefined, 3),
            (Kind::Unspecified, 65_535),
        ],
        &[
            (Association::Image, 0),
            (Association::Color(1), 1),
            (Association::None, 65_535),
        ],
    );
    for options in [
        jp2(FileColor::Grayscale),
        jph(FileColor::Grayscale),
        jph(FileColor::Unspecified),
    ] {
        assert!(compare_with_the_reader(options, 2, &[], &definitions) > 0);
    }
}

/// Three colours in their order, and every choice of up to three definitions
/// of the two channels after them, with opacity of the whole image and of each
/// colour.
#[test]
fn the_reader_takes_the_opacity_of_three_colours_that_the_writer_does() {
    let colours = [1, 2, 3].map(|colour| {
        (
            Definition::color(colour - 1, colour),
            [colour - 1, 0, colour],
        )
    });
    let associations = [
        (Association::Image, 0),
        (Association::Color(1), 1),
        (Association::Color(2), 2),
        (Association::Color(3), 3),
        (Association::Color(4), 4),
        (Association::None, 65_535),
    ];
    let mut definitions = coded(
        &[3, 4],
        &[(Kind::Opacity, 1), (Kind::PremultipliedOpacity, 2)],
        &associations,
    );
    definitions.extend(coded(
        &[4],
        &[(Kind::Unspecified, 65_535)],
        &associations[4..],
    ));
    // Worked by hand from the two rules of a JP2 file. A colour has opacity of
    // one channel and kind, and opacity of the image is that of each colour.
    // Two channels may not share a kind and an association, but for the pair
    // 65535, 65535. Channel 4 may have that pair, which is U below.
    //
    // Two definitions, one a channel: U and any of the 2 x 5 for channel 3
    // make 10. Two opacities make 24 of two colours, 32 where one is of
    // neither and 2, by kind, where both are: 58.
    // Three with U: two of channel 3 make 35, which is the 45 pairs of 10 less
    // 4 of two kinds for one thing and 6 of two kinds for the image and a
    // colour, and one of each channel makes 58.
    // Three opacities, two of them of one channel. Those two are of nothing in
    // both kinds, and then 8 for the other channel; of nothing and the image,
    // 4 x 1; of nothing and a colour, 12 x 5; of the image and a colour, 6 x 2;
    // or of two colours, 12 x 4. That is 132, for either channel.
    let taken = compare_with_the_reader(jp2(FileColor::Srgb), 5, &colours, &definitions);
    assert_eq!(taken, 10 + 58 + 35 + 58 + 2 * 132);
    // A JPH file has one definition of opacity, and it is of the whole image:
    // of either kind for channel 3, and then U.
    let taken = compare_with_the_reader(jph(FileColor::Srgb), 5, &colours, &definitions);
    assert_eq!(taken, 2);
}

/// The writer takes opacity to need an unsigned index as well as an unsigned
/// column, and the reader only the column.
#[test]
fn opacity_from_a_signed_index_is_refused() {
    let mut picture = Picture::new(2, 1, &[8, 2]);
    picture.channels[1].signed = true;
    picture.channels[1].samples = vec![0, 1];
    let columns = [format(8, false)];
    let mapping = [
        Source::Component(0),
        Source::Palette {
            component: 1,
            column: 0,
        },
    ];
    let channels = [Definition::color(0, 1), Definition::opacity(1)];
    let options = jp2(FileColor::Grayscale)
        .with_palette(FilePalette::new(&columns, &[9, 200], &mapping))
        .with_channels(&channels);
    refuses(&picture, &classic(), &options, ("channels", "unsigned"));

    let mut ihdr = ihdr(2, 1, 2, 0);
    ihdr[18] = 255;
    let header = [
        ihdr,
        boxed(b"bpcc", &[7, 0x81]),
        colr(17),
        boxed(b"pclr", &[0, 2, 1, 7, 9, 200]),
        boxed(b"cmap", &[0, 0, 0, 0, 0, 1, 1, 0]),
        boxed(b"cdef", &[0, 2, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0]),
    ]
    .concat();
    let file = [
        JP2_START,
        &boxed(b"jp2h", &header),
        &boxed(b"jp2c", &picture.codestream(&classic())),
    ]
    .concat();
    assert!(inspect(&file, &InspectOptions::default()).is_ok());
}
