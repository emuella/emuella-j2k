//! `encode` to JPX files as a user runs it, against what the library writes of
//! the same pictures, and what its readers and `decode` say of the files.

#[allow(dead_code)]
mod common;

use common::{
    HEIGHT, HT, WIDTH, components, fail, folder, grey_profile, interleaved, names, plane, planes,
    succeed,
};
use emuella_j2k_core::{
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeDcOffsets, GeneralEncodeImage,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePart2, JpxChannelDefinition,
    JpxChannelSource, JpxCodestreamHeader, JpxCodestreamSource, JpxColorMethod,
    JpxColorSpecification, JpxComposition, JpxContents, JpxCrop, JpxEntity, JpxGridResolution,
    JpxInstruction, JpxInstructionSet, JpxLayerHeader, JpxLimits, JpxMetadata, JpxMetadataBox,
    JpxMetadataPlace, JpxPalette, JpxRegisteredCodestream, JpxRegistration, JpxResolution,
    JpxRotation, JpxSampleFormat, encode_general_with, read_jpx, write_jpx,
};
use std::fs;
use std::path::Path;

const GREY: u32 = 17;
const SRGB: u32 = 16;

fn pnm(magic: &str, width: usize, height: usize, samples: &[u8]) -> Vec<u8> {
    let header = format!("{magic}\n{width} {height}\n255\n");
    [header.as_bytes(), samples].concat()
}

fn pgx(samples: &[u8]) -> Vec<u8> {
    let header = format!("PG ML +8 {WIDTH} {HEIGHT}\n");
    [header.as_bytes(), samples].concat()
}

/// Samples of a small grey picture.
fn small() -> Vec<u8> {
    (0..12 * 8).map(|index| (index * 37 % 251) as u8).collect()
}

/// A folder with a picture in colours, one in grey and a small one.
fn with_pictures(name: &str) -> std::path::PathBuf {
    let folder = folder(name);
    let write = |name: &str, bytes: Vec<u8>| fs::write(folder.join(name), bytes).unwrap();
    let color = interleaved(&planes());
    write("color.ppm", pnm("P6", WIDTH, HEIGHT, &color));
    write("grey.pgm", pnm("P5", WIDTH, HEIGHT, &plane(3)));
    write("small.pgm", pnm("P5", 12, 8, &small()));
    write("x.xml", b"<a/>".to_vec());
    write("y.xml", b"<b/>".to_vec());
    write("data", vec![7, 8]);
    write("rights", b"<rights/>".to_vec());
    write("grey.icc", grey_profile());
    folder
}

fn encoded(
    components: &[GeneralEncodeComponent<'_>],
    (width, height): (usize, usize),
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Vec<u8> {
    let image = GeneralEncodeImage::new(width as u32, height as u32, components);
    encode_general_with(&image, options, markers, &GeneralEncodeControl::default()).unwrap()
}

/// The codestream of a grey picture without options.
fn grey(samples: &[u8], (width, height): (usize, usize)) -> Vec<u8> {
    encoded(
        &[GeneralEncodeComponent::new(8, false, samples, width)],
        (width, height),
        &GeneralEncodeOptions::default(),
        &GeneralEncodeMarkers::default(),
    )
}

/// The codestream of the picture in colours without options.
fn color() -> Vec<u8> {
    encoded(
        &components(&planes()),
        (WIDTH, HEIGHT),
        &GeneralEncodeOptions::default().with_component_transform(true),
        &GeneralEncodeMarkers::default(),
    )
}

fn contents(codestreams: Vec<Vec<u8>>, space: u32) -> JpxContents<'static> {
    let sources = codestreams.into_iter().map(JpxCodestreamSource::new);
    JpxContents::new(sources.collect(), JpxColorSpecification::enumerated(space))
}

fn in_space(space: u32) -> JpxLayerHeader<'static> {
    let mut header = JpxLayerHeader::default();
    header.color_specifications = Some(vec![JpxColorSpecification::enumerated(space)]);
    header
}

fn colors(count: u16) -> Vec<JpxChannelDefinition> {
    let color = |channel| JpxChannelDefinition::new(channel, 0, channel + 1);
    (0..count).map(color).collect()
}

/// Encode with `line`, and compare the file with that of `expected`.
fn check(folder: &Path, line: &str, expected: &JpxContents<'_>) {
    let name = line.split_whitespace().next_back().unwrap();
    assert_eq!(succeed(folder, &format!("encode {line}")), "", "{line}");
    let expected = write_jpx(expected).unwrap();
    let written = fs::read(folder.join(name)).unwrap();
    assert!(written == expected, "{line}");
    let file = read_jpx(&written, &JpxLimits::default()).unwrap();
    assert!(file.departures().is_empty(), "{line}");
    succeed(folder, &format!("info --jpx {name}"));
    fs::remove_file(folder.join(name)).unwrap();
}

#[test]
fn each_picture_is_a_layer() {
    let folder = with_pictures("jpx-write-layers");
    let size = (WIDTH, HEIGHT);
    let mut one = contents(vec![color()], SRGB);
    check(&folder, "color.ppm a.jpx", &one);
    check(&folder, "--format jpx color.ppm a.other", &one);
    one.baseline = true;
    check(&folder, "--baseline color.ppm a.jpx", &one);

    let streams = vec![color(), grey(&plane(3), size), grey(&small(), (12, 8))];
    let mut three = contents(streams, SRGB);
    three.layer_headers = vec![JpxLayerHeader::default(), in_space(GREY), in_space(GREY)];
    check(&folder, "color.ppm grey.pgm small.pgm a.jpx", &three);

    // They come back as they were, each alone.
    succeed(&folder, "encode color.ppm grey.pgm small.pgm a.jpx");
    for (layer, name) in [(0, "color.ppm"), (1, "grey.pgm"), (2, "small.pgm")] {
        succeed(
            &folder,
            &format!("decode a.jpx back-{name} --layer {layer}"),
        );
        let read = |name: &str| fs::read(folder.join(name)).unwrap();
        assert!(read(name) == read(&format!("back-{name}")), "{name}");
    }
}

/// Coding options are those of every picture, and a codestream is kept.
#[test]
fn codestreams_are_kept_as_they_are() {
    let folder = with_pictures("jpx-write-codestreams");
    let none = GeneralEncodeMarkers::default();
    let samples = plane(5);
    let component = [GeneralEncodeComponent::new(8, false, &samples, WIDTH)];
    let options = GeneralEncodeOptions::default();
    let size = (WIDTH, HEIGHT);
    let fast = encoded(&component, size, &options.with_block_coder(HT), &none);
    let offsets = [100_i16];
    let part2 =
        GeneralEncodePart2::default().with_dc_offsets(GeneralEncodeDcOffsets::Signed16(&offsets));
    let extended = encoded(&component, size, &options, &none.with_part2(part2));
    fs::write(folder.join("fast.jhc"), &fast).unwrap();
    // The name says nothing of what is in it.
    fs::write(folder.join("extended"), &extended).unwrap();
    let level = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let picture = plane(3);
    let picture = [GeneralEncodeComponent::new(8, false, &picture, WIDTH)];
    let level = encoded(&picture, size, &level, &none);
    check(
        &folder,
        "--color grayscale --levels 1 fast.jhc extended grey.pgm a.jpx",
        &contents(vec![fast.clone(), extended, level], GREY),
    );
    succeed(&folder, "encode --color grayscale extended fast.jhc a.jpx");
    for layer in [0, 1] {
        succeed(
            &folder,
            &format!("decode a.jpx {layer}.pgm --layer {layer}"),
        );
        let read = fs::read(folder.join(format!("{layer}.pgm"))).unwrap();
        assert!(read == pnm("P5", WIDTH, HEIGHT, &samples), "{layer}");
    }
    // In a raw codestream or a file of one picture, it is not a picture.
    for name in ["b.jp2", "b.jph"] {
        let error = fail(
            &folder,
            &format!("encode --color grayscale extended {name}"),
        );
        assert!(error.contains("it is not a PGM"), "{error}");
    }
    let error = fail(
        &folder,
        "encode --color grayscale --levels 1 fast.jhc b.jpx",
    );
    assert!(error.contains("no option can say how"), "{error}");
}

#[test]
fn layers_are_shown_in_turn() {
    let folder = with_pictures("jpx-write-animation");
    let size = (WIDTH, HEIGHT);
    let streams = || vec![color(), grey(&plane(3), size), grey(&small(), (12, 8))];
    let headers = || vec![JpxLayerHeader::default(), in_space(GREY), in_space(GREY)];
    let set = |all: &[JpxInstruction]| JpxInstructionSet::new(all).unwrap();
    let shown = |time| JpxInstruction::default().with_life(Some(time));

    let mut plain = contents(streams(), SRGB);
    plain.layer_headers = headers();
    let sets = vec![set(&[shown(40), shown(40), shown(40)])];
    let (width, height) = (WIDTH as u32, HEIGHT as u32);
    let composition = JpxComposition::new(width, height, sets);
    plain.composition = Some(composition.with_repeats(None));
    check(
        &folder,
        "--time 40 --repeat forever color.ppm grey.pgm small.pgm a.jpx",
        &plain,
    );

    let mut placed = contents(streams(), SRGB);
    placed.layer_headers = headers();
    placed.composition = Some(
        JpxComposition::new(
            60,
            50,
            vec![
                set(&[shown(100)]),
                set(&[shown(250)
                    .with_offset((3, 4))
                    .with_crop(JpxCrop::new(8, 2, 20, 10))
                    .with_rotation(JpxRotation::new(1, true))
                    .with_persist(false)]),
                set(&[JpxInstruction::default()
                    .with_life(None)
                    .with_offset((30, 20))
                    .with_size((24, 16))
                    .with_rotation(JpxRotation::new(0, true))]),
            ],
        )
        .with_repeats(Some(2)),
    );
    let line = "--time 100 --canvas 60x50 --repeat 2 \
                --layer 1 --time 250 --at 3,4 --crop 8,2,20,10 --turn 90,flip --keep off \
                --layer 2 --time wait --at 30,20 --scale 24x16 --turn flip \
                color.ppm grey.pgm small.pgm a.jpx";
    check(&folder, line, &placed);

    // Each picture is as large as the canvas, and the second layer goes.
    succeed(&folder, &format!("encode {line}"));
    succeed(&folder, "decode a.jpx frame.png --frame all");
    let frames = names(&folder);
    let frames = frames.iter().filter(|name| name.starts_with("frame"));
    assert_eq!(frames.count(), 3);
    let read = |index: usize| {
        let file = fs::read(folder.join(format!("frame_{index}.png"))).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .unwrap();
        let mut samples = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut samples).unwrap();
        assert_eq!((info.width, info.height), (60, 50));
        samples
    };
    let point = |frame: &[u8], x: usize, y: usize| frame[4 * (60 * y + x)..][..4].to_vec();
    let [first, second, third] = [0, 1, 2].map(read);
    let source = planes();
    let picture = |x: usize, y: usize| {
        let samples = [0, 1, 2].map(|plane| source[plane][y * WIDTH + x]);
        [&samples[..], &[255]].concat()
    };
    assert_eq!(point(&first, 5, 6), picture(5, 6));
    assert_eq!(point(&first, 50, 6), [0; 4]);
    // Of a part of 20 by 10 from (8, 2): a quarter clockwise puts its bottom
    // left sample at the top left, and the exchange puts its top left there.
    let level = |x: usize, y: usize| {
        let sample = plane(3)[y * WIDTH + x];
        vec![sample, sample, sample, 255]
    };
    assert_eq!(point(&second, 3, 4), level(8, 2));
    assert_eq!(point(&second, 12, 4), level(8, 11));
    assert_eq!(point(&second, 3, 23), level(27, 2));
    assert_eq!(point(&second, 13, 4), picture(13, 4));
    assert_eq!(point(&third, 3, 4), picture(3, 4));
    assert_ne!(point(&third, 53, 35), [0; 4]);
    assert_eq!(point(&third, 54, 35), [0; 4]);

    fs::remove_file(folder.join("a.jpx")).unwrap();
    // Without a canvas the picture has room for every layer, as it is placed.
    let mut roomy = contents(vec![grey(&small(), (12, 8)); 2], GREY);
    let below = JpxInstruction::default()
        .with_offset((2, 9))
        .with_rotation(JpxRotation::new(3, false));
    let sets = vec![set(&[JpxInstruction::default(), below])];
    roomy.composition = Some(JpxComposition::new(12, 21, sets));
    check(
        &folder,
        "--layer 1 --at 2,9 --turn 270 small.pgm small.pgm a.jpx",
        &roomy,
    );
}

#[test]
fn several_codestreams_make_a_layer() {
    let folder = with_pictures("jpx-write-registered");
    let size = (WIDTH, HEIGHT);
    let samples = planes();
    for (name, plane) in ["r", "g", "b"].iter().zip(&samples) {
        fs::write(folder.join(format!("{name}.pgx")), pgx(plane)).unwrap();
    }
    let mut streams = samples.map(|plane| grey(&plane, size)).to_vec();
    streams.push(grey(&plane(3), size));
    let mut expected = contents(streams, SRGB);
    let layer = |numbers: std::ops::Range<u16>, mut header: JpxLayerHeader<'static>| {
        let one = |number| JpxRegisteredCodestream::new(number, (1, 1), (0, 0));
        header.registration = Some(JpxRegistration::new((1, 1), numbers.map(one).collect()));
        header
    };
    let mut defined = colors(3);
    defined.push(JpxChannelDefinition::new(3, 1, 0));
    expected.default_layer_header.channel_definitions = Some(defined);
    let mut second = in_space(GREY);
    second.channel_definitions = Some(colors(1));
    expected.layer_headers = vec![layer(0..4, JpxLayerHeader::default()), layer(3..4, second)];
    let line = "--layer 0 --codestreams 0,1,2,3 --color srgb \
                --channels 0=color:1,1=color:2,2=color:3,3=opacity \
                --layer 1 --codestreams 3 --color grayscale \
                r.pgx g.pgx b.pgx grey.pgm a.jpx";
    check(&folder, line, &expected);
    succeed(&folder, &format!("encode {line}"));
    succeed(&folder, "decode a.jpx a.png --layer 0");
    let file = fs::read(folder.join("a.png")).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(file))
        .read_info()
        .unwrap();
    let mut read = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut read).unwrap();
    let [red, green, blue] = planes();
    assert!(read == interleaved(&[red, green, blue, plane(3)]));

    // A layer is as large as the smallest of its codestreams.
    let line = "--layer 0 --codestreams 0,1 --channels 0=color:1,1=opacity --time 1 \
                grey.pgm small.pgm";
    succeed(&folder, &format!("encode {line} b.jpx"));
    let file = fs::read(folder.join("b.jpx")).unwrap();
    let file = read_jpx(&file, &JpxLimits::default()).unwrap();
    let composition = file.composition.as_ref().unwrap();
    assert_eq!((composition.width, composition.height), (12, 8));
    succeed(&folder, "decode b.jpx b.png --frame 0");
    let error = fail(&folder, &format!("encode --crop 5,0,8,8 {line} c.jpx"));
    assert!(error.contains("layer 0 is of 12x8"), "{error}");
    succeed(&folder, &format!("encode --crop 4,0,8,8 {line} c.jpx"));
    succeed(&folder, "decode c.jpx c.png --frame 0");
}

/// A channel that is no colour of the layer needs a definition: without one it
/// is another colour, which no reader can show.
#[test]
fn channels_beyond_the_colours_are_defined() {
    let folder = with_pictures("jpx-write-channels");
    let [red, green, blue] = planes();
    let samples = [red, green, blue, plane(3)];
    let four = samples.each_ref();
    let four = four.map(|plane| GeneralEncodeComponent::new(8, false, plane, WIDTH));
    let options = GeneralEncodeOptions::default();
    let markers = GeneralEncodeMarkers::default();
    let stream = encoded(&four, (WIDTH, HEIGHT), &options, &markers);
    fs::write(folder.join("four.j2k"), stream).unwrap();
    let before = names(&folder);
    for (line, message) in [
        (
            "--color srgb four.j2k",
            "layer 0, of four.j2k, has 4 channels, and its colourspace has 3",
        ),
        (
            "--color sycc four.j2k",
            "has 3; name another with --color, or say with --channels",
        ),
        (
            "--color grayscale four.j2k",
            "has 1; name another with --color, or say with --channels",
        ),
        (
            "--layer 0 --codestreams 0,1 grey.pgm grey.pgm",
            "has 2 channels",
        ),
        (
            "--layer 0 --codestreams 0,1 --channels 0=color:1,1=opacity \
             --layer 1 --codestreams 0,1 grey.pgm grey.pgm",
            "layer 1, of grey.pgm, has 2 channels",
        ),
    ] {
        let error = fail(&folder, &format!("encode {line} a.jpx"));
        assert!(error.contains(message), "{line}: {error}");
        assert_eq!(names(&folder), before, "{line}");
    }
    // A list may leave out a channel, which is then not shown, but no colour.
    let line = "encode --force --color srgb --channels 0=color:1,1=color:2";
    succeed(&folder, &format!("{line},2=color:3 four.j2k a.jpx"));
    succeed(&folder, "decode --force --layer 0 a.jpx a.ppm");
    let error = fail(&folder, &format!("{line},3=opacity four.j2k b.jpx"));
    assert!(error.contains("no channel for a colour"), "{error}");
    assert!(!folder.join("b.jpx").exists());

    let channels = "0=color:1,1=color:2,2=color:3,3=";
    for kind in ["opacity", "unspecified"] {
        succeed(
            &folder,
            &format!("encode --force --color srgb --channels {channels}{kind} four.j2k a.jpx"),
        );
        succeed(&folder, "decode --force a.jpx a.png --layer 0");
    }
    // A movie follows the same rule, in the same words.
    let before = names(&folder);
    for line in [
        "--color srgb four.j2k",
        "--color sycc four.j2k four.j2k",
        "--color grayscale four.j2k",
        "--color grayscale color.ppm",
    ] {
        let layer = fail(&folder, &format!("encode {line} b.jpx"));
        let frame = fail(&folder, &format!("encode --frame-rate 5 {line} b.mj2"));
        let (_, layer) = layer.split_once("layer 0, of ").unwrap();
        let (_, frame) = frame.split_once("cannot write b.mj2: ").unwrap();
        assert_eq!(layer.replacen(", has ", " has ", 1), frame, "{line}");
        assert!(frame.contains("say with --channels"), "{line}: {frame}");
        assert_eq!(names(&folder), before, "{line}");
    }
    for kind in ["opacity", "unspecified"] {
        succeed(
            &folder,
            &format!(
                "encode --force --frame-rate 5 --color srgb --channels {channels}{kind} four.j2k b.mj2"
            ),
        );
        succeed(&folder, "decode --force b.mj2 b.png --track 1 --frame 0");
    }
}

#[test]
fn a_layer_is_described() {
    let folder = with_pictures("jpx-write-description");
    let size = (WIDTH, HEIGHT);
    let samples = plane(3);
    let id = std::array::from_fn(|index| index as u8);
    let grid = |numerator, denominator, exponent| JpxGridResolution {
        vertical_numerator: numerator,
        vertical_denominator: denominator,
        horizontal_numerator: numerator,
        horizontal_denominator: denominator,
        vertical_exponent: exponent,
        horizontal_exponent: exponent,
    };
    let resolution = |capture, default_display| {
        Some(JpxResolution {
            capture,
            default_display,
        })
    };
    let layer = JpxMetadataPlace::LayerHeader(1);
    let raw = |data: &'static [u8]| JpxMetadata::Contents(data.into());
    let label = |text: &str| JpxMetadata::Label(text.to_owned());
    let mut expected = contents(vec![grey(&samples, size); 2], GREY);
    expected.default_layer_header.resolution = resolution(Some(grid(300, 254, 4)), None);
    let mut second = JpxLayerHeader::default();
    let profile = JpxColorMethod::AnyIcc(grey_profile().into());
    second.color_specifications = Some(vec![JpxColorSpecification::new(profile)]);
    second.resolution = resolution(Some(grid(300, 254, 4)), Some(grid(3, 1, 2)));
    expected.layer_headers = vec![JpxLayerHeader::default(), second];
    let file = JpxMetadataPlace::File;
    let shown = JpxMetadata::NumberList(vec![JpxEntity::RenderedResult]);
    let uuid = JpxMetadata::Identified {
        id,
        data: vec![7, 8].into(),
    };
    expected.metadata = vec![
        JpxMetadataBox::new(file, *b"asoc", JpxMetadata::Association),
        JpxMetadataBox::new(file, *b"nlst", shown).with_parent(0),
        JpxMetadataBox::new(file, *b"lbl ", label("Both")).with_parent(0),
        JpxMetadataBox::new(file, *b"xml ", raw(b"<a/>")),
        JpxMetadataBox::new(file, *b"jp2i", raw(b"<rights/>")),
        JpxMetadataBox::new(layer, *b"lbl ", label("Second")),
        JpxMetadataBox::new(layer, *b"xml ", raw(b"<b/>")),
        JpxMetadataBox::new(layer, *b"uuid", uuid),
    ];
    let line = "--label Both --xml x.xml --intellectual-property rights \
                --capture-resolution 300dpi \
                --layer 1 --icc-profile grey.icc --color any-icc --display-resolution 3e2 \
                --xml y.xml --label Second \
                --uuid 000102030405060708090a0b0c0d0e0f=data grey.pgm grey.pgm a.jpx";
    check(&folder, line, &expected);

    // A resolution of one layer alone is not that of the file.
    let mut expected = contents(vec![grey(&samples, size); 2], GREY);
    let mut first = JpxLayerHeader::default();
    first.resolution = resolution(Some(grid(5, 1, 0)), None);
    expected.layer_headers = vec![first, JpxLayerHeader::default()];
    check(
        &folder,
        "--layer 0 --capture-resolution 5 grey.pgm grey.pgm a.jpx",
        &expected,
    );
}

#[test]
fn the_colours_of_a_png_file_are_kept() {
    let folder = with_pictures("jpx-write-png");
    let write = |name: &str, color, samples: &[u8], palette: Option<(&[u8], &[u8])>| {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, WIDTH as u32, HEIGHT as u32);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        if let Some((colors, opacity)) = palette {
            encoder.set_palette(colors);
            encoder.set_trns(opacity);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(samples).unwrap();
        writer.finish().unwrap();
        fs::write(folder.join(name), out).unwrap();
    };
    let samples = [plane(0), plane(1), plane(2), plane(3)];
    let clear = interleaved(&samples);
    write("clear.png", png::ColorType::Rgba, &clear, None);
    let indices: Vec<_> = (0..WIDTH * HEIGHT).map(|at| (at % 2) as u8).collect();
    let (table, opacity) = ([10, 20, 30, 40, 50, 60], [70, 255]);
    let palette = Some((&table[..], &opacity[..]));
    write("indexed.png", png::ColorType::Indexed, &indices, palette);

    let four = encoded(
        &components(&samples),
        (WIDTH, HEIGHT),
        &GeneralEncodeOptions::default().with_component_transform(true),
        &GeneralEncodeMarkers::default(),
    );
    let mut defined = colors(3);
    defined.push(JpxChannelDefinition::new(3, 1, 0));
    let mut expected = contents(vec![four, color()], SRGB);
    expected.default_layer_header.channel_definitions = Some(defined.clone());
    let mut opaque = JpxLayerHeader::default();
    opaque.channel_definitions = Some(colors(3));
    expected.layer_headers = vec![JpxLayerHeader::default(), opaque];
    expected.baseline = true;
    check(&folder, "--baseline clear.png color.ppm a.jpx", &expected);
    for inputs in ["color.ppm clear.png", "clear.png color.ppm"] {
        let line = format!("encode --layer 0 --codestreams 0,1 {inputs} b.jpx");
        let error = fail(&folder, &line);
        assert!(error.contains("clear.png has opacity"), "{error}");
        assert!(!folder.join("b.jpx").exists());
    }

    let mut header = JpxCodestreamHeader::default();
    header.palette = Some(JpxPalette::new(
        2,
        vec![JpxSampleFormat::new(8, false); 4],
        vec![10, 20, 30, 70, 40, 50, 60, 255],
    ));
    let column = |column| JpxChannelSource::Palette {
        component: 0,
        column,
    };
    header.component_mapping = Some((0..4).map(column).collect());
    let stream = grey(&indices, (WIDTH, HEIGHT));
    let mut expected = contents(vec![stream.clone()], SRGB);
    expected.default_codestream_header = header.clone();
    expected.default_layer_header.channel_definitions = Some(defined);
    check(&folder, "--palette keep indexed.png a.jpx", &expected);
    // Only the first codestream has a palette of the two, when it is one of
    // a file with a codestream that has none.
    fs::write(folder.join("two.j2k"), color()).unwrap();
    expected.codestreams.push(JpxCodestreamSource::new(color()));
    expected.codestream_headers = vec![header, JpxCodestreamHeader::default()];
    expected.default_codestream_header = JpxCodestreamHeader::default();
    let mut opaque = JpxLayerHeader::default();
    opaque.channel_definitions = Some(colors(3));
    expected.layer_headers = vec![JpxLayerHeader::default(), opaque];
    check(
        &folder,
        "--palette keep --layer 1 --color srgb indexed.png two.j2k a.jpx",
        &expected,
    );
}

#[test]
fn what_makes_no_file_is_refused_and_leaves_none() {
    let folder = with_pictures("jpx-write-refused");
    fs::write(folder.join("in.pgx"), pgx(&plane(0))).unwrap();
    let stream = color();
    fs::write(folder.join("cut.j2k"), &stream[..stream.len() / 2]).unwrap();
    fs::write(folder.join("in.j2k"), &stream).unwrap();
    let before = names(&folder);
    for (line, message) in [
        // The command line contradicts itself.
        ("--layer 0 --layer 0 grey.pgm", "--layer 0 is given twice"),
        ("--layer 1 --label a grey.pgm", "layers 0 to 0"),
        ("--time 1 --time 2 grey.pgm", "--time is given twice"),
        ("--codestreams 0 grey.pgm", "comes after the --layer"),
        (
            "--layer 1 --codestreams 0 grey.pgm grey.pgm",
            "every layer from --layer 0",
        ),
        (
            "--layer 0 --codestreams 0 --layer 1 --time 1 grey.pgm grey.pgm",
            "every layer from --layer 0",
        ),
        ("--layer 0 --codestreams 0,2 grey.pgm in.pgx", "no input 2"),
        (
            "--layer 0 --color srgb --icc-profile grey.icc grey.pgm",
            "--icc-profile goes with",
        ),
        ("--repeat 255 grey.pgm", "forever or 0 to 254"),
        ("--time 2147483647 grey.pgm", "wait or 0 to"),
        ("--turn 45 grey.pgm", "is not one of 0, 90"),
        ("--turn flip,90 grey.pgm", "DEGREES,flip"),
        ("--keep yes grey.pgm", "is not one of on"),
        ("--crop 30,0,11,2 grey.pgm", "does not have all"),
        ("--crop 0,0,0,2 grey.pgm", "does not have all"),
        ("--scale 0x2 grey.pgm", "leaves nothing"),
        ("--canvas 0x5 grey.pgm", "no width or no height"),
        // So do the file and the pictures.
        ("in.pgx", "choose a --color"),
        ("in.j2k", "choose a --color"),
        ("--color unspecified in.j2k", "has a colour"),
        ("--color srgb grey.pgm", "colour"),
        ("--channels 0=application grey.pgm", "no channel of that"),
        ("--channels 1=color:1 grey.pgm", "channel"),
        (
            "--uuid-info 000102030405060708090a0b0c0d0e0f=u grey.pgm",
            "--uuid-info is for",
        ),
        ("--color srgb cut.j2k", "cut.j2k"),
        ("x.xml", "it is not a PGM"),
        ("missing.pgm", "missing.pgm"),
        ("--xml missing.xml grey.pgm", "missing.xml"),
        ("--max-output-bytes 20 grey.pgm", "grey.pgm"),
        (
            "--baseline --layer 0 --codestreams 1 --layer 1 --codestreams 0 grey.pgm grey.pgm",
            "first codestream alone",
        ),
    ] {
        let error = fail(&folder, &format!("encode {line} a.jpx"));
        assert!(error.contains(message), "{line}: {error}");
        assert_eq!(names(&folder), before, "{line}");
    }
    for line in [
        "--layer 0 grey.pgm a.jp2",
        "--time 5 grey.pgm a.j2k",
        "--label a --format jph grey.pgm a.jpx",
    ] {
        let error = fail(&folder, &format!("encode {line}"));
        assert!(error.contains("is for JPX files"), "{line}: {error}");
        assert_eq!(names(&folder), before, "{line}");
    }

    // A file that is there stays until another takes its place, and an input
    // is never the output.
    fs::write(folder.join("a.jpx"), "old").unwrap();
    let old = || fs::read(folder.join("a.jpx")).unwrap() == b"old";
    let error = fail(&folder, "encode grey.pgm a.jpx");
    assert!(error.contains("a.jpx") && old(), "{error}");
    fail(&folder, "encode --force in.j2k a.jpx");
    assert!(old());
    for line in [
        "--force --format jpx grey.pgm small.pgm small.pgm",
        "--force --format jpx --layer 0 --xml x.xml grey.pgm x.xml",
        "--force --format jpx --layer 0 --color icc --icc-profile grey.icc grey.pgm grey.icc",
    ] {
        let error = fail(&folder, &format!("encode {line}"));
        assert!(error.contains("is the input"), "{line}: {error}");
    }
    succeed(&folder, "encode --force grey.pgm a.jpx");
    assert!(!old());
}

const TOO_MANY_ENTRIES: &str = "at most 1048576 entries together";

/// What is said of every layer counts for each of them.
#[test]
fn a_file_has_a_bounded_number_of_entries() {
    let folder = with_pictures("jpx-write-entries");
    let before = names(&folder);
    // A layer of each picture has 1000 channels and 7 entries more. Windows
    // starts a program with at most 32,767 characters.
    let channels = (0..1000).map(|channel| format!("{channel}=color:{}", channel + 1));
    let channels = channels.collect::<Vec<_>>().join(",");
    let line = |count| {
        let pictures = "small.pgm ".repeat(count);
        format!("encode --channels {channels} {pictures}a.jpx")
    };
    let error = fail(&folder, &line(1100));
    assert!(error.contains(TOO_MANY_ENTRIES), "{error}");
    let error = fail(&folder, &line(1000));
    assert!(!error.contains(TOO_MANY_ENTRIES), "{error}");
    assert_eq!(names(&folder), before);
}

/// So do the channels that a layer has without `--channels`. That takes a
/// longer line than Windows starts a program with: only the options say which
/// codestreams a layer has, and no file does.
#[cfg(unix)]
#[test]
fn a_file_has_a_bounded_number_of_implied_entries() {
    let folder = with_pictures("jpx-write-implied-entries");
    // 1000 channels of a layer, defined since the first layer's are. The
    // command does not know how many colours this profile has.
    let mut profile = grey_profile();
    profile[16..20].copy_from_slice(b"none");
    fs::write(folder.join("none.icc"), profile).unwrap();
    let before = names(&folder);
    let codestreams = ["0"; 1000].join(",");
    let layers = (1..=530).map(|n| format!(" --layer {n} --codestreams {codestreams}"));
    let layers = layers.collect::<String>();
    let first = "--color icc --icc-profile none.icc --layer 0 --codestreams 0 --channels 0=opacity";
    let error = fail(&folder, &format!("encode {first}{layers} grey.pgm a.jpx"));
    assert!(error.contains(TOO_MANY_ENTRIES), "{error}");
    assert_eq!(names(&folder), before);
}

/// `decode` names its options for JPX files only where they are of use.
#[test]
fn advice_on_jpx_files_is_given_where_it_helps() {
    let folder = with_pictures("jpx-write-advice");
    succeed(&folder, "encode grey.pgm a.jpx");
    let advised = |line: &str| fail(&folder, line).contains("--codestream, --layer or");
    assert!(advised("decode a.jpx a.png"));
    // The same file, which says that it is a JP2 file too.
    let both = |name: &str| {
        let file = fs::read(folder.join(name)).unwrap();
        let end = 12 + u32::from_be_bytes(*file[12..].first_chunk().unwrap()) as usize;
        let mut both = [&file[..end], b"jp2 ", &file[end..]].concat();
        both[12..16].copy_from_slice(&(end as u32 - 12 + 4).to_be_bytes());
        fs::write(folder.join(name), both).unwrap();
    };
    both("a.jpx");
    succeed(&folder, "decode a.jpx a.png");
    assert!(!advised("decode a.jpx b.png --max-output-samples 5"));
    // Nor is a file of several codestreams rendered as a JP2 file.
    succeed(&folder, "encode grey.pgm small.pgm two.jpx");
    both("two.jpx");
    assert!(advised("decode two.jpx b.png"));
    assert!(!advised("decode two.jpx b.png --max-output-samples 5"));
    succeed(&folder, "decode two.jpx b.png --components 0");
    succeed(&folder, "decode two.jpx c.png --layer 1");
}
