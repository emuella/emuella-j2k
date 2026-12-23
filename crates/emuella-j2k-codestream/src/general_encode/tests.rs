//! Admission, header and packet-order tests of the general encoder. Round
//! trips through the public decoder are in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;

use super::*;

fn grey(samples: &[u8], stride: usize) -> GeneralEncodeComponent<'_> {
    GeneralEncodeComponent::new(8, false, samples, stride)
}

fn refusal(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
) -> (&'static str, Option<u16>) {
    match encode(image, options) {
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            ..
        }) => (parameter, component),
        other => panic!("expected an invalid parameter, got {other:?}"),
    }
}

#[test]
fn options_outside_part_1_are_refused() {
    let samples = [0; 4];
    let components = [grey(&samples, 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    let options = GeneralEncodeOptions::default();
    assert_eq!(
        refusal(&image, &options.with_decomposition_levels(33)),
        ("decomposition_levels", None)
    );
    for (width, height) in [(1, 6), (6, 1), (11, 2), (2, 11), (6, 7), (255, 255), (0, 0)] {
        assert_eq!(
            refusal(&image, &options.with_code_block_exponents(width, height)),
            ("code_block_exponents", None),
            "{width} {height}"
        );
    }
}

#[test]
fn images_outside_part_1_are_refused() {
    let samples = [0; 4];
    let component = grey(&samples, 2);
    let options = GeneralEncodeOptions::default();
    let one = [component];
    for (width, height) in [(0, 2), (2, 0)] {
        assert_eq!(
            refusal(&GeneralEncodeImage::new(width, height, &one), &options),
            ("image size", None)
        );
    }
    assert_eq!(
        refusal(&GeneralEncodeImage::new(2, 2, &[]), &options),
        ("component count", None)
    );
    let many = vec![component; MAX_COMPONENTS + 1];
    assert_eq!(
        refusal(&GeneralEncodeImage::new(2, 2, &many), &options),
        ("component count", None)
    );
}

#[test]
fn components_that_contradict_their_plane_are_refused() {
    let samples = [0; 16];
    let options = GeneralEncodeOptions::default();
    let good = grey(&samples, 4);
    let refused = |component| refusal(&GeneralEncodeImage::new(4, 4, &[good, component]), &options);
    for bits in [0, 28, 38, 255] {
        assert_eq!(
            refused(GeneralEncodeComponent::new(bits, false, &samples, 16)),
            ("bits_per_sample", Some(1))
        );
    }
    for (x, y) in [(0, 1), (1, 0)] {
        assert_eq!(refused(good.with_separation(x, y)), ("separation", Some(1)));
    }
    assert_eq!(refused(grey(&samples, 3)), ("stride_bytes", Some(1)));
    assert_eq!(refused(grey(&samples, 0)), ("stride_bytes", Some(1)));
    assert_eq!(refused(grey(&samples[..15], 4)), ("samples", Some(1)));
    assert_eq!(refused(grey(&samples, 5)), ("samples", Some(1)));
    // Nine bits take two bytes a sample.
    assert_eq!(
        refused(GeneralEncodeComponent::new(9, false, &samples, 7)),
        ("stride_bytes", Some(1))
    );
    assert!(encode(&GeneralEncodeImage::new(4, 4, &[good, good]), &options).is_ok());
}

/// The largest grid with far too few samples behind it is refused from its
/// description alone.
#[test]
fn a_plane_shorter_than_its_grid_is_refused_before_any_work() {
    let samples = [0; 8];
    let options = GeneralEncodeOptions::default();
    let component = GeneralEncodeComponent::new(8, false, &samples, u32::MAX as usize);
    assert_eq!(
        refusal(
            &GeneralEncodeImage::new(u32::MAX, u32::MAX, &[component]),
            &options
        ),
        ("samples", Some(0))
    );
    let overflowing = GeneralEncodeComponent::new(8, false, &samples, usize::MAX);
    assert_eq!(
        encode(&GeneralEncodeImage::new(2, 3, &[overflowing]), &options),
        Err(GeneralEncodeError::SizeOverflow)
    );
}

#[test]
fn the_component_transform_needs_three_like_components() {
    let samples = [0; 32];
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let base = grey(&samples, 4);
    let refused = |components: &[_]| refusal(&GeneralEncodeImage::new(4, 4, components), &options);
    let expected = ("component_transform", None);
    assert_eq!(refused(&[base, base]), expected);
    assert_eq!(refused(&[base, base, base.with_separation(2, 1)]), expected);
    assert_eq!(refused(&[base, base.with_separation(1, 2), base]), expected);
    let deeper = GeneralEncodeComponent::new(9, false, &samples, 8);
    assert_eq!(refused(&[base, base, deeper]), expected);
    // A fourth component is free.
    let image = [base, base, base, deeper.with_separation(2, 2)];
    assert!(encode(&GeneralEncodeImage::new(4, 4, &image), &options).is_ok());
}

#[test]
fn position_progressions_across_resolutions_need_power_of_two_sampling() {
    let samples = [0; 16];
    let components = [grey(&samples, 4), grey(&samples, 4).with_separation(1, 3)];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let options = GeneralEncodeOptions::default();
    for progression in [ProgressionOrder::Rpcl, ProgressionOrder::Pcrl] {
        assert_eq!(
            refusal(&image, &options.with_progression(progression)),
            ("separation", Some(1))
        );
    }
    for progression in [
        ProgressionOrder::Lrcp,
        ProgressionOrder::Rlcp,
        ProgressionOrder::Cprl,
    ] {
        assert!(encode(&image, &options.with_progression(progression)).is_ok());
    }
}

#[test]
fn samples_outside_their_precision_are_refused_where_they_are() {
    let options = GeneralEncodeOptions::default();
    let attempt = |bits, signed, value: i32, bytes: usize| {
        let mut samples = vec![0_u8; 6 * bytes];
        samples[4 * bytes..5 * bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
        encode(
            &GeneralEncodeImage::new(
                3,
                2,
                &[GeneralEncodeComponent::new(
                    bits,
                    signed,
                    &samples,
                    3 * bytes,
                )],
            ),
            &options,
        )
    };
    let refused = Err(GeneralEncodeError::SampleOutOfRange {
        component: 0,
        x: 1,
        y: 1,
    });
    for (bits, bytes) in [(1, 1), (7, 1), (12, 2), (17, 3), (23, 3), (25, 4), (27, 4)] {
        assert!(attempt(bits, false, (1 << bits) - 1, bytes).is_ok());
        assert_eq!(attempt(bits, false, 1 << bits, bytes), refused);
        let half = 1 << (bits - 1);
        assert!(attempt(bits, true, half - 1, bytes).is_ok());
        assert!(attempt(bits, true, -half, bytes).is_ok());
        assert_eq!(attempt(bits, true, half, bytes), refused);
        assert_eq!(attempt(bits, true, -half - 1, bytes), refused);
    }
    // The top stored bit alone marks an unsigned four-byte sample too large.
    assert_eq!(attempt(27, false, i32::MIN, 4), refused);
}

/// 5793 by 5793 samples at zero levels are one band of more than 2^20 blocks
/// of 4 by 4, a 2^32 - 1 column strip is one of 2^22 blocks of 1024 by 4, and
/// 1024 strips of 2^30 columns have 2^15 precincts each at their full size.
#[test]
fn counted_resources_are_limited_before_coding() {
    let samples = vec![0; 5793 * 5793];
    let components = [grey(&samples, 5793)];
    let image = GeneralEncodeImage::new(5793, 5793, &components);
    let options = GeneralEncodeOptions::default().with_code_block_exponents(2, 2);
    assert_eq!(
        encode(&image, &options.with_decomposition_levels(0)),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "code-blocks in a sub-band",
            requested: 1449 * 1449,
            limit: MAX_SUBBAND_CODE_BLOCKS,
        })
    );
    // One level leaves 725 by 725 blocks in each band.
    let packets = plan_packets(&image, &options.with_decomposition_levels(1)).unwrap();
    assert_eq!(packets.len(), 2);

    let strip = [grey(&[], 0)];
    let image = GeneralEncodeImage::new(u32::MAX, 1, &strip);
    assert_eq!(
        plan_packets(
            &image,
            &options
                .with_code_block_exponents(10, 2)
                .with_decomposition_levels(0)
        ),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "code-blocks in a sub-band",
            requested: 1 << 22,
            limit: MAX_SUBBAND_CODE_BLOCKS,
        })
    );
    let strip = vec![grey(&[], 0); 1024];
    let image = GeneralEncodeImage::new(1 << 30, 1, &strip);
    assert!(matches!(
        plan_packets(
            &image,
            &options
                .with_code_block_exponents(10, 2)
                .with_decomposition_levels(5)
        ),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "packets",
            limit: MAX_PACKETS,
            ..
        })
    ));
}

/// Two guard bits wherever they fit, one at the top precision's difference
/// components, more than two only for coefficients that need them.
#[test]
fn guard_bits_cover_the_coefficients_within_thirty_planes() {
    let geometry = |levels| TileComponent {
        rect: Rect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        },
        levels,
        code_block: (6, 6),
    };
    // Zero levels: LL only, of exponent `bits`, so `bits + G - 1` planes.
    let single =
        |bits, largest: i32| choose_guard_bits(&geometry(0), bits, &[0, -largest], 2).unwrap();
    assert_eq!(single(8, 0), Some(2));
    assert_eq!(single(8, 511), Some(2));
    assert_eq!(single(8, 512), Some(3));
    assert_eq!(single(8, (1 << 14) - 1), Some(7));
    assert_eq!(single(8, 1 << 14), None);
    assert_eq!(single(28, (1 << 29) - 1), Some(2));
    assert_eq!(single(28, 1 << 29), Some(3));
    assert_eq!(single(28, 1 << 30), None);
    // One level: HH has exponent `bits + 2`, though this one is empty, and
    // the first coefficient is LL, the second HL.
    let split = |bits, plane: [i32; 2]| choose_guard_bits(&geometry(1), bits, &plane, 2).unwrap();
    assert_eq!(split(27, [0, 0]), Some(2));
    assert_eq!(split(28, [0, 0]), Some(1));
    assert_eq!(split(28, [(1 << 28) - 1, (1 << 29) - 1]), Some(1));
    assert_eq!(split(28, [1 << 28, 0]), None);
    assert_eq!(split(28, [0, -(1 << 29)]), None);
}

/// Main header of three unlike components, written out by hand from Annex A.
#[test]
fn main_header_fields_follow_annex_a() {
    let samples = [0; 64];
    let components = [
        grey(&samples, 5),
        GeneralEncodeComponent::new(12, true, &samples, 6).with_separation(2, 2),
        grey(&samples, 5),
    ];
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_code_block_exponents(10, 2)
        .with_progression(ProgressionOrder::Cprl);
    let codestream = encode(&GeneralEncodeImage::new(5, 3, &components), &options).unwrap();
    #[rustfmt::skip]
    let expected = [
        0xff, 0x4f,
        // SIZ: 38 bytes and three a component; Rsiz 0.
        0xff, 0x51, 0, 47, 0, 0,
        0, 0, 0, 5, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 5, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 3, 7, 1, 1, 0x8b, 2, 2, 7, 1, 1,
        // COD: CPRL, one layer, no component transform, one level, 1024 by
        // 4 code-blocks, 5-3.
        0xff, 0x52, 0, 12, 0, 4, 0, 1, 0, 1, 8, 0, 0, 1,
        // QCD: two guard bits; exponents 8, 9, 9 and 10.
        0xff, 0x5c, 0, 7, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // QCC of component 1 alone: 12, 13, 13 and 14.
        0xff, 0x5d, 0, 8, 1, 0x40, 12 << 3, 13 << 3, 13 << 3, 14 << 3,
        // SOT: ten bytes, tile 0.
        0xff, 0x90, 0, 10, 0, 0,
    ];
    assert_eq!(codestream[..expected.len()], expected);
    let tile_part = expected.len() - 6;
    let length = u32::from_be_bytes(
        codestream[expected.len()..expected.len() + 4]
            .try_into()
            .unwrap(),
    ) as usize;
    assert_eq!(codestream[expected.len() + 4..][..4], [0, 1, 0xff, 0x93]);
    assert_eq!(codestream[tile_part + length..], [0xff, 0xd9]);
}

/// From 257 components a QCC names its component in two bytes.
#[test]
fn component_indices_widen_at_257_components() {
    let samples = [0; 2];
    let qcc = |count: usize| {
        let mut components = vec![grey(&samples, 1); count - 1];
        components.push(GeneralEncodeComponent::new(9, false, &samples, 2));
        let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
        let codestream = encode(&GeneralEncodeImage::new(1, 1, &components), &options).unwrap();
        // SOC, SIZ, COD and QCD of one exponent.
        let start = 2 + 2 + 38 + 3 * count + 14 + 2 + 4;
        codestream[start..start + 10].to_vec()
    };
    assert_eq!(qcc(256)[..7], [0xff, 0x5d, 0, 5, 255, 0x40, 9 << 3]);
    assert_eq!(qcc(257)[..8], [0xff, 0x5d, 0, 6, 1, 0, 0x40, 9 << 3]);
}

/// Component, resolution and precinct column of each packet.
fn order(
    image: &GeneralEncodeImage<'_>,
    levels: u8,
    progression: ProgressionOrder,
) -> Vec<(u16, u8, u64)> {
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(levels)
        .with_progression(progression);
    plan_packets(image, &options)
        .unwrap()
        .iter()
        .map(|packet| (packet.component, packet.resolution, packet.precinct.0))
        .collect()
}

/// Two components of 65537 and 32769 columns at one level. Component 0 has
/// two precincts at resolution 0, at grid columns 0 and 65536, and three at
/// resolution 1, at 0, 32768 and 65536. Component 1, of separation 2, has
/// one at resolution 0 and two at resolution 1, at 0 and 65536. The orders
/// below are those loops of B.12.1 run by hand.
#[test]
fn progressions_interleave_precincts_by_grid_position() {
    let components = [grey(&[], 0), grey(&[], 0).with_separation(2, 1)];
    let image = GeneralEncodeImage::new(65_537, 1, &components);
    for progression in [ProgressionOrder::Lrcp, ProgressionOrder::Rlcp] {
        assert_eq!(
            order(&image, 1, progression),
            [
                (0, 0, 0),
                (0, 0, 1),
                (1, 0, 0),
                (0, 1, 0),
                (0, 1, 1),
                (0, 1, 2),
                (1, 1, 0),
                (1, 1, 1)
            ]
        );
    }
    assert_eq!(
        order(&image, 1, ProgressionOrder::Rpcl),
        [
            (0, 0, 0),
            (1, 0, 0),
            (0, 0, 1),
            (0, 1, 0),
            (1, 1, 0),
            (0, 1, 1),
            (0, 1, 2),
            (1, 1, 1)
        ]
    );
    assert_eq!(
        order(&image, 1, ProgressionOrder::Pcrl),
        [
            (0, 0, 0),
            (0, 1, 0),
            (1, 0, 0),
            (1, 1, 0),
            (0, 1, 1),
            (0, 0, 1),
            (0, 1, 2),
            (1, 1, 1)
        ]
    );
    assert_eq!(
        order(&image, 1, ProgressionOrder::Cprl),
        [
            (0, 0, 0),
            (0, 1, 0),
            (0, 1, 1),
            (0, 0, 1),
            (0, 1, 2),
            (1, 0, 0),
            (1, 1, 0),
            (1, 1, 1)
        ]
    );
}

/// The largest sum of response magnitudes, relative to the input's, of any
/// low-pass and any high-pass coefficient at `level` of the 5-3 transform of
/// a line, with the signs of the input that reach each: the filters' worst
/// case, measured from the transform's response to one large sample.
fn worst_case(level: u8, length: usize) -> [(f64, Vec<i32>); 2] {
    const SCALE: i32 = 1 << 24;
    let line = TileComponent {
        rect: Rect {
            x0: 0,
            y0: 0,
            x1: length as u64,
            y1: 1,
        },
        levels: level,
        code_block: (6, 6),
    };
    let mut responses = vec![Vec::new(); length];
    for input in 0..length {
        let mut plane = vec![0; length];
        plane[input] = SCALE;
        forward_wavelet(&line, &mut plane, length, &mut Vec::new()).unwrap();
        for (coefficient, value) in responses.iter_mut().zip(plane) {
            coefficient.push(value);
        }
    }
    let low = line.resolution(0).width() as usize;
    let high = low..low + line.bands(1).next().unwrap().rect.width() as usize;
    [0..low, high].map(|band| {
        responses[band]
            .iter()
            .map(|response| {
                let sum: f64 = response.iter().map(|value| f64::from(value.abs())).sum();
                let signs = response.iter().map(|value| value.signum()).collect();
                (sum / f64::from(SCALE), signs)
            })
            .max_by(|a: &(f64, Vec<i32>), b| a.0.total_cmp(&b.0))
            .unwrap()
    })
}

/// A sample of `R` bits is at most `2^(R - 1)` in magnitude once shifted. With
/// two guard bits LL holds four times that, HL and LH eight times and HH
/// sixteen times, and one guard bit halves each. The two-dimensional worst
/// cases are products of the one-dimensional ones, whose growth from level to
/// level dies away: the filters' own gains tend to 1.72 and 2.87, whose
/// products are 2.96, 4.94 and 8.24.
#[test]
fn two_guard_bits_hold_the_filters_worst_case() {
    for level in 1..=6 {
        let [(low, _), (high, _)] = worst_case(level, 8 << level);
        assert!(low < 1.72 && high < 2.87, "level {level}: {low} {high}");
    }
}

/// The worst case itself, at full scale in both directions, round trips at
/// the widest precision whose HH sub-bands have room for two guard bits.
/// Under the component transform its difference components can pass thirty
/// bit-planes at 27 bits, which is refused, but not at 26.
#[test]
fn worst_case_images_round_trip_or_are_refused() {
    const LEVEL: u8 = 3;
    const SIDE: usize = 8 << LEVEL;
    let lines = worst_case(LEVEL, SIDE).map(|(_, signs)| signs);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(LEVEL);
    let bytes = |bits: u8, sign: i32, vertical: &[i32], horizontal: &[i32]| -> Vec<u8> {
        let half = 1_i32 << (bits - 1);
        vertical
            .iter()
            .flat_map(|y| horizontal.iter().map(move |x| sign * x * y))
            .flat_map(|sign| (if sign > 0 { half - 1 } else { -half }).to_le_bytes())
            .collect()
    };
    let mut refused = 0;
    for vertical in &lines {
        for horizontal in &lines {
            for bits in [25, 26, 27] {
                let direct = bytes(bits, 1, vertical, horizontal);
                let opposite = bytes(bits, -1, vertical, horizontal);
                let plane = |samples| GeneralEncodeComponent::new(bits, true, samples, 4 * SIDE);
                let components = [plane(&direct), plane(&opposite), plane(&direct)];
                let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
                for options in [options, options.with_component_transform(true)] {
                    match encode(&image, &options) {
                        Ok(codestream) => {
                            let decoded =
                                crate::decode_general_part1(&codestream, None, None).unwrap();
                            for (decoded, original) in decoded.components.iter().zip(&components) {
                                assert!(decoded.samples == original.samples);
                            }
                        }
                        Err(error) => {
                            assert_eq!(
                                error,
                                GeneralEncodeError::MagnitudeOverflow { component: 1 }
                            );
                            assert!(bits == 27 && options.component_transform);
                            refused += 1;
                        }
                    }
                }
            }
        }
    }
    assert!((1..4).contains(&refused), "{refused} of 4 refused");
}
