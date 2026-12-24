//! Files compared with bytes that are worked by hand from the boxes of Part 3
//! and Part 12, and with what the reader finds in them. Every time, duration
//! and offset is this project's own.

use super::super::tests::{
    HALF_CHROMA, ONE_GRID, Picture, bx, components, full, halves, jp2, planes,
    with_each_presentation, words,
};
use super::*;
use alloc::vec;

const ONE: u32 = 0x1_0000;
/// `a`, `b`, `u`, `c`, `d`, `v`, `x`, `y` and `w` of no transformation.
const UNITY: [u32; 9] = [ONE, 0, 0, 0, ONE, 0, 0, 0, 0x4000_0000];
const START: &[u8] = b"\0\0\0\x0cjP  \x0d\x0a\x87\x0a\0\0\0\x14ftypmjp2\0\0\0\0mjp2";
const TOP_FIRST: Mj2FieldCoding = Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst);
const BOTTOM_FIRST: Mj2FieldCoding = Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst);

/// A box with a version and flags before `contents`.
fn versioned(kind: &[u8; 4], version_and_flags: u32, contents: &[&[u8]]) -> Vec<u8> {
    bx(kind, &[&words(&[version_and_flags]), &contents.concat()])
}

fn doubles(values: &[u64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

/// `dinf` with one entry, that the media is in this file.
fn this_file() -> Vec<u8> {
    let url = versioned(b"url ", 1, &[]);
    bx(b"dinf", &[&versioned(b"dref", 0, &[&words(&[1]), &url])])
}

fn handler(kind: &[u8; 4]) -> Vec<u8> {
    versioned(b"hdlr", 0, &[&[0; 4], kind, &[0; 13]])
}

/// An `mjp2` entry, from its size to the end of its boxes.
fn frame_entry(size: [u16; 2], resolutions: [u32; 2], depth: u16, boxes: &[&[u8]]) -> Vec<u8> {
    bx(
        b"mjp2",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 16],
            &halves(&size),
            &words(&resolutions),
            &[0; 4],
            &halves(&[1]),
            b"\x10Motion JPEG 2000",
            &[0; 15],
            &halves(&[depth, 0xffff]),
            &boxes.concat(),
        ],
    )
}

/// The first box of `kind` in `file`, wherever its name is.
fn find<'a>(file: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
    let name = file
        .windows(4)
        .position(|bytes| bytes == kind)
        .unwrap_or_else(|| panic!("no {}", kind.escape_ascii()));
    let length = u32::from_be_bytes(file[name - 4..name].try_into().unwrap());
    &file[name - 4..name - 4 + length as usize]
}

fn grey() -> Mj2VideoOptions<'static> {
    Mj2VideoOptions::new(24_000, FileColor::Grayscale)
}

fn stereo() -> Mj2AudioOptions {
    Mj2AudioOptions::new(Mj2AudioEncoding::TwosComplement, 2, 16, 32_000)
}

fn start<'a>(options: &Mj2WriteOptions) -> (Vec<u8>, Mj2Writer<'a>) {
    let mut file = Vec::new();
    let writer = Mj2Writer::new(&mut file, options).unwrap();
    (file, writer)
}

/// A file of one track of frames, each with a duration of 1001, whether the
/// writer borrows the options or copies them.
fn film(options: &Mj2VideoOptions<'_>, frames: &[Vec<Vec<u8>>]) -> Vec<u8> {
    let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
    writer.add_video_track(options).unwrap();
    film_of(&mut writer, &mut file, frames);
    let (mut same, mut writer): (_, Mj2Writer<'static>) = start(&Mj2WriteOptions::new(600));
    writer.add_video_track_owned(options).unwrap();
    film_of(&mut writer, &mut same, frames);
    assert!(file == same);
    file
}

fn film_of(writer: &mut Mj2Writer<'_>, file: &mut Vec<u8>, frames: &[Vec<Vec<u8>>]) {
    for frame in frames {
        let codestreams: Vec<&[u8]> = frame.iter().map(Vec::as_slice).collect();
        writer.write_frame(file, 1, &codestreams, 1001).unwrap();
    }
    writer.finish(file).unwrap();
}

fn encode_options() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_decomposition_levels(1)
}

/// The components of `picture`, for `encode_frame`.
fn parts(picture: &Picture) -> Vec<GeneralEncodeComponent<'_>> {
    picture
        .planes
        .iter()
        .map(|(across, down, samples)| {
            let columns = picture.width.div_ceil((*across).into()) as usize;
            GeneralEncodeComponent::new(8, false, samples, columns).with_separation(*across, *down)
        })
        .collect()
}

fn encode_into(
    writer: &mut Mj2Writer<'_>,
    file: &mut Vec<u8>,
    picture: &Picture,
    options: &GeneralEncodeOptions,
) -> Result<()> {
    let components = parts(picture);
    writer.encode_frame(
        file,
        1,
        &GeneralEncodeImage::new(picture.width, picture.height, &components),
        options,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        1001,
    )
}

/// Every byte of a film of three frames and two parts of audio.
#[test]
fn a_film_is_these_boxes() {
    let still = Picture::new(18, 10, &ONE_GRID[..1], 256).encode();
    let other = Picture::new(18, 10, &ONE_GRID[..1], 7).encode();
    let [a, b] = [still.len() as u32, other.len() as u32];
    let sound: Vec<u8> = (0..28).collect();

    let options = Mj2WriteOptions::new(500)
        .with_creation_time(0xd000_0001)
        .with_volume(0x80)
        .with_matrix(Mj2Matrix::new([0x1_8000, 0, 0, -0x1_0000], [0, 0x2_0000]));
    let (mut file, mut writer) = start(&options);
    let video = writer.add_video_track(&grey()).unwrap();
    writer
        .write_frame(&mut file, video, &[&still], 1200)
        .unwrap();
    let audio = writer
        .add_audio_track(
            &stereo()
                .with_balance(-0x40)
                .with_volume(0xc0)
                .with_track(Mj2TrackOptions::new().with_language(*b"cym")),
        )
        .unwrap();
    assert_eq!((video, audio), (1, 2));
    writer.write_audio(&mut file, audio, &sound[..12]).unwrap();
    writer
        .write_frame(&mut file, video, &[&other], 1200)
        .unwrap();
    writer.write_audio(&mut file, audio, &sound[12..]).unwrap();
    writer
        .write_frame(&mut file, video, &[&other], 1700)
        .unwrap();
    // 125 / 500 seconds of nothing, all but the first 600 of 4100 units of
    // media at 24000 to the second, which is 72.9 / 500 seconds, and 31 / 500
    // seconds of the second frame.
    writer
        .set_edits(
            video,
            &[
                Mj2Edit::new(125, Mj2EditContent::Empty),
                Mj2Edit::new(73, Mj2EditContent::Media(600)),
                Mj2Edit::new(31, Mj2EditContent::Dwell(1300)),
            ],
        )
        .unwrap();
    writer.finish(&mut file).unwrap();

    const MADE: [u32; 2] = [0xd000_0001; 2];
    // Each part of the media has a header of 8 bytes for `mdat` before it, and
    // a frame has one of 8 for `jp2c` in it.
    let first = 32 + 8;
    let second = first + (8 + a) + 8;
    let third = second + 12 + 8;
    let fourth = third + (8 + b) + 8;
    let fifth = fourth + 16 + 8;

    let picture = frame_entry(
        [18, 10],
        [72 * ONE; 2],
        0x28,
        &[&bx(
            b"jp2h",
            &[
                &bx(b"ihdr", &[&words(&[10, 18]), &[0, 1, 7, 7, 0, 0]]),
                &bx(b"colr", &[&[1, 0, 0], &words(&[17])]),
            ],
        )],
    );
    // 125 + 73 + 31 units.
    let video = bx(
        b"trak",
        &[
            &versioned(
                b"tkhd",
                7,
                &[
                    &words(&MADE),
                    &words(&[1, 0, 229, 0, 0, 0, 0]),
                    &words(&UNITY),
                    &words(&[18 * ONE, 10 * ONE]),
                ],
            ),
            &bx(
                b"edts",
                &[&full(
                    b"elst",
                    &[3, 125, 0xffff_ffff, ONE, 73, 600, ONE, 31, 1300, 0],
                )],
            ),
            &bx(
                b"mdia",
                &[
                    // "und" is 21, 14 and 4 in five bits each.
                    &versioned(
                        b"mdhd",
                        0,
                        &[
                            &words(&MADE),
                            &words(&[24_000, 4100]),
                            &halves(&[21 << 10 | 14 << 5 | 4, 0]),
                        ],
                    ),
                    &handler(b"vide"),
                    &bx(
                        b"minf",
                        &[
                            &versioned(b"vmhd", 1, &[&[0; 8]]),
                            &this_file(),
                            &bx(
                                b"stbl",
                                &[
                                    &versioned(b"stsd", 0, &[&words(&[1]), &picture]),
                                    &full(b"stts", &[2, 2, 1200, 1, 1700]),
                                    &full(b"stsc", &[1, 1, 1, 1]),
                                    &full(b"stsz", &[0, 3, a + 8, b + 8, b + 8]),
                                    &full(b"stco", &[3, first, third, fifth]),
                                ],
                            ),
                        ],
                    ),
                ],
            ),
        ],
    );
    let entry = bx(
        b"twos",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 8],
            &halves(&[2, 16, 0, 0]),
            &words(&[32_000 << 16]),
        ],
    );
    // Seven samples of 1/32000 second end within the first unit of 1/500.
    let audio = bx(
        b"trak",
        &[
            &versioned(
                b"tkhd",
                7,
                &[
                    &words(&MADE),
                    &words(&[2, 0, 1, 0, 0, 0, 0x00c0_0000]),
                    &words(&UNITY),
                    &[0; 8],
                ],
            ),
            &bx(
                b"mdia",
                &[
                    // "cym" is 3, 25 and 13.
                    &versioned(
                        b"mdhd",
                        0,
                        &[
                            &words(&MADE),
                            &words(&[32_000, 7]),
                            &halves(&[3 << 10 | 25 << 5 | 13, 0]),
                        ],
                    ),
                    &handler(b"soun"),
                    &bx(
                        b"minf",
                        &[
                            &versioned(b"smhd", 0, &[&halves(&[0xffc0, 0])]),
                            &this_file(),
                            &bx(
                                b"stbl",
                                &[
                                    &versioned(b"stsd", 0, &[&words(&[1]), &entry]),
                                    &full(b"stts", &[1, 7, 1]),
                                    &full(b"stsc", &[2, 1, 3, 1, 2, 4, 1]),
                                    &full(b"stsz", &[4, 7]),
                                    &full(b"stco", &[2, second, fourth]),
                                ],
                            ),
                        ],
                    ),
                ],
            ),
        ],
    );
    let movie = versioned(
        b"mvhd",
        0,
        &[
            &words(&MADE),
            &words(&[500, 229, ONE, 0x0080_0000, 0, 0]),
            &words(&[0x1_8000, 0, 0, 0, 0xffff_0000, 0, 0, 0x2_0000, 0x4000_0000]),
            &[0; 24],
            &words(&[3]),
        ],
    );
    let expected = [
        START.to_vec(),
        bx(b"mdat", &[&bx(b"jp2c", &[&still])]),
        bx(b"mdat", &[&sound[..12]]),
        bx(b"mdat", &[&bx(b"jp2c", &[&other])]),
        bx(b"mdat", &[&sound[12..]]),
        bx(b"mdat", &[&bx(b"jp2c", &[&other])]),
        bx(b"moov", &[&movie, &video, &audio]),
    ]
    .concat();
    assert_eq!(file, expected);

    // The reader finds the same times, and the bytes at the offsets.
    let movie = Mj2Movie::read(&file).unwrap();
    let [video, audio] = &movie.tracks[..] else {
        panic!("not two tracks");
    };
    let shown = |time| {
        let shown = video.sample_at(time, 500).unwrap();
        shown.map(|shown| (shown.edit.unwrap(), shown.media_time, shown.sample.index))
    };
    assert_eq!(shown(124), None);
    assert_eq!(shown(125), Some((1, 600, 0)));
    // 48 units of 1/24000 second for each of 1/500: 13 of them reach 1224.
    assert_eq!(shown(137), Some((1, 1176, 0)));
    assert_eq!(shown(138), Some((1, 1224, 1)));
    assert_eq!(shown(163), Some((1, 2424, 2)));
    assert_eq!(shown(198), Some((2, 1300, 1)));
    assert_eq!(shown(228), Some((2, 1300, 1)));
    assert_eq!(shown(229), None);
    let heard: Vec<u8> = audio
        .samples_from(0)
        .unwrap()
        .flat_map(|sample| sample.data.to_vec())
        .collect();
    assert_eq!(heard, sound);
}

/// The boxes and fields that options add to a track of frames.
#[test]
fn what_options_say_is_in_these_boxes() {
    let picture = Picture::new(20, 12, &ONE_GRID, 256);
    let [top, bottom] = [0, 1].map(|first| picture.field(first).encode());
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 3),
        FileChannelDefinition::new(
            3,
            FileChannelKind::PremultipliedOpacity,
            FileChannelAssociation::Image,
        ),
    ];
    let options = Mj2VideoOptions::new(24_000, FileColor::Srgb)
        .with_channels(&channels)
        .with_resolution(ResolutionInfo::new(
            Some(GridResolution::new((3000, 1, 0), (5000, 2, 0))),
            Some(GridResolution::new((118, 1, 2), (6300, 10, 1))),
        ))
        .with_fields(BOTTOM_FIRST)
        .with_original_format(Mj2OriginalFormat::TwoFields(
            Mj2OriginalFieldOrder::TopLater,
        ))
        .with_pixel_aspect_ratio(Mj2PixelAspectRatio::new(12, 11))
        .with_clean_aperture(Mj2CleanAperture::new([[37, 2], [11, 1]], [(-1, 4), (1, 2)]))
        .with_display_size(0x0014_8000, 0x000c_4000)
        .with_matrix(Mj2Matrix::new([0, ONE as i32, -(ONE as i32), 0], [5, -6]))
        .with_layer(-3)
        .with_track(
            Mj2TrackOptions::new()
                .with_enabled(false)
                .with_alternate_group(9),
        );
    let file = film(&options, &[vec![bottom.clone(), top.clone()]]);

    let grids =
        |kind, fields: [u16; 4], exponents: [u8; 2]| bx(kind, &[&halves(&fields), &exponents]);
    let resolution = bx(
        b"res ",
        &[
            &grids(b"resc", [3000, 1, 5000, 2], [0, 0]),
            &grids(b"resd", [118, 1, 6300, 10], [2, 1]),
        ],
    );
    let definitions = bx(
        b"cdef",
        &[&halves(&[4, 0, 0, 1, 1, 0, 2, 2, 0, 3, 3, 2, 0])],
    );
    let header = bx(
        b"jp2h",
        &[
            &bx(b"ihdr", &[&words(&[12, 20]), &[0, 4, 7, 7, 0, 0]]),
            &bx(b"colr", &[&[1, 0, 0], &words(&[16])]),
            &definitions,
            &resolution,
        ],
    );
    // The display resolution is 6300 points a metre across, which is 160.02 an
    // inch and 10487070.72 in 65536ths, and 11800 down, which is 299.72 and
    // 19642449.92.
    let entry = frame_entry(
        [20, 12],
        [10_487_071, 19_642_450],
        0x20,
        &[
            &header,
            &bx(b"fiel", &[&[2, 6]]),
            &bx(b"orfo", &[&[2, 16]]),
            &bx(b"pasp", &[&words(&[12, 11])]),
            &bx(b"clap", &[&words(&[37, 2, 11, 1, 0xffff_ffff, 4, 1, 2])]),
        ],
    );
    assert_eq!(find(&file, b"stsd")[16..], entry);
    assert_eq!(
        find(&file, b"vmhd")[8..],
        [words(&[1]), halves(&[0x102, 0, 0, 0])].concat()
    );
    // 1001 / 24000 seconds end in the 26th unit of 1/600.
    assert_eq!(
        find(&file, b"tkhd")[8..],
        [
            words(&[6, 0, 0, 1, 0, 26, 0, 0]),
            halves(&[0xfffd, 9, 0, 0]),
            words(&[0, ONE, 0, 0xffff_0000, 0, 0, 5, 0xffff_fffa, 0x4000_0000]),
            words(&[0x0014_8000, 0x000c_4000]),
        ]
        .concat()
    );
    assert_eq!(
        find(&file, b"mdat")[8..],
        [bx(b"jp2c", &[&bottom]), bx(b"jp2c", &[&top])].concat()
    );
    // One size for all samples is stated once.
    let size = (bottom.len() + top.len() + 16) as u32;
    assert_eq!(find(&file, b"stsz"), full(b"stsz", &[size, 1]));

    let movie = Mj2Movie::read(&file).unwrap();
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    frame
        .decode(Mj2Picture::Frame, &DecodeOptions::default())
        .unwrap();
}

/// The codes of the fields that take one of a few values.
#[test]
fn each_choice_has_its_code() {
    let picture = Picture::new(6, 4, &ONE_GRID[..1], 256);
    let fields = [vec![picture.field(0).encode(), picture.field(1).encode()]];
    for (order, expected) in [
        (Mj2FieldOrder::Unknown, 0),
        (Mj2FieldOrder::TopFirst, 1),
        (Mj2FieldOrder::BottomFirst, 6),
    ] {
        let options = grey().with_fields(Mj2FieldCoding::TwoFields(order));
        let file = film(&options, &fields);
        assert_eq!(find(&file, b"fiel")[8..], [2, expected]);
    }
    let whole = [vec![picture.encode()]];
    for (format, expected) in [
        (Mj2OriginalFormat::Whole, [1, 0]),
        (
            Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown),
            [2, 0],
        ),
        (
            Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier),
            [2, 11],
        ),
        (
            Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater),
            [2, 16],
        ),
    ] {
        let file = film(&grey().with_original_format(format), &whole);
        assert_eq!(find(&file, b"orfo")[8..], expected);
    }
    let transparent = grey().with_graphics_mode(Mj2GraphicsMode::Transparent, [7, 8, 9]);
    let file = film(&transparent, &whole);
    assert_eq!(find(&file, b"vmhd")[12..], halves(&[0x24, 7, 8, 9]));

    let (mut file, mut writer) = start(&Mj2WriteOptions::new(1));
    writer.add_video_track(&grey()).unwrap();
    let raw = Mj2AudioOptions::new(Mj2AudioEncoding::OffsetBinary, 3, 8, 65_535).with_track(
        Mj2TrackOptions::new()
            .with_enabled(false)
            .with_in_movie(false),
    );
    writer.add_audio_track(&raw).unwrap();
    writer
        .write_frame(&mut file, 1, &[&whole[0][0]], 1)
        .unwrap();
    writer.write_audio(&mut file, 2, &[128; 6]).unwrap();
    writer.finish(&mut file).unwrap();
    let entry = find(&file, b"raw ");
    assert_eq!(entry[24..], [0, 3, 0, 8, 0, 0, 0, 0, 0xff, 0xff, 0, 0]);
    let audio = &Mj2Movie::read(&file).unwrap().tracks[1];
    assert!(!audio.enabled && !audio.in_movie);
}

/// Opacity of the image, of a colour, and none, with the mode of each.
#[test]
fn opacity_chooses_the_mode_and_the_depth() {
    use FileChannelAssociation::{Color, Image};
    use FileChannelKind::{Opacity, PremultipliedOpacity};
    let picture = Picture::new(6, 4, &ONE_GRID[..2], 256);
    let frames = [vec![picture.encode()]];
    let of = |kind, association| {
        [
            FileChannelDefinition::color(0, 1),
            FileChannelDefinition::new(1, kind, association),
        ]
    };
    for (channels, mode) in [
        (of(Opacity, Image), 0x100),
        (of(PremultipliedOpacity, Image), 0x102),
        (of(Opacity, Color(1)), 0x110),
        (of(PremultipliedOpacity, Color(1)), 0x110),
        (of(Opacity, FileChannelAssociation::None), 0),
    ] {
        let options = grey().with_channels(&channels);
        let file = film(&options, &frames);
        assert_eq!(find(&file, b"vmhd")[12..14], halves(&[mode]));
        assert_eq!(find(&file, b"stsd")[16 + 82..][..2], [0, 0x20]);
        // The mode can always be the one that uses no opacity.
        let copied = options.with_graphics_mode(Mj2GraphicsMode::Copy, [0; 3]);
        assert_eq!(find(&film(&copied, &frames), b"vmhd")[12..14], [0, 0]);
        for other in [
            Mj2GraphicsMode::Transparent,
            Mj2GraphicsMode::Alpha,
            Mj2GraphicsMode::PremultipliedBlackAlpha,
            Mj2GraphicsMode::ComponentAlpha,
        ] {
            let given = options.with_graphics_mode(other, [0; 3]);
            let allowed = other.code() == mode || (mode, other.code()) == (0, 0x24);
            assert_eq!(given.check().is_ok(), allowed, "{mode:#x} {other:?}");
        }
    }
    let unspecified = of(FileChannelKind::Unspecified, Image);
    let file = film(&grey().with_channels(&unspecified), &frames);
    assert_eq!(find(&file, b"vmhd")[12..14], [0, 0]);
    assert_eq!(find(&file, b"stsd")[16 + 82..][..2], [0, 0x28]);
}

/// The points of a grid in 65536ths of a pixel per inch, worked by hand.
#[test]
fn a_resolution_is_that_of_the_component_with_the_most() {
    for (numerator, denominator, exponent, separation, expected) in [
        // 2000 points a metre are 50.8 an inch: 3329228.8.
        (2000, 1, 0, 1, Some(3_329_229)),
        // Half as many pixels: 1664614.4.
        (2000, 1, 0, 2, Some(1_664_614)),
        (2, 1, 3, 1, Some(3_329_229)),
        (20_000, 1, -1, 1, Some(3_329_229)),
        // One point a kilometre is 1.66 of a 65536th an inch.
        (1, 1, -3, 1, Some(2)),
        (1, 3, -3, 1, Some(1)),
        (1, 4, -3, 1, None),
        // 65532 an inch fit in the field, and 65786 do not.
        (258, 1, 4, 1, Some(4_294_705_152)),
        (259, 1, 4, 1, None),
        (1, 1, 127, 1, None),
        (65_535, 65_535, -128, 255, None),
        (65_535, 1, 127, 1, None),
    ] {
        assert_eq!(
            frame::per_inch(numerator, denominator, exponent, separation),
            expected,
            "{numerator}/{denominator} e{exponent} / {separation}"
        );
    }

    // Chroma alone is halved, so the luma has every point of the grid.
    let picture = Picture::new(8, 8, &HALF_CHROMA, 256);
    let grid = GridResolution::new((2000, 1, 0), (4000, 1, 0));
    let options = Mj2VideoOptions::new(24_000, FileColor::Sycc)
        .with_resolution(ResolutionInfo::new(Some(grid), None));
    let file = film(&options, &[vec![picture.encode()]]);
    assert_eq!(
        find(&file, b"stsd")[16 + 36..][..8],
        words(&[6_658_458, 3_329_229])
    );
    let halved = Picture::new(8, 8, &[(2, 2); 3], 256);
    let file = film(&options, &[vec![halved.encode()]]);
    assert_eq!(
        find(&file, b"stsd")[16 + 36..][..8],
        words(&[3_329_229, 1_664_614])
    );
    let movie = Mj2Movie::read(&file).unwrap();
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    frame.decode(Mj2Picture::Frame, &components()).unwrap();
}

/// Numbers that need 64 bits have them, in the boxes that hold them alone.
#[test]
fn long_files_and_times_take_64_bits() {
    let still = Picture::new(6, 4, &ONE_GRID[..1], 256).encode();
    let build = |creation_time: u64, written: u64, media: u64, edits: &[Mj2Edit]| {
        let options = Mj2WriteOptions::new(24_000).with_creation_time(creation_time);
        let (mut file, mut writer) = start(&options);
        writer.add_video_track(&grey()).unwrap();
        writer.write_frame(&mut file, 1, &[&still], 1200).unwrap();
        writer.written = written;
        writer.write_frame(&mut file, 1, &[&still], 1200).unwrap();
        writer.tracks[0].samples.duration = media;
        writer.set_edits(1, edits).unwrap();
        writer.finish(&mut file).unwrap();
        file
    };
    let absent = |file: &[u8], kind: &[u8]| !file.windows(4).any(|bytes| bytes == kind);

    // The offset of the second frame is 8 past the start of its box.
    let last_short = build(0, 0xffff_ffff - 8, 0xffff_fffe, &[]);
    assert_eq!(find(&last_short, b"stco")[12..], words(&[2, 40, u32::MAX]));
    assert!(absent(&last_short, b"co64"));
    let header = |file: &[u8], kind| find(file, kind)[8..].to_vec();
    assert_eq!(
        header(&last_short, b"mdhd")[..20],
        words(&[0, 0, 0, 24_000, 0xffff_fffe])
    );

    let made = 0x1_0000_0002;
    let long = build(made, 0xffff_ffff - 7, 0xffff_ffff, &[]);
    assert_eq!(
        find(&long, b"co64")[12..],
        [words(&[2]), doubles(&[40, 0x1_0000_0000])].concat()
    );
    assert!(absent(&long, b"stco"));
    const VERSION_1: u32 = 1 << 24;
    let expected = [
        words(&[VERSION_1]),
        doubles(&[made, made]),
        words(&[24_000]),
        doubles(&[0xffff_ffff]),
    ]
    .concat();
    assert_eq!(header(&long, b"mvhd")[..32], expected);
    assert_eq!(header(&long, b"mdhd")[..32], expected);
    assert_eq!(header(&long, b"mvhd").len(), 112);
    let expected = [
        words(&[VERSION_1 | 7]),
        doubles(&[made, made]),
        words(&[1, 0]),
        doubles(&[0xffff_ffff]),
    ]
    .concat();
    assert_eq!(header(&long, b"tkhd")[..36], expected);
    assert_eq!(header(&long, b"tkhd").len(), 96);

    // All ones say that a duration is not known, so version 0 ends below them.
    let by_duration = build(0, 500, 0xffff_ffff, &[]);
    assert_eq!(header(&by_duration, b"mdhd")[..4], words(&[VERSION_1]));

    let short = [Mj2Edit::new(1, Mj2EditContent::Dwell(0x7fff_ffff))];
    let file = build(0, 500, u64::MAX, &short);
    assert_eq!(header(&file, b"elst"), words(&[0, 1, 1, 0x7fff_ffff, 0]));
    let late = [
        Mj2Edit::new(3, Mj2EditContent::Empty),
        Mj2Edit::new(1, Mj2EditContent::Media(0x8000_0000)),
    ];
    let file = build(0, 500, u64::MAX, &late);
    assert_eq!(
        header(&file, b"elst"),
        [
            words(&[VERSION_1, 2]),
            doubles(&[3, u64::MAX]),
            words(&[ONE]),
            doubles(&[1, 0x8000_0000]),
            words(&[ONE]),
        ]
        .concat()
    );
    let lasting = [Mj2Edit::new(0x1_0000_0000, Mj2EditContent::Media(7))];
    let file = build(0, 500, u64::MAX, &lasting);
    assert_eq!(header(&file, b"elst")[..4], words(&[VERSION_1]));
}

/// Every colour, palette and kind of opacity, whole and as fields, decodes as
/// a JP2 file of it does.
#[test]
fn a_written_frame_is_what_a_jp2_file_of_it_is() {
    with_each_presentation(|name, _, picture, options| {
        let mut video = Mj2VideoOptions::new(24_000, options.color).with_channels(options.channels);
        video.palette = options.palette;
        let still = picture.still(options);
        let samples = decode(&still, &components()).unwrap();
        let rendered = decode(&still, &DecodeOptions::default()).unwrap();
        let halved = picture.planes.iter().any(|plane| plane.1 > 1);
        let [top, bottom] = [0, 1].map(|first| picture.field(first).encode());
        for (fields, frame) in [
            (Mj2FieldCoding::Whole, vec![picture.encode()]),
            (TOP_FIRST, vec![top.clone(), bottom.clone()]),
            (BOTTOM_FIRST, vec![bottom.clone(), top.clone()]),
        ] {
            let video = video.with_fields(fields);
            let written = film(&video, &[frame.clone(), frame]);
            let movie = Mj2Movie::read(&written).unwrap();
            let read = movie.tracks[0].frame(1).unwrap().unwrap();
            let found = read.decode(Mj2Picture::Frame, &components()).unwrap();
            assert_eq!(planes(&found), planes(&samples), "{name} {fields:?}");
            // Chroma of half the lines is spread over those of its own field.
            if fields == Mj2FieldCoding::Whole || !halved {
                let found = read
                    .decode(Mj2Picture::Frame, &DecodeOptions::default())
                    .unwrap();
                assert_eq!(planes(&found), planes(&rendered), "{name} {fields:?}");
            }

            // Encoding here gives the same file.
            let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
            writer.add_video_track(&video).unwrap();
            for _ in 0..2 {
                encode_into(&mut writer, &mut file, picture, &encode_options()).unwrap();
            }
            writer.finish(&mut file).unwrap();
            assert!(file == written, "{name} {fields:?}");
        }
    });
}

/// Lines go to the fields by their numbers, for every height that the sampling
/// of the components allows, and the bytes round them are not looked at.
#[test]
fn lines_are_divided_between_fields() {
    for height in 2..13 {
        for (separations, color) in [
            (&ONE_GRID[..3], FileColor::Srgb),
            (&HALF_CHROMA[..], FileColor::Sycc),
        ] {
            let picture = Picture::new(9, height, separations, 256);
            let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
            let options = Mj2VideoOptions::new(24_000, color).with_fields(TOP_FIRST);
            writer.add_video_track(&options).unwrap();
            let result = encode_into(&mut writer, &mut file, &picture, &encode_options());
            // Six lines have three of chroma, but each field of three lines
            // would have two.
            if separations == HALF_CHROMA && height % 4 == 2 {
                assert_refused(result, "image");
                continue;
            }
            result.unwrap();
            writer.finish(&mut file).unwrap();
            let expected: Vec<_> = picture.planes.iter().map(|plane| &plane.2).collect();
            let movie = Mj2Movie::read(&file).unwrap();
            let frame = movie.tracks[0].frame(0).unwrap().unwrap();
            let found = frame.decode(Mj2Picture::Frame, &components()).unwrap();
            assert!(planes(&found).iter().eq(expected), "{height}");
        }
    }

    // Two components in one buffer, with bytes between lines and after them.
    let mut pixels = [0xee; 5 * 11 - 3];
    for y in 0..5 {
        for x in 0..4 {
            pixels[y * 11 + x * 2] = (y * 16 + x) as u8;
            pixels[y * 11 + x * 2 + 1] = 200 - (y * 16 + x) as u8;
        }
    }
    let both = [0, 1].map(|component| {
        GeneralEncodeComponent::new(8, false, &pixels[component..], 11).with_step_bytes(2)
    });
    let opacity = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::opacity(1),
    ];
    let options = grey().with_channels(&opacity).with_fields(BOTTOM_FIRST);
    let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
    writer.add_video_track(&options).unwrap();
    let mut encode = |file: &mut Vec<u8>, components: &[GeneralEncodeComponent<'_>]| {
        writer.encode_frame(
            file,
            1,
            &GeneralEncodeImage::new(4, 5, components),
            &encode_options(),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            1001,
        )
    };
    encode(&mut file, &both).unwrap();
    // Lines that overlap would not once every other one is left out.
    let overlapping = [0, 1].map(|component| {
        GeneralEncodeComponent::new(8, false, &pixels[component..], 6).with_step_bytes(2)
    });
    assert_refused(encode(&mut file, &overlapping), "stride_bytes");
    for samples in [&pixels[..11 * 4], &[]] {
        let short = [
            both[0],
            GeneralEncodeComponent::new(8, false, samples, 11).with_step_bytes(2),
        ];
        assert_refused(encode(&mut file, &short), "samples");
    }
    writer.finish(&mut file).unwrap();
    let movie = Mj2Movie::read(&file).unwrap();
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    let found = frame.decode(Mj2Picture::Frame, &components()).unwrap();
    let expected: Vec<u8> = (0..20).map(|n| n / 4 * 16 + n % 4).collect();
    assert_eq!(planes(&found)[0], expected);
    let inverse: Vec<u8> = expected.iter().map(|sample| 200 - sample).collect();
    assert_eq!(planes(&found)[1], inverse);
}

/// Frames of one track may be coded in any way, HT among them, and with or
/// without a component transform where the colour allows one.
#[test]
fn frames_of_a_track_may_be_coded_differently() {
    let picture = Picture::new(21, 13, &ONE_GRID[..3], 256);
    let plain = encode_options();
    let transformed = plain.with_component_transform(true);
    let ht = plain.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
        emuella_j2k_codestream::general_encode::GeneralEncodeHtPasses::Cleanup,
    ));
    let tiled = plain.with_tile_size(8, 5);
    let build = |color, encodings: &[GeneralEncodeOptions]| -> Result<Vec<u8>> {
        let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
        let options = Mj2VideoOptions::new(24_000, color).with_fields(TOP_FIRST);
        writer.add_video_track(&options)?;
        for options in encodings {
            encode_into(&mut writer, &mut file, &picture, options)?;
        }
        writer.finish(&mut file)?;
        Ok(file)
    };
    let all = [plain, transformed, ht, tiled, transformed];
    let file = build(FileColor::Srgb, &all).unwrap();
    let movie = Mj2Movie::read(&file).unwrap();
    let expected: Vec<_> = picture.planes.iter().map(|plane| &plane.2).collect();
    let mut frames = 0;
    for frame in movie.tracks[0].frames_from(0).unwrap() {
        let frame = frame.unwrap();
        for options in [components(), DecodeOptions::default()] {
            let found = frame.decode(Mj2Picture::Frame, &options).unwrap();
            assert!(planes(&found).iter().eq(expected.iter().copied()));
        }
        frames += 1;
    }
    assert_eq!(frames, all.len());
    // A transform calls for red, green and blue, in the first frame or later.
    build(FileColor::Sycc, &[plain, ht, tiled]).unwrap();
    let still = picture.encode_with(&transformed, 0);
    let expected = wrap_codestream(&still, &jp2(FileColor::Sycc)).unwrap_err();
    for refused in [&[transformed][..], &[plain, transformed]] {
        assert_eq!(build(FileColor::Sycc, refused), Err(expected.clone()));
    }
}

/// HT frames in several quality layers, whole and as fields, decode as JPH files
/// of their codestreams do: every layer to the picture that went in, and the first
/// alone to less.
#[test]
fn ht_frames_have_quality_layers() {
    let picture = Picture::new(40, 34, &ONE_GRID[..3], 256);
    let refined = GeneralEncodeHtPasses::Refinement;
    let codings = [
        (
            GeneralEncodeBlockCoder::HighThroughput(refined),
            GeneralEncodeLayers::Passes(&[1, 2, 255]),
        ),
        (
            GeneralEncodeBlockCoder::HighThroughput(refined),
            GeneralEncodeLayers::Bytes(&[1500, 2500, u64::MAX]),
        ),
        (
            GeneralEncodeBlockCoder::Mixed(refined),
            GeneralEncodeLayers::MillibitsPerSample(&[2000, 4000, u32::MAX]),
        ),
    ];
    let first_layer = components().with_max_quality_layers(Some(1));
    let file_options = FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb);
    for fields in [Mj2FieldCoding::Whole, TOP_FIRST] {
        let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
        let video = Mj2VideoOptions::new(24_000, FileColor::Srgb).with_fields(fields);
        writer.add_video_track(&video).unwrap();
        for (coder, layers) in codings {
            writer
                .encode_frame(
                    &mut file,
                    1,
                    &GeneralEncodeImage::new(picture.width, picture.height, &parts(&picture)),
                    &encode_options().with_block_coder(coder),
                    &GeneralEncodeMarkers::default().with_quality_layers(layers),
                    &GeneralEncodeControl::default(),
                    1001,
                )
                .unwrap();
        }
        writer.finish(&mut file).unwrap();

        let movie = Mj2Movie::read(&file).unwrap();
        for (index, (coder, layers)) in codings.iter().enumerate() {
            let name = format!("{fields:?} {coder:?} {layers:?}");
            let frame = movie.tracks[0].frame(index as u32).unwrap().unwrap();
            let all = frame.decode(Mj2Picture::Frame, &components()).unwrap();
            let expected = picture.planes.iter().map(|plane| &plane.2);
            assert!(planes(&all).iter().eq(expected), "{name}");

            // The same codestreams, each in a file of its own.
            let pictures = if fields == Mj2FieldCoding::Whole {
                vec![picture.clone()]
            } else {
                vec![picture.field(0), picture.field(1)]
            };
            let alone: Vec<_> = pictures
                .iter()
                .map(|picture| {
                    let codestream = encode_general_with(
                        &GeneralEncodeImage::new(picture.width, picture.height, &parts(picture)),
                        &encode_options().with_block_coder(*coder),
                        &GeneralEncodeMarkers::default().with_quality_layers(*layers),
                        &GeneralEncodeControl::default(),
                    )
                    .unwrap();
                    let still = wrap_codestream(&codestream, &file_options).unwrap();
                    decode(&still, &first_layer).unwrap()
                })
                .collect();
            let first = frame.decode(Mj2Picture::Frame, &first_layer).unwrap();
            for (component, found) in planes(&first).iter().enumerate() {
                let columns = picture.width as usize;
                for (y, line) in found.chunks_exact(columns).enumerate() {
                    let field = &planes(&alone[y % alone.len()])[component];
                    let expected = field.chunks_exact(columns).nth(y / alone.len());
                    assert_eq!(Some(line), expected, "{name} {component} {y}");
                }
            }
            assert_ne!(planes(&first), planes(&all), "{name}");
        }
    }
}

/// A caller may take the bytes of each call away, and what the writer keeps
/// grows by its tables alone.
#[test]
fn a_file_is_what_the_calls_append() {
    let still = Picture::new(6, 4, &ONE_GRID[..1], 256).encode();
    let mut whole = Vec::new();
    let mut parts = Vec::new();
    for taken in [false, true] {
        let mut take = |buffer: &mut Vec<u8>| {
            if taken {
                parts.append(buffer);
            }
        };
        let (mut buffer, mut writer) = start(&Mj2WriteOptions::new(600));
        take(&mut buffer);
        writer.add_video_track(&grey()).unwrap();
        writer.add_audio_track(&stereo()).unwrap();
        for index in 0..300u32 {
            writer
                .write_frame(&mut buffer, 1, &[&still], 1000 + index / 100)
                .unwrap();
            take(&mut buffer);
            writer
                .write_audio(&mut buffer, 2, &[index as u8; 4 * 5])
                .unwrap();
            take(&mut buffer);
        }
        let tables = &writer.tracks[0].samples;
        assert_eq!(tables.durations, [(100, 1000), (100, 1001), (100, 1002)]);
        assert_eq!(tables.chunk_samples, [(1, 1)]);
        assert_eq!(writer.tracks[1].samples.chunk_samples, [(1, 5)]);
        writer.finish(&mut buffer).unwrap();
        take(&mut buffer);
        whole.append(&mut buffer);
    }
    assert!(whole == parts);
    // What was in the buffer before the file stays there.
    let mut after = vec![1, 2, 3];
    Mj2Writer::new(&mut after, &Mj2WriteOptions::new(600)).unwrap();
    assert_eq!(after, [&[1, 2, 3], START].concat());

    let movie = Mj2Movie::read(&whole).unwrap();
    // 300300 units at 24000 to the second are 7507.5 of the movie's.
    assert_eq!(movie.tracks[0].duration, Some(7508));
    for (index, frame) in movie.tracks[0].samples_from(0).unwrap().enumerate() {
        assert_eq!(frame.data, bx(b"jp2c", &[&still]));
        assert_eq!(frame.duration as usize, 1000 + index / 100);
    }
    for (index, sample) in movie.tracks[1].samples_from(0).unwrap().enumerate() {
        assert_eq!(sample.data, [(index / 5) as u8; 4]);
    }
}

/// The options that a track borrows can go once they are copied, and the frames
/// are still checked against them.
#[test]
fn a_writer_can_outlive_what_describes_its_tracks() {
    let indices = Picture::new(6, 4, &ONE_GRID[..1], 3);
    let colour = Picture::new(6, 4, &ONE_GRID[..3], 256);
    let profile = crate::part2_decode_tests::icc_profile();
    let (mut file, mut writer): (_, Mj2Writer<'static>) = start(&Mj2WriteOptions::new(600));
    {
        let columns = vec![SampleFormat::new(8, false).unwrap(); 3];
        let values = (1..10).collect::<Vec<i64>>();
        let mapping = [0, 1, 2]
            .map(|column| FileChannelSource::Palette {
                component: 0,
                column,
            })
            .to_vec();
        let palette = Mj2VideoOptions::new(24_000, FileColor::Srgb)
            .with_palette(FilePalette::new(&columns, &values, &mapping));
        assert_eq!(writer.add_video_track_owned(&palette), Ok(1));
        let lent = profile.clone();
        let channels = [(0, 3), (1, 2), (2, 1)]
            .map(|(channel, color)| FileChannelDefinition::color(channel, color));
        let with_profile = Mj2VideoOptions::new(24_000, FileColor::RestrictedIccProfile(&lent))
            .with_channels(&channels);
        assert_eq!(writer.add_video_track_owned(&with_profile), Ok(2));
    }
    writer
        .write_frame(&mut file, 1, &[&indices.encode()], 1)
        .unwrap();
    writer
        .write_frame(&mut file, 2, &[&colour.encode()], 1)
        .unwrap();
    writer.finish(&mut file).unwrap();
    assert!(file.windows(profile.len()).any(|bytes| bytes == profile));

    let movie = Mj2Movie::read(&file).unwrap();
    let first = |track: usize, samples: DecodeOptions| {
        let frame = movie.tracks[track].frame(0).unwrap().unwrap();
        let image = frame.decode(Mj2Picture::Frame, &samples).unwrap();
        planes(&image).to_vec()
    };
    let picked = |column: u8| {
        let of = |index: &u8| 3 * index + column + 1;
        indices.planes[0].2.iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(first(0, DecodeOptions::default()), [0, 1, 2].map(picked));
    let samples = colour.planes.iter().map(|plane| plane.2.clone());
    assert_eq!(first(1, components()), samples.collect::<Vec<_>>());
}

fn assert_refused<T: core::fmt::Debug>(result: Result<T>, expected: &str) {
    match result {
        Err(J2kError::InvalidParameter { parameter, .. }) => assert_eq!(parameter, expected),
        other => panic!("{expected}: {other:?}"),
    }
}

#[test]
fn tracks_that_no_file_can_have_are_refused() {
    let mut output = vec![5];
    assert_refused(
        Mj2Writer::new(&mut output, &Mj2WriteOptions::new(0)).map(|_| ()),
        "timescale",
    );
    assert_eq!(output, [5]);

    let (_, mut writer) = start(&Mj2WriteOptions::new(600));
    let aperture = |size, offset| grey().with_clean_aperture(Mj2CleanAperture::new(size, offset));
    let one = [[1, 1]; 2];
    for (options, parameter) in [
        (Mj2VideoOptions::new(0, FileColor::Grayscale), "timescale"),
        (Mj2VideoOptions::new(1, FileColor::Unspecified), "color"),
        (
            grey().with_track(Mj2TrackOptions::new().with_language(*b"Und")),
            "language",
        ),
        (
            grey().with_graphics_mode(Mj2GraphicsMode::Alpha, [0; 3]),
            "graphics_mode",
        ),
        (
            grey().with_graphics_mode(Mj2GraphicsMode::Copy, [0, 1, 0]),
            "opcolor",
        ),
        (
            grey().with_pixel_aspect_ratio(Mj2PixelAspectRatio::new(3, 0)),
            "pixel_aspect_ratio",
        ),
        (aperture([[0, 1], [1, 1]], [(0, 1); 2]), "clean_aperture"),
        (
            aperture([[1, 1], [1, 1 << 31]], [(0, 1); 2]),
            "clean_aperture",
        ),
        (aperture(one, [(0, 1), (0, 0)]), "clean_aperture"),
        (grey().with_display_size(ONE, 0), "display_size"),
    ] {
        assert_refused(writer.add_video_track(&options), parameter);
        assert_refused(writer.add_video_track_owned(&options), parameter);
    }
    let undefined = grey().with_graphics_mode(Mj2GraphicsMode::Other(0x40), [0; 3]);
    assert!(matches!(
        writer.add_video_track(&undefined),
        Err(J2kError::Unsupported { .. })
    ));

    let audio = |channels, bits, rate| {
        Mj2AudioOptions::new(Mj2AudioEncoding::TwosComplement, channels, bits, rate)
    };
    for (options, parameter) in [
        (audio(0, 16, 8000), "channels"),
        (audio(1, 16, 0), "sample_rate"),
        (audio(1, 16, 8000).with_balance(0x101), "balance"),
        (audio(1, 16, 8000).with_balance(i16::MIN), "balance"),
        (
            audio(1, 16, 8000).with_track(Mj2TrackOptions::new().with_language(*b"e  ")),
            "language",
        ),
    ] {
        assert_refused(writer.add_audio_track(&options), parameter);
    }
    for options in [audio(1, 24, 8000), audio(1, 0, 8000), audio(1, 8, 65_536)] {
        assert!(matches!(
            writer.add_audio_track(&options),
            Err(J2kError::Unsupported { .. })
        ));
    }
    // None of them took a number.
    assert_eq!(writer.add_audio_track(&audio(1, 8, 1)), Ok(1));
}

/// Each call that fails leaves the buffer, and the file that is made, as they
/// would be without it.
#[test]
fn a_refused_sample_leaves_the_file_as_it_was() {
    let picture = Picture::new(6, 4, &ONE_GRID[..1], 256);
    let still = picture.encode();
    let build = |between: &dyn Fn(&mut Mj2Writer<'_>, &mut Vec<u8>)| {
        let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
        writer.add_video_track(&grey()).unwrap();
        writer.add_audio_track(&stereo()).unwrap();
        writer.write_frame(&mut file, 1, &[&still], 1001).unwrap();
        writer.write_audio(&mut file, 2, &[3; 8]).unwrap();
        between(&mut writer, &mut file);
        writer.write_frame(&mut file, 1, &[&still], 1001).unwrap();
        writer.finish(&mut file).unwrap();
        file
    };
    let expected = build(&|_, _| {});
    let same = build(&|writer, file| {
        let held = file.clone();
        let wide = Picture::new(7, 4, &ONE_GRID[..1], 256).encode();
        let coloured = Picture::new(6, 4, &ONE_GRID[..3], 256).encode();
        let halved = Picture::new(6, 4, &[(2, 1)], 256).encode();
        for (track, codestreams, duration, parameter) in [
            (0, &[&still[..]][..], 1001, "track"),
            (3, &[&still], 1001, "track"),
            (2, &[&still], 1001, "track"),
            (1, &[&still], 0, "duration"),
            (1, &[], 1001, "frame"),
            (1, &[&still, &still], 1001, "frame"),
            (1, &[&wide], 1001, "frame"),
            (1, &[&coloured], 1001, "frame"),
            (1, &[&halved], 1001, "frame"),
        ] {
            assert_refused(
                writer.write_frame(file, track, codestreams, duration),
                parameter,
            );
            assert_eq!(*file, held);
        }
        for damaged in [&still[..still.len() - 1], &[&still[..], &[0]].concat(), &[]] {
            let expected = wrap_codestream(damaged, &jp2(FileColor::Grayscale));
            let found = writer.write_frame(file, 1, &[damaged], 1001);
            assert_eq!(found, Err(expected.unwrap_err()));
            assert_eq!(*file, held);
        }
        for (track, samples, parameter) in [
            (1, &[0; 4][..], "track"),
            (9, &[0; 4], "track"),
            (2, &[], "samples"),
            (2, &[0; 6], "samples"),
        ] {
            assert_refused(writer.write_audio(file, track, samples), parameter);
            assert_eq!(*file, held);
        }
        // A deeper sample than those of the first frame, an extension of
        // Part 2, and an encoder that has no room.
        let samples = [1; 48];
        let nine = [GeneralEncodeComponent::new(9, false, &samples, 12)];
        let eight = parts(&picture);
        let part_1 = GeneralEncodeMarkers::default();
        let mut encode = |components, markers, control| {
            let result = writer.encode_frame(
                file,
                1,
                &GeneralEncodeImage::new(6, 4, components),
                &encode_options(),
                &markers,
                &control,
                1001,
            );
            assert_eq!(*file, held);
            result
        };
        let control = GeneralEncodeControl::default();
        assert_refused(encode(&nine, part_1, control), "frame");
        let part_2 =
            GeneralEncodePart2::default().with_dc_offsets(GeneralEncodeDcOffsets::Unsigned8(&[1]));
        assert_refused(encode(&eight, part_1.with_part2(part_2), control), "part2");
        let little = GeneralEncodeControl::default().with_max_output_bytes(90);
        assert!(matches!(
            encode(&eight, part_1, little),
            Err(J2kError::LimitExceeded { .. })
        ));
        assert_refused(writer.set_edits(3, &[]), "track");
        // A file that cannot be finished yet can go on.
        let edits = [Mj2Edit::new(99, Mj2EditContent::Media(0))];
        writer.set_edits(1, &edits).unwrap();
        assert_refused(writer.finish(file), "edits");
        writer.set_edits(1, &[]).unwrap();
        assert_eq!(*file, held);
    });
    assert_eq!(same, expected);
}

#[test]
fn fields_that_do_not_make_a_frame_are_refused() {
    use Mj2FieldOrder::{BottomFirst, TopFirst, Unknown};
    let picture = Picture::new(6, 5, &ONE_GRID[..1], 256);
    let [top, bottom] = [0, 1].map(|first| picture.field(first).encode());
    let write = |order, codestreams: &[&[u8]]| {
        let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
        let options = grey().with_fields(Mj2FieldCoding::TwoFields(order));
        writer.add_video_track(&options).unwrap();
        writer.write_frame(&mut file, 1, codestreams, 1001)
    };
    for (order, first, second, fits) in [
        (TopFirst, &top, &bottom, true),
        (TopFirst, &bottom, &top, false),
        (TopFirst, &top, &top, true),
        (BottomFirst, &bottom, &top, true),
        (BottomFirst, &top, &bottom, false),
        (Unknown, &top, &bottom, true),
        (Unknown, &bottom, &top, true),
    ] {
        let result = write(order, &[first, second]);
        if fits {
            result.unwrap();
        } else {
            assert_refused(result, "frame");
        }
    }
    let one_line = Picture::new(6, 1, &ONE_GRID[..1], 256).encode();
    let wide = Picture::new(7, 2, &ONE_GRID[..1], 256).encode();
    let two = Picture::new(6, 2, &ONE_GRID[..2], 256).encode();
    let lower = picture.field(1).encode_with(&encode_options(), 2);
    for second in [&one_line, &wide, &two, &lower] {
        assert_refused(write(TopFirst, &[&top, second]), "frame");
    }
    let field = picture.field(0).encode_with(&encode_options(), 2);
    assert_refused(write(TopFirst, &[&field, &lower]), "frame");
    assert_refused(write(TopFirst, &[&top]), "frame");

    // Heights are checked before anything is reserved for them.
    let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
    writer
        .add_video_track(&grey().with_fields(TOP_FIRST))
        .unwrap();
    let mut high = picture.clone();
    high.height = u32::MAX;
    let result = encode_into(&mut writer, &mut file, &high, &encode_options());
    assert_refused(result, "frame");

    // The order must be known to encode, and a frame of one line has one
    // field.
    let line = Picture::new(6, 1, &ONE_GRID[..1], 256);
    for (order, picture, origin, parameter) in [
        (Unknown, &picture, 0, "fields"),
        (TopFirst, &line, 0, "image"),
        (TopFirst, &picture, 2, "image"),
    ] {
        let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
        let options = grey().with_fields(Mj2FieldCoding::TwoFields(order));
        writer.add_video_track(&options).unwrap();
        let components = parts(picture);
        let result = writer.encode_frame(
            &mut file,
            1,
            &GeneralEncodeImage::new(6, picture.height, &components).with_origin(0, origin),
            &encode_options(),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            1001,
        );
        assert_refused(result, parameter);
    }
}

/// 2002 units of media at 24000 to the second are 50.05 of the movie's, so
/// 51 cover them and no more.
#[test]
fn edits_stay_within_the_media() {
    use Mj2EditContent::{Dwell, Empty, Media};
    let still = Picture::new(6, 4, &ONE_GRID[..1], 256).encode();
    let finish = |edits: &[Mj2Edit]| -> Result<Option<u64>> {
        let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
        writer.add_video_track(&grey()).unwrap();
        writer.write_frame(&mut file, 1, &[&still], 1001).unwrap();
        writer.write_frame(&mut file, 1, &[&still], 1001).unwrap();
        writer.set_edits(1, edits)?;
        writer.finish(&mut file)?;
        Ok(Mj2Movie::read(&file).unwrap().duration)
    };
    assert_eq!(finish(&[]), Ok(Some(51)));
    for (edits, duration) in [
        (&[Mj2Edit::new(51, Media(0))][..], 51),
        (&[Mj2Edit::new(1, Media(2001))], 1),
        // 1962 units are left after 40, or 49.05 of the movie's.
        (&[Mj2Edit::new(50, Media(40))], 50),
        (&[Mj2Edit::new(9000, Dwell(2001))], 9000),
        (&[Mj2Edit::new(17, Empty), Mj2Edit::new(5, Media(3))], 22),
    ] {
        assert_eq!(finish(edits), Ok(Some(duration)), "{edits:?}");
    }
    for edits in [
        &[Mj2Edit::new(52, Media(0))][..],
        &[Mj2Edit::new(51, Media(40))],
        &[Mj2Edit::new(1, Media(2002))],
        &[Mj2Edit::new(1, Dwell(2002))],
        &[Mj2Edit::new(0, Media(0))],
        &[Mj2Edit::new(5, Media(0)), Mj2Edit::new(17, Empty)],
        &[Mj2Edit::new(u64::MAX, Dwell(0))],
        &[Mj2Edit::new(u64::MAX - 1, Empty), Mj2Edit::new(1, Dwell(0))],
    ] {
        assert_refused(finish(edits), "edits");
    }
}

#[test]
fn a_film_is_finished_once_and_has_a_frame() {
    let still = Picture::new(6, 4, &ONE_GRID[..1], 256).encode();
    let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
    assert_refused(writer.finish(&mut file), "track");
    writer.add_audio_track(&stereo()).unwrap();
    writer.write_audio(&mut file, 1, &[0; 4]).unwrap();
    assert_refused(writer.finish(&mut file), "track");
    writer.add_video_track(&grey()).unwrap();
    assert_refused(writer.finish(&mut file), "track");
    writer.write_frame(&mut file, 2, &[&still], 7).unwrap();
    writer.finish(&mut file).unwrap();
    let whole = file.clone();
    assert_refused(writer.finish(&mut file), "writer");
    assert_refused(writer.add_video_track(&grey()), "writer");
    assert_refused(writer.add_audio_track(&stereo()), "writer");
    assert_refused(writer.write_frame(&mut file, 2, &[&still], 7), "writer");
    assert_refused(writer.write_audio(&mut file, 1, &[0; 4]), "writer");
    assert_refused(writer.set_edits(1, &[]), "writer");
    assert_eq!(file, whole);
}

#[test]
fn counts_and_sizes_past_the_fields_are_refused() {
    let (mut file, mut writer) = start(&Mj2WriteOptions::new(600));
    writer.add_audio_track(&stereo()).unwrap();
    writer.write_audio(&mut file, 1, &[0; 4]).unwrap();
    writer.tracks[0].samples.count = u32::MAX - 2;
    let held = file.clone();
    assert_eq!(
        writer.write_audio(&mut file, 1, &[0; 12]),
        Err(J2kError::LimitExceeded {
            limit: "mj2_samples",
            requested: u64::from(u32::MAX) + 1,
            maximum: u32::MAX.into(),
        })
    );
    assert_eq!(file, held);
    writer.write_audio(&mut file, 1, &[0; 8]).unwrap();
    let held = file.clone();
    writer.written = u64::MAX - 11;
    assert!(writer.write_audio(&mut file, 1, &[0; 4]).is_err());
    assert_eq!(file, held);

    assert_eq!(frame_size(u32::MAX as usize), Ok(u32::MAX));
    #[cfg(target_pointer_width = "64")]
    assert!(matches!(
        frame_size(1 << 32),
        Err(J2kError::LimitExceeded {
            limit: "mj2_frame_bytes",
            ..
        })
    ));

    let wide = Picture::new(65_536, 1, &ONE_GRID[..1], 256).encode();
    writer.add_video_track(&grey()).unwrap();
    assert_refused(writer.write_frame(&mut file, 2, &[&wide], 5), "frame");
}
