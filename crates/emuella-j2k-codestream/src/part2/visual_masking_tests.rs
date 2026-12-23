//! Visual masking in synthetic codestreams, against values worked by hand, a
//! plain walk of the samples written for these tests, and an encoder that
//! masks its coefficients.

use alloc::vec;
use alloc::vec::Vec;

use super::decomposition::tests::{ads, dfs};
use super::kernel::tests::odd_irreversible;
use super::point_transform::tests::{decode, decode_request, refused, rejected};
use super::sample_tests::{indexed, indices};
use crate::general_part1_fixture::{
    SyntheticBand, SyntheticComponent, SyntheticMasking, SyntheticNumbers,
    SyntheticPrecinctQuantiser, SyntheticRoi, SyntheticSpec, SyntheticTileOverride, encode,
    reduced_reference, synthetic_component,
};
use crate::part2_fixture::*;
use crate::{CodestreamError, GeneralPart1Request, ReferenceGridRect};

/// The step that [`indexed`] signals.
const STEP: f64 = 32.0;

/// Masking of every component from resolution level 0 that keeps every
/// bit-plane, with both exponents one.
const MASKING: SyntheticMasking = SyntheticMasking {
    tile: None,
    component: None,
    minimum_level: 0,
    respect_block_boundaries: false,
    window_width: 1,
    bits_retained: 40,
    alpha: 128,
    beta: 128,
};

fn plain(width: u32, height: u32) -> SyntheticSpec {
    SyntheticSpec::new(width, height)
}

fn masked(input: &[u8], masking: SyntheticMasking) -> Vec<u8> {
    with_visual_masking(input, &[masking.segment()], &[])
}

/// Clause E.3 by hand for a depth of 16 bits: with beta one, a is
/// 1000 / 2^15. The indices 2, -1 and 1 over 1 and 0 stand for 80, -48, 48,
/// 48 and 0, of which E-5 keeps 64, 32, 32, 32 and 0
///
/// The first coefficient has no neighbour. The next takes the factor
/// 1 + 64a = 2.953125 and gives -141.75 and, to its neighbours, 94.5; the
/// third 1 + 94.5a = 3.883911, which gives 186.4. Below the first
/// 1 + (64 + 94.5)a/2 = 3.418518 gives 164.1.
#[test]
fn coefficients_match_values_worked_by_hand() {
    let input = indexed(&plain(3, 2), &[2, -1, 1, 1, 0, 1000], (2, 0), 0);
    // The largest index only gives the quantiser its ten bit-planes.
    assert_eq!(decode(&input)[0][..5], [80, -48, 48, 48, 0]);
    let decoded = decode(&masked(&input, MASKING)).remove(0);
    assert_eq!(decoded[..5], [80, -142, 186, 164, 0]);

    // The square root as alpha: 48 becomes 48^2.
    let pair = indexed(&plain(2, 1), &[1, -1000], (2, 0), 0);
    let root = SyntheticMasking {
        alpha: 64,
        ..MASKING
    };
    assert_eq!(decode(&masked(&pair, root)), [[2304, -32768]]);

    // With beta zero every neighbour, a zero one too, adds one and a is one.
    let row = indexed(&plain(5, 1), &[1, 1, 0, -1, 1000], (2, 0), 0);
    let constant = SyntheticMasking { beta: 0, ..MASKING };
    assert_eq!(
        decode(&masked(&row, constant)),
        [[48, 96, 0, -96, 32767]] as [[i64; 5]; 1]
    );
    // No window, no neighbour.
    let alone = SyntheticMasking {
        window_width: 0,
        ..MASKING
    };
    assert_eq!(decode(&masked(&row, alone)), decode(&row));
}

/// What Annex E makes of `samples`, the coefficients of one sub-band of gain
/// one, whose top left corner is at `origin`. `quantiser` gives the step and
/// the bit-planes at a place.
fn walked(
    samples: &[i64],
    width: usize,
    masking: SyntheticMasking,
    quantiser: impl Fn(usize, usize) -> (f64, u8),
    (origin, block): ((usize, usize), (usize, usize)),
) -> Vec<f64> {
    let alpha = f64::from(masking.alpha) / 128.0;
    let beta = f64::from(masking.beta) / 128.0;
    let strength = (1000.0_f64 / 32_768.0).powf(beta);
    let reach = usize::from(masking.window_width);
    let same_block = |left: usize, right: usize| {
        let block = |at: usize| {
            (
                (at % width + origin.0) / block.0,
                (at / width + origin.1) / block.1,
            )
        };
        !masking.respect_block_boundaries || block(left) == block(right)
    };
    let mut known: Vec<f64> = Vec::new();
    let mut output = Vec::new();
    for (at, sample) in samples.iter().enumerate() {
        let (x, y) = (at % width, at / width);
        let neighbours = (0..at)
            .filter(|other| {
                (other % width).abs_diff(x) <= reach
                    && y - other / width <= reach
                    && same_block(*other, at)
            })
            .map(|other| known[other].powf(beta))
            .collect::<Vec<_>>();
        let factor = match neighbours.len() {
            0 => 1.0,
            count => 1.0 + strength * neighbours.iter().sum::<f64>() / count as f64,
        };
        let (step, bitplanes) = quantiser(x, y);
        let steps = (sample.abs() as f64 / step).floor();
        let unit = 2_f64.powi(i32::from(bitplanes.saturating_sub(masking.bits_retained)));
        let kept = (steps / unit).floor() * unit * step;
        known.push((kept * factor).powf(1.0 / alpha));
        let expanded = (sample.abs() as f64 * factor).powf(1.0 / alpha);
        output.push(expanded * sample.signum() as f64);
    }
    output
}

#[track_caller]
fn assert_rounded(decoded: &[i64], expected: &[f64]) {
    assert_eq!(decoded.len(), expected.len());
    for (at, (decoded, expected)) in decoded.iter().zip(expected).enumerate() {
        let expected = expected.clamp(-32_768.0, 32_767.0);
        // The decoder holds 24 bits of each coefficient.
        assert!(
            (*decoded as f64 - expected).abs() <= 0.51,
            "sample {at}: {decoded} for {expected}"
        );
    }
}

/// Every field of the segment, with small code-blocks off the origin, on one
/// thread and on three, whole and in regions.
#[test]
fn coefficients_match_a_plain_walk_of_the_sub_band() {
    let (width, height) = (37, 29);
    let origin = (13, 7);
    let mut quiet = indices(37 * 29);
    let largest = quiet.len() / 2;
    for (at, index) in quiet.iter_mut().enumerate() {
        if at != largest {
            *index /= 8;
        }
    }
    for (style, deadzone) in [
        (0, None),
        (0, Some(12_288)),
        (0, Some(-31_744)),
        (0x40, None),
        (0xc0, None),
    ] {
        let mut spec = plain(width, height);
        spec.image_origin = origin;
        spec.code_block_exponents = (4, 3);
        spec.code_block_style = style;
        let quantiser = deadzone.map_or((2, 0), |deadzone| (4, deadzone));
        let input = indexed(&spec, &quiet, quantiser, 0);
        let before = decode(&input).remove(0);
        for (window_width, bits_retained, alpha, beta, respect) in [
            (1, 40, 128, 128, false),
            (1, 40, 90, 64, true),
            (3, 10, 90, 64, false),
            (3, 5, 100, 80, true),
            (8, 3, 90, 200, false),
            (8, 0, 90, 100, false),
            (5, 7, 200, 77, true),
            (2, 40, 90, 0, true),
            (0, 40, 77, 50, false),
        ] {
            let masking = SyntheticMasking {
                window_width,
                bits_retained,
                alpha,
                beta,
                respect_block_boundaries: respect,
                ..MASKING
            };
            let expected = walked(
                &before,
                width as usize,
                masking,
                |_, _| (STEP, 10),
                ((origin.0 as usize, origin.1 as usize), (16, 8)),
            );
            let input = masked(&input, masking);
            let decoded = decode(&input);
            assert_rounded(&decoded[0], &expected);
            assert_ne!(decoded[0], before);
            assert_same_in_parts(&input, &spec, &decoded);
        }
    }
}

/// Threads and regions change no sample of `decoded`.
#[track_caller]
fn assert_same_in_parts(input: &[u8], spec: &SyntheticSpec, decoded: &[Vec<i64>]) {
    let whole = GeneralPart1Request::default();
    assert_eq!(decode_request(input, whole, 3).unwrap(), decoded);
    let (x0, y0) = spec.image_origin;
    let (width, height) = (spec.width, spec.height);
    for (left, top, right, bottom) in [
        (0, 0, 1, 1),
        (width / 2, height / 3, width / 2 + 9, height / 3 + 5),
        (width - 1, height - 1, width, height),
    ] {
        let region = ReferenceGridRect::new(x0 + left, y0 + top, x0 + right, y0 + bottom).unwrap();
        let request = GeneralPart1Request {
            region: Some(region),
            ..whole
        };
        let part = decode_request(input, request, 1).unwrap();
        for (part, decoded) in part.iter().zip(decoded) {
            let expected = (top..bottom)
                .flat_map(|y| {
                    let row = (y * width) as usize;
                    &decoded[row + left as usize..row + right as usize]
                })
                .copied()
                .collect::<Vec<_>>();
            assert_eq!(*part, expected, "{region:?}");
        }
    }
}

/// Trellis coded coefficients are masked as D.4.1 reconstructs them, and the
/// bit-planes that Maxshift adds are none of those that E-5 keeps.
#[test]
fn masking_follows_the_trellis_and_the_region_of_interest() {
    let mut quiet = indices(24 * 17);
    for (at, index) in quiet.iter_mut().enumerate() {
        if at != 24 * 17 / 2 {
            *index /= 8;
        }
    }
    for (style, shift) in [(10, 0), (10, 11), (2, 11)] {
        let mut spec = plain(24, 17);
        if shift > 0 {
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 0,
                shift,
            });
        }
        let input = indexed(&spec, &quiet, (style, 0), 0);
        let before = decode(&input).remove(0);
        for bits_retained in [6, 40] {
            let masking = SyntheticMasking {
                window_width: 2,
                bits_retained,
                alpha: 100,
                beta: 70,
                ..MASKING
            };
            let expected = walked(&before, 24, masking, |_, _| (STEP, 10), ((0, 0), (16, 16)));
            assert_rounded(&decode(&masked(&input, masking))[0], &expected);
        }
    }
}

/// E-5 takes the step and the bit-planes of the precinct that holds each
/// neighbour.
#[test]
fn neighbours_take_the_quantiser_of_their_own_precinct() {
    let mut spec = plain(40, 32);
    spec.decomposition_levels = 0;
    spec.irreversible = true;
    spec.precincts = Some(vec![(4, 4)]);
    spec.guard_bits = 1;
    for (precinct, finer) in [(1, 1), (3, 2), (5, 3)] {
        spec.precinct_quantisers.push(SyntheticPrecinctQuantiser {
            guard_bits: 1,
            finer_steps: finer,
            ..SyntheticPrecinctQuantiser::new(0, precinct)
        });
    }
    // Samples about the level shift of 2^15, small beside the steps below.
    let component = SyntheticComponent {
        bits_per_sample: 16,
        signed: true,
        samples: indices(40 * 32).iter().map(|index| index / 8).collect(),
    };
    let input = encode(&spec, &[component]);
    // Steps of 16, 8, 4 and 2, each with a bit-plane more.
    let input = coarser(&input);
    let before = decode(&input).remove(0);
    let finer = |x: usize, y: usize| match x / 16 + y / 16 * 3 {
        1 => 1,
        3 => 2,
        5 => 3,
        _ => 0_u8,
    };
    let quantiser = |x, y| {
        let finer = finer(x, y);
        (16.0 / 2_f64.powi(i32::from(finer)), 18 + finer)
    };
    for respect in [false, true] {
        let masking = SyntheticMasking {
            window_width: 4,
            bits_retained: 14,
            alpha: 128,
            beta: 60,
            respect_block_boundaries: respect,
            ..MASKING
        };
        let expected = walked(&before, 40, masking, quantiser, ((0, 0), (16, 16)));
        let input = masked(&input, masking);
        let decoded = decode(&input);
        assert_rounded(&decoded[0], &expected);
        assert_same_in_parts(&input, &spec, &decoded);
    }
}

/// `input` where every QCD and QPD, of one step and one guard bit, has seven
/// guard bits, an exponent less by six and no mantissa.
fn coarser(input: &[u8]) -> Vec<u8> {
    let mut output = input.to_vec();
    let mut at = 2;
    while output[at..at + 2] != [0xff, 0x93] {
        let code = u16::from_be_bytes([output[at], output[at + 1]]);
        let length = usize::from(u16::from_be_bytes([output[at + 2], output[at + 3]]));
        if [QCD, QPD].contains(&code) {
            let step = at + length;
            let style = step - 1;
            assert_eq!(output[style], 1 << 5 | 2);
            output[style] = 7 << 5 | 2;
            output[step] -= 6 << 3;
            output[step] &= 0xf8;
            output[step + 1] = 0;
        }
        at += 2 + length;
    }
    output
}

/// Peak difference between two images.
fn peak(left: &[Vec<i64>], right: &[Vec<i64>]) -> i64 {
    left.iter()
        .flatten()
        .zip(right.iter().flatten())
        .map(|(left, right)| (left - right).abs())
        .max()
        .unwrap()
}

/// Encode `components` with the masking of `spec` and return the stream that
/// the VMS segments of its main header and tiles describe.
fn coded(spec: &SyntheticSpec, components: &[SyntheticComponent]) -> Vec<u8> {
    let input = encode(spec, components);
    let in_tile = |tile: Option<u16>| {
        spec.visual_masking
            .iter()
            .filter(|masking| masking.tile == tile)
            .map(SyntheticMasking::segment)
            .collect::<Vec<_>>()
    };
    let tiles = (0..64)
        .map(|tile| (tile, in_tile(Some(tile))))
        .filter(|(_, segments)| !segments.is_empty())
        .collect::<Vec<_>>();
    with_visual_masking(&input, &in_tile(None), &tiles)
}

/// Images whose coefficients were masked come back, and only by the inverse.
#[test]
fn masked_images_come_back() {
    let masking = SyntheticMasking {
        window_width: 3,
        bits_retained: 9,
        alpha: 110,
        beta: 64,
        ..MASKING
    };
    let respected = SyntheticMasking {
        respect_block_boundaries: true,
        ..masking
    };
    type Shape<'a> = &'a dyn Fn(&mut SyntheticSpec);
    let shapes: [(&str, Shape<'_>, Vec<Segment>); 7] = [
        ("one tile", &|_| {}, vec![]),
        ("tiles", &|spec| spec.tile_size = Some((33, 27)), vec![]),
        ("HT", &|spec| spec.code_block_style = 0x40, vec![]),
        ("colour", &|spec| spec.component_transform = true, vec![]),
        ("deadzones", &|spec| spec.deadzones = vec![-9000], vec![]),
        (
            "sub-levels",
            &|spec| {
                use SyntheticBand::{Across, Coded, Down, Joint};
                spec.decomposition_segments = vec![dfs(1, &[2, 1, 3])];
                spec.decompose(
                    0x81,
                    vec![
                        Across(vec![Coded]),
                        Joint(vec![Coded; 3]),
                        Down(vec![Coded]),
                    ],
                );
                // The parts of each sub-band of levels 1 to 3 in turn.
                let mut coding = spec.clone();
                coding.decomposition_segments = vec![ads(2, &[2, 2, 1], &[1, 0, 2, 0])];
                coding.decompose(
                    0x82,
                    vec![
                        Across(vec![Joint(vec![Coded; 4])]),
                        Joint(vec![Coded, Across(vec![Coded; 2]), Coded]),
                        Down(vec![Coded]),
                    ],
                );
                let mut tile = SyntheticTileOverride::new(0, coding);
                tile.cod = true;
                tile.qcd = true;
                spec.tile_overrides = vec![tile];
            },
            vec![],
        ),
        (
            "kernel",
            &|spec| spec.transform_with(&odd_irreversible()),
            vec![odd_irreversible().segment(SyntheticNumbers::F64)],
        ),
    ];
    for (name, shape, segments) in shapes {
        for (bits, masking) in [(8, masking), (12, masking), (8, respected)] {
            for minimum_level in [0, 2] {
                let mut spec = plain(72, 53);
                spec.image_origin = (3, 5);
                spec.irreversible = true;
                spec.decomposition_levels = 3;
                spec.guard_bits = 4;
                spec.finer_steps = 4;
                spec.visual_masking = vec![SyntheticMasking {
                    minimum_level,
                    ..masking
                }];
                shape(&mut spec);
                let components = (0..3)
                    .map(|index| synthetic_component(bits, false, 72, 53, 7 + index))
                    .collect::<Vec<_>>();
                let samples = components
                    .iter()
                    .map(|component| component.samples.clone())
                    .collect::<Vec<_>>();
                // DFS and ATK, where a shape needs them.
                let with_filters = |bytes: Vec<u8>| {
                    if segments.is_empty() {
                        return bytes;
                    }
                    let mut bytes = with_visual_masking(&bytes, &segments, &[]);
                    bytes[7] |= 0x80;
                    bytes
                };
                let input = with_filters(coded(&spec, &components));
                let decoded = decode_request(&input, GeneralPart1Request::default(), 1)
                    .unwrap_or_else(|error| panic!("{name}: {error:?}"));
                let error = peak(&decoded, &samples);
                assert!(error <= 1, "{name} {bits} {minimum_level}: {error}");
                let without = decode(&with_filters(encode(&spec, &components)));
                let change = peak(&without, &samples);
                assert!(change > 8, "{name} {bits} {minimum_level}: {change}");
                assert_same_in_parts(&input, &spec, &decoded);

                // The reference splits both ways at each level.
                let discarded = if spec.decomposition.is_some() { 0 } else { 2 };
                for discard_levels in 1..=discarded {
                    let request = GeneralPart1Request {
                        discard_levels,
                        ..GeneralPart1Request::default()
                    };
                    let reduced = decode_request(&input, request, 1).unwrap();
                    let reference = reduced_reference(&spec, &components, discard_levels, false);
                    for (reduced, reference) in reduced.iter().zip(&reference) {
                        assert_eq!(reduced.len(), reference.len());
                        for (reduced, reference) in reduced.iter().zip(reference) {
                            let top = f64::from((1_u32 << bits) - 1);
                            let shift = f64::from(1_u32 << (bits - 1));
                            let reference = (reference + shift).clamp(0.0, top);
                            let error = (*reduced as f64 - reference).abs();
                            assert!(error <= 1.6, "{name} {discard_levels} {error}");
                        }
                    }
                }
            }
        }
    }
}

/// The segment of a component goes before that of all, and those of a tile
/// before those of the main header (A.3.2).
#[test]
fn segments_apply_by_precedence() {
    let masking = |tile, component, alpha, minimum_level| SyntheticMasking {
        tile,
        component,
        alpha,
        minimum_level,
        beta: 70,
        bits_retained: 13,
        ..MASKING
    };
    // Each earlier entry goes before the later ones.
    let entries = [
        masking(Some(1), Some(1), 120, 0),
        masking(Some(1), None, 100, 1),
        masking(None, Some(1), 90, 0),
        masking(None, None, 140, 0),
    ];
    let components = (0..3)
        .map(|index| synthetic_component(8, true, 60, 30, 3 + index))
        .collect::<Vec<_>>();
    let samples = components
        .iter()
        .map(|component| component.samples.clone())
        .collect::<Vec<_>>();
    for chosen in 1..16 {
        let mut spec = plain(60, 30);
        spec.tile_size = Some((20, 30));
        spec.irreversible = true;
        spec.guard_bits = 5;
        spec.finer_steps = 6;
        spec.visual_masking = (0..4)
            .filter(|entry| chosen & 1 << entry != 0)
            .map(|entry| entries[entry])
            .collect();
        let decoded = decode(&coded(&spec, &components));
        let error = peak(&decoded, &samples);
        assert!(error <= 1, "{chosen}: {error}");
    }
}

/// A minimum level above the resolution levels masks nothing, with either
/// transform, and neither does one above the levels that a request keeps.
#[test]
fn a_minimum_level_above_the_sub_bands_masks_nothing() {
    for irreversible in [false, true] {
        let mut spec = plain(40, 30);
        spec.irreversible = irreversible;
        let input = encode(&spec, &[synthetic_component(8, false, 40, 30, 5)]);
        for (minimum_level, alpha) in [(3, 90), (32, 90), (3, 0)] {
            let masking = SyntheticMasking {
                minimum_level,
                alpha,
                ..MASKING
            };
            assert_eq!(decode(&masked(&input, masking)), decode(&input));
        }
    }
    let mut spec = plain(40, 30);
    spec.irreversible = true;
    let input = encode(&spec, &[synthetic_component(8, false, 40, 30, 5)]);
    let masked = masked(
        &input,
        SyntheticMasking {
            minimum_level: 2,
            beta: 40,
            ..MASKING
        },
    );
    assert_ne!(decode(&masked), decode(&input));
    let request = GeneralPart1Request {
        discard_levels: 1,
        ..GeneralPart1Request::default()
    };
    assert_eq!(
        decode_request(&masked, request, 1).unwrap(),
        decode_request(&input, request, 1).unwrap()
    );
}

#[test]
fn masking_that_has_no_inverse_is_refused() {
    let mut spec = plain(16, 16);
    let source = [synthetic_component(8, false, 16, 16, 1)];
    // Two is the last of the resolution levels.
    for minimum_level in [0, 2] {
        let masking = SyntheticMasking {
            minimum_level,
            ..MASKING
        };
        let (_, message) = refused(&masked(&encode(&spec, &source), masking));
        assert!(message.contains("reversible wavelet transform"));
    }
    spec.irreversible = true;
    let input = masked(
        &encode(&spec, &source),
        SyntheticMasking {
            alpha: 0,
            ..MASKING
        },
    );
    assert!(rejected(&input).contains("alpha of zero"));
}

/// An alpha of one 128th raises a magnitude to the power 128, past the range
/// of a coefficient.
#[test]
fn coefficients_that_leave_the_range_are_rejected() {
    let input = indexed(&plain(2, 1), &[1, -1000], (2, 0), 0);
    let input = masked(
        &input,
        SyntheticMasking {
            alpha: 1,
            ..MASKING
        },
    );
    assert!(matches!(
        decode_request(&input, GeneralPart1Request::default(), 1),
        Err(CodestreamError::InvalidMarker { message, .. }) if message.contains("inverse of visual masking")
    ));
}

/// Fewer layers leave fewer bit-planes, and E-5 takes the whole steps of what
/// they give.
#[test]
fn fewer_layers_mask_what_they_hold() {
    let mut spec = plain(24, 17);
    spec.code_block_exponents = (6, 6);
    spec.layers = 28;
    let masking = SyntheticMasking {
        window_width: 2,
        bits_retained: 4,
        alpha: 120,
        beta: 60,
        ..MASKING
    };
    for style in [2, 10] {
        let input = indexed(&spec, &indices(24 * 17), (style, 0), 0);
        let masked = masked(&input, masking);
        for layers in 1..28 {
            let request = GeneralPart1Request {
                max_layers: Some(layers),
                ..GeneralPart1Request::default()
            };
            let before = decode_request(&input, request, 1).unwrap().remove(0);
            let expected = walked(&before, 24, masking, |_, _| (STEP, 10), ((0, 0), (64, 64)));
            let decoded = decode_request(&masked, request, 1).unwrap();
            assert_rounded(&decoded[0], &expected);
        }
    }
}

/// Transforms of Annexes J and K take the components that Annex E gives.
#[test]
fn other_transforms_follow_masking() {
    let mut spec = plain(32, 20);
    spec.irreversible = true;
    spec.guard_bits = 4;
    spec.finer_steps = 4;
    spec.visual_masking = vec![SyntheticMasking {
        alpha: 100,
        beta: 64,
        ..MASKING
    }];
    let source = [synthetic_component(8, true, 32, 20, 5)];
    let input = coded(&spec, &source);
    let samples = decode(&input).remove(0);
    // Image component 0 is minus codestream component 0.
    let main = [
        (CBD, cbd(&[(8, true)])),
        (MCT, mct(DECORRELATION, 1, Elements::F32(&[-1.0]))),
        (MCC, mcc(1, &[Collection::irreversible(&[0], &[0], 1, 0)])),
        (MCO, mco(&[1])),
    ];
    let negated: Vec<i64> = samples.iter().map(|sample| (-sample).min(127)).collect();
    let transformed = decode(&with_component_transforms(&input, &main, &[]));
    assert!(peak(&transformed, &[negated]) <= 1);
}

/// No change of a header byte makes a decode panic.
#[test]
fn mutated_headers_do_not_panic() {
    for respect_block_boundaries in [false, true] {
        let mut spec = plain(9, 7);
        spec.decomposition_levels = 1;
        spec.irreversible = true;
        let input = encode(&spec, &[synthetic_component(8, false, 9, 7, 1)]);
        let input = masked(
            &input,
            SyntheticMasking {
                respect_block_boundaries,
                bits_retained: 5,
                ..MASKING
            },
        );
        let start = input
            .windows(2)
            .position(|pair| pair == [0xff, 0x93])
            .unwrap();
        let mut decoded = 0;
        for at in 2..start {
            for value in [0, 1, 0x20, 0x7f, 0x80, 0xff, input[at] ^ 1, input[at] ^ 4] {
                let mut input = input.clone();
                input[at] = value;
                let result = decode_request(&input, GeneralPart1Request::default(), 1);
                decoded += usize::from(result.is_ok());
            }
        }
        assert!(decoded > 100, "{decoded}");
    }
}
