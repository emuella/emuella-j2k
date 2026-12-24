//! Layers of files made by hand, box by box. Every expected sample is worked
//! from the clause that a test names, apart from the few that are compared with
//! the JP2 route.

use super::channels::{floating_point, power_of_two};
use super::*;
use crate::part2_decode_tests as part2;
use alloc::vec;

pub(in crate::jpx) fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = (contents.len() as u32 + 8).to_be_bytes();
    [&length[..], kind, contents].concat()
}

/// Big-endian 16-bit fields.
pub(in crate::jpx) fn words(fields: &[u16]) -> Vec<u8> {
    fields
        .iter()
        .flat_map(|field| field.to_be_bytes())
        .collect()
}

/// Precision, sign, subsampling, and the samples row by row.
pub(in crate::jpx) type Plane<'a> = (u8, bool, (u8, u8), &'a [i64]);

/// Full-size unsigned samples.
pub(in crate::jpx) fn plane(bits: u8, samples: &[i64]) -> Plane<'_> {
    (bits, false, (1, 1), samples)
}

/// Full-size signed samples.
pub(in crate::jpx) fn signed(bits: u8, samples: &[i64]) -> Plane<'_> {
    (bits, true, (1, 1), samples)
}

/// A codestream, and the boxes that state its size and its sample formats.
pub(in crate::jpx) struct Stream {
    pub(in crate::jpx) bytes: Vec<u8>,
    pub(in crate::jpx) image: Vec<u8>,
}

impl Stream {
    pub(in crate::jpx) fn coded(
        (width, height): (u32, u32),
        planes: &[Plane<'_>],
        change: impl Fn(GeneralEncodeImage<'_>) -> GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
    ) -> Self {
        let samples = planes
            .iter()
            .map(|(bits, _, _, samples)| {
                let bytes = usize::from(bits.div_ceil(8));
                samples
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes()[..bytes].to_vec())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let components = planes
            .iter()
            .zip(&samples)
            .map(|(&(bits, signed, (across, down), _), samples)| {
                let stride = width.div_ceil(across.into()) as usize * usize::from(bits.div_ceil(8));
                GeneralEncodeComponent::new(bits, signed, samples, stride)
                    .with_separation(across, down)
            })
            .collect::<Vec<_>>();
        let image = change(GeneralEncodeImage::new(width, height, &components));
        let depth = |&(bits, signed, _, _): &Plane<'_>| (bits - 1) | if signed { 0x80 } else { 0 };
        let depths = planes.iter().map(depth).collect::<Vec<_>>();
        Self {
            bytes: encode_general(&image, options).unwrap(),
            image: image_header((width, height), &depths),
        }
    }

    pub(in crate::jpx) fn new(size: (u32, u32), planes: &[Plane<'_>]) -> Self {
        Self::coded(
            size,
            planes,
            |image| image,
            &GeneralEncodeOptions::default(),
        )
    }
}

pub(in crate::jpx) fn image_header((width, height): (u32, u32), depths: &[u8]) -> Vec<u8> {
    let same = depths.iter().all(|depth| *depth == depths[0]);
    let depth = if same { depths[0] } else { 255 };
    let size = [height.to_be_bytes(), width.to_be_bytes()].concat();
    let count = depths.len() as u8;
    let mut boxes = boxed(b"ihdr", &[&size[..], &[0, count, depth, 7, 0, 0]].concat());
    if !same {
        boxes.extend(boxed(b"bpcc", depths));
    }
    boxes
}

/// A colour specification box of the enumerated method.
pub(in crate::jpx) fn space(number: u8) -> Vec<u8> {
    boxed(b"colr", &[1, 0, 1, 0, 0, 0, number])
}

pub(in crate::jpx) fn definitions(entries: &[[u16; 3]]) -> Vec<u8> {
    let count = [entries.len() as u16];
    boxed(b"cdef", &[words(&count), words(&entries.concat())].concat())
}

pub(in crate::jpx) fn formats(entries: &[[u16; 2]]) -> Vec<u8> {
    let count = [entries.len() as u16];
    boxed(b"pxfm", &[words(&count), words(&entries.concat())].concat())
}

/// The distance of the layer's grid points, and for each codestream its number,
/// the distance of its own points and its offset.
pub(in crate::jpx) fn registration(grid: (u16, u16), codestreams: &[(u16, [u8; 4])]) -> Vec<u8> {
    let mut contents = words(&[grid.0, grid.1]);
    for (number, place) in codestreams {
        contents.extend(words(&[*number]));
        contents.extend(place);
    }
    boxed(b"creg", &contents)
}

/// The Reader Requirements box of a file that uses `features`.
pub(in crate::jpx) fn requirements(features: &[u16]) -> Vec<u8> {
    let mut contents = vec![1, 0x80, 0x80];
    contents.extend(words(&[features.len() as u16]));
    for feature in features {
        contents.extend(words(&[*feature]));
        contents.push(0x80);
    }
    contents.extend([0, 0]);
    boxed(b"rreq", &contents)
}

pub(in crate::jpx) fn start(minor_version: u8, features: &[u16]) -> Vec<u8> {
    let version = [0, 0, 0, minor_version];
    [
        boxed(b"jP  ", &[13, 10, 0x87, 10]),
        boxed(b"ftyp", &[&b"jpx "[..], &version, b"jpx "].concat()),
        requirements(features),
    ]
    .concat()
}

/// A file whose one codestream is its one layer, with `header` in its JP2
/// Header box after the image header.
pub(in crate::jpx) fn one(features: &[u16], stream: &Stream, header: &[Vec<u8>]) -> Vec<u8> {
    [
        start(1, features),
        boxed(b"jp2h", &[&stream.image[..], &header.concat()].concat()),
        boxed(b"jp2c", &stream.bytes),
    ]
    .concat()
}

/// A file of several codestreams, each with its own header that ends with the
/// boxes beside it, and one layer with the boxes of `layer`.
pub(in crate::jpx) fn several(
    features: &[u16],
    streams: &[(&Stream, Vec<u8>)],
    layer: &[Vec<u8>],
) -> Vec<u8> {
    let mut file = start(1, features);
    file.extend(boxed(
        b"jp2h",
        &[&streams[0].0.image[..], &space(17)].concat(),
    ));
    for (stream, own) in streams {
        file.extend(boxed(b"jpch", &[&stream.image[..], own].concat()));
    }
    file.extend(boxed(b"jplh", &layer.concat()));
    for (stream, _) in streams {
        file.extend(boxed(b"jp2c", &stream.bytes));
    }
    file
}

pub(in crate::jpx) fn colours(boxes: &[Vec<u8>]) -> Vec<u8> {
    boxed(b"cgrp", &boxes.concat())
}

pub(in crate::jpx) fn render_with(file: &[u8], options: &DecodeOptions) -> Result<Image> {
    let jpx = read_jpx(file, &JpxLimits::default())?;
    decode_jpx_layer(&jpx, 0, options)
}

pub(in crate::jpx) fn render(file: &[u8]) -> Result<Image> {
    render_with(file, &DecodeOptions::default())
}

/// The samples of each channel of an image.
pub(in crate::jpx) fn samples(image: &Image) -> Vec<Vec<i64>> {
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar samples");
    };
    planes
        .iter()
        .zip(&image.component_info)
        .map(|(plane, info)| {
            assert_eq!(
                (info.width, info.height),
                (image.info.width, image.info.height)
            );
            plane
                .chunks(info.sample_format.bytes_per_sample())
                .map(|sample| native_value(sample, false))
                .collect()
        })
        .collect()
}

#[track_caller]
pub(in crate::jpx) fn shows(
    file: &[u8],
    model: ColorModel,
    size: (u32, u32),
    expected: &[&[i64]],
) -> Image {
    let image = render(file).unwrap();
    assert_eq!(image.info.color_model, model);
    assert_eq!((image.info.width, image.info.height), size);
    assert_eq!(samples(&image), expected);
    image
}

/// The precision of each channel of an image.
pub(in crate::jpx) fn precisions(image: &Image) -> Vec<u8> {
    let info = image.component_info.iter();
    info.map(|info| info.sample_format.bits_per_sample)
        .collect()
}

#[track_caller]
pub(in crate::jpx) fn unsupported_by<T: core::fmt::Debug>(result: Result<T>, expected: &str) {
    match result {
        Err(J2kError::Unsupported { detail, .. }) if detail.contains(expected) => {}
        other => panic!("{other:?}"),
    }
}

#[track_caller]
pub(in crate::jpx) fn invalid_by<T: core::fmt::Debug>(result: Result<T>, expected: &str) {
    match result {
        Err(J2kError::InvalidInput { message, .. }) if message.contains(expected) => {}
        other => panic!("{other:?}"),
    }
}

/// M.11.7.7: the area of a codestream runs from its offset for a step a point,
/// and a point of the layer shows the codestream's point nearest to it.
#[test]
fn an_axis_covers_whole_points_that_show_the_nearest_of_its_own() {
    let shown = |size, grid, step, offset| {
        let place = Placement {
            size,
            grid,
            step,
            offset,
        };
        let points = 0..place.extent() as u32;
        points.map(|point| place.shown(point)).collect::<Vec<_>>()
    };
    assert_eq!(shown(3, 1, 1, 0), [0, 1, 2]);
    // Twice, one and a half times and two thirds of the points.
    assert_eq!(shown(2, 5, 10, 0), [0, 0, 1, 1]);
    assert_eq!(shown(2, 2, 3, 0), [0, 1, 1]);
    assert_eq!(shown(3, 3, 2, 0), [0, 1]);
    // From 2 to 14, in points 3 apart. The one before the area shows its edge.
    assert_eq!(shown(3, 3, 4, 2), [0, 0, 1, 2, 2]);
    // Half the points, each between two of the layer.
    assert_eq!(shown(4, 2, 4, 1), [0, 0, 1, 1, 2, 2, 3, 3, 3]);
    // From 5 to 7, which ends within the first point.
    assert_eq!(shown(1, 9, 2, 5), [0]);
}

#[test]
fn codestreams_of_a_layer_are_scaled_shifted_and_cut_to_what_they_share() {
    // Grey, 7 by 2, and an opacity of 3 by 2 that covers 5 by 2 of its points.
    let grey = Stream::new(
        (7, 2),
        &[plane(
            8,
            &[10, 11, 12, 13, 14, 15, 16, 20, 21, 22, 23, 24, 25, 26],
        )],
    );
    let opacity = Stream::new((3, 2), &[plane(4, &[1, 2, 3, 4, 5, 6])]);
    let place = [(0, [3, 3, 0, 0]), (1, [4, 2, 2, 0])];
    let file = several(
        &[9, 21, 32],
        &[(&grey, vec![]), (&opacity, vec![])],
        &[registration((3, 3), &place), boxed(b"opct", &[0])],
    );
    let g: &[i64] = &[10, 11, 12, 13, 14, 20, 21, 22, 23, 24];
    let a: &[i64] = &[1, 1, 2, 3, 3, 4, 4, 5, 6, 6];
    let image = shows(&file, ColorModel::Rgba, (5, 2), &[g, g, g, a]);
    assert_eq!(precisions(&image), [8, 8, 8, 4]);
}

#[test]
fn a_layer_takes_channels_and_palettes_from_several_codestreams() {
    // Red and green are of two palette columns, of 8 bits and 12, that one
    // component selects from. Blue is a component between two unused ones.
    let first = Stream::new((2, 1), &[plane(2, &[1, 2])]);
    let second = Stream::new(
        (2, 1),
        &[plane(8, &[7, 7]), plane(5, &[30, 3]), plane(8, &[9, 9])],
    );
    let palette = [
        boxed(
            b"pclr",
            &[0, 3, 2, 7, 11, 5, 0, 6, 50, 1, 0, 250, 0x0f, 0xff],
        ),
        boxed(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1]),
    ]
    .concat();
    let aligned =
        |numbers: [u16; 2]| registration((1, 1), &numbers.map(|number| (number, [1, 1, 0, 0])));
    let streams = [(&first, palette), (&second, vec![])];
    let layer = [
        aligned([0, 1]),
        definitions(&[
            [0, 0, 1],
            [1, 0, 2],
            [3, 0, 3],
            [2, 0xffff, 0xffff],
            [4, 0xffff, 0],
        ]),
        colours(&[space(16)]),
    ];
    let image = shows(
        &several(&[21], &streams, &layer),
        ColorModel::Rgb,
        (2, 1),
        &[&[50, 250], &[256, 4095], &[30, 3]],
    );
    assert_eq!(precisions(&image), [8, 12, 5]);

    // With the box's entries exchanged, the second codestream's channels are 0
    // to 2.
    let layer = [
        aligned([1, 0]),
        definitions(&[
            [3, 0, 1],
            [4, 0, 2],
            [1, 0, 3],
            [0, 0xffff, 0],
            [2, 0xffff, 0],
        ]),
        colours(&[space(16)]),
    ];
    shows(
        &several(&[21], &streams, &layer),
        ColorModel::Rgb,
        (2, 1),
        &[&[50, 250], &[256, 4095], &[30, 3]],
    );

    // A codestream that is there twice has two sets of channels.
    let layer = [
        registration((2, 2), &[(1, [2, 2, 0, 0]), (1, [2, 2, 1, 0])]),
        definitions(&[
            [0, 0xffff, 0],
            [1, 0, 1],
            [2, 0xffff, 0],
            [3, 0xffff, 0],
            [4, 1, 0],
            [5, 0xffff, 0],
        ]),
    ];
    let grey: &[i64] = &[30, 3];
    shows(
        &several(&[9, 21], &streams, &layer),
        ColorModel::Rgba,
        (2, 1),
        &[grey, grey, grey, &[30, 30]],
    );
}

#[test]
fn a_codestream_without_a_registration_is_a_layer_by_itself() {
    let first = Stream::new((2, 1), &[plane(8, &[1, 2])]);
    // From column 1 on, where the first sample of a component of every second
    // column is in column 2.
    let second = Stream::coded(
        (4, 1),
        &[(8, false, (2, 1), &[5, 6])],
        |image| image.with_origin(1, 0),
        &GeneralEncodeOptions::default(),
    );
    let file = [
        start(1, &[2]),
        boxed(b"jp2h", &[&first.image[..], &space(17)].concat()),
        boxed(b"jpch", &[]),
        boxed(b"jpch", &second.image),
        boxed(b"jp2c", &first.bytes),
        boxed(b"jp2c", &second.bytes),
    ]
    .concat();
    let jpx = read_jpx(&file, &JpxLimits::default()).unwrap();
    let options = DecodeOptions::default();
    let layer = |layer| decode_jpx_layer(&jpx, layer, &options);
    assert_eq!(samples(&layer(0).unwrap()), [[1, 2]]);
    assert_eq!(samples(&layer(1).unwrap()), [[5, 5, 5, 6]]);
    assert!(matches!(
        layer(2),
        Err(J2kError::InvalidParameter {
            parameter: "layer",
            ..
        })
    ));
}

#[test]
fn registrations_that_place_nothing_certain_are_refused() {
    let first = Stream::new((2, 1), &[plane(8, &[1, 2])]);
    let place = |grid, step| {
        let codestreams = [(0, [1, 1, 0, 0]), (1, step)];
        let layer = [registration(grid, &codestreams), boxed(b"opct", &[0])];
        several(&[9, 21], &[(&first, vec![]), (&first, vec![])], &layer)
    };
    render(&place((1, 1), [1, 1, 0, 0])).unwrap();
    for (grid, step) in [((1, 1), [0, 1, 0, 0]), ((1, 1), [1, 0, 0, 0])] {
        invalid_by(render(&place(grid, step)), "no distance");
    }
    // No offset is below a distance of 0.
    invalid_by(render(&place((0, 1), [1, 1, 0, 0])), "not below the size");
    invalid_by(render(&place((1, 0), [1, 1, 0, 0])), "not below the size");
    for origin in [(1, 0), (0, 1)] {
        let moved = Stream::coded(
            (2, 1),
            &[plane(8, &[1, 2])],
            |image| image.with_origin(origin.0, origin.1),
            &GeneralEncodeOptions::default(),
        );
        let layer = registration((1, 1), &[(0, [1, 1, 0, 0])]);
        unsupported_by(
            render(&several(&[2], &[(&moved, vec![])], &[layer])),
            "does not begin at the origin",
        );
    }
    // A CRG marker segment moves components too.
    let mut moved = Stream::new(
        (2, 1),
        &[plane(8, &[1, 2]), plane(8, &[3, 4]), plane(8, &[5, 6])],
    );
    let still = moved.bytes.clone();
    jp2_header_validation_tests::insert_crg(&mut moved.bytes, [0; 6]);
    render(&one(&[5], &moved, &[space(16)])).unwrap();
    moved.bytes = still;
    jp2_header_validation_tests::insert_crg(&mut moved.bytes, [0, 0, 1, 0, 0, 0]);
    unsupported_by(
        render(&one(&[5], &moved, &[space(16)])),
        "component registration",
    );
}

#[test]
fn definitions_give_channels_their_colours_and_opacity() {
    let stream = Stream::new(
        (2, 1),
        &[
            plane(8, &[1, 2]),
            plane(8, &[3, 4]),
            plane(8, &[5, 6]),
            plane(8, &[7, 8]),
        ],
    );
    let file = |entries: &[[u16; 3]]| one(&[5, 9], &stream, &[space(16), definitions(entries)]);
    let all: [&[i64]; 4] = [&[5, 6], &[1, 2], &[3, 4], &[7, 8]];
    let order = [[0, 0, 2], [1, 0, 3], [2, 0, 1]];
    let with = |more: &[[u16; 3]]| file(&[&order[..], more].concat());
    shows(&with(&[[3, 1, 0]]), ColorModel::Rgba, (2, 1), &all);
    shows(
        &with(&[[3, 2, 0]]),
        ColorModel::RgbaPremultiplied,
        (2, 1),
        &all,
    );
    // The opacity of each colour, when it is one channel for all of them.
    shows(
        &with(&[[3, 1, 1], [3, 1, 2], [3, 1, 3]]),
        ColorModel::Rgba,
        (2, 1),
        &all,
    );
    shows(&with(&[[3, 0xffff, 0]]), ColorModel::Rgb, (2, 1), &all[..3]);
    shows(&with(&[]), ColorModel::Rgb, (2, 1), &all[..3]);

    unsupported_by(render(&with(&[[3, 1, 1]])), "differs between colours");
    unsupported_by(
        render(&with(&[[3, 1, 1], [3, 1, 2], [3, 2, 3]])),
        "differs between colours",
    );
    unsupported_by(
        render(&with(&[[3, 0, 1]])),
        "several channels of one colour",
    );
    unsupported_by(
        render(&with(&[[3, 1, 0], [0, 1, 0]])),
        "several channels of one colour",
    );
    unsupported_by(render(&with(&[[3, 0, 0]])), "whole image");
    unsupported_by(render(&with(&[[3, 1, 0xffff]])), "no colour");
    unsupported_by(render(&with(&[[3, 0, 4]])), "does not have");
    invalid_by(render(&with(&[[4, 0xffff, 0]])), "does not have");
    invalid_by(render(&file(&order[..2])), "no channel for a colour");
}

#[test]
fn an_opacity_box_gives_the_last_channel_or_a_key() {
    let stream = Stream::new(
        (3, 1),
        &[
            plane(8, &[1, 2, 3]),
            signed(12, &[-5, 9, -5]),
            plane(8, &[7, 7, 7]),
        ],
    );
    let file = |contents: &[u8]| {
        let layer = [boxed(b"opct", contents), colours(&[space(16)])];
        several(&[11], &[(&stream, vec![])], &layer)
    };
    // Every channel is to have the value of the key, and -5 is ffb of 12 bits.
    // For their colours, the samples are parts of 255 and of 2047 in 12 bits.
    let key = |rest: &[u8]| file(&[&[2, 3][..], rest].concat());
    let image = shows(
        &key(&[3, 0xff, 0xfb, 7]),
        ColorModel::Rgba,
        (3, 1),
        &[&[16, 32, 48], &[0, 18, 0], &[112; 3], &[4095, 4095, 0]],
    );
    assert_eq!(precisions(&image), [12; 4]);
    invalid_by(render(&key(&[3, 0x0f, 0xfb, 7])), "precision does not hold");
    invalid_by(render(&key(&[3, 0xff, 0xfb])), "fewer bytes");
    invalid_by(render(&key(&[3, 0xff, 0xfb, 7, 0])), "more bytes");
    invalid_by(render(&file(&[2, 1, 3])), "one value for each");

    let grey: &[i64] = &[1, 2, 3];
    let stream = Stream::new((3, 1), &[plane(8, grey), signed(8, &[1, 2, 3])]);
    let last = [boxed(b"opct", &[0])];
    invalid_by(
        render(&several(&[9], &[(&stream, vec![])], &last)),
        "signed samples",
    );
    let stream = Stream::new((3, 1), &[plane(8, &[1, 2, 3]), plane(3, &[7, 0, 5])]);
    for (kind, model) in [(0, ColorModel::Rgba), (1, ColorModel::RgbaPremultiplied)] {
        let layer = [boxed(b"opct", &[kind])];
        let file = several(&[9 + u16::from(kind)], &[(&stream, vec![])], &layer);
        shows(&file, model, (3, 1), &[grey, grey, grey, &[7, 0, 5]]);
    }
    // One channel cannot be colour and opacity.
    let stream = Stream::new((3, 1), &[plane(8, &[1, 2, 3])]);
    let file = several(&[9], &[(&stream, vec![])], &[boxed(b"opct", &[0])]);
    invalid_by(render(&file), "no channel for a colour");
}

/// A key is compared with what the palette gives, not with what selects it.
#[test]
fn a_key_is_of_palette_values() {
    let stream = Stream::new((3, 1), &[plane(2, &[0, 1, 2])]);
    let own = [
        boxed(b"pclr", &[0, 3, 1, 7, 2, 60, 2]),
        boxed(b"cmap", &[0, 0, 1, 0]),
    ]
    .concat();
    let layer = [boxed(b"opct", &[2, 1, 2])];
    let grey: &[i64] = &[2, 60, 2];
    shows(
        &several(&[11], &[(&stream, own)], &layer),
        ColorModel::Rgba,
        (3, 1),
        &[grey, grey, grey, &[0, 255, 0]],
    );
}

fn grey_of(planes: &[Plane<'_>], boxes: &[Vec<u8>]) -> Result<Image> {
    let stream = Stream::new((planes[0].3.len() as u32, 1), planes);
    let header = [&[space(17)][..], boxes].concat();
    render(&one(&[5, 80, 81, 82], &stream, &header))
}

#[track_caller]
fn grey_shows(planes: &[Plane<'_>], boxes: &[Vec<u8>], bits: u8, expected: &[i64]) {
    let image = grey_of(planes, boxes).unwrap();
    assert_eq!(image.info.color_model, ColorModel::Grayscale);
    assert_eq!(precisions(&image), [bits]);
    assert_eq!(samples(&image), [expected]);
}

/// M.11.7.8 and Table M.24bis. An intensity of 1 is 65535 of 16 bits.
#[test]
fn pixel_formats_make_numbers_of_samples() {
    let format = |format: u16| [formats(&[[0, format]])];
    // Integers, of which the greatest is the nominal one. Signed ones below 0
    // are clipped.
    grey_shows(&[plane(9, &[0, 300, 511])], &format(0), 9, &[0, 300, 511]);
    let below = &[signed(8, &[-128, -1, 0, 1, 127])];
    for boxes in [&format(0)[..], &[]] {
        // 255 / 127 is 2.008.
        grey_shows(below, boxes, 8, &[0, 0, 0, 2, 255]);
    }
    // Six fractional bits of ten: 64 is 1. Greater ones are clipped.
    let fixed = 0x3000 | 6;
    grey_shows(
        &[plane(10, &[0, 16, 63, 64, 1023])],
        &format(fixed),
        16,
        &[0, 16384, 64511, 65535, 65535],
    );
    grey_shows(
        &[signed(10, &[-512, -1, 16, 64])],
        &format(fixed),
        16,
        &[0, 0, 16384, 65535],
    );
    // A sign, five bits of exponent about 15, and six of mantissa.
    let floating = |exponent: i64, mantissa: i64| (exponent << 6) | mantissa;
    let numbers = [
        0,
        // 2^-15, the greatest number that has no implicit bit, is 1.999.
        floating(0, 32),
        floating(1, 0),
        // 1.5 times 2^-3, and then 1, 1.5 and infinity.
        floating(12, 32),
        floating(15, 0),
        floating(15, 32),
        floating(31, 0),
    ];
    let expected = [0, 2, 4, 12288, 65535, 65535, 65535];
    grey_shows(&[plane(12, &numbers)], &format(0x4000 | 6), 16, &expected);
    // The same bits in signed samples, and those of -1 and minus infinity.
    let below = [
        floating(12, 32),
        floating(15, 0) - 2048,
        floating(31, 0) - 2048,
    ];
    grey_shows(
        &[signed(12, &below)],
        &format(0x4000 | 6),
        16,
        &[12288, 0, 0],
    );
    let nan = grey_of(&[plane(12, &[floating(31, 1)])], &format(0x4000 | 6));
    unsupported_by(nan, "not a number");
    // Twenty bits of mantissa and six of exponent about 31: 0.75.
    let wide = (30 << 20) | (1 << 19);
    grey_shows(
        &[plane(27, &[wide, 31 << 20])],
        &format(0x4000 | 20),
        16,
        &[49151, 65535],
    );

    for (stated, message) in [
        (0x3000 | 13, "more bits"),
        (0x4000 | 11, "more bits"),
        (0x1000, "no channel of exponents"),
    ] {
        invalid_by(grey_of(&[plane(12, &[1])], &format(stated)), message);
    }
    // All 12 bits may be fractional, and ten may be mantissa.
    grey_shows(&[plane(12, &[1024])], &format(0x3000 | 12), 16, &[16384]);
    // With one bit of exponent, its values are for zero and for infinity.
    grey_shows(
        &[plane(12, &[0, 1024])],
        &format(0x4000 | 10),
        16,
        &[0, 65535],
    );
    let two = [plane(8, &[1]), plane(8, &[1])];
    let given = [definitions(&[[0, 0, 1], [1, 0xffff, 0]])];
    let with = |entries: &[[u16; 2]]| grey_of(&two, &[&given[..], &[formats(entries)]].concat());
    with(&[[1, 0], [0, 0]]).unwrap();
    invalid_by(with(&[[0, 0], [2, 0]]), "does not have");
    invalid_by(with(&[[0, 0], [0, 0]]), "more than one");
    invalid_by(with(&[[1, 0]]), "no entry for a channel");
}

/// M.11.7.8: the number is the mantissa times 2 to the power of the exponent
/// less 136.
#[test]
fn a_mantissa_has_the_exponent_of_its_colour_or_of_the_image() {
    // 100 / 128, 512 / 512, 3 / 2 and one too small to see.
    let mantissas = plane(10, &[100, 512, 3, 1023]);
    let exponents = plane(8, &[129, 127, 135, 0]);
    let split = formats(&[[0, 0x1000], [1, 0x2000]]);
    let expected = [51199, 65535, 65535, 0];
    // The kind that is stated for the exponent is ignored.
    for (kind, association, own) in [(0, 1, 1), (0, 0, 1), (1, 1, 1), (2, 0, 1), (0xffff, 0, 1)] {
        let defined = definitions(&[[0, 0, own], [1, kind, association]]);
        grey_shows(
            &[mantissas, exponents],
            &[defined, split.clone()],
            16,
            &expected,
        );
    }
    let refused = |association| {
        let defined = definitions(&[[0, 0, 1], [1, 0, association]]);
        grey_of(&[mantissas, exponents], &[defined, split.clone()])
    };
    invalid_by(refused(2), "no channel of exponents");
    invalid_by(refused(0xffff), "no channel of exponents");
    // Signed exponents are what they are, and signed mantissas are clipped.
    grey_shows(
        &[signed(12, &[-7, 1024]), signed(9, &[136, 124])],
        &[definitions(&[[0, 0, 1], [1, 0, 1]]), split],
        16,
        &[0, 16384],
    );

    // A mantissa of 0 is 0 whatever its exponent.
    grey_shows(
        &[plane(8, &[0, 1]), plane(12, &[2000, 135])],
        &[
            definitions(&[[0, 0, 1], [1, 0, 1]]),
            formats(&[[0, 0x1000], [1, 0x2000]]),
        ],
        16,
        &[0, 32768],
    );

    // Opacity has one too, and two exponents that match have no one meaning.
    let planes = [plane(4, &[8, 3]), plane(4, &[5, 6]), plane(8, &[133, 134])];
    let of = |entries: &[[u16; 3]], kinds: [u16; 3]| {
        let kinds = [[0, kinds[0]], [1, kinds[1]], [2, kinds[2]]];
        grey_of(&planes, &[definitions(entries), formats(&kinds)])
    };
    let image = of(&[[0, 1, 0], [1, 0, 1], [2, 0, 0]], [0x1000, 0, 0x2000]).unwrap();
    assert_eq!(precisions(&image), [4, 4, 4, 16]);
    // 8 / 8 and 3 / 4.
    assert_eq!(
        samples(&image),
        [&[5, 6][..], &[5, 6], &[5, 6], &[65535, 49151]]
    );
    unsupported_by(
        of(&[[0, 0, 1], [1, 0, 1], [2, 0, 0]], [0x1000, 0x2000, 0x2000]),
        "several channels of exponents",
    );
}

#[test]
fn numbers_are_those_that_the_processor_has() {
    for bits in [
        0,
        1,
        0x007f_ffff,
        0x0080_0000,
        0x3f80_0000,
        0x4049_0fdb,
        0x7f7f_ffff,
        0x7f80_0000_u32,
    ] {
        for bits in [bits, bits | 1 << 31] {
            let expected = f64::from(f32::from_bits(bits));
            assert_eq!(
                floating_point(bits.into(), 32, 23).to_bits(),
                expected.to_bits()
            );
            // The same pattern as a signed sample.
            assert_eq!(
                floating_point((bits as i32).into(), 32, 23).to_bits(),
                expected.to_bits()
            );
        }
    }
    assert!(floating_point(0x7f80_0001, 32, 23).is_nan());
    for (exponent, bits) in [
        (0, 0x3ff << 52),
        (1023, 0x7fe << 52),
        (-1022, 1 << 52),
        (-1023, 1 << 51),
        (-1074, 1),
        (-1075, 0),
        (1024, 0x7ff << 52),
    ] {
        assert_eq!(power_of_two(exponent).to_bits(), bits);
    }
}

fn coloured(space: Vec<u8>, planes: &[Plane<'_>], more: &[Vec<u8>]) -> Vec<u8> {
    let stream = Stream::new((planes[0].3.len() as u32, 1), planes);
    one(&[5], &stream, &[&[space][..], more].concat())
}

#[test]
fn a_file_that_a_jp2_reader_opens_looks_as_it_does_there() {
    let ramp = |bits: u8, by: i64| {
        (0..64_i64)
            .map(|at| (at * by + at / 3) % (1 << bits))
            .collect::<Vec<_>>()
    };
    let (a, b, c, d) = (ramp(8, 37), ramp(8, 91), ramp(8, 53), ramp(8, 11));
    let deep = [ramp(12, 911), ramp(12, 1777), ramp(12, 333)];
    let profile = |method: u8| {
        boxed(
            b"colr",
            &[&[method, 0, 1][..], &part2::icc_profile()].concat(),
        )
    };
    let three = [plane(8, &a), plane(8, &b), plane(8, &c)];
    let four = [three[0], three[1], three[2], plane(8, &d)];
    let deep = [
        plane(12, &deep[0]),
        plane(12, &deep[1]),
        plane(12, &deep[2]),
    ];
    let opaque = definitions(&[[0, 0, 3], [1, 0, 1], [2, 0, 2], [3, 1, 0]]);
    let options = DecodeOptions {
        any_icc_profile: Some(IccRenderingIntent::MediaRelativeColorimetric),
        ..DecodeOptions::default()
    };
    let subsampled = |origin: (u32, u32)| {
        let planes = [
            (8, false, (1, 1), &a[..15]),
            (8, false, (2, 2), &b[..6]),
            (8, false, (2, 2), &c[..6]),
        ];
        let stream = Stream::coded(
            (5, 3),
            &planes,
            |image| image.with_origin(origin.0, origin.1),
            &GeneralEncodeOptions::default(),
        );
        one(&[5], &stream, &[space(18)])
    };
    for (index, file) in [
        coloured(space(17), &three[..1], &[]),
        coloured(space(16), &three, &[]),
        coloured(space(16), &four, &[opaque.clone()]),
        coloured(space(18), &three, &[]),
        coloured(space(18), &four, &[opaque.clone()]),
        coloured(space(18), &deep, &[]),
        coloured(profile(2), &three, &[]),
        coloured(profile(2), &deep, &[]),
        coloured(profile(2), &four, &[opaque]),
        subsampled((0, 0)),
        subsampled((1, 1)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut stream = file[start(1, &[5]).len()..].to_vec();
        let colr = stream.windows(4).position(|kind| kind == b"colr");
        stream[colr.unwrap() + 6] = 0;
        let jp2 = [
            boxed(b"jP  ", &[13, 10, 0x87, 10]),
            boxed(b"ftyp", b"jp2 \0\0\0\0jp2 "),
            stream,
        ]
        .concat();
        for options in [&options, &DecodeOptions::default()] {
            let expected = decode(&jp2, options).unwrap();
            let image = render_with(&file, options).unwrap();
            assert_eq!(image, expected, "{index}");
        }
    }
}

/// M.11.7.2: a signed chroma sample of 0 has no chroma, as one of 128 does in 8
/// unsigned bits.
#[test]
fn signed_chroma_is_about_zero() {
    let file = coloured(
        space(18),
        &[
            plane(8, &[100, 100, 100]),
            signed(8, &[0, 0, 20]),
            signed(8, &[0, 50, 0]),
        ],
        &[],
    );
    // 1.402 * 50 is 70.1 and 0.714136 * 50 is 35.7. 1.772 * 20 is 35.4 and
    // 0.344136 * 20 is 6.9.
    shows(
        &file,
        ColorModel::Rgb,
        (3, 1),
        &[&[100, 170, 100], &[100, 64, 93], &[100, 100, 135]],
    );
}

/// The settled treatment of CMYK is a label for the samples as they are.
#[test]
fn enumerated_cmyk_is_a_label() {
    let inks = [
        plane(8, &[1, 255]),
        plane(8, &[2, 0]),
        plane(8, &[3, 9]),
        plane(8, &[4, 8]),
    ];
    let expected: [&[i64]; 4] = [&[1, 255], &[2, 0], &[3, 9], &[4, 8]];
    let file = coloured(space(12), &inks, &[]);
    let image = shows(&file, ColorModel::Cmyk, (2, 1), &expected);
    assert_eq!(precisions(&image), [8; 4]);
    let defined = [definitions(&[[3, 0, 1], [2, 0, 2], [1, 0, 3], [0, 0, 4]])];
    let mut reversed = expected;
    reversed.reverse();
    shows(
        &coloured(space(12), &inks, &defined),
        ColorModel::Cmyk,
        (2, 1),
        &reversed,
    );

    let fifth = [&inks[..], &[plane(8, &[5, 6])]].concat();
    let defined = [definitions(&[
        [0, 0, 1],
        [1, 0, 2],
        [2, 0, 3],
        [3, 0, 4],
        [4, 1, 0],
    ])];
    unsupported_by(
        render(&coloured(space(12), &fifth, &defined)),
        "opacity with enumerated CMYK",
    );
    let below = [signed(8, &[1, 2]); 4];
    let fixed = formats(&[0, 1, 2, 3].map(|channel| [channel, 0x3007]));
    for kinds in [vec![], vec![fixed]] {
        unsupported_by(
            render(&coloured(space(12), &below, &kinds)),
            "a signed sample of 0",
        );
    }
    invalid_by(
        render(&coloured(space(12), &inks[..3], &[])),
        "no channel for a colour",
    );
}

#[test]
fn bi_level_layers_are_grey_with_white_as_one() {
    let bits = [plane(1, &[0, 1, 1])];
    let model = ColorModel::Grayscale;
    shows(
        &coloured(space(0), &bits, &[]),
        model,
        (3, 1),
        &[&[1, 0, 0]],
    );
    let image = shows(
        &coloured(space(15), &bits, &[]),
        model,
        (3, 1),
        &[&[0, 1, 1]],
    );
    assert_eq!(precisions(&image), [1]);
    let with = [bits[0], plane(8, &[9, 8, 7])];
    let defined = [definitions(&[[0, 0, 1], [1, 1, 0]])];
    let (white, opacity): (&[i64], &[i64]) = (&[1, 0, 0], &[9, 8, 7]);
    let file = coloured(space(0), &with, &defined);
    shows(
        &file,
        ColorModel::Rgba,
        (3, 1),
        &[white, white, white, opacity],
    );
    let defined = [definitions(&[[0, 0, 1], [1, 2, 0]])];
    unsupported_by(
        render(&coloured(space(0), &with, &defined)),
        "premultiplied",
    );
    for number in [0, 15] {
        invalid_by(
            render(&coloured(space(number), &[plane(2, &[1])], &[])),
            "one bit",
        );
    }
}

/// The parameters are the range and offset of L*, of a* and of b*, and an
/// illuminant.
fn lab(parameters: [u32; 6], illuminant: &[u8; 4]) -> Vec<u8> {
    let parameters = parameters.map(u32::to_be_bytes).concat();
    let method = [1, 0, 1, 0, 0, 0, 14];
    boxed(b"colr", &[&method[..], &parameters, illuminant].concat())
}

/// Four samples of L*, of a* and of b*, and the red, green and blue that they
/// are.
const LAB: [&[i64]; 3] = [
    &[200, 140, 20, 90],
    &[80, 130, 110, 60],
    &[60, 120, 95, 200],
];
const LAB_RGB: [&[i64]; 3] = [&[147, 173, 33, 53], &[203, 117, 20, 94], &[228, 100, 19, 0]];

/// Equation M-18 for ranges of 100, 180 and 160, with offsets of 0, 100 and 90
/// parts of 2^8. The colours of D50 are adapted to D65 by the Bradford
/// transform, and the expected ones come from a calculation outside this crate.
#[test]
fn cielab_is_converted_by_its_ranges_and_offsets() {
    let ranges = [100, 0, 180, 100, 160, 90];
    let file = coloured(
        lab(ranges, b"\0D50"),
        &[plane(8, LAB[0]), plane(8, LAB[1]), plane(8, LAB[2])],
        &[],
    );
    shows(&file, ColorModel::Rgb, (4, 1), &LAB_RGB);
    // Signed samples of 0 are neutral without an offset, and fewer than 8 bits
    // give 8.
    let below = [plane(8, &[255]), signed(8, &[0]), signed(8, &[0])];
    let file = coloured(lab([100, 0, 180, 0, 160, 0], b"\0D50"), &below, &[]);
    shows(&file, ColorModel::Rgb, (1, 1), &[&[255], &[255], &[255]]);
    let few = [plane(1, &[1, 0]); 3];
    let file = coloured(lab([100, 0, 1, 1, 1, 1], b"\0D50"), &few, &[]);
    assert_eq!(precisions(&render(&file).unwrap()), [8; 3]);

    let planes = [plane(8, &[1]); 3];
    let result = |colr| render(&coloured(colr, &planes, &[]));
    unsupported_by(result(lab(ranges, b"\0D65")), "illuminant D50 only");
    unsupported_by(result(space(14)), "no illuminant");
    for index in [0, 2, 4] {
        let mut ranges = ranges;
        ranges[index] = 0;
        invalid_by(result(lab(ranges, b"\0D50")), "range of 0");
    }
}

#[test]
fn colourspaces_that_are_not_rendered_are_refused_by_what_defines_them() {
    for (number, text) in [
        (1, "BT.601-5"),
        (3, "BT.601-5"),
        (4, "BT.601-5"),
        (9, "Photo CD"),
        (11, "CMY"),
        (13, "BT.601-5"),
        (19, "CIE Publication 131"),
        (20, "PIMA 7667"),
        (21, "ISO 22028-2"),
        (22, "BT.709-3"),
        (23, "BT.709-3"),
        (24, "PIMA 7667"),
        (25, "IEC 61966-2-2"),
        (26, "IEC 61966-2-2"),
        (2, "is not one that"),
        (200, "is not one that"),
    ] {
        let planes = [plane(8, &[1]); 4];
        let result = render(&coloured(space(number), &planes, &[]));
        unsupported_by(result, text);
    }
}

#[test]
fn the_colour_specification_of_highest_precedence_that_is_rendered_is_used() {
    let stream = Stream::new((1, 1), &[plane(8, &[10]), plane(8, &[20]), plane(8, &[30])]);
    let of = |method: u8, precedence: i8, contents: &[u8]| {
        boxed(
            b"colr",
            &[&[method, precedence as u8, 1][..], contents].concat(),
        )
    };
    let enumerated = |number, precedence| of(1, precedence, &[0, 0, 0, number]);
    let vendor = |precedence| of(4, precedence, &[7; 16]);
    let icc = |precedence| of(2, precedence, &part2::icc_profile());
    let h273 = |precedence| of(5, precedence, &[0, 9, 0, 16, 0, 0, 0x80]);
    let linear = |precedence| of(5, precedence, &[0, 1, 0, 8, 0, 0, 0x80]);
    let file = |boxes: &[Vec<u8>]| several(&[5], &[(&stream, vec![])], &[colours(boxes)]);
    let rgb: [&[i64]; 3] = [&[10], &[20], &[30]];
    for boxes in [
        [linear(1), enumerated(16, 0), h273(2)],
        [linear(0), enumerated(16, 0), vendor(1)],
    ] {
        shows(
            &file(&boxes),
            ColorModel::Rgb,
            (1, 1),
            &[&[56], &[79], &[96]],
        );
    }
    let boxes = [linear(0), enumerated(16, 1)];
    shows(&file(&boxes), ColorModel::Rgb, (1, 1), &rgb);
    // The vendor's cannot be, and sRGB is before the profile by its precedence
    // or its place.
    for boxes in [
        [vendor(9), icc(1), enumerated(16, 2)],
        [icc(-2), enumerated(16, -1), vendor(0)],
        [enumerated(16, 0), icc(0), vendor(0)],
    ] {
        shows(&file(&boxes), ColorModel::Rgb, (1, 1), &rgb);
    }
    for boxes in [
        [enumerated(16, 0), icc(1)],
        [icc(0), enumerated(16, 0)],
        [enumerated(11, 2), icc(1)],
    ] {
        assert_ne!(samples(&render(&file(&boxes)).unwrap()), rgb);
    }
    // What is refused is the first choice.
    for (boxes, message) in [
        ([h273(0), enumerated(11, 1), vendor(1)], "space 11"),
        ([h273(0), vendor(-1), enumerated(11, 0)], "(PQ)"),
    ] {
        unsupported_by(render(&file(&boxes)), message);
    }
    // The channels are those of the choice.
    invalid_by(
        render(&file(&[icc(0), enumerated(12, 1)])),
        "no channel for a colour",
    );
    // So is whether they can be rendered by it.
    let signs = Stream::new((2, 1), &[signed(8, &[0, 127]); 3]);
    let boxes = colours(&[icc(1), enumerated(16, 0)]);
    let file = several(&[5], &[(&signs, vec![])], core::slice::from_ref(&boxes));
    shows(&file, ColorModel::Rgb, (2, 1), &[&[0, 255][..]; 3]);
    let four = [10, 20, 30, 40].map(|value| [value]);
    let four = four.each_ref().map(|value| plane(8, value));
    let four = Stream::new((1, 1), &four);
    let premultiplied = boxed(b"opct", &[1]);
    let file = several(&[5], &[(&four, vec![])], &[boxes, premultiplied]);
    let expected: [&[i64]; 4] = [&[10], &[20], &[30], &[40]];
    shows(&file, ColorModel::RgbaPremultiplied, (1, 1), &expected);
    let none = colours(&[icc(1), enumerated(11, 2), vendor(0)]);
    let file = several(&[5], &[(&signs, vec![])], &[none]);
    unsupported_by(render(&file), "space 11");
    // Without a box in the layer's header, that of the JP2 Header box is meant.
    let file = several(&[5], &[(&stream, vec![])], &[definitions(&[[1, 0, 1]])]);
    shows(&file, ColorModel::Grayscale, (1, 1), &[&[20]]);
}

#[test]
fn icc_profiles_convert_channels_of_every_pixel_format() {
    let colr = |method: u8| {
        boxed(
            b"colr",
            &[&[method, 0, 1][..], &part2::icc_profile()].concat(),
        )
    };
    let any = DecodeOptions {
        any_icc_profile: Some(IccRenderingIntent::MediaRelativeColorimetric),
        ..DecodeOptions::default()
    };
    // The greatest value of 16 bits is 1, as 64 is with six fractional bits.
    let whole = [[65535, 0, 0], [0, 65535, 0], [0, 65535, 65535]];
    let fixed = [[64, 0, 0], [0, 64, 0], [0, 64, 64]];
    let six = [formats(&[[0, 0x3006], [1, 0x3006], [2, 0x3006]])];
    for (method, options) in [(2, &DecodeOptions::default()), (3, &any)] {
        let planes = [0, 1, 2].map(|at| plane(16, &whole[at]));
        let expected = render_with(&coloured(colr(method), &planes, &[]), options).unwrap();
        let planes = [0, 1, 2].map(|at| plane(9, &fixed[at]));
        let file = coloured(colr(method), &planes, &six);
        assert_eq!(render_with(&file, options).unwrap(), expected);
        let below = [signed(8, &[1]); 3];
        let file = coloured(colr(method), &below, &[]);
        unsupported_by(render_with(&file, options), "unsigned channel values only");
        let four = [plane(8, &[1]); 4];
        let defined = [definitions(&[[0, 0, 1], [1, 0, 2], [2, 0, 3], [3, 2, 0]])];
        let file = coloured(colr(method), &four, &defined);
        unsupported_by(render_with(&file, options), "premultiplied");
    }
    let file = coloured(colr(3), &[plane(8, &[1]); 3], &[]);
    unsupported_by(render(&file), "any_icc_profile");
    let planes = [plane(8, &[1]); 3];
    let vendor = boxed(b"colr", &[&[4, 0, 1][..], &[7; 16], b"own"].concat());
    unsupported_by(render(&coloured(vendor, &planes, &[])), "vendor method");
}

/// The specification of colour by the four fields of `values`.
fn points([primaries, transfer, matrix]: [u16; 3], range: u8) -> Vec<u8> {
    let values = [primaries, transfer, matrix].map(u16::to_be_bytes).concat();
    boxed(b"colr", &[&[5, 0, 1][..], &values, &[range]].concat())
}

/// Red, green and blue were worked from Rec. ITU-T H.273 with decimal
/// arithmetic outside this crate. The low bits of the last byte are reserved.
#[test]
fn parameterised_colour_is_converted_by_its_code_points() {
    let samples = [120, 90, 170].map(|value| [value]);
    let samples = samples.each_ref().map(|value| plane(8, value));
    let expected: [&[i64]; 3] = [&[202], &[120], &[57]];
    for range in [0, 0x7f] {
        let file = coloured(points([1, 1, 1], range), &samples, &[]);
        shows(&file, ColorModel::Rgb, (1, 1), &expected);
        // The colours are where the definitions say, and opacity is kept.
        let moved = [samples[2], plane(8, &[7]), samples[0], samples[1]];
        let defined = [definitions(&[[0, 0, 3], [1, 1, 0], [2, 0, 1], [3, 0, 2]])];
        let file = coloured(points([1, 1, 1], range), &moved, &defined);
        let expected = [expected[0], expected[1], expected[2], &[7]];
        shows(&file, ColorModel::Rgba, (1, 1), &expected);
    }
    // Signed differences are about 0.
    let signed = [samples[0], signed(8, &[90 - 128]), signed(8, &[170 - 128])];
    let file = coloured(points([1, 1, 1], 0), &signed, &[]);
    shows(&file, ColorModel::Rgb, (1, 1), &expected);
    // Each channel has its precision, and the result the finest of them: 16 is
    // black, 235 white and 128 no colour, in parts of 256.
    let mixed = [
        plane(10, &[16 << 2, 235 << 2]),
        plane(8, &[128, 128]),
        plane(9, &[128 << 1, 128 << 1]),
    ];
    let file = coloured(points([1, 1, 1], 0), &mixed, &[]);
    shows(&file, ColorModel::Rgb, (2, 1), &[&[0, 1023][..]; 3]);
}

/// ColourPrimaries 1, TransferCharacteristics 13, MatrixCoefficients 0 and the
/// full range are sRGB.
#[test]
fn parameterised_srgb_is_enumerated_srgb_for_every_pixel_format() {
    let whole = [[0, 77, 255], [3, 128, 254], [1, 200, 90]];
    let planes = whole.each_ref().map(|value| plane(8, value));
    let below = whole.map(|values| values.map(|value| value / 2 - 10));
    let below = below.each_ref().map(|value| signed(8, value));
    let fine = whole.each_ref().map(|value| plane(12, value));
    let fixed = [formats(&[[0, 0x3006], [1, 0x3006], [2, 0x3006]])];
    let halves = [
        [0x3c00, 0x3800, 0],
        [0x3555, 0x3a00, 1],
        [0x4000, 0xbc00, 0x7c00],
    ];
    let halves = halves.each_ref().map(|value| plane(16, value));
    let floating = [formats(&[[0, 0x400a], [1, 0x400a], [2, 0x400a]])];
    for (planes, more) in [
        (planes, &[][..]),
        (below, &[]),
        (fine, &[]),
        (planes, &fixed),
        (halves, &floating),
    ] {
        let expected = render(&coloured(space(16), &planes, more)).unwrap();
        let file = coloured(points([1, 13, 0], 0x80), &planes, more);
        assert_eq!(render(&file).unwrap(), expected);
    }
    // A difference is of integers only.
    let file = coloured(points([1, 13, 1], 0x80), &planes, &fixed);
    unsupported_by(render(&file), "bit depth of integers");
}

/// A value that has no picture is refused by its name, and the components are
/// there for the caller.
#[test]
fn parameterised_colour_without_a_picture_is_refused_by_name() {
    let planes = [plane(8, &[1]), plane(8, &[2]), plane(8, &[3])];
    let stream = Stream::new((1, 1), &planes);
    for (values, named) in [
        ([0, 0, 0], "ColourPrimaries 0 is reserved"),
        ([2, 13, 0], "ColourPrimaries 2 is unspecified"),
        ([1, 2, 0], "TransferCharacteristics 2 is unspecified"),
        ([9, 16, 0], "TransferCharacteristics 16 (PQ)"),
        ([9, 18, 9], "TransferCharacteristics 18 (HLG)"),
        ([1, 1, 2], "MatrixCoefficients 2 is unspecified"),
        ([10, 17, 11], "MatrixCoefficients 11 (Y'D'ZD'X)"),
        ([1, 1, 15], "MatrixCoefficients 15 (IPT-C2)"),
        ([1, 1, 258], "MatrixCoefficients 258 is reserved"),
        ([65535; 3], "ColourPrimaries 65535 is reserved"),
    ] {
        unsupported_by(render(&coloured(points(values, 0x80), &planes, &[])), named);
        // Another specification of the same colourspace is rendered instead.
        let both = colours(&[points(values, 0x80), space(16)]);
        let file = several(&[5], &[(&stream, vec![])], &[both]);
        shows(&file, ColorModel::Rgb, (1, 1), &[&[1], &[2], &[3]]);
    }
    let few = coloured(points([1, 1, 1], 0), &[plane(8, &[1])], &[]);
    invalid_by(render(&few), "no channel for a colour");
    let defined = [definitions(&[[0, 0, 1], [1, 0, 2], [2, 0, 3], [3, 2, 0]])];
    let four = [plane(8, &[1]); 4];
    unsupported_by(
        render(&coloured(points([1, 1, 1], 0), &four, &defined)),
        "premultiplied",
    );
}

#[test]
fn premultiplied_opacity_stays_with_colour_that_is_not_mixed() {
    let planes = [
        plane(8, &[10, 20]),
        plane(8, &[30, 40]),
        plane(8, &[50, 60]),
        plane(8, &[70, 80]),
    ];
    let defined = [definitions(&[[0, 0, 1], [1, 0, 2], [2, 0, 3], [3, 2, 0]])];
    let all: Vec<&[i64]> = planes.iter().map(|plane| plane.3).collect();
    let file = coloured(space(16), &planes, &defined);
    shows(&file, ColorModel::RgbaPremultiplied, (2, 1), &all);
    unsupported_by(
        render(&coloured(space(18), &planes, &defined)),
        "premultiplied",
    );
}

#[test]
fn extended_and_high_throughput_codestreams_are_in_layers() {
    for ht in [false, true] {
        let (bytes, planes) = part2::stream(ht, &[(8, false); 3]);
        let size = (part2::WIDTH, part2::HEIGHT);
        let stream = Stream {
            bytes,
            image: image_header(size, &[7; 3]),
        };
        let image = render(&one(&[6, 72], &stream, &[space(16)])).unwrap();
        assert_eq!(part2::planes(&image), planes);
        let cut = [
            definitions(&[[2, 0, 1]]),
            registration((2, 1), &[(0, [1, 1, 0, 0])]),
        ];
        let image = render(&several(&[6, 32], &[(&stream, vec![])], &cut)).unwrap();
        let halved = planes[2]
            .chunks(size.0 as usize)
            .flat_map(|row| row.iter().step_by(2).copied())
            .collect::<Vec<_>>();
        assert_eq!(image.data, ImageData::Planes(vec![halved]));
    }
    let coder = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);
    let stream = Stream::coded(
        (2, 1),
        &[plane(8, &[1, 2])],
        |image| image,
        &GeneralEncodeOptions::default().with_block_coder(coder),
    );
    shows(
        &one(&[86], &stream, &[space(17)]),
        ColorModel::Grayscale,
        (2, 1),
        &[&[1, 2]],
    );
}

#[test]
fn options_choose_the_layout_and_nothing_less_than_the_layer() {
    let same = coloured(
        space(16),
        &[plane(8, &[1, 2]), plane(8, &[3, 4]), plane(8, &[5, 6])],
        &[],
    );
    let mixed = coloured(
        space(16),
        &[plane(8, &[1]), plane(8, &[3]), plane(7, &[5])],
        &[],
    );
    let options = DecodeOptions {
        target_layout: ComponentLayout::Interleaved,
        ..DecodeOptions::default()
    };
    let image = render_with(&same, &options).unwrap();
    assert_eq!(image.data, ImageData::Interleaved(vec![1, 3, 5, 2, 4, 6]));
    unsupported_by(render_with(&mixed, &options), "one sample format");
    for options in [
        DecodeOptions {
            mode: DecodeMode::Components,
            ..DecodeOptions::default()
        },
        DecodeOptions {
            requested_components: ComponentSelection::Indices(vec![0]),
            ..DecodeOptions::default()
        },
    ] {
        unsupported_by(render_with(&same, &options), "rendered whole");
    }
    let options = DecodeOptions {
        max_quality_layers: Some(1),
        ..DecodeOptions::default()
    };
    unsupported_by(render_with(&same, &options), "maximum quality-layer");
}

#[test]
fn a_file_with_another_minor_version_gives_its_layer_and_says_so() {
    let stream = Stream::new((1, 1), &[plane(8, &[1])]);
    let mut file = one(&[1], &stream, &[space(17)]);
    let kept = render(&file).unwrap();
    // The minor version, after the boxes' headers and the brand.
    file[12 + 8 + 7] = 0;
    assert_eq!(render(&file).unwrap(), kept);
    let file = read_jpx(&file, &JpxLimits::default()).unwrap();
    let rules: Vec<JpxRule> = file.departures().iter().map(|one| one.rule).collect();
    assert_eq!(rules, [JpxRule::MinorVersion]);
}

#[test]
fn codestreams_must_be_as_the_file_says() {
    let stream = Stream::new((2, 1), &[plane(8, &[1, 2])]);
    for depth in [6, 0x87] {
        let stream = Stream {
            bytes: stream.bytes.clone(),
            image: image_header((2, 1), &[depth]),
        };
        let file = one(&[1], &stream, &[space(17)]);
        invalid_by(render(&file), "not of the format");
    }
    let selected = |more: Vec<u8>| {
        let boxes = [
            boxed(b"pclr", &[0, 2, 1, 7, 60, 70]),
            boxed(b"cmap", &more),
            space(17),
        ];
        render(&one(&[1], &stream, &boxes))
    };
    // Index 2 of a table of two entries, a column and a component that are not
    // there.
    unsupported_by(selected(vec![0, 0, 1, 0]), "outside the table");
    invalid_by(selected(vec![0, 0, 1, 1]), "not there");
    invalid_by(selected(vec![0, 1, 0, 0]), "not there");
}

/// The bytes of a file whose layer uses every box that this module reads.
fn everything() -> Vec<u8> {
    let first = Stream::new((3, 2), &[plane(2, &[0, 1, 2, 2, 1, 0])]);
    let second = Stream::new((2, 1), &[plane(8, &[9, 8]), plane(8, &[200, 100])]);
    let palette = [
        boxed(b"pclr", &[0, 3, 2, 7, 7, 5, 6, 7, 8, 9, 10]),
        boxed(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1]),
    ]
    .concat();
    let layer = [
        registration((2, 2), &[(0, [2, 2, 0, 0]), (1, [3, 4, 1, 0])]),
        definitions(&[[0, 0, 1], [1, 0, 2], [2, 0, 3], [3, 1, 0]]),
        formats(&[[0, 0], [1, 0], [2, 0x3008], [3, 0]]),
        colours(&[
            boxed(b"colr", &[&[4, 9, 1][..], &[7; 16]].concat()),
            space(16),
        ]),
    ];
    let streams = [(&first, palette), (&second, vec![])];
    several(&[9, 21, 32, 80], &streams, &layer)
}

#[test]
fn every_truncation_and_changed_byte_is_an_answer() {
    let file = everything();
    let whole = render(&file).unwrap();
    assert_eq!((whole.info.width, whole.info.height), (3, 2));
    for length in 0..file.len() {
        assert!(render(&file[..length]).is_err(), "{length}");
    }
    // What changes in a box is another layer, or a refusal, and never more than
    // the limit admits.
    let options = DecodeOptions {
        limits: DecodeLimits::default().with_max_output_samples(4096),
        ..DecodeOptions::default()
    };
    for at in 0..file.len() {
        for value in [0, 1, 2, 0x7f, 0x80, 0xff] {
            let mut changed = file.clone();
            changed[at] = value;
            if let Ok(image) = render_with(&changed, &options) {
                let pixels = u64::from(image.info.width) * u64::from(image.info.height);
                assert!(pixels * u64::from(image.info.components) <= 4096);
            }
        }
    }
}

#[test]
fn limits_are_kept_before_anything_is_decoded() {
    let limited = |file: &[u8], maximum: u64| {
        let options = DecodeOptions {
            limits: DecodeLimits::default().with_max_output_samples(maximum),
            ..DecodeOptions::default()
        };
        render_with(file, &options)
    };
    let refused = |result| matches!(result, Err(J2kError::LimitExceeded { .. }));
    // Two channels of six pixels give four planes.
    let stream = Stream::new((3, 2), &[plane(8, &[1; 6]), plane(8, &[2; 6])]);
    let file = several(&[9], &[(&stream, vec![])], &[boxed(b"opct", &[0])]);
    limited(&file, 24).unwrap();
    assert!(refused(limited(&file, 23)));
    // A pixel of a codestream that has twelve in two components.
    let place = registration((65535, 65535), &[(0, [1, 1, 0, 0])]);
    let one = several(
        &[9, 32],
        &[(&stream, vec![])],
        &[place, boxed(b"opct", &[0])],
    );
    assert_eq!(limited(&one, 12).unwrap().info.width, 1);
    assert!(refused(limited(&one, 11)));
    // The greatest image area at the greatest step, with nothing coded in it.
    let mut bytes = stream.bytes.clone();
    for field in [8, 12, 24, 28] {
        bytes[field..field + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    }
    let vast = Stream {
        bytes,
        image: image_header((u32::MAX, u32::MAX), &[7; 2]),
    };
    let place = registration((256, 256), &[(0, [255, 255, 255, 255])]);
    let file = several(&[9, 32], &[(&vast, vec![])], &[place, boxed(b"opct", &[0])]);
    assert!(refused(limited(&file, u64::MAX)));
    // All of it in one point.
    let place = registration((65535, 65535), &[(0, [1, 1, 0, 0])]);
    let file = several(&[9, 32], &[(&vast, vec![])], &[place, boxed(b"opct", &[0])]);
    assert!(refused(render(&file)));
    // A codestream is read for its size, which has to be there.
    let empty = Stream {
        bytes: vec![0xff, 0x4f, 0xff, 0x51],
        image: image_header((1, 1), &[7]),
    };
    assert!(render(&several(&[1], &[(&empty, vec![])], &[])).is_err());
}
