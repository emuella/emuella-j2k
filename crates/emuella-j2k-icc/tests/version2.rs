//! Version 2 profiles, checked against values worked from the text of
//! ICC.1:2001-04. Clause and page references are to it, by PDF page.

use emuella_j2k_icc::{
    ColourSpace, DeviceClass, Error, GreyModel, MatrixModel, Pcs, PcsColour, Profile,
    RenderingIntent, Signature, Transform, UnsupportedFeature, Version,
};
use support::{Parts, assert_components, clut, curv, fixed, is_malformed, lut8, lut16, para, xyz};

mod support;

const PERCEPTUAL: RenderingIntent = RenderingIntent::Perceptual;
const RELATIVE: RenderingIntent = RenderingIntent::MediaRelativeColorimetric;
const SATURATION: RenderingIntent = RenderingIntent::Saturation;
const ABSOLUTE: RenderingIntent = RenderingIntent::IccAbsoluteColorimetric;
const INTENTS: [RenderingIntent; 4] = [PERCEPTUAL, RELATIVE, SATURATION, ABSOLUTE];

/// The illuminant of Table 9 (page 21) and A.1 (page 74), as the header stores it.
const D50: [f64; 3] = [0.9642, 1.0, 0.8249];
const LINE: &[u16] = &[0, 0xFFFF];

type Tags = Vec<(&'static [u8; 4], Vec<u8>)>;

/// A version 2.1 profile holding `tags`.
fn profile(
    class: &[u8; 4],
    space: &[u8; 4],
    pcs: &[u8; 4],
    tags: &[(&[u8; 4], Vec<u8>)],
) -> Vec<u8> {
    changed(&support::profile(class, space, pcs, tags), 8, &[2, 0x10])
}

fn changed(bytes: &[u8], at: usize, value: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes[at..at + value.len()].copy_from_slice(value);
    bytes
}

/// The profile with a size field that agrees with its length.
fn resized(bytes: &[u8]) -> Vec<u8> {
    changed(bytes, 0, &(bytes.len() as u32).to_be_bytes())
}

fn transform(bytes: &[u8], intent: RenderingIntent) -> Result<Transform<'_>, Error> {
    Profile::parse(bytes)
        .expect("the header and tag table are valid")
        .transform(intent)
}

#[track_caller]
fn colour(bytes: &[u8], intent: RenderingIntent, device: &[f64]) -> PcsColour {
    transform(bytes, intent)
        .expect("the profile offers a transform")
        .evaluate(device)
        .expect("the device values fit")
}

#[track_caller]
fn assert_colour(actual: PcsColour, expected: PcsColour) {
    match (actual, expected) {
        (PcsColour::Xyz(actual), PcsColour::Xyz(expected))
        | (PcsColour::Lab(actual), PcsColour::Lab(expected)) => {
            assert_components(actual, expected);
        }
        _ => panic!("{actual:?} is not {expected:?}"),
    }
}

fn refused_feature<T>(result: Result<T, Error>) -> Option<UnsupportedFeature> {
    match result {
        Err(Error::Unsupported { feature, .. }) => Some(feature),
        _ => None,
    }
}

fn missing(tag: &[u8; 4]) -> Error {
    Error::MissingTag {
        tag: Signature(*tag),
    }
}

fn matrix_model(bytes: &[u8]) -> Result<MatrixModel, Error> {
    Profile::parse(bytes)?.matrix_model()
}

fn grey_model(bytes: &[u8]) -> Result<GreyModel, Error> {
    Profile::parse(bytes)?.grey_model()
}

/// Colorants and curves chosen here: a square, a line, and samples of 0, 1/5
/// and 1 at 0, 1/2 and 1.
fn matrix_tags() -> Tags {
    vec![
        (b"rXYZ", xyz([0.5, 0.25, 0.0])),
        (b"gXYZ", xyz([0.25, 0.625, 0.125])),
        (b"bXYZ", xyz([0.125, 0.125, 0.75])),
        (b"rTRC", curv(&[0x0200])),
        (b"gTRC", curv(&[])),
        (b"bTRC", curv(&[0, 13107, 65535])),
    ]
}

/// A CMYK output profile whose grid gives an L* of 80 (1 - C/4) (1 - K), an
/// a* of 4 + 64 (M - C) and a b* of 32 Y - 8, in the 16-bit encoding.
fn cmyk_profile() -> Vec<u8> {
    let mut grid = Vec::new();
    for point in 0..16_u16 {
        let [c, m, y, k] = [3, 2, 1, 0].map(|bit| point >> bit & 1);
        grid.extend([
            (4 - c) * 0x3300 * (1 - k),
            0x8400 + 0x4000 * m - 0x4000 * c,
            0x7800 + 0x2000 * y,
        ]);
    }
    let element = lut16(2, &[LINE; 4], &grid, [LINE; 3]);
    let tags = [(b"A2B0", element), (b"wtpt", xyz([0.75, 0.75, 0.5]))];
    profile(b"prtr", b"CMYK", b"Lab ", &tags)
}

/// The codes of the grid points of three channels, each code at the end of
/// its range that its channel is at.
fn corners(most: u16) -> Vec<u16> {
    (0..8_u16)
        .flat_map(|point| [2, 1, 0].map(|bit| most * (point >> bit & 1)))
        .collect()
}

/// 6.3.1.2 and 6.3.2.2 (pages 29 to 33): linear values from the curves, then
/// the colorants weighted by them.
#[test]
fn a_matrix_profile_is_evaluated() {
    for class in [b"scnr", b"mntr"] {
        let bytes = profile(class, b"RGB ", b"XYZ ", &matrix_tags());
        for (device, expected) in [
            ([0.0; 3], [0.0; 3]),
            ([1.0; 3], [0.875, 1.0, 0.875]),
            // Linear values of 1/4, 1/2 and 1/5.
            ([0.5, 0.5, 0.5], [0.275, 0.4, 0.2125]),
            // Linear values of 1, 1/4 and 3/5.
            ([1.0, 0.25, 0.75], [0.6375, 0.481_25, 0.481_25]),
        ] {
            let expected = PcsColour::Xyz(expected);
            assert_colour(colour(&bytes, PERCEPTUAL, &device), expected);
            let model = matrix_model(&bytes).expect("a matrix model");
            assert_colour(model.evaluate(device), expected);
        }
    }
}

/// 6.3.1.1, 6.3.2.1 and 6.3.3.1 (pages 28 to 33), with the curve's value as
/// the achromatic channel of the PCS.
#[test]
fn a_grey_profile_is_evaluated() {
    for class in [b"scnr", b"mntr", b"prtr"] {
        for (curve, device, connection) in [
            (curv(&[0x0300]), 0.5, 0.125),
            (curv(&[0, 13107, 65535]), 0.75, 0.6),
            // A curve from ink to light.
            (curv(&[0xFFFF, 0]), 0.75, 0.25),
        ] {
            let tags = [(b"kTRC", curve)];
            let bytes = profile(class, b"GRAY", b"XYZ ", &tags);
            let expected = PcsColour::Xyz(D50.map(|white| white * connection));
            assert_colour(colour(&bytes, RELATIVE, &[device]), expected);
            let model = grey_model(&bytes).expect("a grey model");
            assert_colour(model.evaluate(device), expected);
            let bytes = profile(class, b"GRAY", b"Lab ", &tags);
            let expected = PcsColour::Lab([connection * 100.0, 0.0, 0.0]);
            assert_colour(colour(&bytes, RELATIVE, &[device]), expected);
        }
    }
}

/// The PCS encodings of A.1 (pages 75 to 76), on the output of each
/// type of lookup table.
#[test]
fn lookup_tables_are_decoded() {
    let one = |pcs, element| {
        let bytes = profile(b"spac", b"GRAY", pcs, &[(b"A2B0", element)]);
        colour(&bytes, SATURATION, &[0.6])
    };
    let table = |code: [u16; 3]| lut16(2, &[LINE], &[code, code].concat(), [LINE; 3]);
    assert_colour(
        one(b"XYZ ", table([0x2000, 0x6000, 0xA000])),
        PcsColour::Xyz([0.25, 0.75, 1.25]),
    );
    for (code, expected) in [
        ([0x3300, 0x7E00, 0x9040], [20.0, -2.0, 16.25]),
        // L* above 100 is not used, and a* and b* above 127 are valid.
        ([0xFF20, 0xFFA0, 0x2000], [100.0, 127.625, -96.0]),
    ] {
        assert_colour(one(b"Lab ", table(code)), PcsColour::Lab(expected));
    }
    let ramp = std::array::from_fn(|entry| entry as u8);
    let code = [153, 100, 178];
    let element = lut8(2, &[ramp], &[code, code].concat(), [ramp; 3]);
    let expected = PcsColour::Lab([60.0, -28.0, 50.0]);
    assert_colour(one(b"Lab ", element), expected);
}

/// Sampled input and output tables, and a grid that is linear between its
/// points (6.5.7, pages 53 to 56).
#[test]
fn every_part_of_a_lookup_table_applies() {
    let input: [&[u16]; 3] = [&[0, 0, 0xFFFF], &[0xFFFF, 0, 0], &[0, 13107, 0xFFFF]];
    let output: [&[u16]; 3] = [
        &[0, 13107, 0xFFFF],
        &[0x6000, 0x4000, 0],
        &[0, 0x2000, 0x6000],
    ];
    let element = lut16(2, &input, &corners(0xFFFF), output);
    let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &[(b"A2B0", element)]);
    let whole = 65535.0 / 32768.0;
    for (device, expected) in [
        ([0.25, 0.0, 1.0], [0.0, 0.0, 0.75]),
        // The input tables give 1/2, 1/4 and 1/10.
        ([0.75, 0.375, 0.25], [whole / 5.0, 0.625, 0.05]),
    ] {
        let actual = colour(&bytes, PERCEPTUAL, &device);
        assert_colour(actual, PcsColour::Xyz(expected));
    }
}

#[test]
fn a_cmyk_profile_is_evaluated() {
    let bytes = cmyk_profile();
    for (device, expected) in [
        ([0.0; 4], [80.0, 4.0, -8.0]),
        ([0.0, 0.0, 0.0, 1.0], [0.0, 4.0, -8.0]),
        ([0.5, 1.0, 0.25, 0.2], [56.0, 36.0, 0.0]),
    ] {
        let expected = PcsColour::Lab(expected);
        assert_colour(colour(&bytes, RELATIVE, &device), expected);
    }
}

/// Where the two texts agree, so do the results: the same profile marked as
/// version 4 converts alike, under each intent and from each kind of model.
#[test]
fn both_versions_agree_where_their_texts_do() {
    let white = || (b"wtpt", xyz(D50));
    let ramp = std::array::from_fn(|entry| entry as u8);
    let mut matrix = matrix_tags();
    matrix.push(white());
    let grey = vec![(b"kTRC", curv(&[0x01C0])), white()];
    let codes = [30, 90, 200, 220, 140, 60];
    let grid = |code: u16| lut16(2, &[LINE], &[[0; 3], [code; 3]].concat(), [LINE; 3]);
    let tables = vec![
        (b"A2B0", lut8(2, &[ramp], &codes, [ramp; 3])),
        (b"A2B1", grid(0xE000)),
        (b"A2B2", grid(0xA000)),
        white(),
    ];
    for bytes in [
        cmyk_profile(),
        profile(b"mntr", b"RGB ", b"XYZ ", &matrix),
        profile(b"scnr", b"3CLR", b"XYZ ", &matrix),
        profile(b"prtr", b"GRAY", b"Lab ", &grey),
        profile(b"mntr", b"GRAY", b"XYZ ", &grey),
        profile(b"spac", b"GRAY", b"Lab ", &tables),
    ] {
        let version_4 = changed(&bytes, 8, &[4, 0x30]);
        for intent in INTENTS {
            for x in [0.0, 0.1, 0.45, 0.8, 1.0] {
                let device: Vec<f64> = (0..transform(&bytes, intent).expect("valid").inputs())
                    .map(|channel| x / (channel + 1) as f64)
                    .collect();
                assert_eq!(
                    colour(&bytes, intent, &device),
                    colour(&version_4, intent, &device)
                );
            }
        }
    }
}

/// 0.8 (pages 12 to 13) and Table 20 (page 28).
#[test]
fn each_intent_selects_its_tag() {
    let level = |code: u16| {
        let grid = [[code; 3]; 8].concat();
        lut16(2, &[LINE; 3], &grid, [LINE; 3])
    };
    let mut tags = matrix_tags();
    tags.push((b"wtpt", xyz(D50)));
    tags.push((b"A2B1", level(0x4000)));
    let bytes = profile(b"scnr", b"RGB ", b"XYZ ", &tags);
    let model = PcsColour::Xyz([0.875, 1.0, 0.875]);
    assert_colour(colour(&bytes, PERCEPTUAL, &[1.0; 3]), model);
    assert_colour(colour(&bytes, SATURATION, &[1.0; 3]), model);
    let half = PcsColour::Xyz([0.5; 3]);
    assert_colour(colour(&bytes, RELATIVE, &[1.0; 3]), half);
    // A2B0 also serves an intent without a tag of its own.
    tags.push((b"A2B0", level(0x2000)));
    let bytes = profile(b"scnr", b"RGB ", b"XYZ ", &tags);
    let quarter = PcsColour::Xyz([0.25; 3]);
    assert_colour(colour(&bytes, PERCEPTUAL, &[1.0; 3]), quarter);
    assert_colour(colour(&bytes, SATURATION, &[1.0; 3]), quarter);
    assert_colour(colour(&bytes, RELATIVE, &[1.0; 3]), half);
}

/// A.1 (page 75) scales by the media white point. A.3.1.1 (page 77) only
/// recommends that a display's is the PCS white.
#[test]
fn the_absolute_intent_scales_by_the_white_point() {
    let mut tags = matrix_tags();
    for class in [b"scnr", b"mntr"] {
        let bytes = profile(class, b"RGB ", b"XYZ ", &tags);
        assert_eq!(transform(&bytes, ABSOLUTE), Err(missing(b"wtpt")));
    }
    tags.push((b"wtpt", xyz([0.875, 1.0, 1.25])));
    for class in [b"scnr", b"mntr"] {
        let bytes = profile(class, b"RGB ", b"XYZ ", &tags);
        let expected = [0.875 * 0.875 / 0.9642, 1.0, 0.875 * 1.25 / 0.8249];
        let actual = colour(&bytes, ABSOLUTE, &[1.0; 3]);
        assert_colour(actual, PcsColour::Xyz(expected));
    }
    tags.last_mut().expect("the white point").1 = xyz([0.875, -1.0, 1.25]);
    let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
    assert!(is_malformed(transform(&bytes, ABSOLUTE)));
}

/// 6.5.7 and 6.5.8 (pages 55 and 58): the matrix applies to data in XYZ, with
/// the rows varying least rapidly, and is the identity for other data.
#[test]
fn a_matrix_applies_to_xyz_data() {
    let rows = [0.5, 0.25, 0.0, 0.0, 1.0, -0.5, 0.0, 0.0, 2.0];
    let with_matrix = |element: &[u8]| changed(element, 12, &rows.map(fixed).concat());
    let element = with_matrix(&lut16(2, &[LINE; 3], &corners(0xC000), [LINE; 3]));
    let cases = [
        ([0.5, 0.5, 0.25], [0.375, 0.375, 0.5]),
        // Results outside 0 to 1 are clipped, as are the device values.
        ([0.0, 0.25, 1.0], [0.0625, 0.0, 1.0]),
        ([2.0, f64::NAN, -1.0], [0.5, 0.0, 0.0]),
    ];
    for class in [b"scnr", b"spac"] {
        let tags = [(b"A2B0", element.clone())];
        let bytes = profile(class, b"XYZ ", b"XYZ ", &tags);
        for (device, expected) in cases {
            let actual = colour(&bytes, PERCEPTUAL, &device);
            let expected = expected.map(|value| 1.5 * value);
            assert_colour(actual, PcsColour::Xyz(expected));
        }
        let version_4 = changed(&bytes, 8, &[4]);
        assert!(is_malformed(transform(&version_4, PERCEPTUAL)));
        for space in [b"RGB ", b"Lab "] {
            let bytes = changed(&bytes, 16, space);
            assert!(is_malformed(transform(&bytes, PERCEPTUAL)));
        }
    }
    let ramp = std::array::from_fn(|entry| entry as u8);
    let grid = corners(0xFF).into_iter().map(|code| code as u8);
    let element = with_matrix(&lut8(2, &[ramp; 3], &grid.collect::<Vec<_>>(), [ramp; 3]));
    let bytes = profile(b"scnr", b"XYZ ", b"Lab ", &[(b"A2B0", element)]);
    for (device, [l, a, b]) in cases {
        let expected = [100.0 * l, 255.0 * a - 128.0, 255.0 * b - 128.0];
        let actual = colour(&bytes, PERCEPTUAL, &device);
        assert_colour(actual, PcsColour::Lab(expected));
    }
    // XYZ data has three channels.
    let element = lut16(2, &[LINE; 4], &[0; 48], [LINE; 3]);
    let element = with_matrix(&element);
    let bytes = profile(b"scnr", b"XYZ ", b"XYZ ", &[(b"A2B0", element)]);
    assert!(is_malformed(transform(&bytes, PERCEPTUAL)));
}

/// 6.1 (pages 21 to 26). What version 4 adds to the header does not bind a
/// version 2 profile.
#[test]
fn a_version_2_header_is_read() {
    let valid = profile(b"mntr", b"RGB ", b"XYZ ", &matrix_tags());
    let header = |bytes: &[u8]| Profile::parse(bytes).map(|profile| *profile.header());
    let read = header(&valid).expect("a valid header");
    let version = Version {
        major: 2,
        minor: 1,
        bug_fix: 0,
    };
    assert_eq!(read.version, version);
    assert_eq!(read.class, DeviceClass::Display);
    assert_eq!(read.colour_space, ColourSpace::Rgb);
    assert_eq!(read.pcs, Pcs::Xyz);
    assert_eq!(read.rendering_intent, PERCEPTUAL);
    for minor in [0x00, 0x20, 0x40, 0x99] {
        assert!(header(&changed(&valid, 9, &[minor])).is_ok());
    }

    // Bytes 84 to 127 are reserved without being zero, and the upper half of
    // the intent is not the ICC's.
    let reserved = changed(&valid, 84, &[0xA5; 44]);
    assert_eq!(header(&reserved), Ok(read));
    let intent = changed(&valid, 64, &[0x12, 0x34, 0, 2]);
    let intent = header(&intent).expect("a valid intent");
    assert_eq!(intent.rendering_intent, SATURATION);
    for bytes in [
        &reserved,
        &changed(&valid, 64, &[0x12, 0x34, 0, 2]),
        // The rule that only whole words make a profile.
        &resized(&[&valid[..], &[0]].concat()),
    ] {
        assert!(header(bytes).is_ok());
        assert!(is_malformed(header(&changed(bytes, 8, &[4]))));
    }

    for (at, value) in [
        (3, &[valid[3] - 1][..]),
        (9, &[0xA0]),
        (9, &[0x0A]),
        (10, &[1]),
        (12, b"none"),
        (16, b"none"),
        (20, b"RGB "),
        (36, b"ascp"),
        (66, &[1]),
        (67, &[4]),
        (69, &[1]),
        (72, &[0; 4]),
    ] {
        let result = header(&changed(&valid, at, value));
        assert!(is_malformed(result), "{at}");
    }
    for class in [b"link", b"abst", b"nmcl"] {
        assert_eq!(
            refused_feature(header(&changed(&valid, 12, class))),
            Some(UnsupportedFeature::DeviceClass)
        );
    }
}

/// parametricCurveType and lutAToBType came later than ICC.1:2001-04, which
/// states curveType for the curve tags (pages 39 to 42), and lut8Type or
/// lut16Type for the lookup-table tags (pages 38 to 39).
#[test]
fn later_element_types_are_refused() {
    let mut tags = matrix_tags();
    tags[4].1 = para(0, &[2.0]);
    let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
    assert!(is_malformed(matrix_model(&bytes)));
    assert!(is_malformed(transform(&bytes, PERCEPTUAL)));
    let version_4 = changed(&bytes, 8, &[4]);
    assert!(matrix_model(&version_4).is_ok());

    let bytes = profile(b"prtr", b"GRAY", b"Lab ", &[(b"kTRC", para(0, &[2.0]))]);
    assert!(is_malformed(grey_model(&bytes)));

    let element = Parts {
        b: vec![curv(&[]); 3],
        clut: clut(&[2], 1, &[0; 6]),
        a: vec![curv(&[])],
        ..Parts::default()
    }
    .element(1);
    let bytes = profile(b"prtr", b"GRAY", b"Lab ", &[(b"A2B0", element)]);
    assert!(is_malformed(transform(&bytes, PERCEPTUAL)));
    let version_4 = changed(&bytes, 8, &[4]);
    assert!(transform(&version_4, PERCEPTUAL).is_ok());
}

/// 5.3.10 and 6.5.26 (pages 18 and 72). Negative values in a matrix column
/// belong to version 4 only.
#[test]
fn negative_matrix_columns_are_refused() {
    let mut tags = matrix_tags();
    tags[2].1 = xyz([0.125, -0.125, 0.75]);
    let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
    assert!(is_malformed(transform(&bytes, PERCEPTUAL)));
    assert!(matrix_model(&changed(&bytes, 8, &[4])).is_ok());
}

/// 6.3.1.2 (page 29) gives any three-component input profile the matrix
/// model, and 6.3.2.2 (page 32) gives it to RGB display profiles.
#[test]
fn a_display_matrix_needs_rgb_data() {
    let tags = matrix_tags();
    for space in [b"YCbr", b"CMY ", b"3CLR"] {
        let bytes = profile(b"scnr", space, b"XYZ ", &tags);
        assert!(transform(&bytes, PERCEPTUAL).is_ok());
        let bytes = profile(b"mntr", space, b"XYZ ", &tags);
        assert_eq!(
            refused_feature(matrix_model(&bytes)),
            Some(UnsupportedFeature::Model)
        );
        assert_eq!(transform(&bytes, PERCEPTUAL), Err(missing(b"A2B0")));
        let version_4 = changed(&bytes, 8, &[4]);
        assert!(transform(&version_4, PERCEPTUAL).is_ok());
    }
}

#[test]
fn profiles_without_a_transform_are_refused() {
    let tags = matrix_tags();
    for (class, space, pcs) in [
        (b"prtr", b"RGB ", b"XYZ "),
        (b"spac", b"RGB ", b"XYZ "),
        (b"scnr", b"RGB ", b"Lab "),
        (b"scnr", b"CMYK", b"XYZ "),
    ] {
        let bytes = profile(class, space, pcs, &tags);
        assert_eq!(transform(&bytes, PERCEPTUAL), Err(missing(b"A2B0")));
        assert_eq!(
            refused_feature(matrix_model(&bytes)),
            Some(UnsupportedFeature::Model)
        );
    }
    let bytes = profile(b"scnr", b"RGB ", b"XYZ ", &tags[..5]);
    assert_eq!(transform(&bytes, PERCEPTUAL), Err(missing(b"bTRC")));
    // Version 2 does not define the floating-point tags.
    let bytes = profile(b"prtr", b"CMYK", b"Lab ", &[(b"D2B0", vec![0; 8])]);
    assert_eq!(transform(&bytes, PERCEPTUAL), Err(missing(b"A2B0")));
    assert_eq!(
        refused_feature(transform(&changed(&bytes, 8, &[4]), PERCEPTUAL)),
        Some(UnsupportedFeature::FloatingPointTransform)
    );
    // Page 58 leaves this encoding to the implementation.
    let ramp = std::array::from_fn(|entry| entry as u8);
    let element = lut8(2, &[ramp], &[0; 6], [ramp; 3]);
    let bytes = profile(b"scnr", b"GRAY", b"XYZ ", &[(b"A2B0", element)]);
    assert_eq!(
        refused_feature(transform(&bytes, PERCEPTUAL)),
        Some(UnsupportedFeature::LookupTable)
    );
}

/// No truncation is read, and every other change to one byte gives an error or
/// finite colours, with sRGB in 0 to 1.
#[test]
fn damaged_profiles_fail_closed() {
    let mut tags = matrix_tags();
    tags.push((b"wtpt", xyz(D50)));
    let matrix = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
    let element = lut16(2, &[LINE; 3], &corners(0xC000), [LINE; 3]);
    let element = changed(&element, 12, &[0.75, 0.5, 0.25].map(fixed).concat());
    let tags = [(b"A2B0", element), (b"wtpt", xyz(D50))];
    let xyz_data = profile(b"spac", b"XYZ ", b"XYZ ", &tags);
    let grey = profile(b"prtr", b"GRAY", b"Lab ", &[(b"kTRC", curv(&[0, 9, 99]))]);
    let mut evaluated = 0;
    let mut check = |bytes: &[u8]| {
        let Ok(profile) = Profile::parse(bytes) else {
            return;
        };
        for intent in INTENTS {
            let Ok(transform) = profile.transform(intent) else {
                continue;
            };
            let device = vec![0.3; transform.inputs()];
            let colour = transform.evaluate(&device).expect("the values fit");
            let linear = [colour.to_xyz(), colour.to_linear_srgb()].concat();
            assert!(linear.iter().all(|value| value.is_finite()));
            let encoded = colour.to_srgb();
            assert!(encoded.iter().all(|value| (0.0..=1.0).contains(value)));
            evaluated += 1;
        }
    };
    for valid in [cmyk_profile(), matrix, xyz_data, grey] {
        for length in 0..valid.len() {
            assert!(Profile::parse(&valid[..length]).is_err());
            if length >= 4 {
                check(&resized(&valid[..length]));
            }
        }
        for at in 0..valid.len() {
            for change in 1..=u8::MAX {
                check(&changed(&valid, at, &[valid[at] ^ change]));
            }
        }
    }
    assert!(evaluated > 0);
}
