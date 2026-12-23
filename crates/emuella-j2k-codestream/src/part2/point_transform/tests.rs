//! Point transforms of synthetic codestreams, against values worked by hand or
//! by plain `f64` arithmetic from the samples that were coded.

use alloc::vec;
use alloc::vec::Vec;

use super::power::power;
use crate::general_part1::GeneralPart1Control;
use crate::general_part1_fixture::{
    SyntheticComponent, SyntheticSpec, encode, synthetic_component,
};
use crate::part2_fixture::NonLinearity::{Gamma, LookUpTable, None as Unchanged, SignMagnitude};
use crate::part2_fixture::*;
use crate::source::SliceSource;
use crate::{
    CodestreamError, GeneralPart1Request, GeneralPart1Source, Part1SourceIndexLimits,
    ReferenceGridRect, Result, UnsupportedConstruct,
};

const ONE: u32 = 1 << 16;
const FULL: u32 = u32::MAX;
/// The negative of an image: the largest sample less each sample.
pub(in crate::part2) const NEGATIVE: NonLinearity<'static> = LookUpTable(0, FULL, 8, &[255, 0]);

pub(in crate::part2) fn open(bytes: &[u8]) -> Result<GeneralPart1Source<SliceSource<'_>>> {
    GeneralPart1Source::open(SliceSource::new(bytes), Part1SourceIndexLimits::default())
}

pub(in crate::part2) fn decode(bytes: &[u8]) -> Vec<Vec<i64>> {
    decode_request(bytes, GeneralPart1Request::default(), 1).unwrap()
}

pub(in crate::part2) fn decode_request(
    bytes: &[u8],
    request: GeneralPart1Request<'_>,
    threads: usize,
) -> Result<Vec<Vec<i64>>> {
    let source = open(bytes)?;
    let control = GeneralPart1Control {
        threads,
        ..GeneralPart1Control::default()
    };
    let image = source.decode(request, control)?.unwrap();
    let siz = source.admission().image_siz();
    let all = (0..siz.component_count()).collect::<Vec<_>>();
    Ok(image
        .components
        .iter()
        .zip(request.components.unwrap_or(&all))
        .map(|(decoded, index)| {
            let component = siz.components[usize::from(*index)];
            let bytes = usize::from(component.bits_per_sample.div_ceil(8));
            decoded
                .samples
                .chunks_exact(bytes)
                .map(|sample| {
                    let fill = if component.signed && sample[bytes - 1] & 0x80 != 0 {
                        0xff
                    } else {
                        0
                    };
                    let mut wide = [fill; 8];
                    wide[..bytes].copy_from_slice(sample);
                    i64::from_le_bytes(wide)
                })
                .collect()
        })
        .collect())
}

/// A one-row 5-3 codestream whose only component holds `samples`.
pub(in crate::part2) fn row(bits_per_sample: u8, signed: bool, samples: &[i64]) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(samples.len() as u32, 1);
    spec.decomposition_levels = 1;
    let component = SyntheticComponent {
        bits_per_sample,
        signed,
        samples: samples.to_vec(),
    };
    encode(&spec, &[component])
}

/// Check that `transform` with an output of `output` turns each first sample
/// of depth `input` into the second, both one by one and from a table.
#[track_caller]
fn assert_curve(
    input: (u8, bool),
    output: (u8, bool),
    transform: NonLinearity<'_>,
    pairs: &[(i64, i64)],
) {
    let (samples, expected): (Vec<_>, Vec<_>) = pairs.iter().copied().unzip();
    let segments = [nlt(None, output, transform)];
    let repeats = if input.0 <= 12 {
        (1 << input.0) / samples.len() + 1
    } else {
        1
    };
    for repeats in [1, repeats] {
        let bytes = row(input.0, input.1, &samples.repeat(repeats));
        let bytes = with_point_transforms(&bytes, &segments, &[]);
        assert_eq!(decode(&bytes), [expected.repeat(repeats)]);
    }
}

#[track_caller]
pub(in crate::part2) fn refused(bytes: &[u8]) -> (UnsupportedConstruct, &'static str) {
    match open(bytes).err() {
        Some(CodestreamError::Unsupported {
            construct, message, ..
        }) => (construct, message),
        other => panic!("not refused by name: {other:?}"),
    }
}

#[track_caller]
pub(in crate::part2) fn rejected(bytes: &[u8]) -> &'static str {
    match open(bytes).err() {
        Some(CodestreamError::InvalidMarker { message, .. }) => message,
        other => panic!("not rejected: {other:?}"),
    }
}

/// Equations K-3 to K-5 with E = 2: 255·√(y/255) = √(255y).
///
/// √(255·1) = 15.97, √(255·64) = 127.75, √(255·100) = 159.69 and
/// √(255·200) = 225.83.
#[test]
fn a_gamma_curve_matches_values_worked_by_hand() {
    assert_curve(
        (8, false),
        (8, false),
        Gamma([2 * ONE, ONE, 0, ONE, 0]),
        &[
            (0, 0),
            (1, 16),
            (64, 128),
            (100, 160),
            (200, 226),
            (255, 255),
        ],
    );
}

/// T = 32768/65535 is 127.5 of 255 and a little more, so 127 is the last
/// sample below it. Those divide by S = 2, with ties to even: 0.5 is 0, 1.5
/// is 2 and 63.5 is 64. Those above it take (y/255 + 1)/4: 128 becomes
/// (128 + 255)/4 = 95.75 and 255 becomes 127.5, a tie, which rounds to 128.
#[test]
fn a_gamma_curve_is_linear_up_to_its_threshold() {
    assert_curve(
        (8, false),
        (8, false),
        Gamma([ONE, 2 * ONE, 0x8000, 4 * ONE, ONE]),
        &[(0, 0), (1, 0), (3, 2), (127, 64), (128, 96), (255, 128)],
    );
}

/// A fraction field counts parts of 65535, so a field of 65535 is 1. Were it
/// counted in parts of 65536, dividing 40000 by S would give 40000.6.
#[test]
fn a_gamma_fraction_counts_parts_of_65535() {
    for exponent in [ONE, 0xffff] {
        assert_curve(
            (16, false),
            (16, false),
            Gamma([exponent, 0xffff, ONE / 2, 0xffff, 0]),
            &[(0, 0), (30000, 30000), (40000, 40000), (65535, 65535)],
        );
    }
}

/// The output has its own depth, and samples that a curve takes beyond it are
/// clipped: with E = 2 and A = 1/255 · 65535/65535 the curve is √(255y') and
/// passes 1 at the first step.
#[test]
fn a_gamma_curve_scales_to_its_output_and_clips() {
    let curve = [2 * ONE, ONE, 0, ONE, 0];
    // 4095·√(64/255) = 2051.5 (2051.54), and 1023·√(1/3) = 590.63.
    assert_curve(
        (8, false),
        (12, false),
        Gamma(curve),
        &[(64, 2052), (255, 4095)],
    );
    assert_curve((8, false), (10, false), Gamma(curve), &[(85, 591)]);
    assert_curve((8, false), (1, false), Gamma(curve), &[(63, 0), (64, 1)]);
    let steep = Gamma([2 * ONE, ONE, 0, 257, 0]);
    assert_curve(
        (8, false),
        (8, false),
        steep,
        &[(0, 0), (1, 255), (255, 255)],
    );
    // Up to T the linear part clips too.
    let linear = Gamma([ONE, 0x4000, ONE, ONE, 0]);
    assert_curve((8, false), (8, false), linear, &[(10, 40), (100, 255)]);
    // Extreme exponents overflow or vanish without another effect.
    let sharp = Gamma([1, ONE, 0, ONE, ONE / 2]);
    assert_curve(
        (8, false),
        (8, false),
        sharp,
        &[(1, 0), (100, 0), (200, 255)],
    );
    let flat = Gamma([0xff_ffff, ONE, 0, ONE, 0]);
    assert_curve(
        (8, false),
        (8, false),
        flat,
        &[(0, 0), (1, 250), (255, 255)],
    );
}

/// Every sample of a curve is the nearest integer to that of the platform's
/// power function.
#[test]
fn gamma_curves_are_the_nearest_integers_to_a_power_function() {
    let samples = (0..4096).collect::<Vec<_>>();
    let bytes = row(12, false, &samples);
    for (parameters, bits) in [
        ([2 * ONE, ONE, 0, ONE, 0], 12),
        ([0x1_9999, 9 * ONE, 700, ONE + 3000, 3000], 16),
        ([0x8000, ONE, 0, ONE, 0], 32),
        ([0x2_6666, 5 * ONE, 0x1000, ONE + 9000, 9000], 32),
    ] {
        let bytes =
            with_point_transforms(&bytes, &[nlt(None, (bits, false), Gamma(parameters))], &[]);
        let [exponent, slope, threshold, a, b] =
            parameters.map(|field| f64::from(field >> 16) + f64::from(field & 0xffff) / 65535.0);
        let scale = ((1_u64 << bits) - 1) as f64;
        for (sample, decoded) in samples.iter().zip(&decode(&bytes)[0]) {
            let input = *sample as f64 / 4095.0;
            let output = if input <= threshold {
                input / slope
            } else {
                ((input + b) / a).powf(1.0 / exponent)
            };
            let error = (*decoded as f64 - output * scale).abs();
            assert!(error < 0.500_01, "{parameters:x?} at {sample}: {error}");
        }
    }
}

#[test]
fn the_power_function_follows_that_of_the_platform() {
    for step in 1..=4000 {
        let base = f64::from(step) / 1777.0;
        for exponent in [1e-3, 0.4, 1.0, 2.5, 17.0, 60.0] {
            let expected = base.powf(exponent);
            let error = (power(base, exponent) - expected).abs() / expected;
            assert!(error < 1e-13, "{base}^{exponent}: {error}");
        }
    }
    assert_eq!(power(0.0, 0.5), 0.0);
    assert_eq!(power(1.0, 65535.0), 1.0);
    assert_eq!(power(0.5, 65535.0), 0.0);
    assert_eq!(power(256.0, 65535.0), f64::INFINITY);
    assert_eq!(power(4.0, 0.5), 2.0);
}

/// Equations K-6 to K-9 for the points (0, 0), (0.5, 200/255) and
/// (1, 100/255): 51 lies at 0.2, two fifths along the first interval, and 204
/// at 0.8, three fifths along the second.
#[test]
fn a_table_is_interpolated_between_its_points() {
    let values = [0, 200, 100];
    let table = LookUpTable(0, FULL, 8, &values);
    let expected = [(0, 0), (51, 80), (102, 160), (204, 140), (255, 100)];
    assert_curve((8, false), (8, false), table, &expected);
    // The scale of the output is its own: 65535/255 = 257.
    let deep = expected.map(|(sample, value)| (sample, value * 257));
    assert_curve((8, false), (16, false), table, &deep);
    // Signed samples and results have an offset of half their range.
    let signed = expected.map(|(sample, value)| (sample - 128, value - 128));
    assert_curve((8, true), (8, true), table, &signed);
    let signed_input = expected.map(|(sample, value)| (sample - 128, value));
    assert_curve((8, true), (8, false), table, &signed_input);
    // 1/255 of 511 is 2.004.
    let table = LookUpTable(0, FULL, 8, &[0, 255]);
    assert_curve((8, false), (9, true), table, &[(1, 2 - 256), (255, 255)]);
}

/// Dmin = 1/5 and Dmax = 3/5, exactly, so samples up to 51 and from 153 take
/// the first and the last value, and 102 lies half-way.
#[test]
fn a_table_holds_its_end_values_outside_its_interval() {
    for (precision, scale) in [(8, 1), (16, 257), (32, 257 * 65537)] {
        let values = [10 * scale, 90 * scale];
        assert_curve(
            (8, false),
            (8, false),
            LookUpTable(FULL / 5, FULL / 5 * 3, precision, &values),
            &[
                (0, 10),
                (51, 10),
                (102, 50),
                (153, 90),
                (154, 90),
                (255, 90),
            ],
        );
    }
}

/// Dmax is 2/3, so 1 of 3 lies half-way. 0.5 is 0 and 1.5 is 2, and a signed
/// result rounds once its offset is removed: 127.5 − 128 = −0.5 and
/// 0.5 − 1 = −0.5 are both 0.
#[test]
fn table_results_round_ties_to_even() {
    let line = LookUpTable(0, FULL / 3 * 2, 1, &[0, 1]);
    for (output, expected) in [
        ((1, false), [0, 0, 1]),
        ((2, false), [0, 2, 3]),
        ((8, true), [-128, 0, 127]),
        ((1, true), [-1, 0, 0]),
    ] {
        let pairs = [0, 1, 2].map(|at| (at, expected[at as usize]));
        assert_curve((2, false), output, line, &pairs);
    }
}

/// Every sample is within half a step of the interpolated table, at every
/// depth of the component and of the result.
#[test]
fn table_results_are_the_nearest_integers_at_every_depth() {
    let values = (0..33).map(|at| at * at * 63).collect::<Vec<u32>>();
    let largest = |bits: u8| ((1_u64 << bits) - 1) as f64;
    for input in [6, 8, 13, 16, 20, 24] {
        let count = 300_i64;
        let last = (1_i64 << input) - 1;
        let samples = (0..count)
            .map(|at| at * last / (count - 1))
            .collect::<Vec<_>>();
        let coded = row(input, false, &samples);
        for output in [1, 8, 9, 16, 17, 24, 25, 32] {
            let table = LookUpTable(FULL / 15, FULL / 15 * 14, 16, &values);
            let segments = [nlt(Some(0), (output, false), table)];
            let decoded = decode(&with_point_transforms(&coded, &segments, &[]));
            for (sample, decoded) in samples.iter().zip(&decoded[0]) {
                let position = (*sample as f64 / largest(input) - 1.0 / 15.0) / (13.0 / 15.0);
                let position = position.clamp(0.0, 1.0) * 32.0;
                let index = (position as usize).min(31);
                let [low, high] = [values[index], values[index + 1]].map(f64::from);
                let value = low + (position - index as f64) * (high - low);
                let error = (*decoded as f64 - value / 65535.0 * largest(output)).abs();
                assert!(error < 0.500_01, "{input} to {output} at {sample}: {error}");
            }
        }
    }
}

/// K.2.3: −1 has magnitude 0 and the most negative sample the largest one.
#[test]
fn sign_magnitude_samples_are_converted() {
    assert_curve(
        (8, true),
        (8, true),
        SignMagnitude,
        &[
            (0, 0),
            (5, 5),
            (127, 127),
            (-1, -128),
            (-100, -29),
            (-128, -1),
        ],
    );
    assert_curve((8, false), (8, false), SignMagnitude, &[(0, 0), (255, 255)]);
}

/// Two 8-bit components in four tiles.
fn tiled() -> (Vec<u8>, Vec<Vec<i64>>) {
    let mut spec = SyntheticSpec::new(40, 30);
    spec.tile_size = Some((20, 15));
    let components = [3, 4].map(|seed| synthetic_component(8, false, 40, 30, seed));
    let bytes = encode(&spec, &components);
    (bytes, components.map(|component| component.samples).into())
}

/// A.3.10: a tile's segment for a component, its segment for all components,
/// the main header's segment for a component and that for all components.
#[test]
fn the_segment_nearest_to_a_component_of_a_tile_applies() {
    let (bytes, coded) = tiled();
    let constant = [40, 80, 120, 160].map(|level| [level; 2]);
    let level = |component, index: usize| {
        nlt(
            component,
            (8, false),
            LookUpTable(0, FULL, 8, &constant[index]),
        )
    };
    let main = [level(None, 0), level(Some(1), 1)];
    let tiles = [
        (1, vec![level(None, 2)]),
        (2, vec![level(Some(0), 3), level(None, 2)]),
        (3, vec![nlt(Some(1), (8, false), Unchanged)]),
    ];
    let decoded = decode(&with_point_transforms(&bytes, &main, &tiles));
    for (at, (first, second)) in decoded[0].iter().zip(&decoded[1]).enumerate() {
        let tile = at / 40 / 15 * 2 + at % 40 / 20;
        let expected = [(40, 80), (120, 120), (160, 120), (40, coded[1][at])][tile];
        assert_eq!((*first, *second), expected, "tile {tile}");
    }
}

/// A codestream whose segments change nothing decodes as it would without
/// them.
#[test]
fn segments_without_a_transform_change_nothing() {
    let (bytes, coded) = tiled();
    let main = [nlt(None, (12, true), Unchanged)];
    let bytes = with_point_transforms(&bytes, &main, &[]);
    assert_eq!(decode(&bytes), coded);
    assert_eq!(
        open(&bytes).unwrap().admission().image_siz().components[0].bits_per_sample,
        8
    );
}

/// Figure K.1: the point transform takes the samples that the component
/// transform of Part 1 leaves.
#[test]
fn point_transforms_follow_part_1_component_transforms() {
    let components = (0..3)
        .map(|seed| synthetic_component(8, false, 24, 18, 20 + seed))
        .collect::<Vec<_>>();
    for irreversible in [false, true] {
        let mut spec = SyntheticSpec::new(24, 18);
        spec.component_transform = true;
        spec.irreversible = irreversible;
        let bytes = encode(&spec, &components);
        let plain = decode(&bytes);
        let segments = [nlt(Some(1), (8, false), NEGATIVE)];
        let decoded = decode(&with_point_transforms(&bytes, &segments, &[]));
        let negative = plain[1].iter().map(|sample| 255 - sample).collect();
        assert_eq!(decoded, [plain[0].clone(), negative, plain[2].clone()]);
    }
}

/// CBD states the depths that the point transform takes, and NLT those of the
/// image (K.1.2 and K.1.3).
#[test]
fn point_transforms_follow_part_2_component_transforms() {
    let (bytes, _) = tiled();
    let main = [
        (CBD, cbd(&[(9, false), (8, false), (8, false)])),
        (
            MCT,
            mct(DECORRELATION, 1, Elements::I16(&[1, 1, 1, 0, 0, 1])),
        ),
        (
            MCC,
            mcc(1, &[Collection::irreversible(&[0, 1], &[0, 1, 2], 1, 0)]),
        ),
        (MCO, mco(&[1])),
    ];
    let bytes = with_component_transforms(&bytes, &main, &[]);
    let plain = decode(&bytes);
    let segments = [
        nlt(Some(0), (16, true), LookUpTable(0, FULL, 1, &[0, 1])),
        nlt(Some(2), (8, false), NEGATIVE),
    ];
    let bytes = with_point_transforms(&bytes, &segments, &[]);
    let decoded = decode(&bytes);
    let line = |sample: &i64| (*sample as f64 * 65535.0 / 511.0).round() as i64 - 32768;
    assert_eq!(decoded[0], plain[0].iter().map(line).collect::<Vec<_>>());
    assert_eq!(decoded[1], plain[1]);
    let negative = plain[2].iter().map(|sample| 255 - sample);
    assert_eq!(decoded[2], negative.collect::<Vec<_>>());
    let source = open(&bytes).unwrap();
    let depths = source
        .admission()
        .image_siz()
        .components
        .iter()
        .map(|component| (component.bits_per_sample, component.signed))
        .collect::<Vec<_>>();
    assert_eq!(depths, [(16, true), (8, false), (8, false)]);
}

/// Regions, reductions, layers, selections and thread counts give the
/// transform of what they give without it.
#[test]
fn requests_transform_the_samples_that_they_select() {
    let mut spec = SyntheticSpec::new(300, 210);
    spec.image_origin = (3, 5);
    spec.tile_size = Some((130, 110));
    spec.layers = 3;
    spec.sampling = vec![(1, 1), (2, 1), (1, 1)];
    let components = [8, 8, 12]
        .into_iter()
        .enumerate()
        .map(|(index, bits)| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(bits, false, width, height, 60 + index as u32)
        })
        .collect::<Vec<_>>();
    let coded = encode(&spec, &components);
    let segments = [
        nlt(None, (8, false), NEGATIVE),
        nlt(Some(2), (12, false), SignMagnitude),
    ];
    let bytes = with_point_transforms(&coded, &segments, &[]);
    let plain = GeneralPart1Request::default();
    let region = ReferenceGridRect::new(101, 77, 249, 170).unwrap();
    let requests = [
        plain,
        GeneralPart1Request {
            region: Some(region),
            ..plain
        },
        GeneralPart1Request {
            discard_levels: 1,
            max_layers: Some(1),
            ..plain
        },
        GeneralPart1Request {
            components: Some(&[2, 1, 1]),
            region: Some(region),
            discard_levels: 2,
            ..plain
        },
    ];
    for request in requests {
        let mut expected = decode_request(&coded, request, 1).unwrap();
        let all = [0, 1, 2];
        for (samples, component) in expected
            .iter_mut()
            .zip(request.components.unwrap_or(&all))
            .filter(|(_, component)| **component != 2)
        {
            assert_ne!(*component, 2);
            for sample in samples {
                *sample = 255 - *sample;
            }
        }
        for threads in [1, 4] {
            assert_eq!(decode_request(&bytes, request, threads).unwrap(), expected);
        }
    }
    let request = GeneralPart1Request {
        before_component_transform: true,
        ..plain
    };
    assert!(matches!(
        decode_request(&bytes, request, 1),
        Err(CodestreamError::Unsupported { message, .. }) if message.contains("point transform")
    ));
}

#[test]
fn gamma_curves_of_signed_components_are_refused() {
    let curve = Gamma([2 * ONE, ONE, 0, ONE, 0]);
    for (input, output) in [(true, true), (true, false), (false, true)] {
        let bytes = row(8, input, &[0; 4]);
        let segments = [nlt(None, (8, output), curve)];
        let (construct, message) = refused(&with_point_transforms(&bytes, &segments, &[]));
        assert_eq!(construct, UnsupportedConstruct::Part2Capabilities);
        assert!(message.contains("gamma"), "{message}");
    }
}

#[test]
fn output_depths_outside_the_service_are_refused() {
    let (bytes, _) = tiled();
    let deep = [nlt(Some(1), (33, false), LookUpTable(0, FULL, 1, &[0, 1]))];
    let (construct, message) = refused(&with_point_transforms(&bytes, &deep, &[]));
    assert_eq!(construct, UnsupportedConstruct::SamplePrecision);
    assert!(message.contains("above 32 bits"), "{message}");

    // One image component has one depth.
    let table = |bits| nlt(Some(1), (bits, false), LookUpTable(0, FULL, 1, &[0, 1]));
    let plain = nlt(None, (8, false), Unchanged);
    for (main, tile) in [
        (vec![], vec![table(9)]),
        (vec![table(9)], vec![table(10)]),
        (vec![table(9)], vec![plain.clone()]),
    ] {
        let (construct, message) =
            refused(&with_point_transforms(&bytes, &main, &[(2, tile.clone())]));
        assert_eq!(construct, UnsupportedConstruct::SamplePrecision);
        assert!(message.contains("another depth"), "{message}");
    }
    // A tile may state the depth that the main header leaves.
    assert!(
        open(&with_point_transforms(
            &bytes,
            &[table(9)],
            &[(2, vec![table(9)])]
        ))
        .is_ok()
    );
    assert!(open(&with_point_transforms(&bytes, &[], &[(2, vec![table(8)])])).is_ok());
}

#[test]
fn malformed_transforms_are_rejected() {
    let (bytes, _) = tiled();
    let small = row(3, false, &[0; 4]);
    let line = |minimum, maximum| LookUpTable(minimum, maximum, 1, &[0, 1]);
    let nine = [0; 9];
    for (bytes, segment, reason) in [
        (&bytes, nlt(None, (8, false), line(FULL, FULL)), "end above"),
        (&bytes, nlt(None, (8, false), line(9, 8)), "end above"),
        (
            &small,
            nlt(None, (3, false), LookUpTable(0, FULL, 1, &nine)),
            "more values",
        ),
        (
            &bytes,
            nlt(None, (9, false), SignMagnitude),
            "keep the depth",
        ),
        (
            &bytes,
            nlt(None, (8, true), SignMagnitude),
            "keep the depth",
        ),
    ] {
        for input in [
            with_point_transforms(bytes, core::slice::from_ref(&segment), &[]),
            with_point_transforms(bytes, &[], &[(0, vec![segment.clone()])]),
        ] {
            let message = rejected(&input);
            assert!(message.contains(reason), "{message}");
        }
    }
    let table = nlt(None, (3, false), LookUpTable(0, FULL, 1, &nine[..8]));
    assert!(open(&with_point_transforms(&small, &[table], &[])).is_ok());
}

/// A segment that no component of any tile takes is not checked against one.
#[test]
fn segments_that_every_tile_replaces_do_not_apply() {
    let bytes = row(8, true, &[-1, 0, 1]);
    let main = [nlt(None, (8, true), Gamma([ONE, ONE, 0, ONE, 0]))];
    let tiles = [(0, vec![nlt(Some(0), (8, true), SignMagnitude)])];
    let decoded = decode(&with_point_transforms(&bytes, &main, &tiles));
    assert_eq!(decoded, [[-128, 0, 1]]);
}

/// Many small tiles with a large table do not each expand it.
#[test]
fn large_tables_serve_many_small_tiles() {
    let mut spec = SyntheticSpec::new(96, 96);
    spec.tile_size = Some((2, 2));
    spec.decomposition_levels = 0;
    let component = synthetic_component(16, false, 96, 96, 9);
    let bytes = encode(&spec, core::slice::from_ref(&component));
    let values = (0..8192)
        .map(|at| 65535 - at * 65535 / 8191)
        .collect::<Vec<_>>();
    let segments = [nlt(None, (16, false), LookUpTable(0, FULL, 16, &values))];
    let decoded = decode(&with_point_transforms(&bytes, &segments, &[]));
    for (sample, decoded) in component.samples.iter().zip(&decoded[0]) {
        assert!((65535 - sample - decoded).abs() <= 1);
    }
}
