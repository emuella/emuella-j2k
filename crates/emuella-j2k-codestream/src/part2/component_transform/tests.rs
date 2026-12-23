//! Component transforms of synthetic codestreams, against values worked by
//! hand or by the plain arithmetic of each test from the codestream
//! components, which a decode of the same tiles without Part 2 signalling
//! returns.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::general_part1::GeneralPart1Control;
use crate::general_part1_fixture::{
    SyntheticComponent, SyntheticSpec, SyntheticTileOverride, encode, synthetic_component,
};
use crate::part2_fixture::*;
use crate::source::SliceSource;
use crate::{
    CodestreamError, DecodedImage, GeneralPart1Request, GeneralPart1Source, Part1SourceIndexLimits,
    ReferenceGridRect, Result, SizMarker, UnsupportedConstruct, inspect_part1_source,
};

mod dependency;
mod selection;
mod wavelet;

fn open(bytes: &[u8]) -> Result<GeneralPart1Source<SliceSource<'_>>> {
    GeneralPart1Source::open(SliceSource::new(bytes), Part1SourceIndexLimits::default())
}

fn decode(bytes: &[u8]) -> Result<Vec<Vec<i64>>> {
    decode_request(bytes, GeneralPart1Request::default())
}

fn decode_request(bytes: &[u8], request: GeneralPart1Request<'_>) -> Result<Vec<Vec<i64>>> {
    let source = open(bytes)?;
    let image = source
        .decode(request, GeneralPart1Control::default())?
        .unwrap();
    Ok(values(
        source.admission().image_siz(),
        request.components,
        &image,
    ))
}

/// The samples of each component of `image`.
fn values(siz: &SizMarker, components: Option<&[u16]>, image: &DecodedImage) -> Vec<Vec<i64>> {
    let all = (0..siz.component_count()).collect::<Vec<_>>();
    image
        .components
        .iter()
        .zip(components.unwrap_or(&all))
        .map(|(decoded, index)| {
            let component = siz.components[usize::from(*index)];
            let bytes = usize::from(component.bits_per_sample.div_ceil(8));
            decoded
                .samples
                .chunks_exact(bytes)
                .map(|sample| {
                    let mut wide = [0_u8; 8];
                    wide[..bytes].copy_from_slice(sample);
                    if component.signed && sample[bytes - 1] & 0x80 != 0 {
                        wide[bytes..].fill(0xff);
                    }
                    i64::from_le_bytes(wide)
                })
                .collect()
        })
        .collect()
}

/// A 5-3 codestream of constant signed 12-bit components, whose samples a
/// decode reconstructs exactly.
fn constants(samples: &[i64]) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(5, 4);
    spec.decomposition_levels = 1;
    let components = samples
        .iter()
        .map(|sample| SyntheticComponent {
            bits_per_sample: 12,
            signed: true,
            samples: vec![*sample; 20],
        })
        .collect::<Vec<_>>();
    encode(&spec, &components)
}

/// Check that every sample of component `n` is `expected[n]`.
#[track_caller]
fn assert_constants(bytes: &[u8], expected: &[i64]) {
    let decoded = decode(bytes).unwrap();
    assert_eq!(
        decoded,
        expected
            .iter()
            .map(|sample| vec![*sample; 20])
            .collect::<Vec<_>>()
    );
}

/// One stage of one collection over components `0..inputs` and `0..outputs`.
fn single(reversible: bool, inputs: u16, outputs: u16, array: u8, offsets: u8) -> Vec<Segment> {
    let inputs = (0..inputs).collect::<Vec<_>>();
    let outputs = (0..outputs).collect::<Vec<_>>();
    let collection = if reversible {
        Collection::reversible(&inputs, &outputs, array, offsets)
    } else {
        Collection::irreversible(&inputs, &outputs, array, offsets)
    };
    vec![(MCC, mcc(1, &[collection])), (MCO, mco(&[1]))]
}

fn main(depths: &[(u8, bool)], rest: &[Segment]) -> Vec<Segment> {
    let mut segments = vec![(CBD, cbd(depths))];
    segments.extend_from_slice(rest);
    segments
}

fn matrix(index: u8, elements: &[f64]) -> Segment {
    (MCT, mct(DECORRELATION, index, Elements::F64(elements)))
}

fn integers(index: u8, elements: &[i32]) -> Segment {
    (MCT, mct(DECORRELATION, index, Elements::I32(elements)))
}

fn offsets(index: u8, elements: &[i16]) -> Segment {
    (MCT, mct(OFFSET, index, Elements::I16(elements)))
}

/// Four signed components in tiles, over several levels and layers.
fn image(irreversible: bool) -> (SyntheticSpec, Vec<SyntheticComponent>) {
    let mut spec = SyntheticSpec::new(45, 38);
    spec.tile_size = Some((24, 20));
    spec.decomposition_levels = 2;
    spec.code_block_exponents = (3, 3);
    spec.layers = 2;
    spec.irreversible = irreversible;
    let components = (0..4)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(9, true, width, height, 40 + index as u32)
        })
        .collect();
    (spec, components)
}

/// The value of `row` over the inputs at one position, rounded to an integer
/// with ties to even and clipped to a component of `depth`.
fn combine(row: &[f64], offset: f64, inputs: &[i64], depth: (u8, bool)) -> i64 {
    let sum = row
        .iter()
        .zip(inputs)
        .map(|(element, input)| element * *input as f64)
        .sum::<f64>();
    clip((sum + offset).round_ties_even() as i64, depth)
}

fn clip(sample: i64, (bits, signed): (u8, bool)) -> i64 {
    if signed {
        sample.clamp(-(1 << (bits - 1)), (1 << (bits - 1)) - 1)
    } else {
        sample.clamp(0, (1 << bits) - 1)
    }
}

/// Every position of `planes` as one vector.
fn positions(planes: &[Vec<i64>]) -> impl Iterator<Item = Vec<i64>> + '_ {
    (0..planes[0].len()).map(|at| planes.iter().map(|plane| plane[at]).collect())
}

#[track_caller]
fn refused(bytes: &[u8]) -> (UnsupportedConstruct, &'static str) {
    match open(bytes).err() {
        Some(CodestreamError::Unsupported {
            construct, message, ..
        }) => (construct, message),
        other => panic!("not refused by name: {other:?}"),
    }
}

#[track_caller]
fn rejected(bytes: &[u8]) -> &'static str {
    match open(bytes).err() {
        Some(CodestreamError::InvalidMarker { message, .. }) => message,
        other => panic!("not rejected: {other:?}"),
    }
}

/// Equation J-2 with more outputs than inputs:
/// 10 − 2 + 100 = 108, 2.5 + 4 + 3 = 9.5, whose tie rounds to 10, and
/// 20 − 0 − 7 = 13.
#[test]
fn an_irreversible_matrix_matches_values_worked_by_hand() {
    let coded = constants(&[10, -4]);
    let array = [1.0, 0.5, 0.25, -1.0, 2.0, 0.0];
    let mut segments = main(&[(8, false); 3], &single(false, 2, 3, 7, 9));
    segments.extend([matrix(7, &array), offsets(9, &[100, 3, -7])]);
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[108, 10, 13],
    );

    // The same array in the narrower element types, and fewer outputs than
    // inputs.
    for elements in [
        Elements::F32(&[1.0, 0.5, 0.25, -1.0, 2.0, 0.0]),
        Elements::F64(&array),
    ] {
        let mut segments = main(&[(8, false); 3], &single(false, 2, 3, 7, 0));
        segments.push((MCT, mct(DECORRELATION, 7, elements)));
        let bytes = with_component_transforms(&coded, &segments, &[]);
        assert_constants(&bytes, &[8, 6, 20]);
    }
    for elements in [Elements::I16(&[3, 2]), Elements::I32(&[3, 2])] {
        let mut segments = main(&[(12, true)], &single(false, 2, 1, 7, 0));
        segments.push((MCT, mct(DECORRELATION, 7, elements)));
        assert_constants(&with_component_transforms(&coded, &segments, &[]), &[22]);
    }
}

/// Equations J-4 to J-6 for C = (20, −7, 50):
///
/// - S₀ = 2·20 + 3·(−7) + 4/2 = 21, so P₂ = 50 − ⌊21/4⌋ = 45;
/// - S₁ = 1·20 − 5·45 + 8/2 = −201, so P₁ = −7 − ⌊−201/8⌋ = 19;
/// - S₂ = 3·19 − 6·45 + 16/2 = −205, so P₀ = 20 − ⌊−205/16⌋ = 33;
/// - S₃ = 7·33 − 9·19 + 8/2 = 64, so P₂ = −(45 − ⌊64/8⌋) = −37.
#[test]
fn a_reversible_array_matches_values_worked_by_hand() {
    let coded = constants(&[20, -7, 50]);
    let array = [2, 3, 4, 1, 8, -5, 16, 3, -6, 7, -9, -8];
    let mut segments = main(&[(8, true); 3], &single(true, 3, 3, 1, 1));
    segments.extend([integers(1, &array), offsets(1, &[100, 0, 40])]);
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[127, 19, 3],
    );
    segments[0] = (CBD, cbd(&[(9, true); 3]));
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[133, 19, 3],
    );
    segments[1] = single(true, 3, 3, 1, 0).remove(0);
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[33, 19, -37],
    );

    // One component: the first step divides nothing but its own rounding
    // term, and the last one negates.
    let mut segments = main(&[(8, true)], &single(true, 1, 1, 1, 0));
    segments.push(integers(1, &[2, -1]));
    assert_constants(
        &with_component_transforms(&constants(&[20]), &segments, &[]),
        &[-20],
    );
}

/// The steps that undo Equations J-5 and J-4, in that order.
fn lift_forward(array: &[i64], samples: &mut [i64]) {
    let count = samples.len();
    let row = |step: usize| &array[step * count..][..count];
    let sum = |samples: &[i64], step: usize, target: usize| {
        let others = (0..count)
            .filter(|other| *other != target)
            .map(|other| row(step)[other] * samples[other])
            .sum::<i64>();
        let divisor = row(step)[target].abs();
        (others + divisor / 2).div_euclid(divisor)
    };
    let last = count - 1;
    let adjustment = sum(samples, count, last);
    samples[last] = samples[last] * row(count)[last].signum() + adjustment;
    for step in (0..count).rev() {
        let target = last - step;
        samples[target] += sum(samples, step, target);
    }
}

#[test]
fn a_reversible_array_restores_what_its_forward_steps_took() {
    let (spec, _) = image(false);
    let array = [
        3, -5, 7, 16, 11, 0, 32, -9, -4, 64, 21, 30, 8, 1, -3, 6, 13, -2, 5, -4_i64,
    ];
    let originals = (0..4)
        .map(|index| synthetic_component(8, false, 45, 38, 90 + index).samples)
        .collect::<Vec<_>>();
    let mut coded = vec![Vec::new(); 4];
    for mut samples in positions(&originals) {
        samples.iter_mut().for_each(|sample| *sample -= 128);
        lift_forward(&array, &mut samples);
        for (plane, sample) in coded.iter_mut().zip(samples) {
            plane.push(sample);
        }
    }
    let components = coded
        .into_iter()
        .map(|samples| SyntheticComponent {
            bits_per_sample: 16,
            signed: true,
            samples,
        })
        .collect::<Vec<_>>();
    let mut segments = main(&[(8, false); 4], &single(true, 4, 4, 3, 4));
    segments.push(integers(3, &array.map(|element| element as i32)));
    segments.push(offsets(4, &[128; 4]));
    let bytes = with_component_transforms(&encode(&spec, &components), &segments, &[]);
    assert_eq!(decode(&bytes).unwrap(), originals);
}

/// Two stages that hand over seven intermediate components, of which the
/// first stage leaves 1 and 4 null, and an image component that no
/// collection fills.
#[test]
fn stages_apply_in_order_and_read_null_components_as_zero() {
    let coded = constants(&[30, 5, -8]);
    let stage_one = mcc(
        9,
        &[
            Collection::irreversible(&[2, 0], &[0, 2], 1, 0),
            Collection::null(&[1], &[3]),
            Collection::null(&[0, 1], &[6, 5]),
        ],
    );
    let stage_two = mcc(
        4,
        &[
            // (22, 38) from the matrix, the null component 1 and 5.
            Collection::irreversible(&[0, 1, 2, 3], &[4, 0], 2, 3),
            Collection::reversible(&[4, 5], &[1, 2], 0, 4),
            Collection::null(&[6], &[5]),
        ],
    );
    let segments = main(
        &[
            (8, false),
            (8, false),
            (8, false),
            (8, false),
            (9, true),
            (8, false),
        ],
        &[
            (MCC, stage_one),
            (MCC, stage_two),
            (MCO, mco(&[9, 4])),
            matrix(1, &[1.0, 1.0, -1.0, 1.0]),
            matrix(2, &[1.0, 100.0, 2.0, 3.0, 1.0, 100.0, -1.0, 1.0]),
            offsets(3, &[-200, 50]),
            offsets(4, &[60, 70]),
        ],
    );
    let bytes = with_component_transforms(&coded, &segments, &[]);
    // 22 + 76 + 15 − 200 = −87 and 22 − 38 + 5 + 50 = 39.
    assert_constants(&bytes, &[39, 60, 75, 0, -87, 30]);

    // The order in MCO is that of application: the second stage alone reads
    // seven components, which the codestream does not have.
    let mut swapped = segments;
    swapped[3] = (MCO, mco(&[4, 9]));
    assert_eq!(
        rejected(&with_component_transforms(&coded, &swapped, &[])),
        "a component collection reads a component beyond those available to its stage"
    );
}

/// An array of 1s outside the square part of a null irreversible
/// transformation is still an identity.
#[test]
fn a_null_array_is_an_identity_of_any_shape() {
    let coded = constants(&[30, 5]);
    let mut segments = main(&[(8, false); 3], &single(false, 2, 3, 0, 1));
    segments.push(offsets(1, &[1, 2, 3]));
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[31, 7, 3],
    );
    let segments = main(&[(8, false); 3], &single(false, 2, 3, 0, 0));
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[30, 5, 0],
    );
    let mut segments = main(&[(8, false)], &single(false, 2, 1, 0, 1));
    segments.push(offsets(1, &[9]));
    assert_constants(&with_component_transforms(&coded, &segments, &[]), &[39]);
}

/// The offsets replace the DC level shift of the codestream components, and
/// samples are clipped to the depths and signs of CBD alone.
#[test]
fn image_components_take_the_depths_of_cbd_without_a_level_shift() {
    let mut spec = SyntheticSpec::new(5, 4);
    spec.decomposition_levels = 1;
    let component = |sample| SyntheticComponent {
        bits_per_sample: 8,
        signed: false,
        samples: vec![sample; 20],
    };
    let coded = encode(&spec, &[component(200), component(10)]);
    let mut segments = main(&[(8, true), (8, true)], &single(true, 2, 2, 0, 0));
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[72, -118],
    );
    segments[1] = single(true, 2, 2, 0, 1).remove(0);
    segments.push(offsets(1, &[128, 128]));
    segments[0] = (CBD, cbd(&[(8, false), (8, false)]));
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[200, 10],
    );

    // 72·20000 = 1440000, and −118·20000 = −2360000.
    let mut segments = main(&[(8, false); 2], &single(false, 2, 2, 1, 0));
    segments.push(matrix(1, &[20000.0, 0.0, 0.0, 20000.0]));
    for (depths, expected) in [
        ([(24, true), (24, true)], [1_440_000, -2_360_000]),
        ([(22, true), (22, true)], [1_440_000, -2_097_152]),
        ([(20, false), (32, false)], [1_048_575, 0]),
        ([(32, false), (32, true)], [1_440_000, -2_360_000]),
        ([(1, false), (1, true)], [1, -1]),
    ] {
        segments[0] = (CBD, cbd(&depths));
        assert_constants(
            &with_component_transforms(&coded, &segments, &[]),
            &expected,
        );
    }
    segments[0] = (CBD, cbd(&[(33, false), (8, false)]));
    assert_eq!(
        refused(&with_component_transforms(&coded, &segments, &[])).0,
        UnsupportedConstruct::SamplePrecision
    );
}

/// Each tile applies the MCT, MCC and MCO definitions of its own first
/// tile-part header before those of the main header.
#[test]
fn tile_headers_override_arrays_collections_and_order() {
    let mut spec = SyntheticSpec::new(12, 8);
    spec.tile_size = Some((2, 8));
    spec.decomposition_levels = 1;
    let components = [40, 3].map(|sample| SyntheticComponent {
        bits_per_sample: 8,
        signed: true,
        samples: vec![sample; 96],
    });
    let coded = encode(&spec, &components);
    let pair = [0, 1];
    let mut segments = main(&[(8, true); 2], &single(false, 2, 2, 1, 1));
    segments.extend([
        matrix(1, &[1.0, 1.0, 1.0, -1.0]),
        offsets(1, &[10, 20]),
        (MCC, mcc(2, &[Collection::null(&pair, &[1, 0])])),
    ]);
    let tiles = [
        (1, vec![offsets(1, &[0, 5])]),
        (2, vec![matrix(1, &[0.5, 0.0, 0.0, 2.0])]),
        (3, vec![(MCC, mcc(1, &[Collection::null(&pair, &pair)]))]),
        (4, vec![(MCO, mco(&[1, 2]))]),
        (5, vec![(MCO, mco(&[]))]),
    ];
    let bytes = with_component_transforms(&coded, &segments, &tiles);
    let expected = [(53, 57), (43, 42), (30, 26), (40, 3), (57, 53), (40, 3)];
    let decoded = decode(&bytes).unwrap();
    for (at, (first, second)) in decoded[0].iter().zip(&decoded[1]).enumerate() {
        assert_eq!((*first, *second), expected[at % 12 / 2], "position {at}");
    }
}

/// A tile whose MCO names no stage keeps the codestream components, with
/// their DC level shift, and is refused where CBD describes them otherwise.
#[test]
fn a_tile_without_stages_needs_image_components_like_the_coded_ones() {
    let mut spec = SyntheticSpec::new(8, 4);
    spec.tile_size = Some((4, 4));
    spec.decomposition_levels = 1;
    let component = |sample| SyntheticComponent {
        bits_per_sample: 8,
        signed: false,
        samples: vec![sample; 32],
    };
    let coded = encode(&spec, &[component(200), component(10)]);
    let mut segments = main(&[(8, false); 2], &single(true, 2, 2, 0, 0));
    let tiles = [(1, vec![(MCO, mco(&[]))])];
    let decoded = decode(&with_component_transforms(&coded, &segments, &tiles)).unwrap();
    assert_eq!(decoded[0][..8], [72, 72, 72, 72, 200, 200, 200, 200]);
    assert_eq!(decoded[1][..8], [0, 0, 0, 0, 10, 10, 10, 10]);
    for depths in [
        &[(8, false), (9, false)][..],
        &[(8, true); 2],
        &[(8, false)],
    ] {
        segments[0] = (CBD, cbd(depths));
        let outputs = (0..depths.len() as u16).collect::<Vec<_>>();
        segments[1] = (
            MCC,
            mcc(1, &[Collection::irreversible(&[0, 1], &outputs, 0, 0)]),
        );
        assert_eq!(
            refused(&with_component_transforms(&coded, &segments, &tiles)).1,
            "a tile without a component transform is decoded only where CBD describes the codestream components as SIZ does"
        );
    }
}

/// Integer inputs of an irreversible matrix over every request shape, against
/// the codestream components of the same request.
#[test]
fn requests_return_what_the_same_codestream_components_give() {
    let (mut spec, _) = image(false);
    spec.sampling = vec![(1, 1), (2, 1), (1, 1), (2, 1)];
    spec.image_origin = (3, 2);
    spec.tile_origin = (1, 1);
    let components = (0..4)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(9, true, width, height, 40 + index as u32)
        })
        .collect::<Vec<_>>();
    let coded = encode(&spec, &components);
    let rows = [
        [0.75, -0.5],
        [1.25, 0.125],
        [-0.375, 1.5],
        [0.5, 0.5],
        [1.0, -1.0],
    ];
    let shifts = [3_i16, 200, 0, -20, 256];
    let depths = [(9, true), (10, false), (8, true), (9, true), (10, false)];
    // Image components 0, 2 and 4 come from codestream components 2 and 0,
    // and the others, with half the columns, from 1 and 3.
    let pick = |outputs: [usize; 5], count: usize| {
        outputs[..count]
            .iter()
            .flat_map(|output| rows[*output])
            .collect::<Vec<_>>()
    };
    let collections = [
        Collection::irreversible(&[2, 0], &[4, 0, 2], 1, 1),
        Collection::irreversible(&[1, 3], &[1, 3], 2, 2),
    ];
    let segments = main(
        &depths,
        &[
            matrix(1, &pick([4, 0, 2, 0, 0], 3)),
            matrix(2, &pick([1, 3, 0, 0, 0], 2)),
            offsets(1, &[shifts[4], shifts[0], shifts[2]]),
            offsets(2, &[shifts[1], shifts[3]]),
            (MCC, mcc(6, &collections)),
            (MCO, mco(&[6])),
        ],
    );
    let bytes = with_component_transforms(&coded, &segments, &[]);
    let source = open(&bytes).unwrap();
    let siz = source.admission().image_siz().clone();
    assert_eq!(
        siz.components
            .iter()
            .map(|component| (
                component.bits_per_sample,
                component.signed,
                component.horizontal_separation
            ))
            .collect::<Vec<_>>(),
        [
            (9, true, 1),
            (10, false, 2),
            (8, true, 1),
            (9, true, 2),
            (10, false, 1)
        ]
    );
    let region = |x0, y0, x1, y1| Some(ReferenceGridRect::new(x0, y0, x1, y1).unwrap());
    for selection in [None, Some(&[3_u16, 0, 2][..]), Some(&[1]), Some(&[4, 2])] {
        for (discard_levels, region) in [
            (0, None),
            (2, None),
            (0, region(20, 9, 41, 27)),
            (1, region(7, 5, 30, 40)),
            (0, region(4, 3, 6, 4)),
        ] {
            let request = GeneralPart1Request {
                components: selection,
                discard_levels,
                region,
                ..Default::default()
            };
            let inputs = decode_request(
                &coded,
                GeneralPart1Request {
                    components: None,
                    ..request
                },
            )
            .unwrap();
            let expected = selection
                .unwrap_or(&[0, 1, 2, 3, 4])
                .iter()
                .map(|output| {
                    let output = usize::from(*output);
                    let pair = if output % 2 == 0 { [2, 0] } else { [1, 3] };
                    positions(&pair.map(|input: usize| inputs[input].clone()))
                        .map(|samples| {
                            combine(
                                &rows[output],
                                f64::from(shifts[output]),
                                &samples,
                                depths[output],
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            for threads in [1, 4] {
                let decoded = source
                    .decode(
                        request,
                        GeneralPart1Control {
                            threads,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    values(&siz, selection, &decoded),
                    expected,
                    "{request:?} on {threads} threads"
                );
                let first = usize::from(selection.map_or(0, |selection| selection[0]));
                assert_eq!((decoded.bits_per_sample, decoded.signed), depths[first]);
            }
        }
    }
    let inspection = inspect_part1_source(&SliceSource::new(&bytes)).unwrap();
    assert_eq!(inspection, source.inspect().unwrap());
    assert_eq!(inspection.components.len(), 5);
    assert_eq!(inspection.components[1].horizontal_separation, 2);
    assert_eq!(inspection.components[1].width, 22);
}

/// A tile large enough to share its transform among threads.
#[test]
fn threads_share_a_transform_without_changing_it() {
    let mut spec = SyntheticSpec::new(300, 250);
    spec.decomposition_levels = 1;
    let components = (0..3)
        .map(|index| synthetic_component(8, true, 300, 250, index))
        .collect::<Vec<_>>();
    let array = [2, 3, 4, 1, 8, -5, 16, 3, -6, 7, -9, -8];
    let mut segments = main(&[(12, true); 3], &single(true, 3, 3, 1, 0));
    segments.push(integers(1, &array));
    let bytes = with_component_transforms(&encode(&spec, &components), &segments, &[]);
    let source = open(&bytes).unwrap();
    let decode = |threads| {
        source
            .decode(
                GeneralPart1Request::default(),
                GeneralPart1Control {
                    threads,
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap()
    };
    let serial = decode(1);
    assert_eq!(decode(3), serial);
    let mut restored = values(source.admission().image_siz(), None, &serial);
    let array = array.map(i64::from);
    let originals = components
        .iter()
        .map(|component| component.samples.clone())
        .collect::<Vec<_>>();
    for at in 0..originals[0].len() {
        let mut samples = [restored[0][at], restored[1][at], restored[2][at]];
        lift_forward(&array, &mut samples);
        for (plane, sample) in restored.iter_mut().zip(samples) {
            plane[at] = sample;
        }
    }
    assert_eq!(restored, originals);
}

/// The 9-7 transform leaves real samples, which reach the matrix unrounded.
#[test]
fn irreversible_components_reach_the_matrix_as_real_samples() {
    let (spec, components) = image(true);
    let coded = encode(&spec, &components);
    let rows = [[0.5, -0.25, 1.0, 0.0], [0.125, 0.75, 0.0, -0.5]];
    let mut segments = main(&[(12, true); 2], &single(false, 4, 2, 1, 1));
    segments.push(matrix(1, rows.as_flattened()));
    segments.push(offsets(1, &[70, -30]));
    let decoded = decode(&with_component_transforms(&coded, &segments, &[])).unwrap();
    // Every codestream component is within one of its own reconstruction by
    // Part 1, which rounds it to an integer.
    let rounded = decode(&coded).unwrap();
    for (at, samples) in positions(&rounded).enumerate() {
        for ((row, offset), output) in rows.iter().zip([70.0, -30.0]).zip(&decoded) {
            let near = combine(row, offset, &samples, (12, true));
            let slack = row.iter().map(|element: &f64| element.abs()).sum::<f64>() / 2.0 + 1.0;
            assert!((output[at] - near).abs() as f64 <= slack, "position {at}");
        }
    }
    // A gain of 1024 shows more than an integer sample could hold.
    let identity = [1024.0, 0.0, 0.0, 0.0];
    let mut segments = main(&[(24, true)], &single(false, 4, 1, 1, 0));
    segments.push(matrix(1, &identity));
    let scaled = decode(&with_component_transforms(&coded, &segments, &[])).unwrap();
    assert!(scaled[0].iter().any(|sample| sample % 1024 != 0));
    for (scaled, rounded) in scaled[0].iter().zip(&rounded[0]) {
        assert!((scaled - rounded * 1024).abs() <= 520);
    }
}

/// Tiles whose components differ in wavelet transform each get the plan that
/// their samples need, and a reversible collection takes only integers.
#[test]
fn wavelets_may_differ_between_components_and_tiles() {
    let (mut spec, components) = image(false);
    let mut lossy = spec.clone();
    lossy.irreversible = true;
    let mut tile = SyntheticTileOverride::new(1, lossy.clone());
    tile.component_coding = vec![(3, lossy)];
    spec.tile_overrides = vec![tile];
    let coded = encode(&spec, &components);
    let collections = |reversible| {
        [
            Collection::reversible(&[0, 1, 2], &[2, 1, 0], 0, 1),
            Collection {
                reversible,
                ..Collection::irreversible(&[3], &[3], 0, 2)
            },
        ]
    };
    let mut segments = main(
        &[(10, true); 4],
        &[
            (MCC, mcc(1, &collections(false))),
            (MCO, mco(&[1])),
            offsets(1, &[1, 2, 3]),
            offsets(2, &[-4]),
        ],
    );
    let decoded = decode(&with_component_transforms(&coded, &segments, &[])).unwrap();
    let rounded = decode(&coded).unwrap();
    for (output, input, offset) in [(0, 2, 3), (1, 1, 2), (2, 0, 1)] {
        let shifted = rounded[input]
            .iter()
            .map(|sample| sample + offset)
            .collect::<Vec<_>>();
        assert_eq!(decoded[output], shifted);
    }
    for (decoded, rounded) in decoded[3].iter().zip(&rounded[3]) {
        assert!((decoded - (rounded - 4)).abs() <= 1);
    }
    segments[1] = (MCC, mcc(1, &collections(true)));
    assert_eq!(
        refused(&with_component_transforms(&coded, &segments, &[])).1,
        "a reversible component transform of irreversibly transformed samples is not defined"
    );
}

#[test]
fn ht_code_blocks_may_carry_component_transforms() {
    let (mut spec, components) = image(false);
    spec.layers = 1;
    spec.code_block_style = 0x40;
    let coded = encode(&spec, &components);
    let segments = main(&[(9, true); 4], &single(true, 4, 4, 0, 0));
    let bytes = with_component_transforms(&coded, &segments, &[]);
    let originals = components
        .iter()
        .map(|component| component.samples.clone())
        .collect::<Vec<_>>();
    assert_eq!(decode(&bytes).unwrap(), originals);
}

/// Every contradiction or gap in the segments that a tile uses.
#[test]
fn ill_formed_transforms_are_rejected_by_marker() {
    let coded = constants(&[1, 2, 3]);
    let depths = [(8, true); 3];
    let all = [0, 1, 2];
    let good = [2, 3, 4, 1, 8, -5, 16, 3, -6, 7, -9, -8];
    let with =
        |segments: &[Segment]| with_component_transforms(&coded, &main(&depths, segments), &[]);
    let array = |elements: &[i32]| {
        let mut segments = single(true, 3, 3, 1, 0);
        segments.push(integers(1, elements));
        with(&segments)
    };
    assert!(open(&array(&good)).is_ok());
    let lifting_count = "a reversible decorrelation array must hold one row more than its collection has components, and as many columns";
    let power = "a reversible decorrelation step must divide by a power of two";
    let replace = |at: usize, element: i32| {
        let mut elements = good;
        elements[at] = element;
        array(&elements)
    };
    let mut cases: Vec<(Vec<u8>, &str)> = vec![
        (array(&good[..9]), lifting_count),
        (array(&[&good[..], &[1; 3]].concat()), lifting_count),
        (replace(2, 0), power),
        (replace(4, -8), power),
        (replace(6, 12), power),
        (replace(11, 0), power),
        (replace(11, i32::MAX), power),
    ];
    assert!(open(&replace(11, i32::MIN)).is_ok());

    let mut real = single(true, 3, 3, 1, 0);
    real.push(matrix(1, &[1.0; 12]));
    cases.push((
        with(&real),
        "a reversible component transform needs integer array elements",
    ));
    let mut real = single(true, 3, 3, 0, 1);
    real.push((MCT, mct(OFFSET, 1, Elements::F32(&[1.0; 3]))));
    cases.push((
        with(&real),
        "a reversible component transform needs integer array elements",
    ));
    for value in [f64::NAN, f64::INFINITY] {
        let mut infinite = single(false, 3, 3, 1, 0);
        infinite.push(matrix(1, &[value; 9]));
        cases.push((with(&infinite), "an MCT array element is not finite"));
    }
    let mut short = single(false, 3, 3, 1, 0);
    short.push(matrix(1, &[1.0; 8]));
    cases.push((
        with(&short),
        "an irreversible decorrelation array must hold one element for each pair of an output and an input",
    ));
    let mut short = single(false, 3, 3, 0, 1);
    short.push(offsets(1, &[1; 4]));
    cases.push((
        with(&short),
        "an offset array must hold one element for each output of its collection",
    ));
    // An array of another type does not answer to the index.
    let mut absent = single(false, 3, 3, 1, 0);
    absent.push(offsets(1, &[1; 3]));
    cases.push((
        with(&absent),
        "the marker segment refers to an index that no applicable header defines",
    ));
    let stage =
        |collections: &[Collection<'_>]| with(&[(MCC, mcc(1, collections)), (MCO, mco(&[1]))]);
    cases.extend([
        (
            stage(&[Collection::null(&[0, 1], &[0, 1])]),
            "every component available to a transformation stage must be the input of a collection",
        ),
        (
            stage(&[Collection::null(&all, &[0, 1, 3])]),
            "a component collection writes a component beyond those that the next stage or CBD declares",
        ),
        (
            stage(&[Collection::null(&[0, 1, 2, 3], &[0, 1, 2, 3])]),
            "a component collection reads a component beyond those available to its stage",
        ),
        (
            with(&[
                (MCC, mcc(1, &[Collection::null(&all, &all)])),
                (MCC, mcc(2, &[Collection::null(&[0, 1], &[0, 1])])),
                (MCO, mco(&[1, 2])),
            ]),
            "a component collection writes a component beyond those that the next stage or CBD declares",
        ),
        (
            with(&single(true, 3, 3, 0, 0)[..1]),
            "COD selects Part 2 component transforms, but no MCO marker segment applies to the tile",
        ),
    ]);
    for (bytes, message) in cases {
        assert_eq!(rejected(&bytes), message);
    }
}

#[test]
fn transforms_without_a_decoder_are_refused_where_a_tile_uses_them() {
    let coded = constants(&[1, 2, 3]);
    let all = [0, 1, 2];
    let segments = main(
        &[(8, true); 3],
        &[
            (ATK, kernel(2, false)),
            (MCC, mcc(1, &[Collection::wavelet(&all, 2, 1, 0)])),
            (MCO, mco(&[1])),
        ],
    );
    // ATK needs a capability of its own in Rsiz, and is refused before the
    // stage that uses its kernel, for Annex H has no decoder.
    let mut bytes = with_selected_component_transforms(&coded, 4, &segments, &[]);
    bytes[7] |= 0x40;
    assert_eq!(
        refused(&bytes),
        (
            UnsupportedConstruct::Part2Capabilities,
            "a Part 2 arbitrary transformation kernel (ISO/IEC 15444-2 Annex H) is not implemented"
        )
    );
    // A definition that no stage names changes nothing.
    let segments = main(
        &[(8, true); 3],
        &[
            (MCC, mcc(1, &[Collection::reversible(&all, &all, 0, 9)])),
            (MCC, mcc(2, &[Collection::null(&all, &all)])),
            (MCO, mco(&[2])),
            offsets(9, &[1, 2, 3]),
        ],
    );
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[1, 2, 3],
    );

    // CAP that declares a part other than 2 and 15.
    let mut capable = with_component_transforms(&coded, &segments, &[]);
    let siz_end = 4 + usize::from(u16::from_be_bytes([capable[4], capable[5]]));
    capable.splice(siz_end..siz_end, [0xff, 0x50, 0, 8, 0x40, 0, 0, 0, 0x40, 0]);
    assert_constants(&capable, &[1, 2, 3]);
    capable[siz_end + 4] = 0x20;
    assert_eq!(
        refused(&capable),
        (
            UnsupportedConstruct::MarkerSegment,
            "capability and profile declarations are outside the general Part 1 path"
        )
    );

    // COD selects no kind of transform, or not the kind that a stage holds.
    // A stage that only moves components belongs to either.
    let mut bytes = with_component_transforms(&coded, &segments, &[]);
    let cod = bytes
        .windows(2)
        .position(|marker| marker == COD.to_be_bytes())
        .unwrap();
    for transform in [4, 6] {
        bytes[cod + 8] = transform;
        assert_constants(&bytes, &[1, 2, 3]);
    }
    bytes[cod + 8] = 0;
    assert_eq!(
        refused(&bytes).1,
        "transformation stages for a tile whose COD selects no Part 2 component transform are ambiguous"
    );
    for (selected, collection) in [
        (4, Collection::reversible(&all, &all, 0, 1)),
        (2, Collection::wavelet(&all, 1, 1, 0)),
    ] {
        let segments = main(
            &[(8, true); 3],
            &[
                (MCC, mcc(1, &[collection])),
                (MCO, mco(&[1])),
                offsets(1, &[1, 2, 3]),
            ],
        );
        let bytes = with_selected_component_transforms(&coded, selected, &segments, &[]);
        assert_eq!(refused(&bytes).1, super::KIND_REFUSAL);
        let bytes = with_selected_component_transforms(&coded, 6, &segments, &[]);
        assert!(open(&bytes).is_ok());
    }
}

#[test]
fn null_image_components_need_one_sampling() {
    let mut spec = SyntheticSpec::new(8, 8);
    spec.decomposition_levels = 1;
    spec.sampling = vec![(1, 1), (2, 2)];
    let components = [64, 16].map(|samples| SyntheticComponent {
        bits_per_sample: 8,
        signed: true,
        samples: vec![7; samples],
    });
    let coded = encode(&spec, &components);
    let stage = |collections: &[Collection<'_>], count: usize| {
        main(
            &vec![(8, true); count],
            &[(MCC, mcc(1, collections)), (MCO, mco(&[1]))],
        )
    };
    let apart = [Collection::null(&[0], &[0]), Collection::null(&[1], &[1])];
    assert_eq!(
        refused(&with_component_transforms(&coded, &stage(&apart, 3), &[])).1,
        "a null image component has no defined sampling when the codestream components differ in theirs"
    );
    assert_eq!(
        rejected(&with_component_transforms(
            &coded,
            &stage(&[Collection::null(&[0, 1], &[0, 1])], 2),
            &[]
        )),
        "the input components of a collection must share their sampling factors"
    );
    let decoded = decode(&with_component_transforms(&coded, &stage(&apart, 2), &[])).unwrap();
    assert_eq!(decoded, [vec![7; 64], vec![7; 16]]);

    spec.tile_size = Some((4, 8));
    let coded = encode(&spec, &components);
    let swap = [Collection::null(&[0], &[1]), Collection::null(&[1], &[0])];
    assert_eq!(
        refused(&with_component_transforms(
            &coded,
            &stage(&apart, 2),
            &[(1, vec![(MCC, mcc(1, &swap))])]
        ))
        .1,
        "tiles give an image component different sampling factors"
    );
}

/// Sums beyond 64 bits are exact, and a sample beyond the supported range is
/// an error however the samples are divided.
#[test]
fn reversible_sums_neither_wrap_nor_grow_without_bound() {
    let coded = constants(&[2000, -2000]);
    // S₀ = 2³⁰·2000 + ½, so P₁ = −2000 − 2000·2³⁰; S₁ reads it again with a
    // gain of 2³⁰ and divides by 2³⁰, and S₂ adds its double back.
    let gain = 1 << 30;
    let lift = |elements: &[i32]| {
        let mut segments = main(&[(32, true); 2], &single(true, 2, 2, 1, 0));
        segments.push(integers(1, elements));
        with_component_transforms(&coded, &segments, &[])
    };
    let first = -2000 - 2000 * i64::from(gain);
    let second = 2000 - first;
    let last = first + second;
    assert_constants(
        &lift(&[gain, 1, gain, gain, -1, 1]),
        &[clip(second, (32, true)), last],
    );
    let refused = decode(&lift(&[gain, 1, 1, gain, gain, 1]));
    assert!(
        matches!(
            refused,
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::SamplePrecision,
                ..
            })
        ),
        "{refused:?}"
    );
}

/// A full matrix over the most components, applied by every stage, costs more
/// than a request may.
#[test]
fn the_cost_of_a_request_is_bounded_before_decoding() {
    let mut spec = SyntheticSpec::new(512, 512);
    spec.decomposition_levels = 0;
    let components = (0..64)
        .map(|_| SyntheticComponent {
            bits_per_sample: 8,
            signed: true,
            samples: vec![0; 512 * 512],
        })
        .collect::<Vec<_>>();
    let coded = encode(&spec, &components);
    let mut segments = main(&[(8, true); 64], &single(false, 64, 64, 1, 0));
    segments.push(matrix(1, &[0.5; 64 * 64]));
    segments[2] = (MCO, mco(&[1; 255]));
    let bytes = with_component_transforms(&coded, &segments, &[]);
    let source = open(&bytes).unwrap();
    let whole = source.decode(
        GeneralPart1Request::default(),
        GeneralPart1Control::default(),
    );
    assert!(
        matches!(
            &whole,
            Err(CodestreamError::Unsupported { message, .. })
                if message.contains("exceed the bounded number of operations")
        ),
        "{whole:?}"
    );
    let region = GeneralPart1Request {
        region: Some(ReferenceGridRect::new(0, 0, 4, 4).unwrap()),
        ..Default::default()
    };
    assert!(
        source
            .decode(region, GeneralPart1Control::default())
            .is_ok()
    );
}

/// Truncated and altered headers end in an error or a decode, never a panic.
#[test]
fn hostile_transform_headers_fail_closed() {
    let coded = constants(&[20, -7, 50]);
    let mut segments = main(&[(8, true); 3], &single(true, 3, 3, 1, 1));
    segments.extend([
        integers(1, &[2, 3, 4, 1, 8, -5, 16, 3, -6, 7, -9, -8]),
        offsets(1, &[100, 0, 40]),
        (
            MCC,
            mcc(2, &[Collection::irreversible(&[2, 0, 1], &[0, 1, 2], 2, 1)]),
        ),
        matrix(2, &[0.5; 9]),
    ]);
    let tiles = [(0, vec![(MCO, mco(&[1, 2]))])];
    let bytes = with_component_transforms(&coded, &segments, &tiles);
    assert!(decode(&bytes).is_ok());
    let headers = bytes
        .windows(2)
        .position(|marker| marker == [0xff, 0x93])
        .unwrap();
    let mut decoded = 0_usize;
    let mut failures = Vec::<String>::new();
    for at in 2..headers {
        assert!(open(&bytes[..at]).is_err());
        for flip in [0x01, 0x02, 0x40, 0x80, 0xff] {
            let mut altered = bytes.clone();
            altered[at] ^= flip;
            match decode(&altered) {
                Ok(_) => decoded += 1,
                Err(error) => failures.push(alloc::format!("{error}")),
            }
        }
    }
    assert!(decoded > 100 && failures.len() > 100);
}

/// The samples in the buffers that one thread reserves for the plan of the
/// first tile, with a request as large as the longest run.
fn reserved(bytes: &[u8]) -> usize {
    let source = open(bytes).unwrap();
    let transforms = source.admission().admitted_tiles().transforms.unwrap();
    let shape = transforms.plan(0).unwrap().shape;
    let storage = shape.reserve(super::MAX_RUN_SAMPLES).unwrap();
    assert!(storage.stride >= super::MIN_RUN_SAMPLES);
    let samples = [&storage.current, &storage.next]
        .map(|rows| rows.integers.capacity() + rows.reals.capacity())
        .iter()
        .sum::<usize>()
        + storage.scratch.integers.capacity()
        + storage.scratch.reals.capacity()
        + storage.scratch.sums.capacity();
    assert!(samples <= super::RUN_STORAGE_SAMPLES, "{samples}");
    samples
}

/// The most inputs that a collection can name, all of them one component.
#[test]
fn repeated_inputs_stay_within_the_storage_of_a_thread() {
    const MOST: usize = 16_384;
    let coded = constants(&[21]);
    let inputs = vec![0; MOST];

    // One output that adds every fourth input a quarter.
    let elements = (0..MOST)
        .map(|index| if index % 4 == 0 { 64 } else { 0 })
        .collect::<Vec<i16>>();
    let segments = main(
        &[(24, true)],
        &[
            (
                MCC,
                mcc(1, &[Collection::irreversible(&inputs, &[0], 1, 0)]),
            ),
            (MCO, mco(&[1])),
            (MCT, mct(DECORRELATION, 1, Elements::I16(&elements))),
        ],
    );
    let bytes = with_component_transforms(&coded, &segments, &[]);
    assert_constants(&bytes, &[21 * 64 * 4096]);
    // The gathered inputs, and two runs of one component in each number type.
    let run = super::RUN_STORAGE_SAMPLES / (MOST + 4);
    assert_eq!(reserved(&bytes), run * (MOST + 4));

    // One more input is not a count that A.3.8 defines.
    let mut segments = segments;
    segments[1].1 = mcc(1, &[Collection::irreversible(&[0; MOST + 1], &[0], 1, 0)]);
    assert!(rejected(&with_component_transforms(&coded, &segments, &[])).contains("reserve"));
}

/// Stages whose components and gathered inputs leave room for exactly the
/// shortest run, and the same with one input more.
#[test]
fn transforms_beyond_the_storage_of_a_thread_are_refused() {
    const ROWS: u16 = 12_287;
    let coded = constants(&[21]);
    let spread = (0..ROWS).collect::<Vec<_>>();
    let repeated = vec![0; usize::from(ROWS)];
    // Every component, then the first of them until the count is the largest.
    let mut gathered = spread.clone();
    gathered.resize(16_384, 0);
    let stream = |lifted: u16| {
        // A reversible transform that leaves its components alone.
        let count = usize::from(lifted);
        let mut identity = vec![0; count * (count + 1)];
        for step in 0..=count {
            let target = if step == count {
                count - 1
            } else {
                count - 1 - step
            };
            identity[step * count + target] = 1;
        }
        let inputs = (0..lifted).collect::<Vec<_>>();
        let outputs = (1..=lifted).collect::<Vec<_>>();
        let segments = main(
            &vec![(12, true); count + 1],
            &[
                (MCC, mcc(1, &[Collection::null(&repeated, &spread)])),
                (
                    MCC,
                    mcc(
                        2,
                        &[
                            Collection::irreversible(&gathered, &[0], 0, 1),
                            Collection::reversible(&inputs, &outputs, 1, 0),
                        ],
                    ),
                ),
                (MCO, mco(&[1, 2])),
                offsets(1, &[100]),
                integers(1, &identity),
            ],
        );
        with_component_transforms(&coded, &segments, &[])
    };
    let full = stream(3);
    assert_eq!(reserved(&full), super::RUN_STORAGE_SAMPLES);
    assert_constants(&full, &[121, 21, 21, 21]);
    assert_eq!(
        refused(&stream(4)),
        (
            UnsupportedConstruct::Part2Capabilities,
            "the component transforms of a tile need more working storage than the decoder allows a thread"
        )
    );
}

/// The bytes that the plans of a codestream keep.
fn retained(bytes: &[u8]) -> usize {
    fn heap<T>(items: &Vec<T>) -> usize {
        items.capacity() * size_of::<T>()
    }
    let source = open(bytes).unwrap();
    let plans = &source
        .admission()
        .admitted_tiles()
        .transforms
        .unwrap()
        .plans;
    let stages = plans.iter().flat_map(|plan| &plan.stages);
    let collections = stages.clone().flat_map(|stage| &stage.collections);
    heap(plans)
        + plans
            .iter()
            .map(|plan| heap(&plan.inputs) + heap(&plan.stages))
            .sum::<usize>()
        + stages
            .map(|stage| heap(&stage.collections) + heap(&stage.rows) + heap(&stage.nulls))
            .sum::<usize>()
        + collections
            .map(|collection| {
                heap(&collection.inputs)
                    + heap(&collection.outputs)
                    + match &collection.operator {
                        super::Operator::IntegerOffsets(offsets) => heap(offsets),
                        super::Operator::Matrix { offsets, .. } => offsets.as_ref().map_or(0, heap),
                        super::Operator::Lifting { offsets, .. } => {
                            offsets.as_ref().map_or(0, heap)
                        }
                        super::Operator::Dependency { offsets, .. } => {
                            offsets.as_ref().map_or(0, heap)
                        }
                        super::Operator::Wavelet { .. } | super::Operator::Copy => 0,
                    }
            })
            .sum::<usize>()
}

/// Check that the plans of `stream(count)` stay within their limit for every
/// count up to one short of `most`, beyond which the stream is refused.
#[track_caller]
fn assert_plans_are_bounded(most: usize, stream: impl Fn(usize) -> Vec<u8>) {
    let (mut accepted, mut beyond) = (1, most);
    while beyond - accepted > 1 {
        let count = accepted.midpoint(beyond);
        match open(&stream(count)) {
            Ok(_) => accepted = count,
            Err(_) => beyond = count,
        }
    }
    let kept = retained(&stream(accepted));
    assert!(
        (super::MAX_PLAN_BYTES / 4..=super::MAX_PLAN_BYTES).contains(&kept),
        "{accepted} keep {kept}"
    );
    for count in [beyond, most] {
        assert_eq!(
            refused(&stream(count)),
            (
                UnsupportedConstruct::Part2Capabilities,
                "the tiles of the codestream define more component transforms than the decoder resolves"
            )
        );
    }
}

/// Many collections, in a stage that MCO repeats and in stages that tiles
/// resolve again.
#[test]
fn repeated_stages_and_tiles_have_a_bounded_plan() {
    const COLLECTIONS: u16 = 3_000;
    let mut spec = SyntheticSpec::new(16, 16);
    spec.decomposition_levels = 0;
    spec.tile_size = Some((1, 1));
    let coded = encode(
        &spec,
        &[SyntheticComponent {
            bits_per_sample: 8,
            signed: true,
            samples: vec![1; 256],
        }],
    );
    let all = (0..COLLECTIONS).collect::<Vec<_>>();
    let each = all
        .iter()
        .map(core::slice::from_ref)
        .map(|index| Collection::reversible(index, index, 0, 1))
        .collect::<Vec<_>>();
    let stream = |repeats: usize, tiles: u16| {
        let order = [&[1][..], &vec![2; repeats]].concat();
        let segments = main(
            &vec![(8, true); all.len()],
            &[
                (MCC, mcc(1, &[Collection::null(&vec![0; all.len()], &all)])),
                (MCC, mcc(2, &each)),
                (MCO, mco(&order)),
                offsets(1, &[0]),
            ],
        );
        let tiles = (0..tiles)
            .map(|tile| (tile, vec![(MCO, mco(&order))]))
            .collect::<Vec<_>>();
        with_component_transforms(&coded, &segments, &tiles)
    };
    assert_plans_are_bounded(254, |repeats| stream(repeats, 0));
    assert_plans_are_bounded(256, |tiles| stream(1, tiles as u16));
}

/// One coded component in many tiles, from which a stage makes many image
/// components, most of them zero: those count towards the bound on tile-components.
#[test]
fn image_components_count_towards_the_tile_component_bound() {
    let outcome = |tiles: u32, count: u16| {
        let mut spec = SyntheticSpec::new(tiles, 1);
        spec.decomposition_levels = 0;
        spec.tile_size = Some((1, 1));
        let coded = encode(
            &spec,
            &[SyntheticComponent {
                bits_per_sample: 8,
                signed: true,
                samples: vec![1; tiles as usize],
            }],
        );
        let outputs = (0..count).collect::<Vec<_>>();
        let segments = main(
            &vec![(8, true); outputs.len()],
            &[
                (MCC, mcc(1, &[Collection::null(&[0], &outputs)])),
                (MCO, mco(&[1])),
            ],
        );
        let bytes = with_component_transforms(&coded, &segments, &[]);
        let bounded =
            u64::from(tiles) * u64::from(count) <= crate::MAX_GENERAL_PART1_TILE_COMPONENTS;
        if bounded {
            open(&bytes).unwrap();
        }
        (!bounded).then(|| refused(&bytes))
    };
    let refusal = (
        UnsupportedConstruct::PacketDecode,
        "the general Part 1 path admits at most 4 Mi tile-components",
    );
    // 256 x 16,384 is the bound itself.
    assert_eq!(outcome(256, 16_384), None);
    assert_eq!(outcome(257, 16_384), Some(refusal));
    assert_eq!(outcome(257, 16_320), None);
    assert_eq!(outcome(257, 16_321), Some(refusal));
}
