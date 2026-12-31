//! Precinct-dependent quantisation: values worked by hand, and codestreams of
//! the synthetic encoder, which finds the segment of each precinct by itself.

use alloc::vec;
use alloc::vec::Vec;

use super::super::decomposition::tests::{ads, assert_decodes, dfs, image, structure};
use super::super::kernel::tests::{odd_irreversible, wide_reversible, with};
use super::super::point_transform::tests::{decode, decode_request, open, refused, rejected};
use super::super::sample_tests::indexed;
use super::*;
use crate::GeneralPart1Request;
use crate::general_part1_fixture::SyntheticBand::{Across, Coded, Joint};
use crate::general_part1_fixture::{
    SyntheticPrecinctQuantiser, SyntheticQuantisation, SyntheticRoi, SyntheticSpec,
    SyntheticTileOverride, encode,
};
use crate::part2_fixture::{QPC, QPD, join};

/// Declare precinct-dependent quantisation in `input`, widen each SOT and add
/// `main` before the first and `tiles` after the SOT of each tile-part.
pub(crate) fn with_precincts(
    input: &[u8],
    main: &[(u16, Vec<u8>)],
    tiles: &[(usize, (u16, Vec<u8>))],
) -> Vec<u8> {
    let written = |segments: &mut dyn Iterator<Item = &(u16, Vec<u8>)>| {
        let mut bytes = Vec::new();
        for (marker, payload) in segments {
            bytes.extend(marker.to_be_bytes());
            bytes.extend((payload.len() as u16 + 2).to_be_bytes());
            bytes.extend(payload);
        }
        bytes
    };
    let mut at = position(input, 0xff90);
    let mut output = input[..at].to_vec();
    output[6] |= 0x88;
    output.extend(written(&mut main.iter()));
    let mut part = 0;
    while input[at..at + 2] == [0xff, 0x90] {
        let length = u32::from_be_bytes(input[at + 6..at + 10].try_into().unwrap());
        let added = written(
            &mut tiles
                .iter()
                .filter(|(at, _)| *at == part)
                .map(|(_, segment)| segment),
        );
        output.extend([0xff, 0x90, 0, 12]);
        output.extend(&input[at + 4..at + 6]);
        output.extend((length + 2 + added.len() as u32).to_be_bytes());
        output.extend([0, input[at + 10], 0, input[at + 11]]);
        output.extend(added);
        output.extend(&input[at + 12..at + length as usize]);
        at += length as usize;
        part += 1;
    }
    output.extend(&input[at..]);
    output
}

fn position(input: &[u8], marker: u16) -> usize {
    input
        .windows(2)
        .position(|pair| pair == marker.to_be_bytes())
        .unwrap()
}

/// Two precincts of 8 by 8 coefficients of a sub-band coded by itself. QCD
/// gives a step of 32, and the segment of the second precinct one of 64, whose
/// exponent is one lower and needs one guard bit more for the same ten
/// bit-planes. Index q then stands for q + 1/2 - nz steps.
#[test]
fn a_precinct_takes_its_own_step() {
    let mut spec = SyntheticSpec::new(16, 8);
    spec.precincts = Some(vec![(3, 3)]);
    let indices: Vec<i64> = (0..128)
        .map(|at| if at == 0 { 1000 } else { at % 23 - 11 })
        .collect();
    let input = indexed(&spec, &indices, (2, 0), 0);
    let qcd = position(&input, 0xff5c);
    assert_eq!(input[qcd + 4..qcd + 7], [2, 11 << 3, 0]);
    // The quarters of a step that a magnitude moves by, in each precinct.
    let expected = |steps: [i64; 2], quarters: [i64; 2]| {
        indices
            .iter()
            .enumerate()
            .map(|(at, index)| {
                let precinct = usize::from(at % 16 >= 8);
                let sample =
                    index.signum() * (4 * index.abs() + quarters[precinct]) * steps[precinct] / 4;
                sample.min(32_767)
            })
            .collect::<Vec<_>>()
    };
    let plain = [2, 2];
    assert_eq!(decode(&input), [expected([32, 32], plain)]);
    assert_eq!(
        decode(&with_precincts(&input, &[], &[])),
        [expected([32, 32], plain)]
    );
    let wide = vec![0, 1, 1 << 5 | 2, 10 << 3, 0];
    for precinct in [wide.clone(), join(&[0x80, 0], &wide[1..])] {
        let segment = (QPD, precinct);
        for input in [
            with_precincts(&input, core::slice::from_ref(&segment), &[]),
            with_precincts(&input, &[], &[(0, segment)]),
        ] {
            assert_eq!(decode(&input), [expected([32, 64], plain)]);
        }
    }
    let component = (QPC, join(&[0], &wide));
    assert_eq!(
        decode(&with_precincts(&input, &[component], &[])),
        [expected([32, 64], plain)]
    );
    // The derived style gives the only sub-band the step itself, and a
    // deadzone adjustment of a quarter of a step comes before the step.
    let derived = (QPD, vec![0, 0, 1 << 5 | 1, 10 << 3, 0]);
    assert_eq!(
        decode(&with_precincts(&input, &[derived], &[])),
        [expected([64, 32], plain)]
    );
    for style in [3, 4, 5] {
        let adjusted = (QPD, vec![0, 1, 1 << 5 | style, 0x20, 0, 10 << 3, 0]);
        let mut input = with_precincts(&input, &[adjusted], &[]);
        input[7] |= 2;
        assert_eq!(decode(&input), [expected([32, 64], [2, 1])]);
    }
}

/// Equation E-5 of Part 1 lowers the exponent by one for each resolution
/// level above the first two.
#[test]
fn derived_steps_follow_the_level() {
    let entry = PrecinctQuantiser {
        marker: Marker::Unknown(QPD),
        offset: 0,
        tile_part: 0,
        values: Part2Quantisation {
            style: Part2QuantisationStyle::ScalarDerived,
            guard_bits: 2,
            deadzones: Vec::new(),
            steps: vec![10 << 11 | 5],
        },
    };
    let transform = WaveletTransform::Irreversible97;
    for (level, exponent) in [(0, 10), (1, 10), (2, 9), (3, 8), (5, 6)] {
        for position in 0..3 {
            let subband = entry.subband(transform, None, level, position).unwrap();
            assert_eq!(subband.available_bitplanes, exponent + 1);
            let step = subband.step.unwrap();
            assert_eq!((step.exponent, step.mantissa), (i16::from(exponent), 5));
        }
    }
    // With a decomposition of its own a sub-band takes what QCD would give.
    let decomposition = structure(&[1, 1, 1], Some((&[2, 1], &[1, 0, 1]))).unwrap();
    let whole = decomposition
        .bands()
        .iter()
        .map(decomposition.derived_exponents(10).unwrap())
        .collect::<Vec<_>>();
    let mut at = 0;
    for level in 0..=3 {
        let (first, bands) = decomposition.bands_of(level);
        assert_eq!(first, at);
        for position in 0..bands.len() {
            let subband = entry
                .subband(transform, Some(&decomposition), level, position)
                .unwrap();
            assert_eq!(subband.step.unwrap().exponent, whole[at]);
            at += 1;
        }
    }
    assert_eq!(at, whole.len());

    // The first negative step is usable with three guard bits, also
    // when an explicit decomposition gives the level count.
    let mut coarse = entry;
    coarse.values.steps[0] = 5;
    coarse.values.guard_bits = 3;
    let two_levels = structure(&[1, 1], None).unwrap();
    for structure in [None, Some(&two_levels)] {
        let subband = coarse.subband(transform, structure, 2, 0).unwrap();
        assert_eq!(
            subband.step.unwrap(),
            ResolvedStep {
                exponent: -1,
                mantissa: 5
            }
        );
        assert_eq!(subband.available_bitplanes, 1);
    }
    coarse.values.guard_bits = 2;
    let zero_plane = coarse.subband(transform, None, 2, 0).unwrap();
    assert_eq!(zero_plane.available_bitplanes, 0);
    coarse.values.guard_bits = 1;
    assert!(matches!(
        coarse.subband(transform, None, 2, 0),
        Err(CodestreamError::InvalidMarker { .. })
    ));
}

/// Each sub-band of the level has a deadzone adjustment of its own, or shares
/// one, beside its own step.
#[test]
fn each_sub_band_takes_its_deadzone_and_step() {
    let transform = WaveletTransform::Irreversible97;
    let own = vec![0x1000, 0x2000, 0x3000];
    for (style, deadzones) in [
        (Part2QuantisationStyle::DeadzoneExpounded, own),
        (Part2QuantisationStyle::DeadzoneDerived, vec![0x1000]),
    ] {
        let entry = PrecinctQuantiser {
            marker: Marker::Unknown(QPD),
            offset: 0,
            tile_part: 0,
            values: Part2Quantisation {
                style,
                guard_bits: 2,
                deadzones: deadzones.clone(),
                steps: vec![10 << 11, 11 << 11, 12 << 11],
            },
        };
        for (position, exponent) in [10, 11, 12].into_iter().enumerate() {
            let subband = entry.subband(transform, None, 1, position).unwrap();
            let deadzone = deadzones.get(position).unwrap_or(&0x1000);
            assert_eq!(subband.quantiser, Quantiser::Scalar(*deadzone));
            assert_eq!(subband.step.unwrap().exponent, exponent);
        }
        assert!(entry.subband(transform, None, 1, 3).is_err());
    }
}

/// A main-header QPD of a precinct whose steps are `finer` powers of two
/// below those of QCD.
fn quantiser(level: u8, precinct: u16, finer: u8) -> SyntheticPrecinctQuantiser {
    SyntheticPrecinctQuantiser {
        finer_steps: finer,
        ..SyntheticPrecinctQuantiser::new(level, precinct)
    }
}

/// Precincts of every level, quantised by the main header for all components
/// and for one.
fn several(spec: &mut SyntheticSpec) {
    spec.precincts = Some(vec![(3, 3), (4, 4), (4, 4)]);
    spec.precinct_quantisers = vec![
        quantiser(0, 0, 3),
        quantiser(0, 3, 1),
        quantiser(1, 1, 2),
        quantiser(2, 0, 4),
        quantiser(2, 5, 1),
        SyntheticPrecinctQuantiser {
            component: Some(1),
            ..quantiser(1, 1, 5)
        },
        SyntheticPrecinctQuantiser {
            component: Some(2),
            guard_bits: 4,
            ..quantiser(2, 7, 2)
        },
    ];
}

type Case = (&'static str, fn(&mut SyntheticSpec));

fn each(spec: &mut SyntheticSpec, change: impl Fn(usize, &mut SyntheticPrecinctQuantiser)) {
    for (at, entry) in spec.precinct_quantisers.iter_mut().enumerate() {
        change(at, entry);
    }
}

/// Every quantiser, both transforms and the structures that move precincts or
/// change their bit-planes reproduce the samples coded.
#[test]
fn images_decode_to_the_samples_that_were_coded() {
    let cases: [Case; 14] = [
        ("reversible", |_| {}),
        ("irreversible", |spec| spec.irreversible = true),
        ("derived", |spec| {
            spec.irreversible = true;
            each(spec, |at, entry| {
                if at % 2 == 0 {
                    entry.quantisation = SyntheticQuantisation::Derived;
                }
            });
        }),
        ("derived main", |spec| {
            spec.irreversible = true;
            spec.quantisation = SyntheticQuantisation::Derived;
        }),
        ("trellis in some", |spec| {
            spec.irreversible = true;
            each(spec, |at, entry| entry.trellis = at % 3 != 1);
        }),
        ("trellis in others", |spec| {
            spec.irreversible = true;
            spec.trellis = true;
            each(spec, |at, entry| entry.trellis = at % 3 == 1);
        }),
        ("deadzones", |spec| {
            spec.irreversible = true;
            spec.deadzones = vec![-3000];
            each(spec, |at, entry| match at % 3 {
                0 => entry.deadzones = vec![9000],
                1 => entry.deadzones = vec![-7000, 100, 2000, 30, 4000, -5000, 6000],
                _ => {}
            });
        }),
        ("Maxshift", |spec| {
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 1,
                shift: 13,
            });
        }),
        ("irreversible Maxshift", |spec| {
            spec.irreversible = true;
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 0,
                shift: 14,
            });
            // The larger magnitudes have to fit the coefficient store.
            each(spec, |_, entry| {
                entry.finer_steps = entry.finer_steps.min(1);
                entry.guard_bits = 2;
            });
        }),
        ("HT", |spec| spec.code_block_style = 0x40),
        ("bypass", |spec| {
            spec.code_block_style = 1;
            spec.bypass_start = Some(1);
        }),
        ("layers", |spec| {
            spec.layers = 4;
            spec.irreversible = true;
        }),
        ("component transform", |spec| {
            spec.irreversible = true;
            spec.component_transform = true;
        }),
        ("QCC", |spec| {
            spec.irreversible = true;
            spec.component_qcc = true;
        }),
    ];
    for (name, change) in cases {
        for tiled in [false, true] {
            let (spec, mut components) = image((45, 38), 8, |spec| {
                several(spec);
                if tiled {
                    // The main header serves the tiles that have the precinct.
                    spec.tile_size = Some((40, 38));
                    spec.image_origin = (3, 1);
                }
                change(spec);
            });
            if name == "component transform" {
                for component in &mut components {
                    component.signed = false;
                    for sample in &mut component.samples {
                        *sample = sample.rem_euclid(256);
                    }
                }
            }
            assert_decodes(&spec, &components, &alloc::format!("{name} {tiled}"));
        }
    }
}

/// Decompositions and kernels of Part 2 give each level its own sub-bands.
#[test]
fn other_wavelets_combine_with_precinct_quantisers() {
    for (reversible, trellis) in [(true, false), (false, false), (false, true)] {
        let (spec, components) = image((45, 38), 8, |spec| {
            several(spec);
            let kernel = if reversible {
                wide_reversible()
            } else {
                odd_irreversible()
            };
            with(spec, &kernel);
            spec.decomposition_segments.push(dfs(1, &[1, 2]));
            spec.code_block_exponents = (2, 2);
            spec.decompose(0x81, vec![Joint(vec![Coded; 3]), Across(vec![Coded])]);
            each(spec, |at, entry| entry.trellis = trellis && at % 2 == 0);
            // A level that halves the width alone has as many rows as the
            // one above it.
            spec.precinct_quantisers.retain(|entry| entry.precinct < 2);
        });
        assert_decodes(
            &spec,
            &components,
            &alloc::format!("{reversible} {trellis}"),
        );
        // The levels of a structure that splits other bands again.
        let (spec, components) = image((45, 38), 8, |spec| {
            several(spec);
            spec.irreversible = !reversible;
            spec.code_block_exponents = (2, 2);
            // Only a tile-part header holds the structure that it names.
            let mut coding = spec.clone();
            coding
                .decomposition_segments
                .push(ads(1, &[2, 1], &[1, 0, 1]));
            coding.decompose(
                0x81,
                vec![
                    Joint(vec![Joint(vec![Coded; 4]), Coded, Joint(vec![Coded; 4])]),
                    Joint(vec![Coded; 3]),
                ],
            );
            let mut tile = SyntheticTileOverride::new(0, coding);
            tile.cod = true;
            tile.qcd = true;
            spec.tile_overrides = vec![tile];
            each(spec, |at, entry| {
                entry.tile = Some(0);
                entry.trellis = trellis && at % 2 == 0;
                if !reversible && at % 3 == 0 {
                    entry.quantisation = SyntheticQuantisation::Derived;
                }
            });
        });
        assert_decodes(
            &spec,
            &components,
            &alloc::format!("{reversible} {trellis} ADS"),
        );
    }
}

/// Every set of the four segments that can quantise one precinct, with a QCD
/// or QCC in the header of the tile or without.
#[test]
fn the_most_specific_segment_applies() {
    for present in 0..16_u8 {
        for own in 0..3 {
            let (spec, components) = image((40, 32), 8, |spec| {
                spec.tile_size = Some((20, 32));
                spec.irreversible = true;
                spec.precincts = Some(vec![(3, 3), (4, 4), (4, 4)]);
                let mut coding = spec.clone();
                coding.finer_steps = 6;
                let mut tile = SyntheticTileOverride::new(1, coding);
                tile.qcd = own == 1;
                tile.qcc = own == 2;
                if own > 0 {
                    spec.tile_overrides = vec![tile];
                }
                spec.precinct_quantisers = [
                    (None, None),
                    (None, Some(1)),
                    (Some(1), None),
                    (Some(1), Some(1)),
                ]
                .into_iter()
                .enumerate()
                .filter(|(at, _)| present >> at & 1 == 1)
                .map(|(at, (tile, component))| SyntheticPrecinctQuantiser {
                    tile,
                    component,
                    ..quantiser(1, 1, at as u8 + 1)
                })
                .collect();
                spec.extended_sot = true;
            });
            assert_decodes(&spec, &components, &alloc::format!("{present:04b} {own}"));
        }
    }
}

/// A later tile-part may quantise the precincts whose packets it or a later
/// one holds, and not those of an earlier one.
#[test]
fn segments_come_before_the_packets_of_their_precinct() {
    // In thirds, the last tile-part starts with the third precinct of the
    // second component on the highest level.
    let coded = |entries: &[(u8, u16, u8, usize)]| {
        let (spec, components) = image((40, 32), 8, |spec| {
            spec.precincts = Some(vec![(3, 3), (4, 4), (4, 4)]);
            spec.tile_parts = 3;
            spec.precinct_quantisers = entries
                .iter()
                .map(
                    |(level, precinct, tile_part, component)| SyntheticPrecinctQuantiser {
                        tile: Some(0),
                        tile_part: *tile_part,
                        component: Some(*component),
                        ..quantiser(*level, *precinct, 2)
                    },
                )
                .collect();
        });
        (spec, components)
    };
    let (spec, components) = coded(&[
        (0, 0, 0, 0),
        (2, 5, 0, 1),
        (2, 1, 1, 2),
        (2, 2, 2, 1),
        (2, 3, 2, 2),
    ]);
    assert_decodes(&spec, &components, "tile-parts");
    for late in [(0, 0, 1, 0), (1, 0, 2, 2), (2, 1, 2, 1)] {
        let (spec, components) = coded(&[late]);
        let message = failure(&encode(&spec, &components));
        assert!(message.contains("follows a packet"), "{message}");
    }
}

/// The message with which a decode finds `input` invalid.
#[track_caller]
fn failure(input: &[u8]) -> &'static str {
    match decode_request(input, GeneralPart1Request::default(), 1) {
        Err(CodestreamError::InvalidMarker { message, .. }) => message,
        other => panic!("not rejected: {:?}", other.err()),
    }
}

fn base(tile_parts: u8) -> Vec<u8> {
    let (spec, components) = image((40, 32), 8, |spec| {
        spec.precincts = Some(vec![(3, 3), (4, 4), (4, 4)]);
        spec.irreversible = true;
        spec.tile_parts = tile_parts;
    });
    encode(&spec, &components)
}

/// Segments that name nothing, or too little, are rejected, and those whose
/// order the text does not settle are refused.
#[test]
fn segments_that_do_not_fit_are_rejected() {
    let input = base(2);
    // Two guard bits, and one step for each sub-band of a higher level.
    let steps = [0x42, 0x58, 0, 0x58, 0, 0x60, 0];
    let segment = |level: u8, precinct: u8| (QPD, join(&[level, precinct], &steps));
    decode(&with_precincts(&input, &[segment(1, 0)], &[]));
    for (level, precinct, expected) in [
        (3, 0, "no tile-component"),
        (32, 0, "no tile-component"),
        (0, 4, "no tile-component"),
        (2, 6, "no tile-component"),
    ] {
        for bytes in [
            with_precincts(&input, &[segment(level, precinct)], &[]),
            with_precincts(&input, &[], &[(0, segment(level, precinct))]),
        ] {
            let message = rejected(&bytes);
            assert!(message.contains(expected), "{message}");
        }
    }
    for (payload, expected) in [
        (vec![1, 0, 0x42, 0x58, 0, 0x58, 0], "omits a sub-band"),
        (vec![1, 0, 0x02, 0, 0, 0, 0, 0, 0], "bit-planes"),
    ] {
        let message = failure(&with_precincts(&input, &[(QPD, payload)], &[]));
        assert!(message.contains(expected), "{message}");
    }
    // The transform needs steps, as it does of QCD and QCC.
    let unscaled = (QPD, vec![1, 0, 0x40, 0x58, 0x58, 0x60]);
    let error = decode_request(
        &with_precincts(&input, &[unscaled], &[]),
        GeneralPart1Request::default(),
        1,
    );
    assert!(matches!(error, Err(CodestreamError::Unsupported { .. })));
    // One header quantises a precinct once, and so does one tile.
    let twice = [segment(1, 0), segment(1, 0)];
    assert!(open(&with_precincts(&input, &twice, &[])).is_err());
    let twice = [(0, segment(2, 5)), (1, segment(2, 5))];
    let (_, message) = refused(&with_precincts(&input, &[], &twice));
    assert!(message.contains("same precinct"), "{message}");
    // QPD and QPC are no part of a codestream that does not declare them.
    let mut undeclared = with_precincts(&input, &[segment(1, 0)], &[]);
    undeclared[6] &= !0x08;
    assert!(open(&undeclared).is_err());
}

/// The extended SOT holds tile-part numbers that the public state cannot, and
/// belongs to codestreams that declare it alone.
#[test]
fn tile_part_numbers_beyond_eight_bits_are_refused() {
    let input = with_precincts(&base(1), &[], &[]);
    let sot = position(&input, 0xff90);
    for (at, value) in [(10, 1), (11, 255), (12, 1)] {
        let mut input = input.clone();
        input[sot + at] = value;
        assert!(open(&input).is_err());
    }
    let mut many = input.clone();
    many[sot + 12] = 1;
    let (_, message) = refused(&many);
    assert!(message.contains("255 tile-parts"), "{message}");
    // Tile-part 256, tile-part 255, and the last that fits.
    for (fields, refused) in [
        ([1, 0, 0, 0], true),
        ([0, 255, 0, 0], true),
        ([0, 254, 0, 255], false),
    ] {
        let segment = [&[0, 0, 0, 0, 0, 14][..], &fields].concat();
        assert_eq!(crate::parse_sot(&segment, 0).is_err(), refused);
    }
    // Either length without the capabilities that belong to it.
    for bytes in [&input, &base(1)] {
        let mut changed = bytes.to_vec();
        changed[6] ^= 0x88;
        assert!(open(&changed).is_err());
        assert!(crate::parse(&changed).is_err());
    }
}

/// A constant image keeps its value at each reduced resolution.
#[test]
fn reduced_resolutions_decode() {
    let (spec, mut components) = image((45, 38), 8, |spec| {
        several(spec);
        spec.irreversible = true;
        spec.precinct_quantisers.pop();
    });
    for component in &mut components {
        component.samples.fill(77);
    }
    let input = encode(&spec, &components);
    for discard_levels in 0..=2 {
        let request = GeneralPart1Request {
            discard_levels,
            ..GeneralPart1Request::default()
        };
        for plane in decode_request(&input, request, 1).unwrap() {
            assert!(plane.iter().all(|sample| *sample == 77));
        }
    }
}

/// Altered headers and packets decode or fail, within the time of a test.
#[test]
fn altered_codestreams_do_not_panic() {
    let (spec, components) = image((33, 33), 8, |spec| {
        several(spec);
        spec.irreversible = true;
        spec.precinct_quantisers.truncate(4);
        each(spec, |at, entry| {
            entry.trellis = at == 1;
            entry.tile = (at > 1).then_some(0);
        });
    });
    let input = encode(&spec, &components);
    let data = position(&input, 0xff93);
    let mut decoded = 0;
    for at in 2..data + 20 {
        for value in [0x00, 0x01, 0x42, 0x7f, 0x80, 0xff, input[at] ^ 1] {
            let mut altered = input.clone();
            altered[at] = value;
            if (8..40).contains(&at) {
                let _ = open(&altered);
                continue;
            }
            let request = GeneralPart1Request::default();
            decoded += usize::from(decode_request(&altered, request, 1).is_ok());
        }
    }
    for length in 0..data {
        let _ = decode_request(&input[..length], GeneralPart1Request::default(), 1);
    }
    assert!(decoded > 0);
}

/// TLM counts the longer SOT in each tile-part.
#[test]
fn tile_part_lengths_cover_the_extended_sot() {
    let (spec, components) = image((70, 60), 8, |spec| {
        spec.tile_size = Some((32, 32));
        spec.tile_parts = 2;
        spec.tlm = true;
        spec.precincts = Some(vec![(3, 3), (4, 4), (4, 4)]);
        spec.precinct_quantisers = vec![quantiser(0, 0, 3), quantiser(1, 0, 2)];
    });
    let input = encode(&spec, &components);
    assert_eq!(input[position(&input, 0xff90) + 3], 12);
    assert_decodes(&spec, &components, "TLM");
    let table = position(&input, 0xff55);
    let source = crate::source::SliceSource::new(&input);
    let scan = crate::scan_part1_source_headers_with_limits(&source, None, None, true).unwrap();
    let entries = scan.codestream.tile_part_lengths.unwrap().entries;
    assert_eq!(entries.len(), 12);
    // The last byte of the first Ptlm, after Ltlm, Ztlm, Stlm and Ttlm.
    let mut wrong = input.clone();
    wrong[table + 11] ^= 2;
    assert!(failure(&wrong).contains("disagrees"));
}

/// An extended SOT is itself a use of the capability, so the routes other than
/// the general one refuse it by name, also the source route that takes only
/// exact headers at origins other than zero.
#[test]
fn the_extended_sot_reaches_no_other_route() {
    let narrow = crate::encode_grayscale_u8_two_decomp_multitile_test_fixture(
        crate::GrayscaleU8Encode {
            width: 131,
            height: 99,
            samples: &[7; 131 * 99],
            stride_bytes: 131,
        },
        crate::NativeMultitileTestGeometry {
            image_origin_x: 8,
            image_origin_y: 12,
            tile_origin_x: 4,
            tile_origin_y: 4,
            tile_width: 64,
            tile_height: 48,
        },
    )
    .unwrap();
    let wide = with_precincts(&narrow, &[], &[]);
    let region = crate::TileRegionRequest {
        x: 70,
        y: 60,
        width: 3,
        height: 2,
    };
    let scan = |input: &[u8]| {
        let source = crate::source::SliceSource::new(input);
        crate::scan_part1_source_headers_with_limits(&source, Some(region), None, false)
    };
    assert_eq!(scan(&narrow).unwrap().payload_spans.len(), 1);
    for error in [scan(&wide).err(), crate::parse(&wide).err()] {
        let error = alloc::format!("{:?}", error.unwrap());
        assert!(
            error.contains("precinct-dependent") && error.contains("Unsupported"),
            "{error}"
        );
    }
    assert!(open(&wide).is_ok());
    // No route tells such a codestream that its SOT holds eight bytes.
    let mut long = wide.clone();
    long[position(&wide, 0xff90) + 3] = 13;
    for error in [open(&long).err(), crate::parse(&long).err()] {
        let error = alloc::format!("{:?}", error.unwrap());
        assert!(error.contains("InvalidMarker"), "{error}");
        assert!(!error.contains("eight"), "{error}");
    }
}
