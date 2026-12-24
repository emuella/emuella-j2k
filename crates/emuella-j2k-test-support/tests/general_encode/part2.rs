//! DC offsets, deadzones, trellises and point transforms of ISO/IEC 15444-2,
//! through the public decoder.
//!
//! The curves are written anew here, in floating point, from Equations K-2 and
//! K-6 to K-9 (PDF pages 147 to 149). Marker segments and single values worked
//! by hand are in the encoder's own tests.

use emuella_j2k_codestream::general_encode::{
    GeneralEncodeControl, GeneralEncodeDcOffsets as Offsets, GeneralEncodeDeadzone as Deadzone,
    GeneralEncodeGamma, GeneralEncodeLayers, GeneralEncodePart2 as Part2,
    GeneralEncodePart2Component as Own, GeneralEncodePointTable,
    GeneralEncodePointTransform as Transform, GeneralEncodeRegion, encode_with_control,
};

use super::*;

const CONTENTS: [Content; 3] = [Content::Noise, Content::Extremes, Content::Smooth];

fn with(part2: Part2<'_>) -> GeneralEncodeMarkers<'_> {
    GeneralEncodeMarkers::default().with_part2(part2)
}

/// Encode and decode.
fn passed(
    area: Area,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
    part2: Part2<'_>,
) -> Vec<Vec<u8>> {
    decoded(area, planes, &marked(area, planes, options, &with(part2)))
        .unwrap_or_else(|error| panic!("{area:?} {options:?} {part2:?}: {error}"))
}

/// Offsets at both ends of the range, in its middle, and as far outside it as
/// seven guard bits make room for, for samples at both ends of their range.
#[test]
fn whole_offsets_round_trip_without_quantisation() {
    let grid = (23, 19);
    for bits in 1..=26_u8 {
        for signed in [false, true] {
            let half = f64::from(1_u32 << (bits - 1));
            let least = if signed { -half } else { 0.0 };
            // Five guard bits more than without an offset, and no more than 26
            // bits.
            let far = (32.0 * half).min(f64::from(1_u32 << 25)) - half;
            for offset in [least, least + half, least + 2.0 * half - 1.0, -far, far] {
                let offsets = [offset, least, least + half];
                let part2 = Part2::default().with_dc_offsets(Offsets::Float64(&offsets));
                for content in CONTENTS {
                    let planes =
                        [0, 1, 2].map(|seed| Plane::new(grid, bits, signed, (1, 1), content, seed));
                    for transform in [false, true] {
                        let options = options(3).with_component_transform(transform);
                        assert_marked_round_trip(grid, &planes, &options, &with(part2));
                    }
                }
            }
        }
    }
}

/// Fractional offsets and every width of the zero bin, in both styles of QCD,
/// keep to the error that the quantiser's bins allow. The bounds count the
/// whole zero bin and half of any other.
#[test]
fn offsets_and_deadzones_stay_within_their_error() {
    let grid = (37, 29);
    let mut widened = 0;
    for bits in [1, 2, 5, 8, 12, 16, 17, 21, 26_u8] {
        for signed in [false, true] {
            let half = f64::from(1_u32 << (bits - 1));
            let least = if signed { -half } else { 0.0 };
            for (exponent, adjustment) in [
                (bits + 3, i16::MIN),
                (bits.max(3), -20000),
                (bits.max(5) - 2, 9000),
                (bits.max(3), 16384),
                (3, i16::MAX),
                (3, i16::MIN),
            ] {
                // HL and LH lie at places 1 and 2 of three.
                let own: Vec<_> = (0..10_i16)
                    .map(|band| adjustment.saturating_add(400 * band))
                    .collect();
                let steps: Vec<_> = (0..10).map(|band| step(exponent, 200 * band)).collect();
                let first = step(exponent, 0x2a5);
                for (coding, deadzone, deadzones) in [
                    (
                        Coding::Derived(first),
                        Deadzone::Derived(adjustment),
                        vec![adjustment; 10],
                    ),
                    (
                        Coding::Expounded(steps.clone()),
                        Deadzone::Derived(adjustment),
                        vec![adjustment; 10],
                    ),
                    (
                        Coding::Expounded(steps.clone()),
                        Deadzone::Expounded(&own),
                        own.clone(),
                    ),
                ] {
                    for (content, offset) in CONTENTS.into_iter().zip([
                        least + half + 0.375,
                        least,
                        least + 2.0 * half - 0.7,
                    ]) {
                        let planes: Vec<_> = (0..3)
                            .map(|seed| {
                                let mut plane =
                                    Plane::new(grid, bits, signed, (1, 1), content, seed)
                                        .coded(coding.clone());
                                plane.deadzones.clone_from(&deadzones);
                                plane.reach = 2.0;
                                plane
                            })
                            .collect();
                        let components = [Own::default().with_deadzone(deadzone); 3];
                        let offsets = [offset, least, least + half];
                        let part2 = Part2::default()
                            .with_dc_offsets(Offsets::Float64(&offsets))
                            .with_components(&components);
                        for transform in [false, true] {
                            let options = options(3).with_component_transform(transform);
                            let decoded = passed(grid.into(), &planes, &options, part2);
                            let allowed = within_bounds(grid.into(), &planes, &options, &decoded);
                            widened += usize::from(allowed[0] > 0);
                        }
                    }
                }
            }
        }
    }
    assert!(widened > 0, "some of these lose samples");
}

/// Without decompositions a coefficient is a sample less the offset, so each
/// sample's error is that of its own bin: at most half a step, and nothing but
/// the offset left of the zero bin.
#[test]
fn each_sample_stays_in_its_own_bin() {
    // Every sample of eight bits, in a row.
    let area = Area::from((256, 1));
    let samples: Vec<u8> = (0..=255).collect();
    for offset in [0.0, 100.0, 127.5, 255.0] {
        // Steps of 2^(8 - 5) * 1.5 = 12.
        let mut plane = Plane::new(area, 8, false, (1, 1), Content::Smooth, 0)
            .coded(Coding::Derived(step(5, 1024)));
        plane.samples.clone_from(&samples);
        for adjustment in [i16::MIN, -8192, 0, 8192, i16::MAX] {
            let own = [Own::default().with_deadzone(Deadzone::Derived(adjustment))];
            let offsets = [offset];
            let part2 = Part2::default()
                .with_dc_offsets(Offsets::Float32(&offsets))
                .with_components(&own);
            let planes = core::slice::from_ref(&plane);
            let decoded = passed(area, planes, &options(0), part2).remove(0);
            let zero_bin = 12.0 * (1.0 - f64::from(adjustment) / 32768.0);
            for (sample, decoded) in samples.iter().zip(decoded) {
                let (sample, decoded) = (f64::from(*sample), f64::from(decoded));
                let from_zero = (sample - f64::from(offset)).abs();
                if from_zero < zero_bin {
                    assert_eq!(decoded, f64::from(offset).round_ties_even());
                } else {
                    assert!((decoded - sample).abs() <= 6.5, "{sample} {offset}");
                }
            }
        }
    }
}

/// The table's straight lines on scales from zero to one (Equations K-6 to
/// K-9).
fn straight(entries: &[u32], precision: u8, y: f64) -> f64 {
    let intervals = entries.len() - 1;
    let along = y * intervals as f64;
    let index = (along as usize).min(intervals - 1);
    let [low, high] = [entries[index], entries[index + 1]].map(f64::from);
    (low + (high - low) * (along - index as f64)) / f64::from(precision_scale(precision))
}

const fn precision_scale(bits: u8) -> u32 {
    u32::MAX >> (32 - bits)
}

/// The gamma of [`GAMMA`] on such scales (Equations K-2 to K-5).
fn bent(y: f64) -> f64 {
    let [e, s, t, a, b] = GAMMA.map(|raw| f64::from(raw >> 16) + f64::from(raw & 0xffff) / 65535.0);
    if y <= t {
        y / s
    } else {
        ((y + b) / a).powf(1.0 / e).min(1.0)
    }
}

/// `y = 6.2 z` up to 0.12, and `1.09 z^0.42 - 0.09` or so above.
const GAMMA: [u32; 5] = [27525, (6 << 16) + 13107, 7864, 65536 + 5898, 5898];
const TABLE: [u32; 5] = [0, 100, 300, 700, 1023];

/// For each coded value, what `curve` decodes it to.
fn every_code(
    curve: &dyn Fn(f64) -> f64,
    (coded_bits, coded_signed): (u8, bool),
    (bits, signed): (u8, bool),
) -> Vec<(i64, i64)> {
    let largest = f64::from(precision_scale(bits));
    let shift = |bits: u8, signed| if signed { 1_i64 << (bits - 1) } else { 0 };
    (0..=precision_scale(coded_bits))
        .map(|code| {
            let normal = curve(f64::from(code) / f64::from(precision_scale(coded_bits)));
            // Ties go to an even sample, whose shift comes off first.
            let value = normal * largest - shift(bits, signed) as f64;
            (
                i64::from(code) - shift(coded_bits, coded_signed),
                value.round_ties_even() as i64,
            )
        })
        .collect()
}

/// Without quantisation a sample comes back as the one nearest to it that the
/// curve can give, itself wherever the curve gives it.
#[test]
fn point_transforms_give_the_nearest_sample() {
    let area = Area::from((64, 40));
    let table = |coded_bits, coded_signed| {
        Transform::Table(
            GeneralEncodePointTable::new(10, &TABLE, coded_bits).with_coded_signed(coded_signed),
        )
    };
    let by_table = |y| straight(&TABLE, 10, y);
    for ((bits, signed), (coded_bits, coded_signed)) in [
        ((8, false), (12, false)),
        ((8, true), (12, true)),
        ((8, true), (9, false)),
        ((8, false), (8, true)),
        ((12, false), (8, false)),
        ((1, true), (4, false)),
        ((16, false), (12, true)),
    ] {
        let gamma = Transform::Gamma(GeneralEncodeGamma::new(GAMMA, coded_bits));
        let curves: [(Transform<'_>, &dyn Fn(f64) -> f64); 2] =
            [(table(coded_bits, coded_signed), &by_table), (gamma, &bent)];
        // The scale of a signed gamma is not settled.
        let count = if signed || coded_signed { 1 } else { 2 };
        for (transform, curve) in curves.into_iter().take(count) {
            let codes = every_code(curve, (coded_bits, coded_signed), (bits, signed));
            let own = [Own::default().with_point_transform(transform)];
            let part2 = Part2::default().with_components(&own);
            for content in CONTENTS {
                let plane = Plane::new(area, bits, signed, (1, 1), content, 1);
                let planes = core::slice::from_ref(&plane);
                let decoded = passed(area, planes, &options(2), part2).remove(0);
                for (before, after) in plane
                    .values(&plane.samples)
                    .into_iter()
                    .zip(plane.values(&decoded))
                {
                    let nearest = codes
                        .iter()
                        .map(|(_, value)| (value - before).abs())
                        .min()
                        .unwrap();
                    assert_eq!((after - before).abs(), nearest, "{before} {transform:?}");
                }
            }
        }
    }
}

/// With quantisation, the sample lies between those that the curve gives as
/// far from the coded value as the quantiser can miss it.
#[test]
fn point_transforms_carry_the_error_of_what_is_coded() {
    let area = Area::from((53, 31));
    let bits = 12;
    for coded_bits in [8, 11] {
        for (exponent, offset, adjustment) in [
            (coded_bits + 9, 0.0, 0),
            (coded_bits, 77.25, 20000),
            (coded_bits - 2, 100.0, -15000),
        ] {
            let table = Transform::Table(GeneralEncodePointTable::new(10, &TABLE, coded_bits));
            let gamma = Transform::Gamma(GeneralEncodeGamma::new(GAMMA, coded_bits));
            let by_table = |y| straight(&TABLE, 10, y);
            let curves: [(Transform<'_>, &dyn Fn(f64) -> f64); 2] =
                [(table, &by_table), (gamma, &bent)];
            for (transform, curve) in curves {
                let codes = every_code(curve, (coded_bits, false), (bits, false));
                // The middle code of those that give the sample, or the last
                // that stays below it unless the next is nearer.
                let code = |sample: i64| -> usize {
                    let first = codes.partition_point(|(_, value)| *value < sample);
                    let end = codes.partition_point(|(_, value)| *value <= sample);
                    if first == codes.len() {
                        first - 1
                    } else if first < end {
                        first + (end - 1 - first) / 2
                    } else if first == 0 || codes[first].1 - sample < sample - codes[first - 1].1 {
                        first
                    } else {
                        first - 1
                    }
                };
                for content in CONTENTS {
                    let coding = Coding::Derived(step(exponent, 100));
                    let plane =
                        Plane::new(area, bits, false, (1, 1), content, 3).coded(coding.clone());
                    // What is coded has the bounds of a component of its depth.
                    let mut coded =
                        Plane::new(area, coded_bits, false, (1, 1), content, 3).coded(coding);
                    coded.deadzones = vec![adjustment; 7];
                    let options = options(2);
                    let bound = error_bounds(area, &[coded], &options)[0];
                    let missed = (bound + 0.51).floor() as usize;
                    let offsets = [offset];
                    let own = [Own::default()
                        .with_point_transform(transform)
                        .with_deadzone(Deadzone::Derived(adjustment))];
                    let part2 = Part2::default()
                        .with_dc_offsets(Offsets::Float32(&offsets))
                        .with_components(&own);
                    let planes = core::slice::from_ref(&plane);
                    let decoded = passed(area, planes, &options, part2).remove(0);
                    for (before, after) in plane
                        .values(&plane.samples)
                        .into_iter()
                        .zip(plane.values(&decoded))
                    {
                        let code = code(before);
                        let least = codes[code.saturating_sub(missed)].1;
                        let largest = codes[(code + missed).min(codes.len() - 1)].1;
                        assert!(
                            (least..=largest).contains(&after),
                            "{before} became {after}, not {least} to {largest}: {transform:?}"
                        );
                    }
                }
            }
        }
    }
}

/// Every precision that a point transform takes. The conversion to
/// sign-magnitude loses nothing. Nor does a straight line to as many bits, and
/// one to fewer loses half of what lies between two coded values.
#[test]
fn point_transforms_take_every_precision() {
    let grid = (21, 17);
    let line = [0, u32::MAX];
    for bits in 1..=32_u8 {
        for signed in [false, true] {
            // The planes of this file stop short of 32 bits.
            let samples: Vec<u8> = {
                let mut state = 0x9e37_79b9_u32;
                (0..grid.0 * grid.1)
                    .flat_map(|index| {
                        state ^= state << 13;
                        state ^= state >> 17;
                        state ^= state << 5;
                        let word = match index {
                            0 => 0,
                            1 => precision_scale(bits),
                            2 => 1 << (bits - 1),
                            3 => (1 << (bits - 1)) - 1,
                            _ => state & precision_scale(bits),
                        };
                        let unused = 32 - bits;
                        let word = if signed {
                            (((word << unused) as i32) >> unused) as u32
                        } else {
                            word
                        };
                        word.to_le_bytes().into_iter().take(bits.div_ceil(8).into())
                    })
                    .collect()
            };
            let mut plane = Plane::new(grid, 1, signed, (1, 1), Content::Smooth, 0);
            (plane.bits, plane.samples) = (bits, samples);
            let coded_bits = bits.clamp(2, 27);
            let line = Transform::Table(
                GeneralEncodePointTable::new(32, &line, coded_bits).with_coded_signed(signed),
            );
            let planes = core::slice::from_ref(&plane);
            let lost = 1_i64 << (bits.max(28) - 28);
            for (transform, lost) in [
                (Transform::SignMagnitude, 0),
                (line, if bits > 27 { lost } else { 0 }),
            ] {
                if bits > 27 && transform == Transform::SignMagnitude {
                    continue;
                }
                let own = [Own::default().with_point_transform(transform)];
                let part2 = Part2::default().with_components(&own);
                let decoded = passed(grid.into(), planes, &options(3), part2).remove(0);
                for (before, after) in plane
                    .values(&plane.samples)
                    .into_iter()
                    .zip(plane.values(&decoded))
                {
                    assert!(
                        (before - after).abs() <= lost,
                        "{bits} bits: {before} {after}"
                    );
                }
            }
        }
    }
}

const REFINED: GeneralEncodeHtPasses = GeneralEncodeHtPasses::Refinement;
const CODERS: [GeneralEncodeBlockCoder; 5] = [
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::HighThroughput(REFINED),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::Mixed(REFINED),
];

/// A trellis keeps to the error of its own quantisers, a step and a sixteenth
/// for each coefficient, at every depth, in both styles of QCD and at the
/// extremes of the samples' range.
#[test]
fn trellises_stay_within_their_error() {
    let grid = (37, 29);
    let own = [Own::default().with_trellis(true); 3];
    let part2 = Part2::default().with_components(&own);
    for (turn, bits) in [1, 2, 5, 8, 12, 16, 17, 21, 26_u8].into_iter().enumerate() {
        for signed in [false, true] {
            for exponent in [bits + 3, bits.max(3), bits.max(5) - 2, 3] {
                let steps: Vec<_> = (0..10).map(|band| step(exponent, 200 * band)).collect();
                for coding in [
                    Coding::Derived(step(exponent, 0x2a5)),
                    Coding::Expounded(steps),
                ] {
                    for content in CONTENTS {
                        let planes: Vec<_> = (0..3)
                            .map(|seed| {
                                let mut plane =
                                    Plane::new(grid, bits, signed, (1, 1), content, seed)
                                        .coded(coding.clone());
                                plane.trellis = true;
                                plane
                            })
                            .collect();
                        let options = options(3)
                            .with_component_transform(turn % 2 == 0)
                            .with_block_coder(CODERS[turn % CODERS.len()])
                            .with_code_block_exponents(4, 3);
                        let decoded = passed(grid.into(), &planes, &options, part2);
                        within_bounds(grid.into(), &planes, &options, &decoded);
                    }
                }
            }
        }
    }
}

/// Without decompositions the error of a sample is that of its coefficient:
/// 12.75 at most for a step of 12, at the ends of the samples' range too. Over
/// noise the squares are well below those of a scalar quantiser of that step.
#[test]
fn a_trellis_has_less_error_than_a_scalar_quantiser() {
    let area = Area::from((256, 16));
    let mut plane =
        Plane::new(area, 8, false, (1, 1), Content::Noise, 5).coded(Coding::Derived(step(5, 1024)));
    let ends = plane.samples.len() / 2;
    for (place, sample) in plane.samples[ends..].iter_mut().enumerate() {
        *sample = if place / 7 % 2 == 0 { 0 } else { 255 };
    }
    let planes = core::slice::from_ref(&plane);
    let errors = |own| {
        let own = [own];
        let part2 = Part2::default().with_components(&own);
        let decoded = passed(area, planes, &options(0), part2).remove(0);
        let pairs = plane.samples.iter().zip(decoded);
        let errors = pairs.map(|(one, other)| u32::from(one.abs_diff(other)));
        errors.collect::<Vec<_>>()
    };
    let squares = |errors: &[u32]| errors.iter().map(|error| error * error).sum::<u32>();
    let (scalar, trellis) = (
        errors(Own::default()),
        errors(Own::default().with_trellis(true)),
    );
    assert!(trellis.iter().all(|error| *error <= 13));
    let (scalar, trellis) = (squares(&scalar[..ends]), squares(&trellis[..ends]));
    assert!(trellis * 10 < scalar * 9, "{trellis} {scalar}");
}

/// Every extension, on components unlike in depth, sign, sampling and
/// transform, with every block coder, progression, tile-part division,
/// optional marker, layer and region of interest beside them.
#[test]
fn extensions_go_with_the_rest_of_the_encoder() {
    let area = Area {
        origin: (5, 3),
        size: (71, 58),
    };
    let steps = [step(12, 0), step(12, 3), step(13, 0), step(14, 9)];
    let identity = [0, 255];
    let table = Transform::Table(GeneralEncodePointTable::new(8, &identity, 11));
    let deadzones = [-9000, 0, 5000, 12000];
    let own = [
        Own::default().with_point_transform(Transform::SignMagnitude),
        Own::default().with_point_transform(table),
        Own::default().with_deadzone(Deadzone::Expounded(&deadzones)),
        Own::default(),
        Own::default()
            .with_point_transform(table)
            .with_trellis(true),
    ];
    let offsets = [-20, 900, 40, 7, 1000];
    let part2 = Part2::default()
        .with_dc_offsets(Offsets::Signed16(&offsets))
        .with_components(&own);
    let planes = [
        Plane::new(area, 10, true, (1, 1), Content::Noise, 1),
        Plane::new(area, 8, false, (2, 1), Content::Smooth, 2),
        Plane::new(area, 9, true, (1, 2), Content::Extremes, 3)
            .coded(Coding::Expounded(steps.to_vec())),
        Plane::new(area, 4, false, (2, 2), Content::Noise, 4),
        Plane::new(area, 8, false, (1, 2), Content::Extremes, 5).coded(Coding::Derived(step(8, 7))),
    ];
    let mask = vec![1; 71 * 58];
    let mut quantised = None;
    for coder in CODERS {
        for progression in PROGRESSIONS {
            for tile_parts in TILE_PARTS {
                let options = options(1)
                    .with_block_coder(coder)
                    .with_progression(progression)
                    .with_tile_parts(tile_parts)
                    .with_tile_size(33, 29)
                    .with_code_block_exponents(4, 3);
                let layers = GeneralEncodeLayers::Passes(&[2, 5, 255]);
                let markers = with(part2)
                    .with_quality_layers(layers)
                    .with_tile_part_lengths(true)
                    .with_packet_lengths(true)
                    .with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders);
                let codestream = marked(area, &planes, &options, &markers);
                let found = decoded(area, &planes, &codestream).unwrap();
                for lossless in [0, 1, 3] {
                    assert!(found[lossless] == planes[lossless].samples, "{options:?}");
                }
                // Every block coder codes the same indices.
                let found = [2, 4].map(|lossy| found[lossy].clone());
                assert!(found == *quantised.get_or_insert_with(|| found.clone()));

                // A region of interest changes no sample either.
                let mut regional = planes.to_vec();
                regional.truncate(1);
                let width = length(area.sampled((1, 1))[0]);
                let component =
                    GeneralEncodeComponent::new(10, true, &planes[0].samples, 2 * width)
                        .with_region(GeneralEncodeRegion::Mask {
                            samples: &mask,
                            stride_bytes: width,
                        });
                let components = [component];
                let image = GeneralEncodeImage::new(area.size.0, area.size.1, &components)
                    .with_origin(area.origin.0, area.origin.1);
                let part2 = Part2::default()
                    .with_dc_offsets(Offsets::Signed16(&offsets[..1]))
                    .with_components(&own[..1]);
                let codestream = encode_with_markers(&image, &options, &with(part2)).unwrap();
                let found = decoded(area, &regional, &codestream).unwrap();
                assert!(found[0] == planes[0].samples);
            }
        }
    }
}

/// An offset of half the range is the Part 1 level shift, which the same
/// samples without it decode like.
#[test]
fn half_the_range_is_the_level_shift() {
    let area = Area::from((40, 40));
    for coding in [Coding::Reversible, Coding::Derived(step(8, 77))] {
        let plane = Plane::new(area, 8, false, (1, 1), Content::Noise, 9).coded(coding);
        let planes = core::slice::from_ref(&plane);
        let part2 = Part2::default().with_dc_offsets(Offsets::Unsigned8(&[128]));
        let plain = round_trip(area, planes, &options(2));
        assert!(passed(area, planes, &options(2), part2) == plain);
    }
}

/// Every number of threads writes the same bytes, on tiles of their own and
/// on the code-blocks of one.
#[test]
fn threads_do_not_change_the_codestream() {
    let area = Area::from((600, 500));
    let curve = Transform::Gamma(GeneralEncodeGamma::new(GAMMA, 12));
    let own = [
        Own::default()
            .with_point_transform(curve)
            .with_deadzone(Deadzone::Derived(-7000)),
        Own::default()
            .with_point_transform(curve)
            .with_trellis(true),
        Own::default().with_point_transform(curve),
    ];
    let trellis = [Own::default().with_trellis(true); 3];
    let offsets = Part2::default().with_dc_offsets(Offsets::Float32(&[1000.5; 3]));
    let bent = with(offsets.with_components(&own));
    let rated = with(offsets.with_components(&trellis))
        .with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&[300, 2000]));
    let planes = [1, 2, 3].map(|seed| Plane::new(area, 10, false, (1, 1), Content::Noise, seed));
    let components = planes.each_ref().map(|plane| {
        GeneralEncodeComponent::new(10, false, &plane.samples, 1200)
            .with_quantization(GeneralEncodeQuantization::ScalarDerived(step(12, 0)))
    });
    let image = GeneralEncodeImage::new(600, 500, &components);
    for options in [options(3), options(3).with_tile_size(150, 250)] {
        let options = options.with_component_transform(true);
        for markers in [&bent, &rated] {
            let encode = |threads| {
                let control = GeneralEncodeControl::default().with_max_threads(threads);
                encode_with_control(&image, &options, markers, &control).unwrap()
            };
            let one = encode(1);
            for threads in [2, 3, 7] {
                assert!(encode(threads) == one, "{threads} threads");
            }
        }
    }
}
