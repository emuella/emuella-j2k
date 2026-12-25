//! Variable DC offsets, variable scalar quantisation and precinct lengths in
//! synthetic codestreams, against values worked by hand or by the plain
//! arithmetic of each test from the samples that were coded.

use alloc::vec;
use alloc::vec::Vec;

use super::parse_part2_signalling;
use super::point_transform::tests::{
    NEGATIVE, decode, decode_request, open, refused, rejected, row,
};
use super::quantiser::{Quantiser, Quantisers};
use crate::general_part1::GeneralPart1Control;
use crate::general_part1_fixture::{
    SyntheticComponent, SyntheticPacketLengths, SyntheticQuantisation, SyntheticRoi, SyntheticSpec,
    SyntheticTileOverride, encode, synthetic_component,
};
use crate::part2_fixture::*;
use crate::{CodestreamError, GeneralPart1Request, ProgressionOrder, ReferenceGridRect};

/// num_nz of an adjustment of `parts` 32nds of a step.
const fn nz(parts: i16) -> i16 {
    parts * 1024
}

pub(super) fn component(
    bits_per_sample: u8,
    signed: bool,
    samples: Vec<i64>,
) -> SyntheticComponent {
    SyntheticComponent {
        bits_per_sample,
        signed,
        samples,
    }
}

/// `coded` samples, whose level shift is `shift`, with `offset` in its place.
fn moved(coded: &[i64], shift: i64, offset: i64, range: (i64, i64)) -> Vec<i64> {
    coded
        .iter()
        .map(|sample| (sample - shift + offset).clamp(range.0, range.1))
        .collect()
}

/// Equation B-1 on 8-bit components, whose level shift is 128 when they are
/// unsigned and which have none when they are signed.
#[test]
fn an_offset_replaces_the_level_shift() {
    let unsigned = row(8, false, &[0, 1, 128, 255]);
    let signed = row(8, true, &[-128, -1, 0, 127]);
    for (offsets, input, expected) in [
        (Offsets::I16(&[0]), &unsigned, [0, 0, 0, 127]),
        (Offsets::I16(&[100]), &unsigned, [0, 0, 100, 227]),
        (Offsets::I16(&[-20]), &unsigned, [0, 0, 0, 107]),
        (Offsets::U8(&[200]), &unsigned, [72, 73, 200, 255]),
        (Offsets::I16(&[5]), &signed, [-123, 4, 5, 127]),
        (Offsets::U8(&[255]), &signed, [127, 127, 127, 127]),
        (Offsets::F32(&[-1.0e30]), &unsigned, [0; 4]),
        (Offsets::F64(&[1.0e300]), &signed, [127; 4]),
        (Offsets::F64(&[-1.0e300]), &signed, [-128; 4]),
    ] {
        let input = with_dc_offsets(input, &[dco(offsets)], &[]);
        assert_eq!(decode(&input), [expected], "{offsets:?}");
    }
}

/// Sums round to the nearest integer, ties to even: with 0.5, the samples
/// -1, 0, 1, 2 and 3 become -0.5, 0.5, 1.5, 2.5 and 3.5.
#[test]
fn sums_round_ties_to_even() {
    let input = row(8, true, &[-1, 0, 1, 2, 3]);
    for (offset, expected) in [
        (0.5, [0, 0, 2, 2, 4]),
        (0.499, [-1, 0, 1, 2, 3]),
        (0.501, [0, 1, 2, 3, 4]),
        (-1.5, [-2, -2, 0, 0, 2]),
        (-7.25, [-8, -7, -6, -5, -4]),
    ] {
        let input = with_dc_offsets(&input, &[dco(Offsets::F64(&[offset]))], &[]);
        assert_eq!(decode(&input), [expected], "{offset}");
    }
}

/// An offset that equals the level shift gives what a decode without Part 2
/// gives, with either wavelet, at every depth and on any number of threads.
#[test]
fn an_offset_of_the_level_shift_changes_nothing() {
    for (bits, irreversible, transform, style, levels) in [
        (8, false, true, 0, 3),
        (8, true, true, 0, 3),
        (8, false, false, 0, 0),
        (12, true, false, 0x40, 2),
        (16, false, false, 0x40, 0),
        (20, true, false, 0, 1),
        (24, false, false, 0, 2),
    ] {
        let mut spec = SyntheticSpec::new(70, 50);
        spec.decomposition_levels = levels;
        spec.tile_size = Some((40, 50));
        spec.irreversible = irreversible;
        spec.component_transform = transform;
        spec.code_block_style = style;
        let components = (0..3)
            .map(|index| synthetic_component(bits, false, 70, 50, 3 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let expected = decode(&input);
        let shift = f64::from(1_u32 << (bits - 1));
        let input = with_dc_offsets(&input, &[dco(Offsets::F64(&[shift; 3]))], &[]);
        for threads in [1, 3] {
            assert_eq!(
                decode_request(&input, GeneralPart1Request::default(), threads).unwrap(),
                expected,
                "{bits} {irreversible} {threads}"
            );
        }
    }
}

/// The offset follows the inverse component transform, and a DCO segment of
/// a tile replaces the one of the main header.
#[test]
fn offsets_apply_to_the_components_of_their_tile() {
    let mut spec = SyntheticSpec::new(16, 8);
    spec.tile_size = Some((8, 8));
    spec.component_transform = true;
    let components = (0..3)
        .map(|index| synthetic_component(8, false, 16, 8, 40 + index))
        .collect::<Vec<_>>();
    let input = encode(&spec, &components);
    let main = [100_i16, 128, 150];
    let tile = [7_u8, 0, 255];
    let input = with_dc_offsets(
        &input,
        &[dco(Offsets::I16(&main))],
        &[(1, vec![dco(Offsets::U8(&tile))])],
    );
    let decoded = decode(&input);
    for index in 0..3 {
        let sample = |at: usize| {
            let offset = if at % 16 < 8 {
                i64::from(main[index])
            } else {
                i64::from(tile[index])
            };
            moved(&components[index].samples[at..=at], 128, offset, (0, 255))[0]
        };
        assert_eq!(decoded[index], (0..128).map(sample).collect::<Vec<_>>());
    }

    // Only the tile has offsets.
    let input = with_dc_offsets(
        &encode(&spec, &components),
        &[],
        &[(1, vec![dco(Offsets::U8(&[128; 3]))])],
    );
    assert_eq!(decode(&input)[1], components[1].samples);
}

/// A point transform (Annex K) takes the samples that the offset gives.
#[test]
fn point_transforms_follow_offsets() {
    let input = with_dc_offsets(
        &row(8, false, &[0, 118, 128, 255]),
        &[dco(Offsets::I16(&[10]))],
        &[],
    );
    let input = with_point_transforms(&input, &[nlt(None, (8, false), NEGATIVE)], &[]);
    // With the offset 0, 0, 10 and 137.
    assert_eq!(decode(&input), [[255, 255, 245, 118]]);
}

#[test]
fn offsets_that_are_not_finite_are_rejected() {
    let input = row(8, false, &[0, 1, 2, 3]);
    for offset in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for segment in [
            dco(Offsets::F64(&[offset])),
            dco(Offsets::F32(&[offset as f32])),
        ] {
            for bytes in [
                with_dc_offsets(&input, core::slice::from_ref(&segment), &[]),
                with_dc_offsets(&input, &[], &[(0, vec![segment.clone()])]),
            ] {
                assert!(rejected(&bytes).contains("finite"));
            }
        }
    }
}

/// Equation C-3 by hand. A quantiser of step 1.103 / 4 gives the samples 0,
/// 1, -1, 2 and 3 about the level shift the indices 0, 3, -3, 7 and 10. The
/// QCD then states a step of 8, so with r of one half the index 3 becomes
/// (3 + 0.5 - nz) 8 = 28 - 8 nz.
#[test]
fn a_deadzone_adjustment_moves_magnitudes_by_its_part_of_a_step() {
    let mut spec = SyntheticSpec::new(5, 1);
    spec.decomposition_levels = 0;
    spec.irreversible = true;
    let input = encode(&spec, &[component(8, false, vec![128, 129, 127, 130, 131])]);
    for (adjustment, expected) in [
        (0, [128, 156, 100, 188, 212]),
        (nz(8), [128, 154, 102, 186, 210]),
        (nz(16), [128, 152, 104, 184, 208]),
        (nz(-16), [128, 160, 96, 192, 216]),
        (i16::MIN, [128, 164, 92, 196, 220]),
        // 32767 parts of 2^15 are 7.9998 of the step.
        (i16::MAX, [128, 148, 108, 180, 204]),
    ] {
        // Guard bits 7, exponent 5 and mantissa 0: a step of 2^(8 - 5).
        for style in 3..=5 {
            let payload = join(
                &join(&[0xe0 | style], &adjustment.to_be_bytes()),
                &[0x28, 0],
            );
            let input = with_quantisation(&input, &payload);
            assert_eq!(decode(&input), [expected], "{style} {adjustment}");
        }
    }
}

/// The QCD of `input` with steps 32 times as large, and with `deadzones`
/// beside them.
fn coarse(input: &[u8], deadzones: &[i16]) -> Vec<u8> {
    let at = input
        .windows(2)
        .position(|pair| pair == [0xff, 0x5c])
        .unwrap();
    assert_eq!(input[at + 4], 0x42, "two guard bits and expounded steps");
    let mut payload = vec![0xe5];
    for (index, deadzone) in deadzones.iter().enumerate() {
        let step = [
            input[at + 5 + 2 * index] - (5 << 3),
            input[at + 6 + 2 * index],
        ];
        payload.extend(deadzone.to_be_bytes());
        payload.extend(step);
    }
    payload
}

/// Patterns that the 9-7 transform keeps in one or a few sub-bands change
/// with the adjustments of those alone, which come in the order of QCD: LL,
/// then HL, LH and HH of each resolution.
#[test]
fn each_sub_band_takes_its_own_adjustment() {
    let mut spec = SyntheticSpec::new(32, 32);
    spec.irreversible = true;
    let sign = |odd: usize| if odd.is_multiple_of(2) { 2 } else { -2 };
    type Pattern = fn(usize, usize) -> usize;
    let patterns: [(Pattern, &[usize], &[usize]); 7] = [
        (|_, _| 0, &[0], &[1, 2, 3, 4, 5, 6]),
        (|x, _| x, &[4], &[0, 1, 2, 3, 5, 6]),
        (|_, y| y, &[5], &[0, 1, 2, 3, 4, 6]),
        (|x, y| x + y, &[6], &[0, 1, 2, 3, 4, 5]),
        // A period of four samples reaches both resolutions.
        (|x, _| x / 2, &[1, 4], &[2, 3, 5, 6]),
        (|_, y| y / 2, &[2, 5], &[1, 3, 4, 6]),
        (|x, y| x / 2 + y / 2, &[3], &[]),
    ];
    for (pattern, moving, still) in patterns {
        let samples = (0..32 * 32)
            .map(|at| 128 + sign(pattern(at % 32, at / 32)))
            .collect();
        let input = encode(&spec, &[component(8, false, samples)]);
        let decoded = |changed: Option<usize>| {
            let mut deadzones = [0; 7];
            if let Some(index) = changed {
                deadzones[index] = nz(-30);
            }
            decode(&with_quantisation(&input, &coarse(&input, &deadzones)))
        };
        let plain = decoded(None);
        for index in moving {
            assert_ne!(decoded(Some(*index)), plain, "{moving:?} {index}");
        }
        for index in still {
            assert_eq!(decoded(Some(*index)), plain, "{moving:?} {index}");
        }
    }
}

/// Check that a component coded without decomposition decodes to the
/// reconstruction (C-3) of what the quantiser (C-4) made of each sample,
/// where `deadzone` gives num_nz at a sample index.
#[track_caller]
fn assert_dequantised(
    component: &SyntheticComponent,
    decoded: &[i64],
    deadzone: impl Fn(usize) -> i16,
) {
    // The fixture gives the only sub-band this step at every depth.
    let step = 0.25 * (1.0 + 211.0 / 2048.0);
    let shift = if component.signed {
        0
    } else {
        1 << (component.bits_per_sample - 1)
    };
    let largest = (1_i64 << component.bits_per_sample) - 1 - (1 << (component.bits_per_sample - 1));
    assert_eq!(decoded.len(), component.samples.len());
    for (at, (sample, decoded)) in component.samples.iter().zip(decoded).enumerate() {
        let coefficient = (sample - shift) as f64;
        let nz = f64::from(deadzone(at)) / 32_768.0;
        let index = (coefficient.abs() / step + nz).floor();
        let magnitude = if index <= 0.0 {
            0.0
        } else {
            (index + 0.5 - nz) * step
        };
        let value = magnitude.copysign(coefficient);
        let limits = (-(largest + 1) as f64, largest as f64);
        let error = (*decoded - shift) as f64 - value.clamp(limits.0, limits.1);
        assert!(error.abs() <= 0.505, "{at}: {sample} gave {decoded}, {nz}");
    }
}

/// Every style, both block coders, Maxshift and layers, for components
/// that decode through 32-bit and 64-bit floating point.
#[test]
fn dequantisation_follows_the_adjusted_quantiser() {
    for (bits, signed) in [(8, false), (12, true), (20, false)] {
        for deadzone in [nz(30), nz(11), nz(-9), i16::MIN] {
            for (quantisation, coding) in [
                (SyntheticQuantisation::Derived, 0),
                (SyntheticQuantisation::Expounded, 1),
                (SyntheticQuantisation::Expounded, 2),
                (SyntheticQuantisation::Expounded, 3),
            ] {
                let mut spec = SyntheticSpec::new(40, 30);
                spec.decomposition_levels = 0;
                spec.irreversible = true;
                spec.quantisation = quantisation;
                spec.deadzones = vec![deadzone];
                match coding {
                    1 => spec.code_block_style = 0x40,
                    2 => spec.layers = 4,
                    3 if bits == 8 => spec.rois.push(SyntheticRoi {
                        tile: None,
                        component: 0,
                        shift: 12,
                    }),
                    _ => {}
                }
                let source = synthetic_component(bits, signed, 40, 30, 77);
                let input = encode(&spec, core::slice::from_ref(&source));
                if quantisation == SyntheticQuantisation::Expounded {
                    assert_dequantised(&source, &decode(&input)[0], |_| deadzone);
                } else {
                    let decoded = decode(&input);
                    for (sample, decoded) in source.samples.iter().zip(&decoded[0]) {
                        assert!((sample - decoded).abs() <= 1, "{sample} {decoded}");
                    }
                }
            }
        }
    }
}

/// Two raised to this power is the step that [`indexed`] signals for
/// coefficients of 16 bits.
const INDEXED_STEP_BITS: u8 = 5;

/// A codestream of one signed 16-bit component without decomposition, whose
/// quantiser indices are `indices` and whose step is 32: a 5-3 codestream of
/// `spec` that names the 9-7 transform and the quantiser of `style` instead.
/// The largest index has ten bits. The adjustment that a style of Annex C
/// needs is `deadzone`. `spare` bit-planes come below those of the indices.
pub(super) fn indexed(
    spec: &SyntheticSpec,
    indices: &[i64],
    (style, deadzone): (u8, i16),
    spare: u8,
) -> Vec<u8> {
    let mut spec = spec.clone();
    spec.decomposition_levels = 0;
    let mut input = encode(&spec, &[component(16, true, indices.to_vec())]);
    let find = |input: &[u8], marker| {
        input
            .windows(2)
            .position(|pair| pair == [0xff, marker])
            .unwrap()
    };
    let cod = find(&input, 0x52);
    assert_eq!(input[cod + 13], 1, "the 5-3 transform");
    input[cod + 13] = 0;
    if spec.code_block_style & 0x40 != 0 {
        // Ccap^15 bit 5 announces the transform.
        let cap = find(&input, 0x50);
        input[cap + 9] |= 1 << 5;
    }
    let qcd = find(&input, 0x5c);
    let bitplanes = (input[qcd + 4] >> 5) + (input[qcd + 5] >> 3) - 1;
    assert_eq!(bitplanes, 10);
    let exponent = 16 - INDEXED_STEP_BITS;
    let guard_bits = bitplanes + spare + 1 - exponent;
    let mut payload = vec![guard_bits << 5 | style];
    if (3..=5).contains(&style) {
        payload.extend(deadzone.to_be_bytes());
    }
    payload.extend([exponent << 3, 0]);
    let mut output = with_quantisation(&input, &payload);
    if style < 3 {
        output[6..8].copy_from_slice(&input[6..8]);
    }
    output
}

/// Indices of either sign below 1024, most of them small, in a fixed order.
pub(super) fn indices(count: usize) -> Vec<i64> {
    let mut seed = 0x2545_f491_u32;
    let mut indices = (0..count)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let magnitude = i64::from(seed >> 22) >> (seed >> 8 & 15);
            if seed & 1 << 20 == 0 {
                magnitude
            } else {
                -magnitude
            }
        })
        .collect::<Vec<_>>();
    indices[count / 2] = -1000;
    indices
}

/// A limit on the quality layers leaves the adjustment of each magnitude that
/// is not zero as it is. A quarter of the step is 8.
#[test]
fn adjustments_apply_under_a_layer_limit() {
    let mut spec = SyntheticSpec::new(21, 14);
    spec.layers = 9;
    let indices = indices(21 * 14);
    let plain = indexed(&spec, &indices, (2, 0), 0);
    for (deadzone, moved) in [(nz(8), 8), (nz(-8), -8), (i16::MIN, -32)] {
        let input = indexed(&spec, &indices, (4, deadzone), 0);
        let mut zeros = Vec::new();
        for limit in 1..=9 {
            let request = GeneralPart1Request {
                max_layers: Some(limit),
                ..GeneralPart1Request::default()
            };
            let expected = decode_request(&plain, request, 1).unwrap().remove(0);
            zeros.push(expected.iter().filter(|sample| **sample == 0).count());
            let expected = expected
                .iter()
                .map(|sample| sample - sample.signum() * moved)
                .collect::<Vec<_>>();
            let decoded = decode_request(&input, request, 1).unwrap();
            assert_eq!(decoded, [expected], "{deadzone} {limit}");
        }
        assert!(zeros[0] > zeros[4] && zeros[4] > zeros[8], "{zeros:?}");
    }
}

/// A QCC of the tile, its QCD, a QCC and the QCD of the main header, in that
/// order, give the adjustment with the step, and so does a segment of a
/// Part 1 style.
#[test]
fn the_segment_of_the_step_gives_the_adjustment() {
    let coding = |deadzones: &[i16]| {
        let mut spec = SyntheticSpec::new(32, 16);
        spec.tile_size = Some((16, 16));
        spec.decomposition_levels = 0;
        spec.irreversible = true;
        spec.deadzones = deadzones.to_vec();
        spec
    };
    let mut spec = coding(&[nz(24)]);
    spec.component_coding = vec![(1, coding(&[nz(-24)])), (2, coding(&[]))];
    let mut tile = SyntheticTileOverride::new(1, coding(&[nz(-32)]));
    tile.qcd = true;
    tile.component_coding = vec![(2, coding(&[nz(12)]))];
    spec.tile_overrides.push(tile);
    let components = (0..3)
        .map(|index| synthetic_component(8, false, 32, 16, 50 + index))
        .collect::<Vec<_>>();
    let input = encode(&spec, &components);
    let expected = [[nz(24), nz(-32)], [nz(-24), nz(-32)], [0, nz(12)]];

    let signalling = parse_part2_signalling(&input).unwrap().unwrap();
    let quantisers = Quantisers::resolve(&signalling).unwrap().unwrap();
    let decoded = decode(&input);
    for (component, tiles) in expected.iter().enumerate() {
        for (tile, deadzone) in tiles.iter().enumerate() {
            assert_eq!(
                quantisers.get(tile as u16, component as u16, 0),
                Quantiser::Scalar(*deadzone),
                "{component} {tile}"
            );
        }
        assert_dequantised(&components[component], &decoded[component], |at| {
            tiles[usize::from(at % 32 >= 16)]
        });
    }
}

/// Adjustments of zero leave the Part 1 quantiser.
#[test]
fn adjustments_of_zero_change_nothing() {
    let mut spec = SyntheticSpec::new(33, 21);
    spec.irreversible = true;
    let source = [synthetic_component(8, false, 33, 21, 9)];
    let expected = decode(&encode(&spec, &source));
    spec.deadzones = vec![0; 7];
    let input = encode(&spec, &source);
    let signalling = parse_part2_signalling(&input).unwrap().unwrap();
    assert_eq!(Quantisers::resolve(&signalling).unwrap(), None);
    assert_eq!(decode(&input), expected);
}

/// A tiled image with adjustments, offsets and several decompositions.
fn combined(ht: bool) -> (Vec<u8>, Vec<SyntheticComponent>) {
    let mut spec = SyntheticSpec::new(90, 70);
    spec.tile_size = Some((64, 70));
    spec.irreversible = true;
    spec.decomposition_levels = 3;
    spec.component_transform = true;
    spec.deadzones = (0..10).map(|index| nz(6 * index - 30)).collect();
    if ht {
        spec.code_block_style = 0x40;
    }
    let components = (0..3)
        .map(|index| synthetic_component(8, false, 90, 70, 20 + index))
        .collect::<Vec<_>>();
    let input = encode(&spec, &components);
    let main = [dco(Offsets::F32(&[128.25, 120.0, 127.75]))];
    (with_dc_offsets(&input, &main, &[]), components)
}

/// A request for part of an image returns the samples of the whole decode,
/// and the decode is close to the samples that were coded.
#[test]
fn requests_return_the_samples_of_a_whole_decode() {
    for ht in [false, true] {
        let (input, components) = combined(ht);
        let whole = decode(&input);
        for ((coded, decoded), move_by) in components.iter().zip(&whole).zip([0, -8, 0]) {
            for (sample, decoded) in coded.samples.iter().zip(decoded) {
                let sample = (sample + move_by).clamp(0, 255);
                assert!((sample - decoded).abs() <= 2, "{sample} {decoded}");
            }
        }
        for threads in [1, 4] {
            let request = GeneralPart1Request {
                components: Some(&[2, 1]),
                region: Some(ReferenceGridRect::new(50, 11, 80, 51).unwrap()),
                ..GeneralPart1Request::default()
            };
            let part = decode_request(&input, request, threads).unwrap();
            for (index, part) in [2, 1].into_iter().zip(&part) {
                let expected = (11..51)
                    .flat_map(|y| whole[index][y * 90 + 50..y * 90 + 80].to_vec())
                    .collect::<Vec<_>>();
                assert_eq!(*part, expected);
            }
        }
        let source = open(&input).unwrap();
        let refused = source.decode(
            GeneralPart1Request {
                components: Some(&[0]),
                before_component_transform: true,
                ..GeneralPart1Request::default()
            },
            GeneralPart1Control::default(),
        );
        assert!(
            alloc::format!("{:?}", refused.err()).contains("before a Part 2 DC offset"),
            "{ht}"
        );
    }
}

/// At a reduced resolution the low sub-bands keep their adjustments. The
/// image is constant, so each resolution holds the same value: 131 is 3 above
/// the level shift.
#[test]
fn reduced_resolutions_keep_their_adjustments() {
    let mut spec = SyntheticSpec::new(32, 32);
    spec.irreversible = true;
    let input = encode(&spec, &[component(8, false, vec![131; 32 * 32])]);
    let decoded = |deadzone, discard_levels| {
        let mut deadzones = [0; 7];
        deadzones[0] = deadzone;
        let input = with_quantisation(&input, &coarse(&input, &deadzones));
        let request = GeneralPart1Request {
            discard_levels,
            ..GeneralPart1Request::default()
        };
        decode_request(&input, request, 1).unwrap().remove(0)
    };
    // The step of 0.2758 gives index 10, and 32 times that step (8.824)
    // then gives 92.65 with no adjustment and 101.5 with one of -1.
    for (deadzone, expected) in [(0, 221), (i16::MIN, 229)] {
        for discard_levels in 0..=2 {
            let samples = decoded(deadzone, discard_levels);
            assert_eq!(samples.len(), 1024 >> (2 * discard_levels));
            assert!(
                samples.iter().all(|sample| (sample - expected).abs() <= 1),
                "{deadzone} {discard_levels} {:?}",
                &samples[..4]
            );
        }
    }
}

/// Component transforms of Annex J and point transforms of Annex K take
/// components that Annex C dequantises.
#[test]
fn other_transforms_follow_adjusted_dequantisation() {
    let mut spec = SyntheticSpec::new(32, 20);
    spec.irreversible = true;
    spec.deadzones = vec![nz(-20)];
    let source = [synthetic_component(8, true, 32, 20, 5)];
    let input = encode(&spec, &source);
    let plain = decode(&input).remove(0);

    // Image component 0 is minus codestream component 0.
    let main = [
        (CBD, cbd(&[(8, true)])),
        (MCT, mct(DECORRELATION, 1, Elements::F32(&[-1.0]))),
        (MCC, mcc(1, &[Collection::irreversible(&[0], &[0], 1, 0)])),
        (MCO, mco(&[1])),
    ];
    let negated = plain.iter().map(|sample| (-sample).min(127)).collect();
    let transformed = decode(&with_component_transforms(&input, &main, &[]));
    assert_eq!(transformed, [negated] as [Vec<i64>; 1]);

    let table = nlt(None, (8, false), NEGATIVE);
    let transformed = decode(&with_point_transforms(&input, &[table], &[]));
    let expected: Vec<i64> = plain.iter().map(|sample| 127 - sample).collect();
    assert_eq!(transformed, [expected]);
}

/// The reversible transform has no step for an adjustment to move.
#[test]
fn the_reversible_transform_refuses_adjustments() {
    let input = row(8, false, &[1, 2, 3, 4]);
    for payload in [
        &[0x43, 0, 0, 0x48, 0][..],
        &[0x44, 0, 0, 0x48, 0, 0x48, 0, 0x48, 0, 0x48, 0],
    ] {
        let input = with_quantisation(&input, payload);
        assert!(open(&input).is_err());
    }
}

fn with_lengths() -> (Vec<u8>, SyntheticSpec, Vec<SyntheticComponent>) {
    let mut spec = SyntheticSpec::new(60, 40);
    spec.tile_size = Some((32, 40));
    spec.precincts = Some(vec![(4, 4); 3]);
    spec.progression = ProgressionOrder::Rpcl;
    spec.layers = 2;
    spec.sop = true;
    spec.eph = true;
    spec.packet_lengths = SyntheticPacketLengths::Plt;
    let components = (0..2)
        .map(|index| synthetic_component(8, false, 60, 40, 30 + index))
        .collect::<Vec<_>>();
    (encode(&spec, &components), spec, components)
}

/// Precinct lengths change no sample, whatever part of the image is decoded.
#[test]
fn precinct_lengths_change_no_sample() {
    let (input, _, components) = with_lengths();
    for wide in [false, true] {
        let input = with_precinct_lengths(&input, 2, wide);
        let decoded = decode(&input);
        for (component, decoded) in components.iter().zip(&decoded) {
            assert_eq!(component.samples, *decoded);
        }
        let request = GeneralPart1Request {
            region: Some(ReferenceGridRect::new(34, 20, 37, 21).unwrap()),
            ..GeneralPart1Request::default()
        };
        let part = decode_request(&input, request, 1).unwrap();
        assert_eq!(part[0], components[0].samples[20 * 60 + 34..][..3]);
    }
}

/// The lengths of a tile's precincts add up to its packet data.
#[test]
fn precinct_lengths_that_do_not_add_up_are_rejected() {
    let (input, ..) = with_lengths();
    let input = with_precinct_lengths(&input, 2, true);
    let segments = input
        .windows(8)
        .enumerate()
        .filter(|(_, bytes)| bytes[..2] == [0xff, 0x95] && bytes[4..] == [0x80, 0, 0, 1])
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    assert_eq!(segments.len(), 2);
    for at in segments {
        for change in [1, 0xff] {
            let mut input = input.clone();
            input[at + 11] = input[at + 11].wrapping_add(change);
            assert!(rejected(&input).contains("add up"));
        }
        let mut input = input.clone();
        input[at + 8..at + 12].fill(0xff);
        assert!(rejected(&input).contains("add up"));
    }
}

/// No change of a header byte makes a decode panic.
#[test]
fn mutated_headers_do_not_panic() {
    let mut spec = SyntheticSpec::new(8, 8);
    spec.decomposition_levels = 1;
    spec.irreversible = true;
    spec.deadzones = vec![nz(9), nz(-9), nz(30), i16::MIN];
    spec.progression = ProgressionOrder::Rpcl;
    spec.packet_lengths = SyntheticPacketLengths::Plt;
    let input = encode(&spec, &[synthetic_component(8, false, 8, 8, 1)]);
    let input = with_precinct_lengths(&input, 1, false);
    let input = with_dc_offsets(&input, &[dco(Offsets::F32(&[-3.5]))], &[]);
    assert_eq!(decode(&input).len(), 1);
    let start = input
        .windows(2)
        .position(|pair| pair == [0xff, 0x93])
        .unwrap();
    let mut decoded = 0;
    for at in 2..start {
        for value in [0, 1, 0x20, 0x7f, 0x80, 0xff, input[at] ^ 1, input[at] ^ 4] {
            let mut input = input.clone();
            input[at] = value;
            decoded += usize::from(decode_request_or_error(&input).is_ok());
        }
    }
    assert!(decoded > 100, "{decoded}");
}

fn decode_request_or_error(input: &[u8]) -> crate::Result<Vec<Vec<i64>>> {
    decode_request(input, GeneralPart1Request::default(), 1)
}

/// The extensions that stay outside are refused beside those that decode.
#[test]
fn another_extension_is_refused_by_name() {
    let (input, _) = combined(false);
    // A rectangle: its corner, width and height.
    let mut region = vec![0, 1, 3];
    region.extend([0, 0, 2, 2].map(u32::to_be_bytes).concat());
    let mut input = with_dc_offsets(&input, &[(RGN, region)], &[]);
    input[6] |= 0x04;
    assert!(refused(&input).1.contains("shaped region of interest"));
}

/// One tile of `count` components of 4096 by 4096 samples, in code-blocks of
/// 4 by 4 and without a coded sample. Every quantiser step has a deadzone
/// adjustment, and the DC offset of component i is i.
fn empty_components(count: u16) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(4, 4);
    spec.decomposition_levels = 0;
    spec.irreversible = true;
    let samples = component(8, false, vec![128; 16]);
    let mut bytes = encode(&spec, &vec![samples; usize::from(count)]);
    let marker = |bytes: &[u8], code: u8| {
        bytes
            .windows(2)
            .position(|pair| pair == [0xff, code])
            .unwrap()
    };
    let siz = marker(&bytes, 0x51);
    for at in [6, 10, 22, 26] {
        bytes[siz + at..siz + at + 4].copy_from_slice(&4096_u32.to_be_bytes());
    }
    let cod = marker(&bytes, 0x52);
    bytes[cod + 10..cod + 12].fill(0);
    // One empty packet for each component.
    let sot = marker(&bytes, 0x90);
    bytes[sot + 6..sot + 10].copy_from_slice(&(14 + u32::from(count)).to_be_bytes());
    bytes.truncate(marker(&bytes, 0x93) + 2);
    bytes.extend(vec![0; usize::from(count)]);
    bytes.extend([0xff, 0xd9]);
    let offsets = (0..count).map(|index| index as i16).collect::<Vec<_>>();
    let bytes = with_dc_offsets(&bytes, &[dco(Offsets::I16(&offsets))], &[]);
    let payload = coarse(&bytes, &[nz(8)]);
    with_quantisation(&bytes, &payload)
}

/// The bound on a tile's packet state covers these extensions too: a tile
/// below it decodes with them, and one above it is refused by name, whichever
/// component is requested.
#[test]
fn the_bound_on_packet_state_covers_extended_tiles() {
    let request = GeneralPart1Request {
        region: Some(ReferenceGridRect::new(4000, 4000, 4008, 4002).unwrap()),
        components: Some(&[1]),
        ..GeneralPart1Request::default()
    };
    for threads in [1, 2] {
        let decode = |count| decode_request(&empty_components(count), request, threads);
        assert_eq!(decode(2).unwrap(), [vec![1; 16]]);
        let refusal = decode(64).unwrap_err();
        assert!(
            matches!(
                refusal,
                CodestreamError::Unsupported { message, .. }
                    if message == "a tile's packet state is bounded to 2 GiB"
            ),
            "{refusal:?}"
        );
    }
}
