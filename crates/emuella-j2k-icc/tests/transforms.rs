//! Whole profiles, from device values to the output colour spaces, checked
//! against values worked from the text of ICC.1:2010 and of ISO/IEC
//! 15444-1:2024 J.8.3.

use emuella_j2k_icc::{
    Error, PcsColour, Profile, RenderingIntent, Signature, Transform, UnsupportedFeature,
};
use support::{
    Parts, assert_components, clut, curv, is_malformed, is_truncated, lut8, lut16, matrix, para,
    profile, words, xyz,
};

mod support;

const PERCEPTUAL: RenderingIntent = RenderingIntent::Perceptual;
const RELATIVE: RenderingIntent = RenderingIntent::MediaRelativeColorimetric;
const SATURATION: RenderingIntent = RenderingIntent::Saturation;
const ABSOLUTE: RenderingIntent = RenderingIntent::IccAbsoluteColorimetric;
const INTENTS: [RenderingIntent; 4] = [PERCEPTUAL, RELATIVE, SATURATION, ABSOLUTE];

const D50: [f64; 3] = [0.9642, 1.0, 0.8249];
const LINE: &[u16] = &[0, 0xFFFF];

type Tags = Vec<(&'static [u8; 4], Vec<u8>)>;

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
fn assert_lab(actual: PcsColour, expected: [f64; 3]) {
    let PcsColour::Lab(actual) = actual else {
        panic!("{actual:?} is not PCSLAB");
    };
    assert_components(actual, expected);
}

#[track_caller]
fn assert_xyz(actual: PcsColour, expected: [f64; 3]) {
    let PcsColour::Xyz(actual) = actual else {
        panic!("{actual:?} is not PCSXYZ");
    };
    assert_components(actual, expected);
}

/// A lutAToBType from `inputs` channels to the 16-bit codes `code`, whatever
/// the device values.
fn constant(inputs: usize, code: [u16; 3]) -> Vec<u8> {
    let points = vec![code; 1 << inputs].concat();
    Parts {
        b: vec![curv(&[]); 3],
        clut: clut(&vec![2; inputs], 2, &words(&points).collect::<Vec<_>>()),
        a: vec![curv(&[]); inputs],
        ..Parts::default()
    }
    .element(inputs)
}

fn matrix_tags() -> Tags {
    vec![
        (b"rXYZ", xyz([0.5, 0.25, 0.0])),
        (b"gXYZ", xyz([0.25, 0.5, 0.125])),
        (b"bXYZ", xyz([0.125, 0.25, 0.5])),
        (b"rTRC", curv(&[0x0200])),
        (b"gTRC", curv(&[])),
        (b"bTRC", para(0, &[2.0])),
    ]
}

fn refused_feature(result: Result<Transform<'_>, Error>) -> Option<UnsupportedFeature> {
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

/// The encodings of 6.3.4.2, which lut8Type and lutAToBType use for the PCS.
/// The colours are chosen here and their codes worked from the linear scales.
#[test]
fn version_4_encodings_are_decoded() {
    let one = |pcs, element| {
        let bytes = profile(b"scnr", b"GRAY", pcs, &[(b"A2B0", element)]);
        colour(&bytes, PERCEPTUAL, &[0.3])
    };
    for code in [[1, 0x4000, 0x7FFF], [0xC000, 0xA000, 0xE001]] {
        let expected = code.map(|code| f64::from(code) / 32768.0);
        assert_xyz(one(b"XYZ ", constant(1, code)), expected);
        // A lut16Type has the same encoding of PCSXYZ.
        let element = lut16(2, &[LINE], &[code, code].concat(), [LINE; 3]);
        assert_xyz(one(b"XYZ ", element), expected);
    }
    let ramp = std::array::from_fn(|entry| entry as u8);
    for (code, expected) in [
        ([51, 127, 144], [20.0, -1.0, 16.0]),
        ([204, 28, 228], [80.0, -100.0, 100.0]),
    ] {
        // The 16-bit encoding of these values is the 8-bit one times 257.
        let words = code.map(|code: u8| u16::from(code) * 257);
        assert_lab(one(b"Lab ", constant(1, words)), expected);
        let element = lut8(2, &[ramp], &[code, code].concat(), [ramp; 3]);
        assert_lab(one(b"Lab ", element), expected);
    }
}

/// The legacy encoding of a lut16Type (10.8), worked in the same way.
#[test]
fn a_lut16_uses_the_legacy_lab_encoding() {
    for (code, expected) in [
        ([0x3300, 0x7F00, 0x9080], [20.0, -1.0, 16.5]),
        ([0xCC00, 0x1C00, 0xE400], [80.0, -100.0, 100.0]),
        // L* above 100 is not used, and a* and b* above 127 are valid.
        ([0xFF40, 0xFF80, 0xFFC0], [100.0, 127.5, 127.75]),
    ] {
        let element = lut16(2, &[LINE], &[code, code].concat(), [LINE; 3]);
        let bytes = profile(b"prtr", b"GRAY", b"Lab ", &[(b"A2B0", element)]);
        assert_lab(colour(&bytes, PERCEPTUAL, &[0.3]), expected);
    }
}

/// A.3 and 6.4, with the function's values chosen first.
#[test]
fn lab_converts_to_xyz() {
    // The slope of the straight piece from L* to Y.
    let slope = 27.0 / 24389.0;
    for (lab, ratios) in [
        ([100.0, 0.0, 0.0], [1.0; 3]),
        ([0.0; 3], [0.0; 3]),
        // The cube roots are 3/4, 1/2 and 1/4.
        ([42.0, 125.0, 50.0], [0.421_875, 0.125, 0.015_625]),
        // The pieces meet at L* = 8.
        ([8.0, 0.0, 0.0], [8.0 * slope; 3]),
        ([7.0, 0.0, 0.0], [7.0 * slope; 3]),
        ([9.0, 0.0, 0.0], [(25.0_f64 / 116.0).powi(3); 3]),
        // The straight piece continues below zero.
        (
            [0.0, -128.0, 100.0],
            [-0.256 * 108.0 / 841.0, 0.0, -0.5 * 108.0 / 841.0],
        ),
    ] {
        let expected = [0, 1, 2].map(|index| D50[index] * ratios[index]);
        assert_components(PcsColour::Lab(lab).to_xyz(), expected);
        assert_components(PcsColour::Xyz(expected).to_xyz(), expected);
    }
}

/// ISO/IEC 15444-1:2024 Equations J-7 and J-8.
#[test]
fn xyz_converts_to_linear_and_encoded_srgb() {
    let encode = |linear: f64| 1.055 * linear.powf(1.0 / 2.4) - 0.055;
    let colour = PcsColour::Xyz([0.5, 0.25, 0.125]);
    let linear = [1.101_187_5, -0.006_025, 0.154_45];
    assert_components(colour.to_linear_srgb(), linear);
    assert_components(colour.to_srgb(), [1.0, 0.0, encode(0.154_45)]);
    // Below the threshold of 0.0031308, and just above it.
    let colour = PcsColour::Xyz([0.001, 0.0, 0.002_25]);
    let linear = [0.002_029_625, -0.000_903_35, 0.003_234_6];
    assert_components(colour.to_linear_srgb(), linear);
    let expected = [12.92 * 0.002_029_625, 0.0, encode(0.003_234_6)];
    assert_components(colour.to_srgb(), expected);
    // The rows of Equation J-7 take the PCS white point to 1 within 0.0006.
    for value in PcsColour::Lab([100.0, 0.0, 0.0]).to_linear_srgb() {
        assert!((value - 1.0).abs() < 0.0006, "{value}");
    }
}

/// A matrix profile and a grey one of each PCS, through every output.
#[test]
fn models_without_tables_serve_every_intent() {
    // Linear values of 1/4, 1/2 and 1/16.
    let device = [0.5, 0.5, 0.25];
    let relative = [0.257_812_5, 0.328_125, 0.093_75];
    let mut tags = matrix_tags();
    tags.push((b"wtpt", xyz([0.5, 0.75, 0.25])));
    let bytes = profile(b"scnr", b"RGB ", b"XYZ ", &tags);
    for intent in [PERCEPTUAL, RELATIVE, SATURATION] {
        assert_xyz(colour(&bytes, intent, &device), relative);
    }
    let white = [0x8000, 0xC000, 0x4000].map(|units: u16| f64::from(units) / 65536.0);
    let scaled = |value: [f64; 3]| [0, 1, 2].map(|index| value[index] * white[index] / D50[index]);
    assert_xyz(colour(&bytes, ABSOLUTE, &device), scaled(relative));

    // L* of 8 gives a luminance of 216/24389.
    let wtpt = xyz([0.5, 0.75, 0.25]);
    let tags = [(b"kTRC", curv(&[])), (b"wtpt", wtpt)];
    for (class, pcs, luminance) in [
        (b"scnr", b"XYZ ", 0.08),
        (b"prtr", b"XYZ ", 0.08),
        (b"prtr", b"Lab ", 216.0 / 24389.0),
    ] {
        let bytes = profile(class, b"GRAY", pcs, &tags);
        for intent in [PERCEPTUAL, RELATIVE, SATURATION] {
            let actual = colour(&bytes, intent, &[0.08]);
            assert_components(actual.to_xyz(), D50.map(|value| value * luminance));
        }
        let expected = white.map(|value| value * luminance);
        assert_xyz(colour(&bytes, ABSOLUTE, &[0.08]), expected);
    }
}

/// F.3's note gives the lutAToBType equivalent to a matrix model. It scales
/// the matrix by the PCSXYZ encoding, to the resolution of its numbers.
#[test]
fn a_matrix_model_equals_its_lookup_table() {
    let scale = 32768.0 / 65535.0;
    let rows = [
        0.5, 0.25, 0.125, 0.25, 0.5, 0.25, 0.0, 0.125, 0.5, 0.0, 0.0, 0.0,
    ];
    let element = Parts {
        b: vec![curv(&[]); 3],
        matrix: matrix(rows.map(|entry| entry * scale)),
        m: vec![curv(&[0x0200]), curv(&[]), para(0, &[2.0])],
        ..Parts::default()
    }
    .element(3);
    let table = profile(b"mntr", b"RGB ", b"XYZ ", &[(b"A2B0", element)]);
    let model = profile(b"mntr", b"RGB ", b"XYZ ", &matrix_tags());
    for device in [[0.0; 3], [1.0; 3], [0.5, 0.5, 0.25], [0.9, 0.1, 0.7]] {
        let table = colour(&table, PERCEPTUAL, &device).to_xyz();
        let model = colour(&model, PERCEPTUAL, &device).to_xyz();
        for (table, model) in table.into_iter().zip(model) {
            assert!((table - model).abs() < 5e-5, "{table} is not {model}");
        }
    }
}

/// A CMYK profile whose grid gives an L* of 100 (1 - C/5) (1 - K), an a* of
/// 64 (M - C) and a b* of 64 Y.
fn cmyk_profile() -> Vec<u8> {
    let mut grid = Vec::new();
    for point in 0..16_u16 {
        let [c, m, y, k] = [point >> 3, point >> 2 & 1, point >> 1 & 1, point & 1];
        grid.extend([
            (5 - c) * 13056 * (1 - k),
            0x8000 + 0x4000 * m - 0x4000 * c,
            0x8000 + 0x4000 * y,
        ]);
    }
    let element = lut16(2, &[LINE; 4], &grid, [LINE; 3]);
    let tags = [(b"A2B1", element), (b"wtpt", xyz([0.75, 0.75, 0.5]))];
    profile(b"prtr", b"CMYK", b"Lab ", &tags)
}

#[test]
fn cmyk_converts_to_every_output() {
    let bytes = cmyk_profile();
    for (device, expected) in [
        ([0.0; 4], [100.0, 0.0, 0.0]),
        ([1.0, 0.0, 0.0, 0.0], [80.0, -64.0, 0.0]),
        ([0.0, 1.0, 1.0, 0.0], [100.0, 64.0, 64.0]),
        ([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
        ([0.5, 0.75, 0.25, 0.5], [45.0, 16.0, 16.0]),
    ] {
        assert_lab(colour(&bytes, RELATIVE, &device), expected);
    }
    // L* of 50 is a cube root of 33/58.
    let grey = [0.0, 0.0, 0.0, 0.5];
    let luminance = (33.0_f64 / 58.0).powi(3);
    let relative = colour(&bytes, RELATIVE, &grey);
    assert_components(relative.to_xyz(), D50.map(|value| value * luminance));
    let sums = [
        3.1337 * 0.9642 - 1.6173 - 0.4907 * 0.8249,
        -0.9785 * 0.9642 + 1.9162 + 0.0334 * 0.8249,
        0.0720 * 0.9642 - 0.2290 + 1.4056 * 0.8249,
    ];
    let linear = sums.map(|sum| sum * luminance);
    assert_components(relative.to_linear_srgb(), linear);
    let encoded = linear.map(|value| 1.055 * value.powf(1.0 / 2.4) - 0.055);
    assert_components(relative.to_srgb(), encoded);
    // Paper white is the media white point of the ICC-absolute intent.
    let absolute = |device| colour(&bytes, ABSOLUTE, device);
    assert_xyz(absolute(&[0.0; 4]), [0.75, 0.75, 0.5]);
    let expected = [0.75, 0.75, 0.5].map(|value| value * luminance);
    assert_xyz(absolute(&grey), expected);
}

/// The legacy encoding applies to the PCS side of a lut16Type only (10.8).
#[test]
fn lab_device_data_has_its_own_encoding() {
    // Codes for L* 40, a* -28 and b* 72 in Tables 12 and 13.
    let device = [40.0 / 100.0, 100.0 / 255.0, 200.0 / 255.0];
    let identity = Parts {
        b: vec![curv(&[]); 3],
        ..Parts::default()
    }
    .element(3);
    let bytes = profile(b"spac", b"Lab ", b"Lab ", &[(b"A2B0", identity)]);
    assert_lab(colour(&bytes, PERCEPTUAL, &device), [40.0, -28.0, 72.0]);

    // The output tables' 0xFF00 turns the device encoding into the legacy one.
    let corners: Vec<u16> = (0..8_u16)
        .flat_map(|point| [point >> 2, point >> 1 & 1, point & 1])
        .map(|bit| bit * 0xFFFF)
        .collect();
    let to_legacy: &[u16] = &[0, 0xFF00];
    let element = lut16(2, &[LINE; 3], &corners, [to_legacy; 3]);
    let bytes = profile(b"spac", b"Lab ", b"Lab ", &[(b"A2B0", element)]);
    assert_lab(colour(&bytes, PERCEPTUAL, &device), [40.0, -28.0, 72.0]);
}

/// Two to fifteen named colours, whose mean is the lightness.
#[test]
fn n_colour_data_converts() {
    for (signature, inputs) in [(b"2CLR", 2), (b"6CLR", 6), (b"FCLR", 15)] {
        let points: Vec<u16> = (0..1_u32 << inputs)
            .flat_map(|point| {
                let lightness = f64::from(point.count_ones()) / inputs as f64 * 65280.0;
                [lightness as u16, 0x8000, 0x8000]
            })
            .collect();
        let element = lut16(2, &vec![LINE; inputs], &points, [LINE; 3]);
        let bytes = profile(b"prtr", signature, b"Lab ", &[(b"A2B0", element)]);
        let transform = transform(&bytes, SATURATION).expect("A2B0 serves every intent");
        assert_eq!(transform.inputs(), inputs);
        let device: Vec<f64> = (0..inputs)
            .map(|channel| channel as f64 / inputs as f64)
            .collect();
        let expected = 100.0 * device.iter().sum::<f64>() / inputs as f64;
        let colour = transform.evaluate(&device).expect("the device values fit");
        assert_lab(colour, [expected, 0.0, 0.0]);
        for wrong in [&device[1..], &[], &[0.5; 16]] {
            assert_eq!(transform.evaluate(wrong), None);
        }
    }
}

/// 8.10.2 and Table 25.
#[test]
fn each_intent_selects_its_tag() {
    let lightness = |level: u16| constant(3, [level * 257, 0x8080, 0x8080]);
    let mut tags: Tags = vec![
        (b"A2B0", lightness(51)),
        (b"A2B1", lightness(102)),
        (b"A2B2", lightness(153)),
        (b"D2B0", vec![0; 8]),
        (b"D2B1", vec![0; 8]),
        (b"wtpt", xyz([1.0; 3])),
    ];
    let level = |tags: &Tags, intent| {
        let bytes = profile(b"prtr", b"RGB ", b"Lab ", tags);
        // Undo the ICC-absolute scale, and so that of D50, to compare L*.
        let y = colour(&bytes, intent, &[0.5; 3]).to_xyz()[1];
        (116.0 * y.cbrt() - 16.0).round()
    };
    let levels = |tags: &Tags| INTENTS.map(|intent| level(tags, intent));
    assert_eq!(levels(&tags), [20.0, 40.0, 60.0, 40.0]);
    let saturation = tags.remove(2);
    assert_eq!(levels(&tags), [20.0, 40.0, 20.0, 40.0]);
    tags[1] = saturation;
    assert_eq!(levels(&tags), [20.0, 20.0, 60.0, 20.0]);
    tags.remove(1);
    assert_eq!(levels(&tags), [20.0; 4]);

    // Tables rank above curves and matrices, which serve what they do not.
    let table = |code| constant(3, code);
    for (tag, tabled) in [
        (b"A2B0", [true; 4]),
        (b"A2B1", [false, true, false, true]),
        (b"A2B2", [false, false, true, false]),
    ] {
        let mut tags = matrix_tags();
        tags.push((tag, table([0x8000; 3])));
        tags.push((b"wtpt", xyz(D50)));
        let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
        for (intent, tabled) in INTENTS.into_iter().zip(tabled) {
            let y = colour(&bytes, intent, &[0.0; 3]).to_xyz()[1];
            assert_eq!(y, if tabled { 1.0 } else { 0.0 }, "{intent:?}");
        }
    }
    // The same holds for grey profiles.
    let tags = [(b"kTRC", curv(&[])), (b"A2B0", constant(1, [0x8000; 3]))];
    let bytes = profile(b"prtr", b"GRAY", b"XYZ ", &tags);
    assert_xyz(colour(&bytes, RELATIVE, &[0.0]), [1.0; 3]);
}

/// A profile without the transform its class requires, or with only one that
/// this crate does not evaluate.
#[test]
fn profiles_without_a_transform_are_refused() {
    let curves = || vec![(b"kTRC", curv(&[]))];
    for (class, space, pcs, tags, tag) in [
        (b"prtr", b"CMYK", b"Lab ", vec![], b"A2B0"),
        // Clause 8 gives these no model of curves.
        (b"prtr", b"RGB ", b"XYZ ", matrix_tags(), b"A2B0"),
        (b"spac", b"RGB ", b"XYZ ", matrix_tags(), b"A2B0"),
        (b"spac", b"GRAY", b"XYZ ", curves(), b"A2B0"),
        (b"mntr", b"RGB ", b"Lab ", matrix_tags(), b"A2B0"),
        (b"mntr", b"RGB ", b"XYZ ", curves(), b"rXYZ"),
        (b"scnr", b"GRAY", b"XYZ ", vec![], b"kTRC"),
    ] {
        for intent in INTENTS {
            let bytes = profile(class, space, pcs, &tags);
            assert_eq!(transform(&bytes, intent), Err(missing(tag)));
            for unsupported in [b"D2B0", b"D2B1", b"D2B2", b"D2B3"] {
                let mut tags: Tags = tags.clone();
                tags.push((unsupported, vec![0; 8]));
                assert_eq!(
                    refused_feature(transform(&profile(class, space, pcs, &tags), intent)),
                    Some(UnsupportedFeature::FloatingPointTransform)
                );
            }
        }
    }
}

#[test]
fn a_lut8_with_pcsxyz_is_refused_by_name() {
    let ramp = std::array::from_fn(|entry| entry as u8);
    let element = lut8(2, &[ramp], &[0; 6], [ramp; 3]);
    let bytes = |pcs| profile(b"scnr", b"GRAY", pcs, &[(b"A2B0", element.clone())]);
    assert!(transform(&bytes(b"Lab "), PERCEPTUAL).is_ok());
    assert_eq!(
        refused_feature(transform(&bytes(b"XYZ "), PERCEPTUAL)),
        Some(UnsupportedFeature::LookupTable)
    );
}

#[test]
fn a_table_must_suit_the_data_colour_space() {
    let bytes = |space, inputs| {
        let tags = [(b"A2B0", constant(inputs, [0; 3]))];
        profile(b"prtr", space, b"Lab ", &tags)
    };
    for (space, channels) in [(b"GRAY", 1), (b"Lab ", 3), (b"CMYK", 4), (b"7CLR", 7)] {
        for inputs in 1..=8 {
            let bytes = bytes(space, inputs);
            let result = transform(&bytes, PERCEPTUAL);
            if inputs == channels {
                assert_eq!(result.map(|transform| transform.inputs()), Ok(channels));
            } else {
                assert!(is_malformed(result), "{space:?} {inputs}");
            }
        }
    }
}

/// A chosen tag that is not valid is not passed over for one that is.
#[test]
fn a_damaged_tag_is_not_passed_over() {
    let mut tags: Tags = vec![
        (b"A2B0", constant(3, [0; 3])),
        (b"A2B1", constant(3, [0; 3])[..40].to_vec()),
        (b"A2B2", curv(&[])),
        (b"wtpt", xyz(D50)),
    ];
    let bytes = profile(b"scnr", b"RGB ", b"Lab ", &tags);
    assert!(transform(&bytes, PERCEPTUAL).is_ok());
    assert!(is_truncated(transform(&bytes, RELATIVE)));
    assert!(is_truncated(transform(&bytes, ABSOLUTE)));
    assert!(is_malformed(transform(&bytes, SATURATION)));
    tags[1] = (b"A2B0", constant(3, [0; 3]));
    let bytes = profile(b"scnr", b"RGB ", b"Lab ", &tags);
    assert!(is_malformed(transform(&bytes, PERCEPTUAL)));
}

/// 9.2.34 and Equations 4 to 6: only the ICC-absolute intent reads `wtpt`.
#[test]
fn the_absolute_intent_needs_a_valid_white_point() {
    let result = |class, white: Option<Vec<u8>>, intent| {
        let mut tags = matrix_tags();
        tags.extend(white.map(|element| (b"wtpt", element)));
        let bytes = profile(class, b"RGB ", b"XYZ ", &tags);
        transform(&bytes, intent).map(|_| ())
    };
    let paper = xyz([0.75, 0.8, 0.6]);
    let negative = xyz([0.9642, -1.0, 0.8249]);
    let two = [xyz(D50), vec![0; 12]].concat();
    for intent in [PERCEPTUAL, RELATIVE, SATURATION] {
        for white in [None, Some(paper.clone()), Some(negative.clone())] {
            assert_eq!(result(b"mntr", white, intent), Ok(()));
        }
    }
    assert_eq!(result(b"scnr", None, ABSOLUTE), Err(missing(b"wtpt")));
    for element in [negative, two, curv(&[])] {
        assert!(is_malformed(result(b"scnr", Some(element), ABSOLUTE)));
    }
    assert!(is_truncated(result(
        b"scnr",
        Some(xyz(D50)[..16].to_vec()),
        ABSOLUTE
    )));
    // A display's media white point is the PCS illuminant.
    assert_eq!(result(b"scnr", Some(paper.clone()), ABSOLUTE), Ok(()));
    assert!(is_malformed(result(b"mntr", Some(paper), ABSOLUTE)));
    assert_eq!(result(b"mntr", Some(xyz(D50)), ABSOLUTE), Ok(()));
}

/// 6.2.1, NOTE 1: PCS values are already adapted, so `chad` changes nothing.
#[test]
fn the_chromatic_adaptation_tag_is_not_applied_again() {
    let mut tags = matrix_tags();
    tags.push((b"wtpt", xyz([0.75, 0.8, 0.6])));
    let without = profile(b"scnr", b"RGB ", b"XYZ ", &tags);
    let swap = [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0];
    let mut element = b"sf32\0\0\0\0".to_vec();
    element.extend(swap.iter().flat_map(|entry| support::fixed(*entry)));
    tags.push((b"chad", element));
    let with = profile(b"scnr", b"RGB ", b"XYZ ", &tags);
    for intent in INTENTS {
        let device = [0.2, 0.4, 0.8];
        assert_eq!(
            colour(&with, intent, &device),
            colour(&without, intent, &device)
        );
    }
}

/// 7.2.1, NOTE 2: a ColorSpace profile may leave the illuminant zero, and its
/// PCS white point is D50 all the same.
#[test]
fn a_colour_space_profile_may_omit_the_illuminant() {
    let tags = [
        (b"A2B0", constant(3, [51 * 257, 0x8080, 0x8080])),
        (b"wtpt", xyz(D50)),
    ];
    for class in [b"spac", b"scnr", b"mntr", b"prtr"] {
        let mut bytes = profile(class, b"RGB ", b"Lab ", &tags);
        bytes[68..80].fill(0);
        if class != b"spac" {
            assert!(is_malformed(Profile::parse(&bytes)));
            continue;
        }
        for intent in INTENTS {
            // L* of 20 has a cube root of 36/116.
            let grey = colour(&bytes, intent, &[0.5; 3]).to_xyz();
            for (value, white) in grey.into_iter().zip(D50) {
                let expected = white * (36.0_f64 / 116.0).powi(3);
                assert!((value - expected).abs() < 1e-5, "{value}");
            }
        }
        // Some of the illuminant is not none of it.
        bytes[73] = 1;
        assert!(is_malformed(Profile::parse(&bytes)));
    }
}

/// No changed byte makes a panic or a value that is not finite, for any
/// intent and output.
#[test]
fn damaged_profiles_fail_closed() {
    let mut tags = matrix_tags();
    tags.push((b"wtpt", xyz(D50)));
    tags.push((b"A2B2", constant(3, [0x1234, 0x8080, 0xFFFF])));
    let matrix = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
    let mut evaluated = 0;
    for valid in [cmyk_profile(), matrix] {
        for at in 0..valid.len() {
            for change in 1..=u8::MAX {
                let mut bytes = valid.clone();
                bytes[at] ^= change;
                let Ok(profile) = Profile::parse(&bytes) else {
                    continue;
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
            }
        }
    }
    assert!(evaluated > 0);
}
