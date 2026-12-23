//! Black-point compensation, checked against values worked by hand from the
//! equations of ISO 18619:2015 4.2.6 and 4.2.7 (PDF pages 16 and 17).
//!
//! For a source black point of luminance `Y` and a black of 0 in the outputs,
//! they scale XYZ by `1 / (1 - Y)` and add `1 - 1 / (1 - Y)` of the PCS white
//! point.

use emuella_j2k_icc::{
    Error, PcsColour, Profile, RenderingIntent, Signature, Transform, UnsupportedFeature,
};
use support::{
    Parts, assert_close, assert_components, clut, curv, fixed, is_malformed, is_truncated, lut8,
    lut16, matrix, para, profile, words, xyz,
};

mod support;

const PERCEPTUAL: RenderingIntent = RenderingIntent::Perceptual;
const RELATIVE: RenderingIntent = RenderingIntent::MediaRelativeColorimetric;
const SATURATION: RenderingIntent = RenderingIntent::Saturation;
const INTENTS: [RenderingIntent; 3] = [PERCEPTUAL, RELATIVE, SATURATION];

const WHITE: [f64; 3] = [0.9642, 1.0, 0.8249];
const LINE: &[u16] = &[0, 0xFFFF];

fn compensated(bytes: &[u8], intent: RenderingIntent) -> Result<Transform<'_>, Error> {
    Profile::parse(bytes)
        .expect("the header and tag table are valid")
        .transform_with_black_point_compensation(intent)
}

#[track_caller]
fn colour(bytes: &[u8], intent: RenderingIntent, device: &[f64]) -> [f64; 3] {
    let colour = compensated(bytes, intent)
        .expect("the profile offers a transform")
        .evaluate(device)
        .expect("the device values fit");
    let PcsColour::Xyz(xyz) = colour else {
        panic!("{colour:?} is not XYZ");
    };
    xyz
}

/// The transform for `intent` scales XYZ by `numerator / denominator` about the
/// white point.
#[track_caller]
fn assert_scale(bytes: &[u8], intent: RenderingIntent, numerator: f64, denominator: f64) {
    let plain = Profile::parse(bytes).unwrap().transform(intent).unwrap();
    let transform = compensated(bytes, intent).expect("the profile offers a transform");
    assert_eq!(transform.inputs(), plain.inputs());
    for value in [0.0, 0.3, 1.0] {
        let device: Vec<f64> = (0..plain.inputs())
            .map(|channel| value / (channel + 1) as f64)
            .collect();
        let xyz = plain.evaluate(&device).unwrap().to_xyz();
        let expected = core::array::from_fn(|index| {
            (numerator * xyz[index] - (numerator - denominator) * WHITE[index]) / denominator
        });
        let actual = transform.evaluate(&device).unwrap().to_xyz();
        assert_components(actual, expected);
    }
}

fn refused_feature<T>(result: Result<T, Error>) -> Option<UnsupportedFeature> {
    match result {
        Err(Error::Unsupported { feature, .. }) => Some(feature),
        _ => None,
    }
}

/// The profile as version 2.1.
fn version_2(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes[8..10].copy_from_slice(&[2, 0x10]);
    bytes
}

/// A lut16Type of `inputs` channels and two grid points in each dimension.
/// `code` gives the outputs of the point whose channels are at the ends of
/// their ranges that the slice says.
fn corners<const N: usize>(inputs: usize, code: impl Fn(&[usize]) -> [u16; N]) -> Vec<u8> {
    let grid: Vec<u16> = (0..1_usize << inputs)
        .flat_map(|point| {
            // The last channel varies fastest.
            let ends: Vec<usize> = (0..inputs)
                .map(|channel| point >> (inputs - 1 - channel) & 1)
                .collect();
            code(&ends)
        })
        .collect();
    lut16(2, &vec![LINE; inputs], &grid, [LINE; N])
}

/// Three equal curves, and columns whose Y values add up to 1.
fn matrix_profile(curve: Vec<u8>) -> Vec<u8> {
    profile(
        b"mntr",
        b"RGB ",
        b"XYZ ",
        &[
            (b"rXYZ", xyz([0.25, 0.5, 0.125])),
            (b"gXYZ", xyz([0.5, 0.25, 0.25])),
            (b"bXYZ", xyz([0.125, 0.25, 0.25])),
            (b"rTRC", curve.clone()),
            (b"gTRC", curve.clone()),
            (b"bTRC", curve),
        ],
    )
}

fn grey_profile(pcs: &[u8; 4], curve: Vec<u8>) -> Vec<u8> {
    profile(b"prtr", b"GRAY", pcs, &[(b"kTRC", curve)])
}

#[test]
fn a_matrix_black_point_becomes_zero() {
    // 4369 / 65535 is 1/15, so black is 1/15 of the columns' sum of 0.875, 1
    // and 0.625, the scale is 15/14 and the offset -1/14 of the white point.
    let bytes = matrix_profile(curv(&[4369, 0xFFFF]));
    for bytes in [bytes.clone(), version_2(bytes)] {
        for intent in INTENTS {
            assert_components(
                colour(&bytes, intent, &[0.0; 3]),
                [(0.875 - 0.9642) / 14.0, 0.0, (0.625 - 0.8249) / 14.0],
            );
            // Red alone is at 1, green and blue at 1/15: X, Y and Z are 7/24,
            // 8/15 and 19/120.
            assert_components(
                colour(&bytes, intent, &[1.0, 0.0, 0.0]),
                [
                    (15.0 * 7.0 / 24.0 - 0.9642) / 14.0,
                    (8.0 - 1.0) / 14.0,
                    (19.0 / 8.0 - 0.8249) / 14.0,
                ],
            );
            assert_scale(&bytes, intent, 15.0, 14.0);
        }
    }
    // The darkest end of the range is black, whichever it is.
    let inverted = matrix_profile(curv(&[0xFFFF, 4369]));
    assert_close(colour(&inverted, RELATIVE, &[1.0; 3])[1], 0.0);
    assert_scale(&inverted, RELATIVE, 15.0, 14.0);
}

#[test]
fn a_grey_black_point_becomes_zero_for_every_output() {
    // Black is 1/15 of the white point, and code 34952, 8/15.
    let bytes = grey_profile(b"XYZ ", curv(&[4369, 34952, 0xFFFF]));
    let transform = compensated(&bytes, RELATIVE).unwrap();
    for (device, level) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)] {
        let colour = transform.evaluate(&[device]).unwrap();
        assert_components(colour.to_xyz(), WHITE.map(|white| level * white));
        let expected = PcsColour::Xyz(WHITE.map(|white| level * white));
        assert_components(colour.to_linear_srgb(), expected.to_linear_srgb());
        assert_components(colour.to_srgb(), expected.to_srgb());
    }
    // Without compensation black is not black.
    let plain = Profile::parse(&bytes).unwrap().transform(RELATIVE).unwrap();
    assert_components(
        plain.evaluate(&[0.0]).unwrap().to_xyz(),
        WHITE.map(|white| white / 15.0),
    );
}

#[test]
fn lightness_gives_luminance_on_both_pieces() {
    // L* 40, above 8: its luminance is (56 / 116)^3 = 2744 / 24389.
    let bytes = grey_profile(b"Lab ", curv(&[26214, 0xFFFF]));
    assert_scale(&bytes, PERCEPTUAL, 24389.0, 24389.0 - 2744.0);
    // L* 20/3, below 8: it is 27 / 24389 of L*, which is 180 / 24389.
    let bytes = grey_profile(b"Lab ", curv(&[4369, 0xFFFF]));
    assert_scale(&bytes, PERCEPTUAL, 24389.0, 24389.0 - 180.0);
}

#[test]
fn a_light_black_point_is_limited() {
    // Luminances of 1/5 and 1 are above that of L* 50, 35937 / 195112.
    for curve in [curv(&[13107, 0xFFFF]), curv(&[0xFFFF, 0xFFFF])] {
        let bytes = matrix_profile(curve);
        assert_scale(&bytes, RELATIVE, 195_112.0, 195_112.0 - 35_937.0);
    }
    // L* 60 is above it too.
    let bytes = grey_profile(b"Lab ", curv(&[39321, 0xFFFF]));
    assert_scale(&bytes, RELATIVE, 195_112.0, 195_112.0 - 35_937.0);
}

#[test]
fn a_black_point_of_zero_changes_nothing() {
    let zero = matrix_profile(para(0, &[2.0]));
    // The columns' Y values add up to -1/4, so the darker end is below zero.
    let below = profile(
        b"scnr",
        b"RGB ",
        b"XYZ ",
        &[
            (b"rXYZ", xyz([0.5, 0.25, 0.0])),
            (b"gXYZ", xyz([0.25, -0.75, 0.25])),
            (b"bXYZ", xyz([0.0, 0.25, 0.5])),
            (b"rTRC", curv(&[])),
            (b"gTRC", curv(&[])),
            (b"bTRC", curv(&[])),
        ],
    );
    for bytes in [zero, below] {
        for device in [[0.0; 3], [0.25, 0.5, 0.75], [1.0; 3]] {
            let plain = Profile::parse(&bytes).unwrap().transform(RELATIVE).unwrap();
            let expected = plain.evaluate(&device).unwrap().to_xyz();
            assert_eq!(colour(&bytes, RELATIVE, &device), expected);
        }
    }
}

#[test]
fn lab_data_is_black_at_its_neutral_zero() {
    // At L* 0 the luminance is 4080 / 32768 times the place of a*, which is
    // 128 / 255 for an a* of 0. That is 1/16.
    let element = corners(3, |ends| {
        let luminance = if ends[0] == 1 { 0x8000 } else { 4080 * ends[1] };
        [0, luminance as u16, 0]
    });
    for class in [b"spac", b"prtr"] {
        let bytes = profile(class, b"Lab ", b"XYZ ", &[(b"A2B0", element.clone())]);
        for bytes in [bytes.clone(), version_2(bytes)] {
            assert_scale(&bytes, RELATIVE, 16.0, 15.0);
        }
    }
}

/// A CMYK input profile whose luminance is 0.75, except 1/16 where the inks are
/// `dark`, and 0 for cyan with magenta.
fn cmyk_vertex(dark: [usize; 4]) -> Vec<u8> {
    let element = corners(4, |ends| {
        let luminance = match ends {
            _ if ends == dark => 0x0800,
            [1, 1, 0, 0] => 0,
            _ => 0x6000,
        };
        [0x1000, luminance, 0x1000]
    });
    profile(b"scnr", b"CMYK", b"XYZ ", &[(b"A2B0", element)])
}

#[test]
fn cmyk_input_is_black_at_its_darkest_vertex() {
    for dark in [[0; 4], [1; 4], [0, 0, 0, 1], [1, 1, 1, 0]] {
        for intent in INTENTS {
            assert_scale(&cmyk_vertex(dark), intent, 16.0, 15.0);
        }
        assert_scale(&version_2(cmyk_vertex(dark)), RELATIVE, 16.0, 15.0);
    }
    // Cyan with magenta does not count, and nor does another vertex.
    let bytes = cmyk_vertex([1, 1, 0, 1]);
    assert_scale(&bytes, RELATIVE, 195_112.0, 195_112.0 - 35_937.0);
}

/// The luminance is a quarter of cyan where black is 1, and 1 without black.
fn cyan_table() -> Vec<u8> {
    corners(4, |ends| {
        let luminance = if ends[3] == 0 {
            0x8000
        } else {
            0x2000 * ends[0] as u16
        };
        [luminance; 3]
    })
}

/// The codes of a table from the PCS to CMYK in which cyan is the second
/// channel, black is 1 without the first and the other inks are 1.
fn inks(ends: &[usize]) -> [u16; 4] {
    [
        0xFFFF * ends[1] as u16,
        0xFFFF,
        0xFFFF,
        0xFFFF * (1 - ends[0]) as u16,
    ]
}

/// A CMYK output profile of `to_device`. With PCSXYZ its colours are those of
/// [`cyan_table`]. With PCSLAB, L* is 40 times cyan where black is 1, and 100
/// without black.
fn cmyk_profile(pcs: &[u8; 4], to_device: Vec<u8>) -> Vec<u8> {
    let table = if pcs == b"XYZ " {
        cyan_table()
    } else {
        // Legacy codes of L*, 652.8 for each unit, and of a* and b* of 0.
        corners(4, |ends| {
            let lightness = if ends[3] == 0 {
                0xFF00
            } else {
                26112 * ends[0] as u16
            };
            [lightness, 0x8000, 0x8000]
        })
    };
    profile(
        b"prtr",
        b"CMYK",
        pcs,
        &[(b"A2B0", table), (b"B2A0", to_device)],
    )
}

fn inks_16() -> Vec<u8> {
    corners(3, inks)
}

fn inks_8() -> Vec<u8> {
    let line: [u8; 256] = core::array::from_fn(|index| index as u8);
    let grid: Vec<u8> = (0..8)
        .flat_map(|point| inks(&[point >> 2, point >> 1 & 1, point & 1]).map(|code| code as u8))
        .collect();
    lut8(2, &[line; 3], &grid, [line; 4])
}

/// The permitted parts of a lutBToAType of four outputs: with and without a
/// matrix.
fn inks_b_to_a(with_matrix: bool) -> Parts {
    let grid: Vec<u16> = (0..8)
        .flat_map(|point| inks(&[point >> 2, point >> 1 & 1, point & 1]))
        .collect();
    let line = curv(&[]);
    let mut parts = Parts {
        b: vec![line.clone(); 3],
        clut: clut(&[2; 3], 2, &words(&grid).collect::<Vec<_>>()),
        a: vec![line.clone(); 4],
        ..Parts::default()
    };
    if with_matrix {
        // The second channel is a quarter of itself and an eighth more.
        parts.matrix = matrix([
            1.0, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 1.0, 0.0, 0.125, 0.0,
        ]);
        parts.m = vec![line; 3];
    }
    parts
}

#[test]
fn an_xyz_pcs_is_encoded_as_zero() {
    // The second channel is Y, so the inks have no cyan.
    let bytes = cmyk_profile(b"XYZ ", inks_16());
    for bytes in [bytes.clone(), version_2(bytes)] {
        assert_scale(&bytes, RELATIVE, 1.0, 1.0);
    }
    // A matrix keeps zero at zero, but one of a lutBToAType has offsets: the
    // cyan of 1/8 gives a luminance of 1/32.
    let mut element = inks_16();
    element[16..20].copy_from_slice(&fixed(0.5));
    assert_scale(&cmyk_profile(b"XYZ ", element), RELATIVE, 1.0, 1.0);
    let element = inks_b_to_a(true).to_cmyk();
    assert_scale(&cmyk_profile(b"XYZ ", element), RELATIVE, 32.0, 31.0);
}

#[test]
fn a_lab_pcs_is_encoded_for_each_type_of_table() {
    // The second channel is a*, so cyan is the place of a* 0 in its encoding,
    // and L* is 40 times that, which is above 8 for each.
    let bytes = |to_device| cmyk_profile(b"Lab ", to_device);
    let check = |bytes: Vec<u8>, cyan: f64| {
        let luminance = ((40.0 * cyan + 16.0) / 116.0_f64).powi(3);
        assert_scale(&bytes, RELATIVE, 1.0, 1.0 - luminance);
    };
    // The legacy encoding of zero is code 8000h; the others give 128 of 255.
    check(bytes(inks_16()), 32768.0 / 65535.0);
    check(version_2(bytes(inks_16())), 32768.0 / 65535.0);
    check(bytes(inks_8()), 128.0 / 255.0);
    check(version_2(bytes(inks_8())), 128.0 / 255.0);
    check(bytes(inks_b_to_a(false).to_cmyk()), 128.0 / 255.0);
    check(bytes(inks_b_to_a(true).to_cmyk()), 32.0 / 255.0 + 0.125);

    // Every curve applies in its place: "B" squares, the matrix scales and
    // shifts, "M" squares, and "A" gives 1 - x/2.
    let mut parts = inks_b_to_a(true);
    parts.b[1] = para(0, &[2.0]);
    parts.m[1] = para(0, &[2.0]);
    parts.a[0] = curv(&[0xFFFF, 0x7FFF]);
    let place = 128.0 / 255.0;
    let after = place * place / 4.0 + 0.125;
    let cyan = 1.0 - after * after * (1.0 - 32767.0 / 65535.0);
    check(bytes(parts.to_cmyk()), cyan);
}

#[test]
fn only_the_perceptual_table_gives_the_inks() {
    // Each intent's own table gives the inks a luminance: 1/16, 1/8 and 1/32.
    let table = |dark: u16| {
        corners(4, move |ends| {
            [if ends == [1, 0, 1, 0] { dark } else { 0x8000 }; 3]
        })
    };
    let to_inks = |inks: [u16; 4]| corners(3, move |_| inks);
    let bytes = profile(
        b"prtr",
        b"CMYK",
        b"XYZ ",
        &[
            (b"A2B0", table(0x0800)),
            (b"A2B1", table(0x1000)),
            (b"A2B2", table(0x0400)),
            (b"B2A0", to_inks([0xFFFF, 0, 0xFFFF, 0])),
            (b"B2A1", to_inks([0; 4])),
            (b"B2A2", to_inks([0; 4])),
        ],
    );
    for bytes in [bytes.clone(), version_2(bytes)] {
        assert_scale(&bytes, PERCEPTUAL, 16.0, 15.0);
        assert_scale(&bytes, RELATIVE, 8.0, 7.0);
        assert_scale(&bytes, SATURATION, 32.0, 31.0);
    }
}

#[test]
fn inputs_outside_the_standard_are_refused_by_name() {
    let refused = Some(UnsupportedFeature::BlackPointCompensation);
    let mut bytes = matrix_profile(curv(&[]));
    let absolute = RenderingIntent::IccAbsoluteColorimetric;
    assert_eq!(refused_feature(compensated(&bytes, absolute)), refused);
    for space in [b"YCbr", b"HSV ", b"CMY ", b"3CLR", b"XYZ "] {
        bytes[16..20].copy_from_slice(space);
        assert_eq!(refused_feature(compensated(&bytes, RELATIVE)), refused);
    }
    let table = corners(5, |_| [0; 3]);
    let bytes = profile(b"prtr", b"5CLR", b"XYZ ", &[(b"A2B0", table)]);
    assert_eq!(refused_feature(compensated(&bytes, RELATIVE)), refused);

    // What the transform itself refuses stays refused.
    let bytes = profile(b"prtr", b"CMYK", b"XYZ ", &[(b"B2A0", inks_16())]);
    assert_eq!(
        compensated(&bytes, RELATIVE),
        Err(Error::MissingTag {
            tag: Signature(*b"A2B0")
        })
    );
}

#[test]
fn an_output_profile_needs_its_perceptual_table() {
    let with = |tags: &[(&[u8; 4], Vec<u8>)]| {
        let mut all = vec![(b"A2B0", cyan_table())];
        all.extend_from_slice(tags);
        profile(b"prtr", b"CMYK", b"XYZ ", &all)
    };
    let missing = Err(Error::MissingTag {
        tag: Signature(*b"B2A0"),
    });
    for tag in [b"B2A1", b"B2A2"] {
        let bytes = with(&[(tag, inks_16())]);
        assert_eq!(compensated(&bytes, RELATIVE), missing);
        assert_eq!(compensated(&version_2(bytes), RELATIVE), missing);
    }
    // Version 2 does not define the floating-point tags, so such a profile has
    // no transform to device values there.
    for tag in [b"B2D0", b"B2D1", b"B2D2", b"B2D3"] {
        let bytes = with(&[(tag, vec![0; 12])]);
        assert_eq!(
            refused_feature(compensated(&bytes, RELATIVE)),
            Some(UnsupportedFeature::FloatingPointTransform)
        );
        assert_scale(&version_2(bytes), RELATIVE, 1.0, 1.0);
    }
    // They are passed over beside a table.
    let bytes = with(&[(b"B2D0", vec![0; 12]), (b"B2A0", inks_16())]);
    assert_scale(&bytes, RELATIVE, 1.0, 1.0);
    // The other data colour spaces do not read the tags.
    let bytes = profile(
        b"prtr",
        b"GRAY",
        b"XYZ ",
        &[(b"kTRC", curv(&[4369, 0xFFFF])), (b"B2A1", vec![0; 12])],
    );
    assert_scale(&bytes, RELATIVE, 15.0, 14.0);
}

#[test]
fn an_invalid_perceptual_table_is_refused() {
    let result = |pcs, element: &[u8]| {
        let bytes = cmyk_profile(pcs, element.to_vec());
        compensated(&bytes, RELATIVE).map(|_| ())
    };
    assert_eq!(
        refused_feature(result(b"XYZ ", &inks_8())),
        Some(UnsupportedFeature::LookupTable)
    );
    // A lutAToBType, a curve, and a lutBToAType in version 2.
    assert!(is_malformed(result(
        b"Lab ",
        &inks_b_to_a(false).element(3)
    )));
    assert!(is_malformed(result(b"Lab ", &curv(&[]))));
    let element = inks_b_to_a(false).to_cmyk();
    let bytes = version_2(cmyk_profile(b"Lab ", element.clone()));
    assert!(is_malformed(compensated(&bytes, RELATIVE)));
    // Inputs and outputs other than three and four, reserved bytes, and a
    // matrix for data that is not XYZ.
    for (valid, at, value) in [
        (inks_16(), 8, 4),
        (inks_16(), 9, 3),
        (inks_16(), 11, 1),
        (inks_16(), 14, 1),
        (inks_16(), 10, 1),
        (inks_8(), 9, 5),
        (element.clone(), 8, 2),
        (element.clone(), 9, 3),
        (element.clone(), 10, 1),
        (element, 11, 1),
    ] {
        let mut changed = valid;
        changed[at] = value;
        assert!(is_malformed(result(b"Lab ", &changed)), "byte {at}");
    }
    let mut longer = inks_16();
    longer.extend([0; 4]);
    assert!(is_malformed(result(b"Lab ", &longer)));
    // Each part that this many outputs needs, and one of a pair alone.
    let remove = |change: fn(&mut Parts)| {
        let mut parts = inks_b_to_a(true);
        change(&mut parts);
        result(b"Lab ", &parts.to_cmyk())
    };
    assert!(is_malformed(remove(|parts| parts.b.clear())));
    assert!(is_malformed(remove(|parts| parts.clut.clear())));
    assert!(is_malformed(remove(|parts| parts.a.clear())));
    assert!(is_malformed(remove(|parts| parts.m.clear())));
    assert!(is_malformed(remove(|parts| parts.matrix.clear())));
    assert!(is_malformed(remove(|parts| parts.clut[0] = 1)));
    assert!(is_truncated(remove(|parts| parts.a.truncate(3))));
    // A repeated tag has no one meaning.
    let bytes = profile(
        b"prtr",
        b"CMYK",
        b"XYZ ",
        &[
            (b"A2B0", cyan_table()),
            (b"B2A0", inks_16()),
            (b"B2A0", inks_16()),
        ],
    );
    assert!(is_malformed(compensated(&bytes, RELATIVE)));
}

/// No damage to a table makes a transform panic or give a result that is not
/// finite, and no truncation of one is read.
#[test]
fn damaged_perceptual_tables_fail_closed() {
    for element in [inks_16(), inks_8(), inks_b_to_a(true).to_cmyk()] {
        for length in 0..element.len() {
            let bytes = cmyk_profile(b"Lab ", element[..length].to_vec());
            assert!(compensated(&bytes, RELATIVE).is_err(), "{length} bytes");
        }
        // Later bytes of the longer elements are entries of tables.
        for at in 0..element.len().min(320) {
            for value in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut changed = element.clone();
                changed[at] = value;
                let bytes = cmyk_profile(b"Lab ", changed);
                let Ok(transform) = compensated(&bytes, RELATIVE) else {
                    continue;
                };
                for value in [0.0, 0.5, 1.0] {
                    let xyz = transform.evaluate(&[value; 4]).unwrap().to_xyz();
                    assert!(xyz.iter().all(|component| component.is_finite()));
                }
            }
        }
    }
}
