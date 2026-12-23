//! Curves, models and refusals, checked against values worked from the text
//! of ICC.1:2010 with hand-built elements and profiles.

use emuella_j2k_icc::{
    ColourSpace, Curve, DeviceClass, Error, Pcs, PcsColour, Profile, RenderingIntent, Signature,
    UnsupportedFeature, Version,
};

/// An s15Fixed16Number (4.6).
fn fixed(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

fn curv(entries: &[u16]) -> Vec<u8> {
    let mut element = b"curv\0\0\0\0".to_vec();
    element.extend((entries.len() as u32).to_be_bytes());
    element.extend(entries.iter().flat_map(|entry| entry.to_be_bytes()));
    element
}

fn para(function: u16, parameters: &[f64]) -> Vec<u8> {
    let mut element = b"para\0\0\0\0".to_vec();
    element.extend(function.to_be_bytes());
    element.extend([0; 2]);
    element.extend(parameters.iter().flat_map(|value| fixed(*value)));
    element
}

fn xyz(value: [f64; 3]) -> Vec<u8> {
    let mut element = b"XYZ \0\0\0\0".to_vec();
    element.extend(value.iter().flat_map(|component| fixed(*component)));
    element
}

/// A version 4.3 profile holding `tags` in order, each padded to four bytes.
fn profile(
    class: &[u8; 4],
    space: &[u8; 4],
    pcs: &[u8; 4],
    tags: &[(&[u8; 4], Vec<u8>)],
) -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[8..10].copy_from_slice(&[4, 0x30]);
    bytes[12..16].copy_from_slice(class);
    bytes[16..20].copy_from_slice(space);
    bytes[20..24].copy_from_slice(pcs);
    bytes[36..40].copy_from_slice(b"acsp");
    for (index, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        bytes[68 + 4 * index..72 + 4 * index].copy_from_slice(&fixed(value));
    }
    bytes.extend((tags.len() as u32).to_be_bytes());
    let mut offset = 132 + 12 * tags.len();
    for (signature, element) in tags {
        bytes.extend(*signature);
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((element.len() as u32).to_be_bytes());
        offset += element.len().next_multiple_of(4);
    }
    for (_, element) in tags {
        bytes.extend(element);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    let size = bytes.len() as u32;
    bytes[..4].copy_from_slice(&size.to_be_bytes());
    bytes
}

fn matrix_tags() -> Vec<(&'static [u8; 4], Vec<u8>)> {
    vec![
        (b"rXYZ", xyz([0.5, 0.25, 0.0])),
        (b"gXYZ", xyz([0.25, 0.5, 0.125])),
        (b"bXYZ", xyz([0.125, 0.25, 0.5])),
        (b"rTRC", curv(&[0x0200])),
        (b"gTRC", curv(&[])),
        (b"bTRC", para(0, &[2.0])),
    ]
}

fn matrix_profile() -> Vec<u8> {
    profile(b"mntr", b"RGB ", b"XYZ ", &matrix_tags())
}

fn grey_profile(class: &[u8; 4], pcs: &[u8; 4]) -> Vec<u8> {
    profile(
        class,
        b"GRAY",
        pcs,
        &[(b"kTRC", curv(&[0, 0x8000, 0xFFFF]))],
    )
}

fn curve(element: &[u8]) -> Curve {
    Curve::parse(element).expect("the curve is valid")
}

#[track_caller]
fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-12,
        "{actual} is not {expected}"
    );
}

#[track_caller]
fn assert_components(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert_close(actual, expected);
    }
}

fn is_malformed<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Malformed { .. }))
}

fn is_truncated<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Truncated { .. }))
}

fn refused_feature<T>(result: Result<T, Error>) -> Option<UnsupportedFeature> {
    match result {
        Err(Error::Unsupported { feature, .. }) => Some(feature),
        _ => None,
    }
}

/// 10.5: no entries, one entry as a u8Fixed8Number exponent, and two or more
/// uniformly spaced entries with linear interpolation.
#[test]
fn sampled_curves_follow_their_entry_count() {
    let identity = curve(&curv(&[]));
    for x in [0.0, 0.1, 0.5, 1.0] {
        assert_eq!(identity.evaluate(x), x);
    }
    for (entry, x, expected) in [
        (0x0200, 0.5, 0.25),
        (0x0200, 0.25, 0.0625),
        (0x0080, 0.25, 0.5),
        (0x0180, 0.25, 0.125),
        (0x0100, 0.3, 0.3),
        (0x0000, 0.3, 1.0),
    ] {
        assert_close(curve(&curv(&[entry])).evaluate(x), expected);
    }
    // Entries at 0, 1/4, 1/2, 3/4 and 1, not monotonic.
    let table = curve(&curv(&[0, 13107, 65535, 0, 52428]));
    for (x, expected) in [
        (0.0, 0.0),
        (0.125, 0.1),
        (0.25, 0.2),
        (0.375, 0.6),
        (0.5, 1.0),
        (0.625, 0.5),
        (0.75, 0.0),
        (0.9375, 0.6),
        (1.0, 0.8),
    ] {
        assert_close(table.evaluate(x), expected);
    }
}

/// 10.16 and Table 65: both pieces of function types 0 to 3, at, above and
/// below the threshold.
#[test]
fn parametric_curves_follow_both_pieces() {
    type Case<'a> = (u16, &'a [f64], &'a [(f64, f64)]);
    let cases: [Case; 5] = [
        (0, &[2.0], &[(0.0, 0.0), (0.5, 0.25), (1.0, 1.0)]),
        // The threshold -b/a is 1/4.
        (
            1,
            &[2.0, 2.0, -0.5],
            &[(0.125, 0.0), (0.25, 0.0), (0.5, 0.25), (0.75, 1.0)],
        ),
        (
            2,
            &[2.0, 2.0, -0.5, 0.125],
            &[(0.125, 0.125), (0.25, 0.125), (0.5, 0.375), (1.0, 1.0)],
        ),
        // The pieces do not meet at d = 1/2.
        (
            3,
            &[2.0, 0.5, 0.5, 0.25, 0.5],
            &[
                (0.25, 0.0625),
                (0.4375, 0.109375),
                (0.5, 0.5625),
                (1.0, 1.0),
            ],
        ),
        // Both pieces reach outside the range, which is clipped to 0 to 1.
        (
            3,
            &[1.0, 4.0, 0.0, -1.0, 0.25],
            &[(0.125, 0.0), (0.25, 1.0), (0.5, 1.0)],
        ),
    ];
    for (function, parameters, points) in cases {
        let curve = curve(&para(function, parameters));
        for (x, expected) in points {
            assert_close(curve.evaluate(*x), *expected);
        }
    }
}

/// Function type 3 with the sRGB constants undoes the encoding of ISO/IEC
/// 15444-1:2024 Equation J-8, to the resolution of its s15Fixed16Numbers.
#[test]
fn a_type_3_curve_undoes_the_srgb_encoding() {
    let curve = curve(&para(
        3,
        &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045],
    ));
    for linear in [0.0005, 0.003, 0.0032, 0.01, 0.18, 0.5, 0.9, 1.0_f64] {
        let encoded = if linear <= 0.003_130_8 {
            12.92 * linear
        } else {
            1.055 * linear.powf(1.0 / 2.4) - 0.055
        };
        assert!((curve.evaluate(encoded) - linear).abs() < 5e-5, "{linear}");
    }
}

#[test]
fn curve_arguments_are_clipped_to_the_domain() {
    for element in [
        curv(&[]),
        curv(&[0x0200]),
        curv(&[0, 0xFFFF]),
        para(0, &[2.0]),
    ] {
        let curve = curve(&element);
        for (x, expected) in [
            (-1.0, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (f64::NAN, 0.0),
            (2.0, 1.0),
            (f64::INFINITY, 1.0),
        ] {
            assert_eq!(curve.evaluate(x), expected);
        }
    }
}

#[test]
fn a_curve_must_match_its_element_exactly() {
    for element in [
        curv(&[]),
        curv(&[1]),
        curv(&[1, 2, 3]),
        para(3, &[1.0, 1.0, 0.0, 0.0, 0.0]),
    ] {
        assert!(Curve::parse(&element).is_ok());
        for length in 0..element.len() {
            assert!(is_truncated(Curve::parse(&element[..length])), "{length}");
        }
        let longer = [&element[..], &[0; 2]].concat();
        assert!(is_malformed(Curve::parse(&longer)));
        let mut reserved = element.clone();
        reserved[7] = 1;
        assert!(is_malformed(Curve::parse(&reserved)));
    }
    // A count far beyond the data is refused before any storage is reserved.
    let mut count = curv(&[1, 2]);
    count[8..12].fill(0xFF);
    assert!(is_truncated(Curve::parse(&count)));
    let mut reserved = para(0, &[1.0]);
    reserved[11] = 1;
    assert!(is_malformed(Curve::parse(&reserved)));
    assert!(is_malformed(Curve::parse(&xyz([0.0; 3]))));
}

/// The notes to 10.16 leave these parameters undefined.
#[test]
fn undefined_parametric_curves_are_refused() {
    let step = 1.0 / 65536.0;
    let refused: [(u16, &[f64]); 8] = [
        (0, &[0.0]),
        (0, &[-1.0]),
        (1, &[0.0, 1.0, 0.0]),
        (1, &[1.0, 0.0, 0.0]),
        (1, &[1.0, -1.0, 0.0]),
        (2, &[1.0, 0.0, 0.0, 0.0]),
        (3, &[1.0, 0.0, 0.0, 0.0, 0.0]),
        // d is one step below -b/a = 1/4.
        (3, &[1.0, 2.0, -0.5, 0.0, 0.25 - step]),
    ];
    for (function, parameters) in refused {
        assert!(
            is_malformed(Curve::parse(&para(function, parameters))),
            "{function} {parameters:?}"
        );
    }
    assert!(Curve::parse(&para(0, &[step])).is_ok());
    assert!(Curve::parse(&para(3, &[1.0, 2.0, -0.5, 0.0, 0.25])).is_ok());
}

#[test]
fn unstated_parametric_functions_are_refused_by_name() {
    for function in [4, 5, 0xFFFF] {
        let element = para(function, &[1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            refused_feature(Curve::parse(&element)),
            Some(UnsupportedFeature::CurveFunction)
        );
    }
}

#[test]
fn extreme_parameters_stay_in_range() {
    let extremes = [i32::MIN, -1, 1, i32::MAX].map(|units| f64::from(units) / 65536.0);
    let mut evaluated = 0;
    for choice in 0..4_usize.pow(5) {
        let parameters: Vec<f64> = (0..5)
            .map(|place| extremes[choice / 4_usize.pow(place) % 4])
            .collect();
        if let Ok(curve) = Curve::parse(&para(3, &parameters)) {
            evaluated += 1;
            for x in [0.0, 1.0 / 65536.0, 0.5, 1.0] {
                assert!((0.0..=1.0).contains(&curve.evaluate(x)), "{parameters:?}");
            }
        }
    }
    assert!(evaluated > 0);
}

/// Equations F.3 to F.6 with linear values 1/4, 1/2 and 1/16.
#[test]
fn the_matrix_model_weights_its_columns() {
    let bytes = matrix_profile();
    let model = Profile::parse(&bytes)
        .and_then(|profile| profile.matrix_model())
        .expect("the model is valid");
    for (device, expected) in [
        ([0.5, 0.5, 0.25], [0.257_812_5, 0.328_125, 0.093_75]),
        ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ([1.0, 0.0, 0.0], [0.5, 0.25, 0.0]),
        ([0.0, 1.0, 0.0], [0.25, 0.5, 0.125]),
        ([0.0, 0.0, 1.0], [0.125, 0.25, 0.5]),
        ([1.0, 1.0, 1.0], [0.875, 1.0, 0.625]),
    ] {
        let PcsColour::Xyz(actual) = model.evaluate(device) else {
            panic!("the matrix model gives XYZ");
        };
        assert_components(actual, expected);
    }
}

/// F.2: the curve's value scales the PCS white point of Table 14.
#[test]
fn the_grey_model_scales_the_pcs_white() {
    // The curve's middle entry is 32768/65535.
    let middle = 32768.0 / 65535.0;
    for class in [b"scnr", b"mntr", b"prtr"] {
        for (device, value) in [(0.0, 0.0), (0.25, middle / 2.0), (0.5, middle), (1.0, 1.0)] {
            let evaluate = |pcs| {
                Profile::parse(&grey_profile(class, pcs))
                    .and_then(|profile| profile.grey_model())
                    .expect("the model is valid")
                    .evaluate(device)
            };
            let PcsColour::Xyz(xyz) = evaluate(b"XYZ ") else {
                panic!("the PCS is PCSXYZ");
            };
            assert_components(xyz, [0.9642 * value, value, 0.8249 * value]);
            let PcsColour::Lab(lab) = evaluate(b"Lab ") else {
                panic!("the PCS is PCSLAB");
            };
            assert_components(lab, [100.0 * value, 0.0, 0.0]);
        }
    }
}

#[test]
fn the_header_is_reported() {
    let mut bytes = profile(b"prtr", b"CMYK", b"Lab ", &[(b"test", vec![1, 2, 3])]);
    bytes[9] = 0x21;
    bytes[67] = 3;
    let profile = Profile::parse(&bytes).expect("the profile is valid");
    let header = profile.header();
    let version = Version {
        major: 4,
        minor: 2,
        bug_fix: 1,
    };
    assert_eq!(header.version, version);
    assert_eq!(header.class, DeviceClass::Output);
    assert_eq!(header.colour_space, ColourSpace::Cmyk);
    assert_eq!(header.pcs, Pcs::Lab);
    assert_eq!(
        header.rendering_intent,
        RenderingIntent::IccAbsoluteColorimetric
    );
    assert_eq!(profile.tag(Signature(*b"test")), Ok(Some(&[1, 2, 3][..])));
    assert_eq!(profile.tag(Signature(*b"none")), Ok(None));
}

/// Table 19.
#[test]
fn every_data_colour_space_has_its_channels() {
    for (signature, channels) in [
        (b"XYZ ", 3),
        (b"Lab ", 3),
        (b"Luv ", 3),
        (b"YCbr", 3),
        (b"Yxy ", 3),
        (b"RGB ", 3),
        (b"GRAY", 1),
        (b"HSV ", 3),
        (b"HLS ", 3),
        (b"CMYK", 4),
        (b"CMY ", 3),
        (b"2CLR", 2),
        (b"3CLR", 3),
        (b"9CLR", 9),
        (b"ACLR", 10),
        (b"FCLR", 15),
    ] {
        let bytes = profile(b"spac", signature, b"Lab ", &[]);
        let profile = Profile::parse(&bytes).expect("the colour space is permitted");
        assert_eq!(profile.header().colour_space.channels(), channels);
    }
    for signature in [b"1CLR", b"0CLR", b"GCLR", b"aCLR", b"rgb ", b"\0\0\0\0"] {
        assert!(is_malformed(Profile::parse(&profile(
            b"spac",
            signature,
            b"Lab ",
            &[]
        ))));
    }
}

#[test]
fn invalid_headers_are_refused() {
    let valid = matrix_profile();
    assert!(Profile::parse(&valid).is_ok());
    let changed = |at: usize, value: &[u8]| {
        let mut bytes = valid.clone();
        bytes[at..at + value.len()].copy_from_slice(value);
        bytes
    };
    for (at, value) in [
        (3, &[valid[3] - 4][..]),
        (9, &[0xA0]),
        (9, &[0x0A]),
        (10, &[1]),
        (11, &[1]),
        (12, b"none"),
        (16, b"none"),
        (20, b"RGB "),
        (36, b"ascp"),
        (64, &[1]),
        (67, &[4]),
        (69, &[1]),
        (72, &[0; 4]),
        (79, &[0]),
        (100, &[1]),
        (127, &[1]),
    ] {
        assert!(is_malformed(Profile::parse(&changed(at, value))), "{at}");
    }
    // One unit of 1/65536 either way still rounds to the stated illuminant.
    for units in [63189_u32, 63191] {
        assert!(Profile::parse(&changed(68, &units.to_be_bytes())).is_ok());
    }
    for major in [2, 3, 5] {
        assert_eq!(
            refused_feature(Profile::parse(&changed(8, &[major]))),
            Some(UnsupportedFeature::Version)
        );
    }
    for class in [b"link", b"abst", b"nmcl"] {
        assert_eq!(
            refused_feature(Profile::parse(&changed(12, class))),
            Some(UnsupportedFeature::DeviceClass)
        );
    }
    // A length that agrees with the size field but is not a multiple of four.
    let mut odd = [&valid[..], &[0]].concat();
    odd[3] += 1;
    assert!(is_malformed(Profile::parse(&odd)));
}

#[test]
fn invalid_tag_tables_are_refused() {
    let valid = matrix_profile();
    let first = u32::from_be_bytes(*valid[136..].first_chunk().expect("an offset"));
    let length = valid.len() as u32;
    let parse = |at: usize, value: u32| {
        let mut bytes = valid.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
        Profile::parse(&bytes).map(|_| ())
    };
    // More entries than the profile holds.
    for count in [length, 0x1555_5556, u32::MAX] {
        assert!(is_truncated(parse(128, count)), "{count}");
    }
    // Offsets that are misaligned, or inside the header or table.
    for offset in [first + 2, 0, 128, first - 4] {
        assert!(is_malformed(parse(136, offset)), "{offset}");
    }
    // Elements that end after the profile.
    for offset in [length - 16, length, length + 4, u32::MAX - 3] {
        assert!(is_truncated(parse(136, offset)), "{offset}");
    }
    for size in [length - first + 1, u32::MAX] {
        assert!(is_truncated(parse(140, size)), "{size}");
    }
    assert_eq!(parse(140, length - first), Ok(()));
}

#[test]
fn tags_may_share_an_element_but_not_repeat() {
    // rTRC takes the position of gTRC's element.
    let mut shared = matrix_profile();
    let (red, green) = (132 + 12 * 3, 132 + 12 * 4);
    shared.copy_within(green + 4..green + 12, red + 4);
    let model = Profile::parse(&shared)
        .and_then(|profile| profile.matrix_model())
        .expect("a shared element is allowed");
    assert_eq!(
        model.evaluate([0.5, 0.0, 0.0]),
        PcsColour::Xyz([0.25, 0.125, 0.0])
    );

    let mut tags = matrix_tags();
    tags.push((b"gTRC", curv(&[])));
    let repeated = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
    let profile = Profile::parse(&repeated).expect("the table's layout is valid");
    assert!(is_malformed(profile.tag(Signature(*b"gTRC"))));
    assert!(is_malformed(profile.matrix_model()));
}

#[test]
fn a_model_needs_each_of_its_tags() {
    for missing in 0..6 {
        let mut tags = matrix_tags();
        let (signature, _) = tags.remove(missing);
        let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
        let result = Profile::parse(&bytes).and_then(|profile| profile.matrix_model());
        let tag = Signature(*signature);
        assert_eq!(result, Err(Error::MissingTag { tag }));
    }
    let bytes = profile(b"scnr", b"GRAY", b"XYZ ", &[]);
    let tag = Signature(*b"kTRC");
    let result = Profile::parse(&bytes).and_then(|profile| profile.grey_model());
    assert_eq!(result, Err(Error::MissingTag { tag }));
}

/// 8.3 to 8.7: which classes, data colour spaces and PCS each model serves.
#[test]
fn a_model_is_refused_where_the_text_does_not_offer_it() {
    let matrix = |class, space, pcs| {
        let bytes = profile(class, space, pcs, &matrix_tags());
        refused_feature(Profile::parse(&bytes).and_then(|profile| profile.matrix_model()))
    };
    assert_eq!(matrix(b"scnr", b"RGB ", b"XYZ "), None);
    assert_eq!(matrix(b"mntr", b"3CLR", b"XYZ "), None);
    for (class, space, pcs) in [
        (b"prtr", b"RGB ", b"XYZ "),
        (b"spac", b"RGB ", b"XYZ "),
        (b"mntr", b"RGB ", b"Lab "),
        (b"mntr", b"CMYK", b"XYZ "),
        (b"mntr", b"GRAY", b"XYZ "),
    ] {
        assert_eq!(matrix(class, space, pcs), Some(UnsupportedFeature::Model));
    }
    let grey = |class, space| {
        let tags = [(b"kTRC", curv(&[]))];
        let bytes = profile(class, space, b"XYZ ", &tags);
        refused_feature(Profile::parse(&bytes).and_then(|profile| profile.grey_model()))
    };
    assert_eq!(grey(b"prtr", b"GRAY"), None);
    for (class, space) in [(b"spac", b"GRAY"), (b"mntr", b"RGB ")] {
        assert_eq!(grey(class, space), Some(UnsupportedFeature::Model));
    }
}

#[test]
fn invalid_matrix_columns_are_refused() {
    let two = [xyz([0.1; 3]), vec![0; 12]].concat();
    let negative = xyz([0.1, -1.0 / 65536.0, 0.1]);
    let short = xyz([0.1; 3])[..16].to_vec();
    for (element, truncated) in [
        (two, false),
        (negative, false),
        (curv(&[]), false),
        (short, true),
    ] {
        let mut tags = matrix_tags();
        tags[1].1 = element;
        let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &tags);
        let result = Profile::parse(&bytes).and_then(|profile| profile.matrix_model());
        assert!(if truncated {
            is_truncated(result)
        } else {
            is_malformed(result)
        });
    }
}

/// Every truncation is refused, and no single changed byte makes a panic or a
/// value that is not finite.
#[test]
fn damaged_profiles_fail_closed() {
    for valid in [matrix_profile(), grey_profile(b"prtr", b"Lab ")] {
        for length in 0..valid.len() {
            assert!(is_truncated(Profile::parse(&valid[..length])), "{length}");
        }
        for at in 0..valid.len() {
            for change in 1..=u8::MAX {
                let mut bytes = valid.clone();
                bytes[at] ^= change;
                let Ok(profile) = Profile::parse(&bytes) else {
                    continue;
                };
                let colours = [
                    profile
                        .matrix_model()
                        .map(|model| model.evaluate([0.3, 0.6, 0.9])),
                    profile.grey_model().map(|model| model.evaluate(0.3)),
                ];
                for colour in colours.into_iter().flatten() {
                    let (PcsColour::Xyz(value) | PcsColour::Lab(value)) = colour;
                    assert!(value.iter().all(|component| component.is_finite()));
                }
            }
        }
    }
}

#[test]
fn errors_name_what_was_refused() {
    let tag = Signature(*b"kTRC");
    assert_eq!(
        Error::MissingTag { tag }.to_string(),
        "the ICC profile lacks its 'kTRC' tag"
    );
    assert_eq!(
        Signature([b'a', 0, 0xFF, b' ']).to_string(),
        "'a\\x00\\xff '"
    );
    let error: Box<dyn std::error::Error> = Box::new(Error::OutOfMemory);
    assert!(error.to_string().contains("could not be allocated"));
}
