//! What the encoder writes and computes for component stages, against values
//! worked by hand from the equations and tables of ISO/IEC 15444-2:2021. None
//! is one of the standard's examples. Round trips are in
//! `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use super::super::{
    GeneralEncodeComment, GeneralEncodeControl, GeneralEncodeDcOffsets, GeneralEncodeDeadzone,
    GeneralEncodeFrameRate, GeneralEncodeLayers, GeneralEncodePointTable,
    GeneralEncodePointTransform, GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeStep,
    Settings, encode_into, encode_with_control, encode_with_markers, parts, requirements,
};
use super::*;
use GeneralEncodeArray::{Float32, Float64, Signed16, Signed32};
use GeneralEncodeComponentCollection as Collection;
use GeneralEncodeComponentStage as Stage;

const STEP: GeneralEncodeQuantization<'static> =
    GeneralEncodeQuantization::ScalarDerived(match GeneralEncodeStep::new(8, 0) {
        Ok(step) => step,
        Err(_) => panic!(),
    });

fn plane(bits: u8, signed: bool) -> GeneralEncodeComponent<'static> {
    GeneralEncodeComponent::new(bits, signed, &[0; 64], 16).with_quantization(STEP)
}

fn options() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_decomposition_levels(0)
}

fn staged<'a>(stages: &'a [Stage<'a>]) -> GeneralEncodePart2<'a> {
    GeneralEncodePart2::default().with_component_stages(stages)
}

fn with(part2: GeneralEncodePart2<'_>) -> GeneralEncodeMarkers<'_> {
    GeneralEncodeMarkers::default().with_part2(part2)
}

/// The segments between the last component of SIZ and COD.
fn before_cod(codestream: &[u8], components: usize) -> &[u8] {
    let start = 2 + 2 + 38 + 3 * components;
    let end = codestream
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x90, 0, 10])
        .unwrap();
    &codestream[start..end]
}

/// Every segment of a header, each with its marker.
fn segments(mut header: &[u8]) -> Vec<(u16, &[u8])> {
    let mut found = Vec::new();
    while let [high, low, long, short, ..] = *header {
        let length = 2 + usize::from(u16::from_be_bytes([long, short]));
        found.push((u16::from_be_bytes([high, low]), &header[4..length]));
        header = &header[length..];
    }
    found
}

/// Sums and halved differences of two components about 128, and a third by
/// itself, whose depth and sign are its own: Tables A.2, A.8 and A.33 to A.41
/// by hand.
#[test]
fn segments_follow_annex_a() {
    let sums = [1, 1, 1, -1];
    let halves = [128, 128];
    let collections = [
        Collection::new(&[0, 1], &[0, 1])
            .with_array(Signed16(&sums))
            .with_offsets(Signed16(&halves)),
        Collection::new(&[2], &[2]),
    ];
    let stages = [Stage::new(&collections)];
    let components = [plane(8, false), plane(8, false), plane(10, true)];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let codestream = encode_with_markers(&image, &options(), &with(staged(&stages))).unwrap();
    // Rsiz: Part 2 and its multiple component transformation.
    assert_eq!(codestream[6..8], [0x81, 0]);
    // The codestream has the mean less 128, from -128 to 127, and half the
    // difference, from -127.5 to 127.5. Both are signed of 8 bits.
    assert_eq!(codestream[40..42], [0, 3]);
    assert_eq!(codestream[42..51], [0x87, 1, 1, 0x87, 1, 1, 0x89, 1, 1]);
    let header = before_cod(&codestream, 3);
    let segments = segments(header);
    let (_, cod) = segments.iter().find(|(own, _)| *own == 0xff52).unwrap();
    assert_eq!(cod[4], 2, "SGcod names an array-based transformation");
    let place = header
        .windows(2)
        .position(|bytes| bytes == [0xff, 0x78])
        .unwrap();
    #[rustfmt::skip]
    let expected = [
        // CBD: three depths, one of them signed.
        0xff, 0x78, 0, 7, 0, 3, 7, 7, 0x89,
        // MCT: array 1 is for decorrelation, of 16-bit integers.
        0xff, 0x74, 0, 16, 0, 0, 0x01, 1, 0, 0, 0, 1, 0, 1, 0, 1, 0xff, 0xff,
        // MCT: array 1 of offsets.
        0xff, 0x74, 0, 12, 0, 0, 0x02, 1, 0, 0, 0, 128, 0, 128,
        // MCC: stage 1 has two collections.
        0xff, 0x75, 0, 31, 0, 0, 1, 0, 0, 0, 2,
        1, 0, 2, 0, 1, 0, 2, 0, 1, 0, 1, 1,
        1, 0, 1, 2, 0, 1, 2, 0, 0, 0,
        // MCO: one stage, number 1.
        0xff, 0x77, 0, 4, 1, 1,
    ];
    assert_eq!(header[place..][..expected.len()], expected);
}

/// One depth for all components takes one byte. Each element type has its own
/// number, arrays that several collections share are written once, and indices
/// from 256 take two bytes.
#[test]
fn each_form_follows_annex_a() {
    let indices: Vec<u16> = (0..258).collect();
    let (first, last) = indices.split_at(256);
    let ones = [1.0_f32, 0.0, 0.0, 1.0];
    let doubles = [2.0_f64, 0.0, 0.0, 0.5];
    let offsets = [-1_i32, 1 << 20];
    let one = [
        Collection::new(first, first),
        Collection::new(last, last)
            .with_array(Float32(&ones))
            .with_offsets(Signed32(&offsets)),
    ];
    let two = [
        Collection::new(first, first),
        Collection::new(last, last).with_array(Float64(&doubles)),
    ];
    let three = [Collection::new(&indices, &indices)];
    // The same again, in other storage.
    let again = [1.0_f32, 0.0, 0.0, 1.0];
    let four = [
        Collection::new(last, last).with_array(Float32(&again)),
        Collection::new(first, first),
    ];
    let stages = [&one[..], &two, &three, &four].map(Stage::new);
    let components = vec![plane(20, true); 258];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let codestream = encode_with_markers(&image, &options(), &with(staged(&stages))).unwrap();
    let found = segments(before_cod(&codestream, 258));
    let of = |marker| {
        let own = found.iter().filter(move |(own, _)| *own == marker);
        own.map(|(_, body)| *body).collect::<Vec<_>>()
    };
    assert_eq!(of(0xff78), [[0x81, 2, 0x93]]);
    #[rustfmt::skip]
    let arrays: [&[u8]; 3] = [
        // Array 1 of 32-bit floating point.
        &[0, 0, 0x09, 1, 0, 0,
          0x3f, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x3f, 0x80, 0, 0],
        // Array 2 of 64-bit floating point.
        &[0, 0, 0x0d, 2, 0, 0,
          0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
          0, 0, 0, 0, 0, 0, 0, 0, 0x3f, 0xe0, 0, 0, 0, 0, 0, 0],
        // Offsets 1 of 32-bit integers.
        &[0, 0, 0x06, 1, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0x10, 0, 0],
    ];
    assert_eq!(of(0xff74), arrays);
    let stages = of(0xff75);
    // The indices from 256 on, and the numbers of the arrays.
    let tail = |offsets, array| {
        [
            1, 0x80, 2, 1, 0, 1, 1, 0x80, 2, 1, 0, 1, 1, 0, offsets, array,
        ]
    };
    let bytes: Vec<u8> = (0..=255).collect();
    let head = [&[1, 1, 0][..], &bytes, &[1, 0], &bytes, &[0, 0, 0]].concat();
    for (number, body, expected) in [
        (1, stages[0], [&head[..], &tail(1, 1)].concat()),
        (2, stages[1], [&head[..], &tail(0, 2)].concat()),
        (4, stages[3], [&tail(0, 1)[..], &head].concat()),
    ] {
        assert_eq!(body[..7], [0, 0, number, 0, 0, 0, 2]);
        assert_eq!(body[7..], expected);
    }
    // Every index takes two bytes where one needs them.
    assert_eq!(
        stages[2][..14],
        [0, 0, 3, 0, 0, 0, 1, 1, 0x81, 2, 0, 0, 0, 1]
    );
    assert_eq!(stages[2].len(), 7 + 1 + 2 * (2 + 2 * 258) + 3);
    // The stages in the order that a decoder runs them.
    assert_eq!(of(0xff77), [[4, 1, 2, 3, 4]]);
}

/// An array and a stage of more bytes than a segment holds go on in the next,
/// whose bytes follow on: Zmct and Zmcc number them, and the first tells the
/// last.
#[test]
fn long_series_take_several_segments() {
    // 100 components that all depend on one another: 80 000 bytes.
    let indices: Vec<u16> = (0..100).collect();
    let mut elements = vec![0.0_f64; 100 * 100];
    for (row, own) in elements.chunks_mut(100).enumerate() {
        own[row] = 1.0;
        own[99] = 1.0;
    }
    let collections = [Collection::new(&indices, &indices).with_array(Float64(&elements))];
    let stages = [Stage::new(&collections)];
    let components = vec![plane(8, true); 100];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let codestream = encode_with_markers(&image, &options(), &with(staged(&stages))).unwrap();
    let found = segments(before_cod(&codestream, 100));
    let arrays: Vec<_> = found.iter().filter(|(own, _)| *own == 0xff74).collect();
    assert_eq!(arrays.len(), 2);
    assert_eq!(arrays[0].1[..6], [0, 0, 0x0d, 1, 0, 1]);
    assert_eq!(arrays[1].1[..4], [0, 1, 0x0d, 1]);
    let joined = [&arrays[0].1[6..], &arrays[1].1[4..]].concat();
    let written: Vec<u8> = elements.iter().flat_map(|own| own.to_be_bytes()).collect();
    assert_eq!(joined, written);

    // 16 384 components of two bytes, in and out: 65 544 bytes.
    let indices: Vec<u16> = (0..16_384).collect();
    let collections = [Collection::new(&indices, &indices)];
    let stages = [Stage::new(&collections)];
    let components = vec![plane(8, true); 16_384];
    let image = GeneralEncodeImage::new(1, 1, &components);
    let codestream = encode_with_markers(&image, &options(), &with(staged(&stages))).unwrap();
    let found = segments(before_cod(&codestream, 16_384));
    let stages: Vec<_> = found.iter().filter(|(own, _)| *own == 0xff75).collect();
    assert_eq!(stages.len(), 2);
    assert_eq!(stages[0].1[..7], [0, 0, 1, 0, 1, 0, 1]);
    assert_eq!(stages[1].1[..3], [0, 1, 1]);
    let joined = [&stages[0].1[7..], &stages[1].1[3..]].concat();
    let mut written = vec![1];
    for _ in 0..2 {
        written.extend([0xc0, 0]);
        written.extend(indices.iter().flat_map(|own| own.to_be_bytes()));
    }
    written.extend([0; 3]);
    assert_eq!(joined, written);
}

/// The codestream's samples for one of each image component.
fn forward(
    components: &[(u8, bool, i32)],
    part2: GeneralEncodePart2<'_>,
) -> Result<(Vec<f64>, Vec<u8>)> {
    let words: Vec<_> = components.iter().map(|own| own.2.to_le_bytes()).collect();
    let components: Vec<_> = components
        .iter()
        .zip(&words)
        .map(|((bits, signed, _), word)| {
            let word = &word[..usize::from(bits.div_ceil(8))];
            GeneralEncodeComponent::new(*bits, *signed, word, 4).with_quantization(STEP)
        })
        .collect();
    let image = GeneralEncodeImage::new(1, 1, &components);
    let (options, markers) = (options(), with(part2));
    let execution = Execution::unlimited();
    let plan = Plan::new(&image, &options, &markers, &execution)?.unwrap();
    let (image, markers) = plan.coded(&markers);
    let grid = check_grid(&image, &options)?;
    let mut planes = Planes::new(&plan, &grid, grid.image, &execution)?;
    let found = parts(
        &image,
        &Settings::plain(&options),
        markers.part2,
        &grid,
        grid.image,
    )
    .map(|part| Ok(planes.next(&part)?[0]))
    .collect::<Result<_>>()?;
    planes.finish()?;
    let depths = image.components.iter().map(|own| own.bits_per_sample);
    Ok((found, depths.collect()))
}

/// The samples of the codestream are those that Equation J-2 makes the image
/// of, by hand.
#[test]
fn samples_are_those_that_the_arrays_make_the_image_of() {
    // Means less 128 and halved differences.
    let collections = [Collection::new(&[0, 1], &[0, 1])
        .with_array(Signed16(&[1, 1, 1, -1]))
        .with_offsets(Float32(&[128.0, 128.0]))];
    let stages = [Stage::new(&collections)];
    for (samples, expected) in [
        ([100, 50], [-53.0, 25.0]),
        ([0, 0], [-128.0, 0.0]),
        ([255, 0], [-0.5, 127.5]),
        ([0, 255], [-0.5, -127.5]),
        ([255, 255], [127.0, 0.0]),
    ] {
        let image = samples.map(|sample| (8, false, sample));
        let found = forward(&image, staged(&stages));
        assert_eq!(found, Ok((expected.to_vec(), vec![8, 8])));
    }

    // Two stages, which exchange the components on the way, and three
    // components of the image from two of the codestream. Y1 = 2 C0 + 1 and
    // Y0 = 4 C1 - 1; W0 = Y0, W1 = Y1 and W2 = Y0 + Y1. The nearest to W0 = 9,
    // W1 = 21 and W2 = 36 by least squares has 2 C0 = 22 and 4 C1 = 12.
    let one = [Collection::new(&[0, 1], &[1, 0])
        .with_array(Signed32(&[2, 0, 0, 4]))
        .with_offsets(Signed32(&[1, -1]))];
    let two = [
        Collection::new(&[0, 1], &[2, 0, 1]).with_array(Float64(&[1.0, 1.0, 1.0, 0.0, 0.0, 1.0]))
    ];
    let stages = [Stage::new(&one), Stage::new(&two)];
    let image = [(8, true, 9), (8, false, 21), (12, true, 36)];
    let (found, _) = forward(&image, staged(&stages)).unwrap();
    for (found, expected) in found.iter().zip([11.0, 3.0]) {
        assert!((found - expected).abs() < 1e-12, "{found}");
    }

    // An input of a collection may come twice: W0 = 2 C0 + C1 and W1 = C0.
    let collections = [
        Collection::new(&[0, 1, 0], &[0]).with_array(Signed16(&[1, 1, 1])),
        Collection::new(&[0], &[1]),
    ];
    let stages = [Stage::new(&collections)];
    let image = [(8, true, 100), (8, true, -20)];
    let (found, depths) = forward(&image, staged(&stages)).unwrap();
    // C1 = W0 - 2 W1 is at most 127 + 256 and at least -128 - 254.
    assert_eq!(depths, [8, 10]);
    for (found, expected) in found.iter().zip([-20.0, 140.0]) {
        assert!((found - expected).abs() < 1e-12, "{found}");
    }

    // A null array has ones on its diagonal and zeros after it.
    let collections = [Collection::new(&[0], &[0, 1]).with_offsets(Signed16(&[0, 7]))];
    let stages = [Stage::new(&collections)];
    let found = forward(&[(8, true, -5), (8, true, 77)], staged(&stages));
    assert_eq!(found, Ok((vec![-5.0], vec![8])));
}

/// A point transform is undone after the stages (K.1), so that its curve comes
/// before them here. CBD has the coded depth, and NLT the image's.
#[test]
fn point_transforms_come_before_the_stages() {
    // From 8 bits to 10: four times the sample.
    let values = [0, 255];
    let table = GeneralEncodePointTable::new(8, &values, 10);
    let own = [
        GeneralEncodePart2Component::default()
            .with_point_transform(GeneralEncodePointTransform::Table(table)),
        GeneralEncodePart2Component::default(),
    ];
    let collections = [Collection::new(&[0, 1], &[0, 1]).with_array(Signed16(&[1, 1, 0, 1]))];
    let stages = [Stage::new(&collections)];
    let part2 = staged(&stages).with_components(&own);
    // Values of 0 to 1023 less 0 to 255 lie from -255 to 1023.
    let (found, depths) = forward(&[(8, false, 255), (8, false, 3)], part2).unwrap();
    // 1021 to 1023 decode to 255, and the middle of them is coded.
    assert_eq!((found, depths), (vec![1022.0 - 3.0, 3.0], vec![11, 9]));
    let components = [plane(8, false); 2];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let codestream = encode_with_markers(&image, &options(), &with(part2)).unwrap();
    assert_eq!(codestream[6..8], [0x83, 0]);
    let found = segments(before_cod(&codestream, 2));
    let depths = found.iter().find(|(own, _)| *own == 0xff78).unwrap();
    assert_eq!(depths.1, [0, 2, 9, 7]);
    let curve = found.iter().find(|(own, _)| *own == 0xff76).unwrap();
    assert_eq!(curve.1[..3], [0, 0, 7]);
}

/// Each depth is the least that holds what the image can make of the
/// component, and is known without samples.
#[test]
fn depths_are_the_least_that_hold_the_samples() {
    let depths = |components: &[GeneralEncodeComponent<'_>], array: &[f64], offsets: &[f64]| {
        let indices: Vec<u16> = (0..components.len() as u16).collect();
        let collections = [Collection::new(&indices, &indices)
            .with_array(Float64(array))
            .with_offsets(Float64(offsets))];
        let stages = [Stage::new(&collections)];
        component_depths(&GeneralEncodeImage::new(4, 4, components), &staged(&stages))
    };
    let empty = |bits, signed| GeneralEncodeComponent::new(bits, signed, &[], 0);
    // 0 to 255 needs nine bits with a sign, less 128 it needs eight, and
    // -128.5 is just past eight. 128 counts as within them, though the highest
    // value of the depth is 127.
    for (offset, expected) in [(0.0, 9), (128.0, 8), (128.5, 9), (127.0, 8), (126.5, 9)] {
        let found = depths(&[empty(8, false)], &[1.0], &[offset]);
        assert_eq!(found, Ok(vec![expected]), "{offset}");
    }
    // Weights of the decoder's side, so that a small one makes large samples.
    for (weight, expected) in [
        (1.0, 8),
        (0.5, 9),
        (0.501, 9),
        (2.0, 7),
        (128.0, 1),
        (1e9, 1),
    ] {
        let found = depths(&[empty(8, true)], &[weight], &[0.0]);
        assert_eq!(found, Ok(vec![expected]), "{weight}");
    }
    let found = depths(&[empty(27, true)], &[1.0], &[0.0]);
    assert_eq!(found, Ok(vec![27]));
    assert!(depths(&[empty(27, true)], &[0.99], &[0.0]).is_err());
    assert!(depths(&[empty(27, true)], &[1.0], &[1.0]).is_err());
    assert!(depths(&[empty(0, true)], &[1.0], &[0.0]).is_err());

    // Without stages they are the image's, after any point transform.
    let components = [empty(8, false), empty(12, true)];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let found = component_depths(&image, &GeneralEncodePart2::default());
    assert_eq!(found, Ok(vec![8, 12]));
    let none = GeneralEncodeImage::new(4, 4, &[]);
    let collections = [Collection::new(&[0], &[0])];
    assert!(component_depths(&none, &staged(&[Stage::new(&collections)])).is_err());
}

/// A dense matrix without structure, over more components than one run of the
/// inner loops takes, undone by the arrays themselves.
#[test]
fn large_matrices_are_inverted_closely() {
    for (inputs, outputs) in [(41, 41), (30, 43)] {
        let mut state = 1_u32;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            f64::from(state >> 16) / 65536.0 - 0.5
        };
        let array: Vec<f64> = (0..inputs * outputs).map(|_| next()).collect();
        let offsets: Vec<f64> = (0..outputs).map(|_| 100.0 * next()).collect();
        let codestream: Vec<f64> = (0..inputs).map(|_| 60.0 * next()).collect();
        let (from, to): (Vec<u16>, Vec<u16>) = (
            (0..inputs as u16).collect(),
            (0..outputs as u16).rev().collect(),
        );
        let collections = [Collection::new(&from, &to)
            .with_array(Float64(&array))
            .with_offsets(Float64(&offsets))];
        let stages = [Stage::new(&collections)];
        let mut exact = vec![0.0; outputs];
        for (row, output) in array.chunks(inputs).zip(&to) {
            let sum: f64 = row.iter().zip(&codestream).map(|(a, b)| a * b).sum();
            exact[usize::from(*output)] = sum + offsets[usize::from(outputs as u16 - 1 - output)];
        }
        // Whole samples put the codestream's off a little, and the image that
        // comes back by no more than they were.
        let image: Vec<_> = exact
            .iter()
            .map(|own| (14, true, own.round() as i32))
            .collect();
        let (found, _) = forward(&image, staged(&stages)).unwrap();
        let mut squares = [0.0; 2];
        for ((row, output), exact) in array.chunks(inputs).zip(&to).zip(exact.iter().rev()) {
            let sum: f64 = row.iter().zip(&found).map(|(a, b)| a * b).sum();
            let back = sum + offsets[usize::from(outputs as u16 - 1 - output)];
            let sample = f64::from(image[usize::from(*output)].2);
            assert!((back - sample).abs() < if inputs == outputs { 1e-9 } else { 2.0 });
            squares[0] += (back - sample) * (back - sample);
            squares[1] += (exact - sample) * (exact - sample);
        }
        assert!(squares[0] <= squares[1], "least squares is the nearest");
    }
}

fn refusal(
    components: &[GeneralEncodeComponent<'_>],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> (&'static str, Option<u16>, &'static str) {
    let image = GeneralEncodeImage::new(4, 4, components);
    let refused = requirements(&image, options, markers).unwrap_err();
    assert_eq!(
        encode_with_markers(&image, options, markers).err(),
        Some(refused.clone())
    );
    match refused {
        GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            message,
        } => (parameter, component, message),
        other => panic!("{other:?}"),
    }
}

/// Stages that no codestream has a form or a meaning for.
#[test]
fn stages_outside_annex_j_are_refused() {
    let hand_on = |inputs, outputs| Collection::new(inputs, outputs);
    let both = hand_on(&[0, 1], &[0, 1]);
    let cases: [(&[&[Collection<'_>]], &str); 24] = [
        (&[&[]], "needs a component collection"),
        (&[&[hand_on(&[], &[0, 1])]], "an input and an output"),
        (&[&[hand_on(&[0], &[])]], "an input and an output"),
        (
            &[&[both.with_array(Signed16(&[1, 0, 0]))]],
            "for each input of each output",
        ),
        (
            &[&[both.with_array(Float64(&[1.0; 5]))]],
            "for each input of each output",
        ),
        (
            &[&[both.with_offsets(Signed32(&[1]))]],
            "an offset for each output",
        ),
        (
            &[&[both.with_array(Float32(&[1.0, 0.0, f32::NAN, 1.0]))]],
            "must be finite",
        ),
        (
            &[&[both.with_offsets(Float64(&[0.0, f64::INFINITY]))]],
            "must be finite",
        ),
        (
            &[&[hand_on(&[0, 16_384], &[0, 1])]],
            "at most 16384 components",
        ),
        (&[&[hand_on(&[0, 2], &[0, 1])]], "must go into a collection"),
        (&[&[hand_on(&[1], &[0, 1])]], "must go into a collection"),
        (
            &[&[hand_on(&[0, 1], &[0, 2])]],
            "that the image does not have",
        ),
        (
            &[&[hand_on(&[0, 1], &[0, 2])], &[both]],
            "that the next one does not take",
        ),
        (
            &[&[hand_on(&[0, 1], &[0, 0])]],
            "must not make the same component",
        ),
        (
            &[&[both, hand_on(&[0], &[1])]],
            "must not make the same component",
        ),
        (
            &[&[hand_on(&[0], &[0])]],
            "must make every component of the image",
        ),
        (
            &[&[hand_on(&[0, 1, 2], &[0, 1])]],
            "must not have more components than the image",
        ),
        // Component 1 of the second stage is null, and so is that of the image.
        (
            &[
                &[hand_on(&[0, 1], &[0])],
                &[hand_on(&[0], &[0]), hand_on(&[1], &[1])],
            ],
            "make an image component of nothing",
        ),
        (
            &[&[both.with_array(Signed16(&[1, 2, 2, 4]))]],
            "they have no inverse",
        ),
        (
            &[&[both.with_array(Signed16(&[0; 4]))]],
            "they have no inverse",
        ),
        (
            &[&[both.with_array(Signed16(&[1, 0, 1, 0]))]],
            "they have no inverse",
        ),
        (
            &[&[both.with_array(Float64(&[1.0, 1.0, 1.0, 1.0 + 1e-6]))]],
            "more than 27 bits",
        ),
        (
            &[&[both.with_offsets(Signed32(&[1 << 27, 0]))]],
            "more than 27 bits",
        ),
        // The second stage takes back what the first adds, which leaves no
        // bits for the samples.
        (
            &[
                &[both.with_offsets(Float64(&[1e15, 0.0]))],
                &[both.with_offsets(Float64(&[-1e15, 0.0]))],
            ],
            "too uneven",
        ),
    ];
    let components = [plane(8, false); 2];
    for (collections, expected) in cases {
        let stages: Vec<_> = collections.iter().map(|own| Stage::new(own)).collect();
        let (parameter, _, message) = refusal(&components, &options(), &with(staged(&stages)));
        assert_eq!(parameter, "component_stages");
        assert!(message.contains(expected), "{expected}: {message}");
    }
    // Components that a collection joins, at once or through another stage.
    let mut unlike = [plane(8, false); 3];
    unlike[1] = unlike[1].with_separation(2, 1);
    let through = [
        [hand_on(&[0, 2], &[0, 2]), hand_on(&[1], &[1])],
        [
            hand_on(&[0], &[0]),
            hand_on(&[1, 2], &[1, 2]).with_array(Signed16(&[1, 1, 0, 1])),
        ],
    ];
    let through = through.each_ref().map(|own| Stage::new(own));
    let found = refusal(&unlike, &options(), &with(staged(&through)));
    assert_eq!((found.0, found.1), ("component_stages", Some(1)));
    let apart = [[hand_on(&[0, 2], &[0, 2]), hand_on(&[1], &[1])]];
    let apart = [Stage::new(&apart[0])];
    let image = GeneralEncodeImage::new(4, 4, &unlike);
    let found = encode_with_markers(&image, &options(), &with(staged(&apart))).unwrap();
    assert_eq!(found[42..51], [0x88, 1, 1, 0x88, 2, 1, 0x88, 1, 1]);
}

/// Counts and work are bounded before either is done.
#[test]
fn stages_are_limited_together() {
    let limit = |components: &[GeneralEncodeComponent<'_>], stages: &[Stage<'_>]| {
        let image = GeneralEncodeImage::new(4, 4, components);
        requirements(&image, &options(), &with(staged(stages)))
    };
    let exceeded = |resource, requested, limit| {
        Err(GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        })
    };
    let components = [plane(8, true); 1];
    let hand_on = [Collection::new(&[0], &[0])];
    let stages = vec![Stage::new(&hand_on); 256];
    assert!(limit(&components, &stages[..255]).is_ok());
    let found = limit(&components, &stages);
    assert_eq!(found, exceeded("component stages", 256, 255));

    // 256 arrays, of which each stage but the last has its own.
    let arrays: Vec<_> = (0..256_i16).map(|own| [1 + own % 2, 0, own, 1]).collect();
    let collections: Vec<_> = arrays
        .iter()
        .zip(0_u16..)
        .map(|(own, place)| {
            let indices = [2 * place, 2 * place + 1];
            (indices, own)
        })
        .collect();
    let collections: Vec<_> = collections
        .iter()
        .map(|(indices, own)| Collection::new(indices, indices).with_array(Signed16(*own)))
        .collect();
    let many = vec![plane(8, true); 512];
    assert!(limit(&many[..510], &[Stage::new(&collections[..255])]).is_ok());
    let found = limit(&many, &[Stage::new(&collections)]);
    assert_eq!(found, exceeded("arrays", 256, 255));

    // One array for every collection is one, however many there are.
    let indices: Vec<u16> = (0..16_384).collect();
    let pairs: Vec<_> = indices
        .chunks(2)
        .map(|own| Collection::new(own, own).with_array(Signed16(&[1, 1, 1, -1])))
        .collect();
    let most = vec![plane(8, true); 16_384];
    assert!(limit(&most, &[Stage::new(&pairs)]).is_ok());

    // Qmcc has 14 bits, and components that are handed on can share a
    // collection.
    let single: Vec<_> = indices
        .chunks(1)
        .map(|own| Collection::new(own, own))
        .collect();
    let found = limit(&most, &[Stage::new(&single)]);
    assert_eq!(found, exceeded("collections of a stage", 16_384, 16_383));
    assert!(limit(&most[1..], &[Stage::new(&single[..16_383])]).is_ok());

    // 1449 squared is just more than 2^21, and 1024 components in one matrix
    // are the most whose inversion is within the work.
    let square = |count: usize| {
        let mut elements = vec![0_i16; count * count];
        elements[..count].fill(1);
        for own in 0..count {
            elements[own * count + own] = 1;
        }
        elements
    };
    let matrix = |count: usize| {
        let elements = square(count);
        let own = [
            Collection::new(&indices[..count], &indices[..count]).with_array(Signed16(&elements))
        ];
        limit(&most[..count], &[Stage::new(&own)])
    };
    let found = matrix(1449);
    assert_eq!(
        found,
        exceeded("array elements", 1 + 2 * 1449 + 1449 * 1449, 1 << 21)
    );
    let found = matrix(1025);
    let work = 1025 * 1025 * 1025;
    assert_eq!(
        found,
        exceeded("products of component arrays", work, 1 << 30)
    );
}

/// What has no rule beside component stages is refused by name, and so is what
/// a component that the codestream does not have asks for.
#[test]
fn options_without_a_rule_are_refused() {
    let collections = [Collection::new(&[0], &[0, 1])];
    let fewer = [Stage::new(&collections)];
    let collections = [Collection::new(&[0, 1], &[0, 1])];
    let same = [Stage::new(&collections)];
    let components = [plane(8, false); 2];
    let part2 = staged(&same);
    fn name(
        components: &[GeneralEncodeComponent<'_>],
        options: &GeneralEncodeOptions,
        markers: &GeneralEncodeMarkers<'_>,
    ) -> (&'static str, Option<u16>) {
        let (parameter, component, _) = refusal(components, options, markers);
        (parameter, component)
    }
    let offsets = part2.with_dc_offsets(GeneralEncodeDcOffsets::Unsigned8(&[1, 1]));
    assert_eq!(
        name(&components, &options(), &with(offsets)),
        ("dc_offsets", None)
    );
    let transformed = options().with_component_transform(true);
    assert_eq!(
        name(&components, &transformed, &with(part2)),
        ("component_transform", None)
    );
    let cinema = options().with_profile(GeneralEncodeProfile::Cinema2k(
        GeneralEncodeFrameRate::new(24, 1),
    ));
    assert_eq!(name(&components, &cinema, &with(part2)), ("part2", None));

    let exact = [
        components[0],
        components[1].with_quantization(GeneralEncodeQuantization::Reversible),
    ];
    assert_eq!(
        name(&exact, &options(), &with(part2)),
        ("quantization", Some(1))
    );
    // It does not matter for a component that the codestream does not have.
    let image = GeneralEncodeImage::new(4, 4, &exact);
    assert!(requirements(&image, &options(), &with(staged(&fewer))).is_ok());

    let region = components[1].with_region(GeneralEncodeRegion::Rectangle {
        x: 1,
        y: 1,
        width: 2,
        height: 2,
    });
    let regions = [components[0], region];
    let found = name(&regions, &options(), &with(staged(&fewer)));
    assert_eq!(found, ("region", Some(1)));
    let image = GeneralEncodeImage::new(4, 4, &regions);
    assert!(requirements(&image, &options(), &with(part2)).is_ok());
    let nothing = GeneralEncodePart2Component::default();
    for (own, expected) in [
        (
            nothing.with_deadzone(GeneralEncodeDeadzone::Derived(1)),
            "deadzone",
        ),
        (nothing.with_trellis(true), "trellis"),
    ] {
        let own = [nothing, own];
        let found = name(
            &components,
            &options(),
            &with(staged(&fewer).with_components(&own)),
        );
        assert_eq!(found, (expected, Some(1)));
        let image = GeneralEncodeImage::new(4, 4, &components);
        let markers = with(part2.with_components(&own));
        assert!(requirements(&image, &options(), &markers).is_ok());
    }
    let quality = [30_000];
    let layers = GeneralEncodeLayers::PsnrMillidecibels(&quality);
    assert_eq!(
        name(
            &components,
            &options(),
            &with(staged(&fewer)).with_quality_layers(layers)
        ),
        ("quality_layers", None)
    );
}

/// Planes and samples are the image's, and errors name its components.
#[test]
fn the_image_s_own_planes_are_checked() {
    let collections = [Collection::new(&[0], &[0, 1])];
    let stages = [Stage::new(&collections)];
    let markers = with(staged(&stages));
    let encode = |components: &[GeneralEncodeComponent<'_>]| {
        encode_with_markers(
            &GeneralEncodeImage::new(4, 4, components),
            &options(),
            &markers,
        )
    };
    let named = |error| match error {
        GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            ..
        } => (parameter, component),
        other => panic!("{other:?}"),
    };
    let whole = plane(8, false);
    let short = GeneralEncodeComponent::new(8, false, &[0; 15], 4).with_quantization(STEP);
    let narrow = GeneralEncodeComponent::new(8, false, &[0; 64], 3).with_quantization(STEP);
    assert!(encode(&[whole, whole]).is_ok());
    let found = named(encode(&[whole, short]).unwrap_err());
    assert_eq!(found, ("samples", Some(1)));
    let found = named(encode(&[whole, narrow]).unwrap_err());
    assert_eq!(found, ("stride_bytes", Some(1)));
    // No codestream component is made of the second plane alone in this image,
    // yet a sample out of its range is found.
    let nulls = [Collection::new(&[0], &[0, 1]).with_array(Signed16(&[1, 0]))];
    let stages = [Stage::new(&nulls)];
    let wild = GeneralEncodeComponent::new(7, false, &[200; 16], 4).with_quantization(STEP);
    let components = [whole, wild];
    let found = encode_with_markers(
        &GeneralEncodeImage::new(4, 4, &components),
        &options(),
        &with(staged(&stages)),
    );
    assert!(matches!(
        found,
        Err(GeneralEncodeError::SampleOutOfRange { component: 1, .. })
    ));
}

/// Errors count in fractions of what they become in the image.
#[test]
fn errors_count_as_the_image_s() {
    let depths = [(8, false), (10, true)].map(|(bits, signed)| plane(bits, signed));
    let image = GeneralEncodeImage::new(4, 4, &depths);
    let execution = Execution::unlimited();
    let collections = [Collection::new(&[0, 1], &[0, 1]).with_array(Signed16(&[1, 2, 3, 4]))];
    let stages = [Stage::new(&collections)];
    let markers = with(staged(&stages));
    let plan = Plan::new(&image, &options(), &markers, &execution)
        .unwrap()
        .unwrap();
    // One in component 0 is a 256th of image component 0 and three 1024ths of
    // component 1.
    let square = |value: f64| value * value;
    let expected = square(1.0 / 256.0) + square(3.0 / 1024.0);
    assert!((plan.range(0) * expected - 1.0).abs() < 1e-12);
    let expected = square(2.0 / 256.0) + square(4.0 / 1024.0);
    assert!((plan.range(1) * expected - 1.0).abs() < 1e-12);
    let errors = |component| [10.0, 100.0][component];
    assert_eq!(plan.image_error(0, errors), 10.0 + 4.0 * 100.0);
    assert_eq!(plan.image_error(1, errors), 9.0 * 10.0 + 16.0 * 100.0);
}

/// The planes held at once are those that a component yet to come needs.
#[test]
fn planes_are_kept_while_they_are_needed() {
    let bytes = |stages: &[Stage<'_>], count: usize| {
        let components = vec![plane(8, true); count];
        let image = GeneralEncodeImage::new(4, 4, &components);
        let (execution, options) = (Execution::unlimited(), options());
        let markers = with(staged(stages));
        let plan = Plan::new(&image, &options, &markers, &execution);
        let grid = check_grid(&image, &options).unwrap();
        plan.unwrap().unwrap().plane_bytes(grid.image) / 16
    };
    // One by one: 4 bytes a sample and 8 for the sum, or 12 for sum and index.
    let indices: Vec<u16> = (0..8).collect();
    let apart = [Collection::new(&indices, &indices)];
    assert_eq!(bytes(&[Stage::new(&apart)], 8), 12);
    // Two by two: both until the second is made.
    let pairs: Vec<_> = indices
        .chunks(2)
        .map(|own| Collection::new(own, own).with_array(Signed16(&[1, 1, 1, -1])))
        .collect();
    assert_eq!(bytes(&[Stage::new(&pairs)], 8), 8 + 12);
}

/// The stop flag is looked at while the stages are worked out and while a
/// plane is transformed.
#[test]
fn stages_can_be_stopped() {
    let indices: Vec<u16> = (0..40).collect();
    let mut elements = vec![1_i16; 1600];
    (0..40).for_each(|own| elements[41 * own] = 50);
    let collections = [Collection::new(&indices, &indices).with_array(Signed16(&elements))];
    let stages = [Stage::new(&collections)];
    let components = vec![plane(8, true); 40];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let (options, markers) = (options(), with(staged(&stages)));
    let mut stopped = 0;
    for checks in 0.. {
        let execution = Execution::unlimited();
        execution.checks.store(checks, Ordering::Relaxed);
        match Plan::new(&image, &options, &markers, &execution) {
            Err(error) => assert_eq!(error, GeneralEncodeError::Cancelled),
            Ok(_) => break,
        }
        stopped += 1;
    }
    assert!(stopped > 200, "{stopped}");
}

/// The storage that `requirements` tells is enough on one thread and no byte
/// of it is spare in the check that comes first.
#[test]
fn storage_is_counted() {
    let indices: Vec<u16> = (0..60).collect();
    let mut elements = vec![1_i16; 3600];
    (0..60).for_each(|own| elements[61 * own] = 80);
    let collections = [Collection::new(&indices, &indices).with_array(Signed16(&elements))];
    let stages = [Stage::new(&collections)];
    let components = vec![plane(8, true); 60];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let (options, markers) = (options(), with(staged(&stages)));
    let need = requirements(&image, &options, &markers).unwrap();
    assert_eq!(need.component_samples, 16 * 60);
    let plain = requirements(&image, &options, &GeneralEncodeMarkers::default()).unwrap();
    // Two matrices of 3600 weights of 16 bytes.
    assert!(need.working_bytes > plain.working_bytes + 2 * 3600 * 16);
    let run = |bytes| {
        let control = GeneralEncodeControl::default()
            .with_max_threads(1)
            .with_max_working_bytes(bytes);
        encode_with_control(&image, &options, &markers, &control)
    };
    assert!(run(need.working_bytes + (1 << 16)).is_ok());
    assert!(matches!(
        run(need.working_bytes - 1),
        Err(GeneralEncodeError::LimitExceeded { .. })
    ));
}

/// Comments can borrow one buffer many times over, so what they come to is
/// refused before any is copied, beside component stages too. None of it
/// counts as working storage.
#[test]
fn comments_that_share_a_buffer_stand_beside_stages() {
    static TEXT: [u8; 65_000] = [b'x'; 65_000];
    const COMMENTS: usize = 64;
    // The marker, Lcom and Rcom come before each text.
    const BYTES: usize = COMMENTS * (2 + 2 + 2 + TEXT.len());
    let comments = [GeneralEncodeComment::Latin(&TEXT); COMMENTS];
    let indices: Vec<u16> = (0..60).collect();
    let mut elements = vec![1_i16; 3600];
    (0..60).for_each(|own| elements[61 * own] = 80);
    let collections = [Collection::new(&indices, &indices).with_array(Signed16(&elements))];
    let stages = [Stage::new(&collections)];
    let components = vec![plane(8, true); 60];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let options = options();
    let target = [BYTES as u64 + 140_000];
    for layers in [
        GeneralEncodeLayers::default(),
        GeneralEncodeLayers::Bytes(&target),
    ] {
        let plain = with(staged(&stages)).with_quality_layers(layers);
        let markers = plain.with_comments(&comments);
        let need = requirements(&image, &options, &plain).unwrap();
        assert_eq!(requirements(&image, &options, &markers), Ok(need));

        let control = GeneralEncodeControl::default()
            .with_max_threads(1)
            .with_max_working_bytes(need.working_bytes + (1 << 16));
        for limit in [0, BYTES as u64 - 1] {
            assert_eq!(
                encode_with_control(
                    &image,
                    &options,
                    &markers,
                    &control.with_max_output_bytes(limit)
                ),
                Err(GeneralEncodeError::LimitExceeded {
                    resource: "output bytes",
                    requested: BYTES as u64,
                    limit,
                })
            );
        }

        // The output is that without comments, with them at the end of the
        // main header.
        let bare = encode_with_markers(&image, &options, &plain).unwrap();
        let whole = bare.len() + BYTES;
        let mut output = Vec::with_capacity(whole);
        encode_into(&image, &options, &markers, &control, &mut output).unwrap();
        assert_eq!(output.len(), whole);
        let header = 4 + 38 + 3 * 60 + before_cod(&bare, 60).len();
        let sot = header
            + bare[header..]
                .windows(4)
                .position(|bytes| bytes == [0xff, 0x90, 0, 10])
                .unwrap();
        assert_eq!(output[..sot], bare[..sot]);
        for comment in output[sot..sot + BYTES].chunks(BYTES / COMMENTS) {
            assert_eq!(comment[..6], [0xff, 0x64, 0xfd, 0xec, 0, 1]);
            assert_eq!(comment[6..], TEXT);
        }
        assert_eq!(output[sot + BYTES..], bare[sot..]);

        let exact = GeneralEncodeControl::default().with_max_output_bytes(whole as u64);
        assert_eq!(
            encode_with_control(&image, &options, &markers, &exact).as_ref(),
            Ok(&output)
        );
        for control in [
            exact.with_max_output_bytes(whole as u64 - 1),
            control.with_max_working_bytes(need.working_bytes - 1),
        ] {
            assert!(matches!(
                encode_with_control(&image, &options, &markers, &control),
                Err(GeneralEncodeError::LimitExceeded { .. })
            ));
        }
    }
}
