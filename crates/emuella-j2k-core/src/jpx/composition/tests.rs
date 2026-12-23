//! Compositions of files made by hand, box by box. Every expected sample and
//! time is worked from the clause that a test names.

use super::super::layer::tests::{
    Stream, boxed, colours, invalid_by, plane, samples, space, start, unsupported_by,
};
use super::*;
use crate::part2_decode_tests as part2;
use alloc::vec;

mod threads;

/// Bits of the Ityp field (Table M.38).
const OFFSET: u8 = 1;
const SIZE: u8 = 2;
const TIMING: u8 = 8;
const CROP: u8 = 32;
const ROTATION: u8 = 64;
/// The flag of LIFE that is PERSIST, and the LIFE that waits for the user.
const PERSIST: u32 = 1 << 31;
const PAUSE: u32 = PERSIST - 1;

/// The options of a picture.
fn copt((width, height): (u32, u32), repeats: u8) -> Vec<u8> {
    let size = [height.to_be_bytes(), width.to_be_bytes()].concat();
    boxed(b"copt", &[&size[..], &[repeats]].concat())
}

/// A set that is not repeated, whose ticks are milliseconds.
fn inst(kind: u8, instructions: &[&[u32]]) -> Vec<u8> {
    repeated(kind, 0, 1, instructions)
}

fn repeated(kind: u8, repeats: u16, tick: u32, instructions: &[&[u32]]) -> Vec<u8> {
    let mut contents = vec![0, kind];
    contents.extend(repeats.to_be_bytes());
    contents.extend(tick.to_be_bytes());
    let fields = instructions.concat();
    contents.extend(fields.iter().flat_map(|field| field.to_be_bytes()));
    boxed(b"inst", &contents)
}

/// A layer, and the boxes of its header.
type Layer = (Stream, Vec<u8>);

/// Grey samples of 8 bits.
fn grey(size: (u32, u32), samples: &[i64]) -> Layer {
    (Stream::new(size, &[plane(8, samples)]), vec![])
}

/// Grey samples with their opacity: `kind` is 0, or 1 for colour that is
/// premultiplied.
fn seen(size: (u32, u32), samples: &[i64], opacity: &[i64], kind: u8) -> Layer {
    let stream = Stream::new(size, &[plane(8, samples), plane(8, opacity)]);
    (stream, boxed(b"opct", &[kind]))
}

/// A file with these layers, each of a codestream of its own.
fn composed(composition: &[Vec<u8>], layers: &[Layer]) -> Vec<u8> {
    let header = [&layers[0].0.image[..], &space(17)].concat();
    let mut file = [start(1, &[1, 2, 9]), boxed(b"jp2h", &header)].concat();
    for (stream, _) in layers {
        file.extend(boxed(b"jpch", &stream.image));
    }
    for (_, header) in layers {
        file.extend(boxed(b"jplh", header));
    }
    file.extend(boxed(b"comp", &composition.concat()));
    for (stream, _) in layers {
        file.extend(boxed(b"jp2c", &stream.bytes));
    }
    file
}

/// At most `count` pictures.
fn play_with(
    file: &[u8],
    count: usize,
    options: &DecodeOptions,
    limits: &JpxFrameLimits,
) -> Result<Vec<JpxFrame>> {
    let jpx = read_jpx(file, &JpxLimits::default())?;
    compose_jpx(&jpx, options, limits)?.take(count).collect()
}

fn play(file: &[u8]) -> Result<Vec<JpxFrame>> {
    let (options, limits) = (DecodeOptions::default(), JpxFrameLimits::default());
    play_with(file, 64, &options, &limits)
}

/// The one picture of a file, whose samples have 8 bits.
fn picture(file: &[u8]) -> Vec<Vec<i64>> {
    let frames = play(file).unwrap();
    assert_eq!(frames.len(), 1);
    let info = &frames[0].image.info;
    assert_eq!(info.color_model, ColorModel::Rgba);
    assert_eq!(info.sample_format, SampleFormat::U8);
    samples(&frames[0].image)
}

/// A grey picture, with -1 where nothing is drawn and all of the rest opaque.
#[track_caller]
fn shows(channels: &[Vec<i64>], expected: &[i64]) {
    let grey = expected.iter().map(|&one| one.max(0)).collect::<Vec<_>>();
    let opacity = expected.iter().map(|&one| if one < 0 { 0 } else { 255 });
    let opacity = opacity.collect::<Vec<_>>();
    assert_eq!(channels, [grey.clone(), grey.clone(), grey, opacity]);
}

/// The grey samples of each picture and its time.
#[track_caller]
fn plays(frames: &[JpxFrame], expected: &[(Option<u64>, &[i64])]) {
    let durations = frames.iter().map(|frame| frame.duration);
    let times = expected.iter().map(|(duration, _)| *duration);
    assert_eq!(durations.collect::<Vec<_>>(), times.collect::<Vec<_>>());
    for (frame, (_, expected)) in frames.iter().zip(expected) {
        shows(&samples(&frame.image), expected);
    }
}

/// XO and YO (page 210), and what of the layer is in the picture.
#[test]
fn a_layer_is_placed_and_cut_to_the_picture() {
    let layer = || grey((3, 2), &[1, 2, 3, 4, 5, 6]);
    let at = |x, y| {
        picture(&composed(
            &[copt((4, 3), 0), inst(OFFSET, &[&[x, y]])],
            &[layer()],
        ))
    };
    let o = -1;
    shows(&at(0, 0), &[1, 2, 3, o, 4, 5, 6, o, o, o, o, o]);
    shows(&at(2, 1), &[o, o, o, o, o, o, 1, 2, o, o, 4, 5]);
    // Outside altogether, or with an edge that is beyond 32 bits.
    for (x, y) in [(4, 0), (0, 3), (u32::MAX, u32::MAX)] {
        let layer = [layer()];
        let file = composed(&[copt((4, 3), 0), inst(OFFSET, &[&[x, y]])], &layer);
        shows(&picture(&file), &[o; 12]);
    }
    // A set without parameters draws nothing, and one that has any other places
    // the layer at the corner.
    let file = composed(
        &[copt((2, 1), 0), inst(TIMING, &[&[PERSIST, 0]])],
        &[layer()],
    );
    shows(&picture(&file), &[1, 2]);
    let file = composed(&[copt((2, 1), 0), inst(0, &[])], &[layer()]);
    assert_eq!(play(&file).unwrap(), []);
}

/// XC, YC, WC and HC (page 211), and page 212 for their place before the rest.
#[test]
fn a_layer_is_cropped_first() {
    let layer = || grey((4, 3), &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    let crop = |kind, fields: &[u32]| {
        composed(&[copt((3, 2), 0), inst(CROP | kind, &[fields])], &[layer()])
    };
    let o = -1;
    let part = picture(&crop(0, &[1, 1, 2, 2]));
    shows(&part, &[6, 7, o, 10, 11, o]);
    // Turned a quarter, and then scaled to 3 by 2 from 2 by 2.
    let part = picture(&crop(ROTATION, &[1, 1, 2, 2, 2]));
    shows(&part, &[10, 6, o, 11, 7, o]);
    let part = picture(&crop(ROTATION | SIZE, &[3, 2, 1, 1, 2, 2, 2]));
    shows(&part, &[10, 10, 6, 11, 11, 7]);
    shows(&picture(&crop(0, &[4, 3, 0, 0])), &[o; 6]);
    for outside in [
        [1, 0, 4, 1],
        [0, 1, 1, 3],
        [5, 0, 0, 0],
        [u32::MAX, 0, 1, 1],
    ] {
        invalid_by(play(&crop(0, &outside)), "layer 0 to an area");
    }
}

/// Table M.40bis: clockwise, and then left for right.
#[test]
fn a_layer_is_turned_and_then_flipped() {
    let turned = |field: u32, size: (u32, u32)| {
        let composition = [copt(size, 0), inst(ROTATION, &[&[field]])];
        picture(&composed(
            &composition,
            &[grey((3, 2), &[1, 2, 3, 4, 5, 6])],
        ))
    };
    // 1 2 3
    // 4 5 6
    for (field, expected) in [
        (0, [1, 2, 3, 4, 5, 6]),
        (1, [1, 2, 3, 4, 5, 6]),
        (3, [6, 5, 4, 3, 2, 1]),
        (0x11, [3, 2, 1, 6, 5, 4]),
        (0x13, [4, 5, 6, 1, 2, 3]),
    ] {
        shows(&turned(field, (3, 2)), &expected);
    }
    for (field, expected) in [
        (2, [4, 1, 5, 2, 6, 3]),
        (4, [3, 6, 2, 5, 1, 4]),
        (0x12, [1, 4, 2, 5, 3, 6]),
        (0x14, [6, 3, 5, 2, 4, 1]),
    ] {
        shows(&turned(field, (2, 3)), &expected);
    }
}

/// WIDTH and HEIGHT (page 210). The middle of each sample of the picture is
/// nearest to that of the one it shows.
#[test]
fn a_layer_is_scaled_to_its_nearest_samples() {
    let scaled = |from: &[i64], to: u32, across: u32| {
        let layer = grey((from.len() as u32, 1), from);
        let set = inst(SIZE, &[&[to, 1]]);
        picture(&composed(&[copt((across, 1), 0), set], &[layer]))
    };
    let o = -1;
    shows(&scaled(&[1, 2], 5, 6), &[1, 1, 1, 2, 2, o]);
    shows(&scaled(&[1, 2, 3], 2, 2), &[1, 3]);
    shows(&scaled(&[1, 2, 3, 4], 2, 2), &[1, 3]);
    shows(&scaled(&[1, 2, 3, 4, 5], 1, 1), &[3]);
    shows(&scaled(&[1, 2], u32::MAX, 3), &[1, 1, 1]);
    shows(&scaled(&[1, 2], 0, 3), &[o; 3]);
}

/// Equation M-1 (page 166), over a picture that is opaque, partly so, and
/// empty.
#[test]
fn opacity_mixes_a_layer_with_what_is_under_it() {
    let below = || seen((3, 1), &[100, 100, 0], &[255, 51, 0], 0);
    let twice = inst(OFFSET, &[&[0, 0], &[0, 0]]);
    let over = |samples, opacity, kind| {
        let layers = [below(), seen((3, 1), samples, opacity, kind)];
        let channels = picture(&composed(&[copt((3, 1), 0), twice.clone()], &layers));
        assert_eq!(channels[0], channels[1]);
        assert_eq!(channels[0], channels[2]);
        (channels[0].clone(), channels[3].clone())
    };
    // 0.4 of 200 and 0.6 of 100. Then 0.4 + 0.6 * 0.2 = 0.52 opaque, of which
    // 0.4 is 200: (80 + 12) / 0.52 = 176.9.
    let mixed = (vec![140, 177, 200], vec![255, 133, 102]);
    assert_eq!(over(&[200; 3], &[102; 3], 0), mixed);
    // The same colour, already times 0.4.
    assert_eq!(over(&[80; 3], &[102; 3], 1), mixed);
    // Nothing, whatever its colour, and all.
    let same = (vec![100, 100, 0], vec![255, 51, 0]);
    assert_eq!(over(&[200; 3], &[0; 3], 0), same);
    assert_eq!(over(&[200; 3], &[0; 3], 1), same);
    let whole = (vec![200; 3], vec![255; 3]);
    assert_eq!(over(&[200; 3], &[255; 3], 0), whole);
    // Premultiplied colour is no more than its opacity: 0.4 of 255.
    let clipped = (vec![162, 219, 255], vec![255, 133, 102]);
    assert_eq!(over(&[103; 3], &[102; 3], 1), clipped);
}

#[test]
fn colour_channels_keep_their_order() {
    let planes = [plane(8, &[1, 2]), plane(8, &[3, 4]), plane(8, &[5, 6])];
    let layer = (Stream::new((2, 1), &planes), colours(&[space(16)]));
    let set = inst(ROTATION, &[&[0x11]]);
    let file = composed(&[copt((2, 1), 0), set], &[layer]);
    let expected = [[2, 1], [4, 3], [6, 5], [255, 255]];
    assert_eq!(picture(&file), expected);
    let options = DecodeOptions {
        target_layout: ComponentLayout::Interleaved,
        ..DecodeOptions::default()
    };
    let frames = play_with(&file, 2, &options, &JpxFrameLimits::default()).unwrap();
    let data = ImageData::Interleaved(vec![2, 4, 6, 255, 1, 3, 5, 255]);
    assert_eq!(frames[0].image.data, data);
}

/// The scale to the picture's precision is by the greatest values of both.
#[test]
fn samples_have_the_precision_that_the_file_needs() {
    let layers = |bits| {
        let fine = Stream::new((2, 1), &[plane(bits, &[1, (1 << bits) - 1])]);
        let coarse = Stream::new((2, 1), &[plane(2, &[1, 2])]);
        [(fine, vec![]), (coarse, vec![])]
    };
    let set = inst(OFFSET, &[&[0, 0], &[0, 1]]);
    let file = composed(&[copt((2, 2), 0), set.clone()], &layers(4));
    shows(&picture(&file), &[17, 255, 85, 170]);
    // 65535 / 4095 is 16.004.
    let file = composed(&[copt((2, 2), 0), set], &layers(12));
    let frames = play(&file).unwrap();
    assert_eq!(frames[0].image.info.sample_format, SampleFormat::U16_LE);
    let grey = vec![16, 65535, 21845, 43690];
    let expected = [grey.clone(), grey.clone(), grey, vec![65535; 4]];
    assert_eq!(samples(&frames[0].image), expected);
}

/// M.5.3.2.1 (page 167): LIFE counts ticks, and PERSIST false takes the layer
/// away again.
#[test]
fn pictures_have_a_time_and_a_layer_can_go_after_it() {
    let layers = [1, 2, 3, 4].map(|one| grey((1, 1), &[one]));
    let set = repeated(
        OFFSET | TIMING,
        0,
        40,
        &[
            &[0, 0, PERSIST | 1, 0],
            &[1, 0, 2, 0],
            &[2, 0, PAUSE, 0],
            &[0, 0, PERSIST | 0x7fff_fffe, 0],
        ],
    );
    let o = -1;
    let frames = play(&composed(&[copt((3, 1), 0), set], &layers)).unwrap();
    plays(
        &frames,
        &[
            (Some(40), &[1, o, o]),
            (Some(80), &[1, 2, o]),
            (None, &[1, o, 3]),
            (Some(40 * 0x7fff_fffe), &[4, o, o]),
        ],
    );
}

/// M.5.3.2.1: layers without a life are one picture with the next that has one,
/// whose PERSIST is for all of them. One that does not persist either is not
/// shown.
#[test]
fn a_sequence_of_layers_is_one_picture() {
    let layers = [1, 2, 3, 4, 5, 6, 7].map(|one| grey((1, 1), &[one]));
    let set = inst(
        OFFSET | TIMING,
        &[
            &[0, 0, PERSIST | 5, 0],
            &[1, 0, PERSIST, 0],
            &[2, 0, 0, 0],
            &[0, 0, 6, 0],
            &[3, 0, PERSIST | 7, 0],
            &[1, 0, PERSIST, 0],
            &[2, 0, PERSIST, 0],
        ],
    );
    let o = -1;
    let frames = play(&composed(&[copt((4, 1), 0), set], &layers)).unwrap();
    plays(
        &frames,
        &[
            (Some(5), &[1, o, o, o]),
            // The second goes with the fourth, which closes the sequence.
            (Some(6), &[4, 2, o, o]),
            (Some(7), &[1, o, o, 5]),
            // The end closes the last.
            (Some(0), &[1, 6, 7, 5]),
        ],
    );
}

/// M.5.3.2.2 (page 167): NEXT-USE counts instructions from the one that has it,
/// repetitions and those that show nothing included, and the instructions
/// between have the layers that have not been used.
#[test]
fn a_layer_is_used_again_by_the_instruction_that_it_is_kept_for() {
    let layers = || [1, 2, 3].map(|one| grey((1, 1), &[one]));
    let file = |sets: &[Vec<u8>]| composed(&[&[copt((1, 1), 0)], sets].concat(), &layers());
    let shown = |file: &[u8]| {
        let frames = play(file).unwrap();
        let grey = frames.iter().map(|frame| samples(&frame.image)[0][0]);
        grey.collect::<Vec<_>>()
    };
    let one = |next| [PERSIST | 1, next];
    let sets = [inst(TIMING, &[&one(2), &one(1), &one(0), &one(0)])];
    // The second would keep its layer for the third, which has the first.
    unsupported_by(play(&file(&sets)), "one instruction");
    let sets = [inst(TIMING, &[&one(2), &one(2), &one(3), &one(0), &one(0)])];
    assert_eq!(shown(&file(&sets)), [1, 2, 1, 2, 3]);
    // From one set to the next, and through one that is not shown.
    let sets = [
        inst(TIMING, &[&one(2), &[0, 1]]),
        repeated(TIMING, 1, 1, &[&one(1)]),
    ];
    unsupported_by(play(&file(&sets)), "one instruction");
    let sets = [inst(TIMING, &[&[0, 2]]), repeated(TIMING, 4, 1, &[&one(2)])];
    assert_eq!(shown(&file(&sets)), [2, 1, 2, 1, 2]);
    // The layers end before the instructions.
    let sets = [repeated(TIMING, 9, 1, &[&one(0)])];
    assert_eq!(shown(&file(&sets)), [1, 2, 3]);
    let sets = [
        inst(TIMING, &[&one(0)]),
        inst(TIMING, &[&one(u32::MAX >> 1)]),
    ];
    assert_eq!(shown(&file(&sets)), [1, 2]);
}

/// REPT (page 210), and M.5.3.2.3 for the instructions of all sets.
#[test]
fn sets_repeat_in_their_order_and_can_do_so_without_end() {
    let layers = [1, 2].map(|one| grey((1, 1), &[one]));
    let next = |repeats, next| repeated(TIMING, repeats, 3, &[&[PERSIST | 1, next]]);
    let sets = [
        copt((1, 1), 255),
        repeated(0, 65535, 0, &[]),
        next(0, 3),
        next(1, 1),
    ];
    let shown = |file: &[u8], count| {
        let limits = JpxFrameLimits::default();
        let frames = play_with(file, count, &DecodeOptions::default(), &limits).unwrap();
        let grey = frames.iter().map(|frame| samples(&frame.image)[0][0]);
        grey.collect::<Vec<_>>()
    };
    let wrong = composed(&sets, &layers);
    unsupported_by(play(&wrong), "one instruction");
    let sets = [copt((1, 1), 255), next(65535, 2), next(0, 0)];
    let file = composed(&sets, &layers);
    let expected = [1, 2].repeat(500);
    assert_eq!(shown(&file, 1000), expected);
    // The caller repeats the whole, and it is the same again.
    let jpx = read_jpx(&file, &JpxLimits::default()).unwrap();
    assert_eq!(jpx.composition.as_ref().unwrap().repeats, None);
    let again = shown(&file, 3);
    assert_eq!(again, [1, 2, 1]);
}

/// The iterator does not go on after an error, and holds nothing of it back.
#[test]
fn an_error_ends_the_pictures_that_are_before_it() {
    let layers = [1, 2, 3].map(|one| grey((1, 1), &[one]));
    let set = inst(
        TIMING | CROP,
        &[
            &[PERSIST | 1, 0, 0, 0, 1, 1],
            &[PERSIST | 1, 0, 1, 0, 1, 1],
            &[PERSIST | 1, 0, 0, 0, 1, 1],
        ],
    );
    let file = composed(&[copt((1, 1), 0), set], &layers);
    let jpx = read_jpx(&file, &JpxLimits::default()).unwrap();
    let (options, limits) = (DecodeOptions::default(), JpxFrameLimits::default());
    let mut frames = compose_jpx(&jpx, &options, &limits).unwrap();
    plays(&[frames.next().unwrap().unwrap()], &[(Some(1), &[1])]);
    invalid_by(frames.next().unwrap(), "layer 1 to an area");
    assert!(frames.next().is_none() && frames.next().is_none());
}

#[test]
fn what_cannot_be_composed_is_refused_by_name() {
    let set = || [copt((1, 1), 0), inst(OFFSET, &[&[0, 0]])];
    let good = || grey((1, 1), &[1]);
    let inks = [1, 2, 3, 4].map(|_| plane(8, &[9]));
    let inks = (Stream::new((1, 1), &inks), colours(&[space(12)]));
    unsupported_by(play(&composed(&set(), &[inks])), "layer 0 is in CMYK");

    // The minor version, after the boxes' headers and the brand.
    let mut broken = composed(&set(), &[good()]);
    play(&broken).unwrap();
    broken[12 + 8 + 7] = 0;
    unsupported_by(play(&broken), "M.8");

    let none = super::super::layer::tests::one(&[1], &good().0, &[space(17)]);
    assert!(matches!(
        play(&none),
        Err(J2kError::InvalidParameter {
            parameter: "file",
            ..
        })
    ));
    let options = DecodeOptions {
        mode: DecodeMode::Components,
        ..DecodeOptions::default()
    };
    let limits = JpxFrameLimits::default();
    let file = composed(&set(), &[good()]);
    unsupported_by(play_with(&file, 1, &options, &limits), "rendered whole");
}

#[track_caller]
fn limited(result: Result<Vec<JpxFrame>>, name: &str, asked: u64) {
    match result {
        Err(J2kError::LimitExceeded {
            limit, requested, ..
        }) if limit == name => assert_eq!(requested, asked),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_picture_is_within_the_limit_before_it_is_made() {
    let with = |size, maximum| {
        let file = composed(&[copt(size, 0), inst(0, &[])], &[grey((1, 1), &[1])]);
        let options = DecodeOptions {
            limits: DecodeLimits::default().with_max_output_samples(maximum),
            ..DecodeOptions::default()
        };
        play_with(&file, 1, &options, &JpxFrameLimits::default())
    };
    assert_eq!(with((3, 2), 24).unwrap(), []);
    limited(with((3, 2), 23), "max_output_samples", 24);
    limited(
        with((8192, 8193), u64::MAX),
        "max_output_samples",
        8192 * 8193 * 4,
    );
    limited(
        with((u32::MAX, u32::MAX), u64::MAX),
        "max_output_samples",
        u64::MAX,
    );
}

/// A layer with many colour specifications, none of which its many channels
/// fit. What is said of the channels is looked at once and not for each.
#[test]
fn channels_and_colour_specifications_are_counted_apart() {
    const MANY: usize = 1 << 10;
    let (stream, _) = grey((1, 1), &[0]);
    let palette = boxed(b"pclr", &[0, 1, 1, 7, 9]);
    let mapping = boxed(b"cmap", &[0, 0, 1, 0].repeat(MANY));
    let codestream = [&stream.image[..], &palette, &mapping].concat();
    // Of the methods that are rendered, a layer can have only this one often.
    let profile = part2::icc_profile();
    let specification = boxed(b"colr", &[&[3, 0, 1][..], &profile].concat());
    let set = inst(OFFSET | TIMING, &[&[0, 0, PERSIST, 0]]);
    let file = [
        start(1, &[1, 2, 9]),
        boxed(b"jp2h", &[&stream.image[..], &space(17)].concat()),
        boxed(b"jpch", &codestream),
        boxed(b"jplh", &colours(&vec![specification; MANY])),
        boxed(b"comp", &[copt((1, 1), 0), set].concat()),
        boxed(b"jp2c", &stream.bytes),
    ]
    .concat();
    let options = DecodeOptions {
        any_icc_profile: Some(IccRenderingIntent::MediaRelativeColorimetric),
        ..DecodeOptions::default()
    };
    let least = (stream.bytes.len() + MANY * (profile.len() + 2)) as u64;
    let limits = JpxFrameLimits::default().with_max_frame_samples(least);
    let why = "a colour that the layer's colourspace does not have";
    unsupported_by(play_with(&file, 1, &options, &limits), why);
    let limits = limits.with_max_frame_samples(least - 1);
    let few = play_with(&file, 1, &options, &limits);
    limited(few, "max_frame_samples", least);
}

/// Instructions that repeat without end, and use the same layer each time.
#[test]
fn a_picture_that_never_comes_is_given_up() {
    let layers = || [grey((2, 1), &[1, 2])];
    let endless = |timing| {
        let set = repeated(OFFSET | TIMING, 65535, 1, &[&[0, 0, timing, 1]]);
        composed(&[copt((2, 1), 0), set], &layers())
    };
    let options = DecodeOptions::default();
    let default = JpxFrameLimits::default();
    for (file, asked) in [(endless(PERSIST), 65537), (endless(0), 65537)] {
        limited(play(&file), "max_frame_instructions", asked);
        let few = default.with_max_frame_instructions(9);
        limited(
            play_with(&file, 1, &options, &few),
            "max_frame_instructions",
            10,
        );
    }
    // The bytes of the codestream, a channel and a colour specification,
    // two samples of the layer in each of the codestream and what it renders,
    // and eight of the picture each time.
    let file = endless(PERSIST);
    let first = layers()[0].0.bytes.len() as u64 + 2 + 2 + 2 + 8;
    let few = default.with_max_frame_samples(first + 8 * 5 - 1);
    limited(
        play_with(&file, 1, &options, &few),
        "max_frame_samples",
        first + 8 * 5,
    );
    let few = default.with_max_frame_samples(first - 9);
    limited(
        play_with(&file, 1, &options, &few),
        "max_frame_samples",
        first - 8,
    );
    // The limits are of each picture, however many there are.
    let endless = endless(PERSIST | 1);
    let few = default
        .with_max_frame_instructions(1)
        .with_max_frame_samples(first);
    assert_eq!(play_with(&endless, 99, &options, &few).unwrap().len(), 99);
}

#[test]
fn layers_that_are_held_are_within_a_limit() {
    let layers = [1, 2, 3].map(|one| grey((2, 1), &[one, one]));
    let one = |next| [PERSIST | 1, next];
    let set = inst(
        TIMING,
        &[&one(3), &one(3), &one(3), &one(0), &one(0), &one(0)],
    );
    let file = composed(&[copt((2, 1), 0), set], &layers);
    let held = |maximum| {
        let limits = JpxFrameLimits::default().with_max_held_samples(maximum);
        play_with(&file, 9, &DecodeOptions::default(), &limits)
    };
    assert_eq!(held(6).unwrap().len(), 6);
    limited(held(5), "max_held_samples", 6);
    // Held in turn, and let go.
    let set = repeated(TIMING, 9, 1, &[&one(1)]);
    let file = composed(&[copt((2, 1), 0), set], &layers);
    let limits = JpxFrameLimits::default().with_max_held_samples(2);
    let options = DecodeOptions::default();
    assert_eq!(play_with(&file, 99, &options, &limits).unwrap().len(), 10);
}

/// A file whose instructions have every parameter.
fn everything() -> Vec<u8> {
    let layers = [
        grey((3, 2), &[1, 2, 3, 4, 5, 6]),
        seen((2, 2), &[9, 8, 7, 6], &[10, 20, 30, 40], 0),
        seen((2, 1), &[9, 8], &[10, 20], 1),
    ];
    let all = OFFSET | SIZE | TIMING | CROP | ROTATION;
    let sets = [
        copt((4, 3), 1),
        repeated(OFFSET | TIMING, 1, 2, &[&[0, 1, PERSIST | 1, 3]]),
        repeated(
            all,
            1,
            1,
            &[&[1, 0, 2, 3, 4, 0, 0, 0, 2, 1, 0x12], &[0; 11]],
        ),
    ];
    composed(&sets, &layers)
}

#[test]
fn every_truncation_and_changed_byte_is_an_answer() {
    let file = everything();
    // The third layer is once turned and scaled, and what is left has no size.
    assert_eq!(play(&file).unwrap().len(), 4);
    for length in 0..file.len() {
        assert!(play(&file[..length]).is_err(), "{length}");
    }
    let options = DecodeOptions {
        limits: DecodeLimits::default().with_max_output_samples(4096),
        ..DecodeOptions::default()
    };
    let limits = JpxFrameLimits::default()
        .with_max_frame_instructions(64)
        .with_max_frame_samples(1 << 16)
        .with_max_held_samples(1 << 12);
    for at in 0..file.len() {
        for value in [0, 1, 2, 0x7f, 0x80, 0xff] {
            let mut changed = file.clone();
            changed[at] = value;
            for frame in play_with(&changed, 8, &options, &limits).unwrap_or_default() {
                let info = &frame.image.info;
                assert!(u64::from(info.width) * u64::from(info.height) <= 1024);
            }
        }
    }
}
