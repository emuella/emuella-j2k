//! Component stages of ISO/IEC 15444-2 Annex J, through the public decoder.
//!
//! Each test writes out the matrix that its stages amount to, and holds the
//! image to the error that this matrix makes of the quantiser's. Marker
//! segments and single values worked by hand are in the encoder's own tests.

use emuella_j2k_codestream::general_encode::{
    GeneralEncodeArray as Array, GeneralEncodeComponentCollection as Collection,
    GeneralEncodeComponentStage as Stage, GeneralEncodeControl, GeneralEncodeDeadzone as Deadzone,
    GeneralEncodeLayers, GeneralEncodePart2 as Part2, GeneralEncodePart2Component as Own,
    GeneralEncodePointTable, GeneralEncodePointTransform as Transform, GeneralEncodeRegion,
    component_depths, decorrelation, encode_with_control,
};

use super::*;

const CONTENTS: [Content; 3] = [Content::Noise, Content::Extremes, Content::Smooth];

fn with(part2: Part2<'_>) -> GeneralEncodeMarkers<'_> {
    GeneralEncodeMarkers::default().with_part2(part2)
}

/// The depths of the codestream's components for `planes`.
fn depths(area: Area, planes: &[Plane], part2: &Part2<'_>) -> Vec<u8> {
    let components: Vec<_> = planes
        .iter()
        .map(|plane| {
            GeneralEncodeComponent::new(plane.bits, plane.signed, &[], 0)
                .with_separation(plane.separation.0, plane.separation.1)
        })
        .collect();
    let image = GeneralEncodeImage::new(area.size.0, area.size.1, &components);
    component_depths(&image, part2).unwrap()
}

/// Give the codestream's components, of these depths, steps between a half and
/// one, `fraction` bits below that.
fn quantised(planes: &mut [Plane], depths: &[u8], fraction: i32) {
    for (plane, depth) in planes.iter_mut().zip(depths) {
        let exponent = (i32::from(*depth) + fraction).clamp(3, 30) as u8;
        plane.coding = Coding::Derived(step(exponent, 77));
    }
}

/// Encode, decode and hold each sample to the errors of the codestream's
/// components, each as often as `matrix` has it. Returns the largest whole
/// error that each bound allows.
fn within<const COUNT: usize>(
    area: Area,
    planes: &[Plane],
    matrix: &[[f64; COUNT]],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Vec<i64> {
    let depths = depths(area, planes, &markers.part2);
    assert_eq!(depths.len(), COUNT);
    let coded: Vec<_> = planes
        .iter()
        .zip(&depths)
        .map(|(plane, depth)| Plane {
            bits: *depth,
            signed: true,
            ..plane.clone()
        })
        .collect();
    let bounds = error_bounds(area, &coded, options);
    let codestream = marked(area, planes, options, markers);
    let decoded = decoded(area, planes, &codestream)
        .unwrap_or_else(|error| panic!("{area:?} {options:?} {markers:?}: {error}"));
    let decoded = decoded.iter().zip(planes).zip(matrix).enumerate();
    decoded
        .map(|(index, ((decoded, plane), row))| {
            // The decoder has up to 16 bits in `f32`; see `within_bounds`.
            let bound: f64 = row
                .iter()
                .zip(bounds.iter().zip(&depths))
                .map(|(weight, (bound, depth))| {
                    weight.abs() * (bound + 2_f64.powi(i32::from(*depth) - 20))
                })
                .sum();
            let allowed = (bound + 0.5).floor() as i64;
            let largest = plane
                .values(decoded)
                .into_iter()
                .zip(plane.values(&plane.samples))
                .map(|(decoded, original)| (decoded - original).abs())
                .max()
                .unwrap();
            assert!(
                largest <= allowed,
                "component {index} is off by {largest}, over {allowed}: {} bits, {options:?} {markers:?}",
                plane.bits
            );
            allowed
        })
        .collect()
}

/// Every depth and both signs, at the ends of the range, through a mean, a
/// difference and a component that has a part of both. The error is that of the
/// steps, and fine ones leave none.
#[test]
fn every_depth_comes_back() {
    let area = Area::from((37, 29));
    let array = [1.0, 0.5, 0.0, 1.0, -0.5, 0.0, 0.25, -0.75, 1.0];
    let matrix = [[1.0, 0.5, 0.0], [1.0, -0.5, 0.0], [0.25, -0.75, 1.0]];
    let (mut exact, mut lossy) = (0, 0);
    for bits in 1..=24_u8 {
        for signed in [false, true] {
            let half = f64::from(1_u32 << (bits - 1));
            let offsets = if signed { [0.0; 3] } else { [half, half, 0.0] };
            let collections = [Collection::new(&[0, 1, 2], &[0, 1, 2])
                .with_array(Array::Float64(&array))
                .with_offsets(Array::Float64(&offsets))];
            let stages = [Stage::new(&collections)];
            let part2 = Part2::default().with_component_stages(&stages);
            for (content, fraction) in CONTENTS
                .into_iter()
                .flat_map(|content| [9, 2, -4].map(|fraction| (content, fraction)))
            {
                let mut planes =
                    [1, 2, 3].map(|seed| Plane::new(area, bits, signed, (1, 1), content, seed));
                let depths = depths(area, &planes, &part2);
                quantised(&mut planes, &depths, fraction);
                let allowed = within(area, &planes, &matrix, &options(3), &with(part2));
                exact += usize::from(allowed == [0; 3]);
                lossy += usize::from(allowed[0] > 0);
            }
        }
    }
    assert!(exact > 80 && lossy > 80, "{exact} {lossy}");
}

/// Components of 27 bits have no room for a sign, so that the stages must take
/// half their range off, and those of one bit have the least.
#[test]
fn the_ends_of_the_depths_come_back() {
    let area = Area::from((21, 17));
    for (bits, signed, offset) in [
        (27, false, f64::from(1 << 26)),
        (27, true, 0.0),
        (1, false, 1.0),
        (1, true, 0.0),
    ] {
        let offsets = [offset, offset];
        let collections =
            [Collection::new(&[1, 0], &[0, 1]).with_offsets(Array::Float64(&offsets))];
        let stages = [Stage::new(&collections)];
        let part2 = Part2::default().with_component_stages(&stages);
        for content in CONTENTS {
            let mut planes =
                [1, 2].map(|seed| Plane::new(area, bits, signed, (1, 1), content, seed));
            let found = depths(area, &planes, &part2);
            assert_eq!(found, [bits; 2]);
            quantised(&mut planes, &found, 3);
            let matrix = [[0.0, 1.0], [1.0, 0.0]];
            within(area, &planes, &matrix, &options(2), &with(part2));
        }
    }
}

/// A stage of as many collections as Qmcc counts, for as many components as
/// there may be, of which the first collection therefore hands on two.
#[test]
fn the_most_collections_of_a_stage_come_back() {
    let area = Area::from((1, 1));
    let indices: Vec<u16> = (0..16_384).collect();
    let (first, others) = indices.split_at(2);
    let collections: Vec<_> = core::iter::once(first)
        .chain(others.chunks(1))
        .map(|own| Collection::new(own, own))
        .collect();
    assert_eq!(collections.len(), 16_383);
    let stages = [Stage::new(&collections)];
    let part2 = Part2::default().with_component_stages(&stages);
    let mut planes: Vec<_> = (0..16_384)
        .map(|seed| Plane::new(area, 8, true, (1, 1), Content::Noise, seed))
        .collect();
    let depths = depths(area, &planes, &part2);
    quantised(&mut planes, &depths, 9);
    let codestream = marked(area, &planes, &options(0), &with(part2));
    // Zmcc, the number of the stage, Ymcc and Qmcc. A collection takes ten bytes,
    // or twelve where an index is over 255: 12 + 254 * 10 + 16 128 * 12 bytes
    // are 196 088, which three segments of up to 65 530 hold.
    let stage = codestream
        .windows(2)
        .position(|own| own == [0xff, 0x75])
        .unwrap();
    assert_eq!(codestream[stage + 4..][..7], [0, 0, 1, 0, 2, 0x3f, 0xff]);
    let decoded = decoded(area, &planes, &codestream).unwrap();
    for (decoded, plane) in decoded.iter().zip(&planes) {
        assert_eq!(plane.values(decoded), plane.values(&plane.samples));
    }
}

/// Five components of the image from three of the codestream, in three stages
/// with null arrays, reused and exchanged components. The image is one that
/// the stages can make, so it comes back exactly.
#[test]
fn fewer_components_make_the_image_of_several_stages() {
    let area = Area::from((40, 31));
    // Y = (C2, C0, C1 + 2 C0); Z = Y + (0, 5, 0) and their sum;
    // W = (Z3, Z0, Z2, Z1, 7).
    let one = [
        Collection::new(&[2, 0], &[0, 1]),
        Collection::new(&[1, 0], &[2]).with_array(Array::Signed16(&[1, 2])),
    ];
    let sums = [1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 1];
    let two = [Collection::new(&[0, 1, 2], &[0, 1, 2, 3])
        .with_array(Array::Signed32(&sums))
        .with_offsets(Array::Float32(&[0.0, 5.0, 0.0, 0.0]))];
    let three = [
        Collection::new(&[3, 0], &[0, 1]),
        Collection::new(&[2, 1], &[2, 3, 4]).with_offsets(Array::Signed16(&[0, 0, 7])),
    ];
    let stages = [Stage::new(&one), Stage::new(&two), Stage::new(&three)];
    let part2 = Part2::default().with_component_stages(&stages);
    let coded = [1, 2, 3].map(|seed| Plane::new(area, 9, true, (1, 1), Content::Noise, seed));
    let [c0, c1, c2] = coded.each_ref().map(|plane| plane.values(&plane.samples));
    let image = |place: usize| -> [i64; 5] {
        let (c0, c1, c2) = (c0[place], c1[place], c2[place]);
        [c2 + c0 + c1 + 2 * c0, c2, c1 + 2 * c0, c0 + 5, 7]
    };
    let mut planes: Vec<_> = (0..5)
        .map(|index| {
            let mut plane = Plane::new(area, 14, true, (1, 1), Content::Smooth, 0);
            plane.samples = (0..c0.len())
                .flat_map(|place| (image(place)[index] as i16).to_le_bytes())
                .collect();
            plane
        })
        .collect();
    let found = depths(area, &planes, &part2);
    quantised(&mut planes, &found, 9);
    let matrix = [
        [3.0, 1.0, 1.0],
        [0.0, 0.0, 1.0],
        [2.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    let allowed = within(area, &planes, &matrix, &options(2), &with(part2));
    assert_eq!(allowed, [0; 5]);
}

const CODERS: [GeneralEncodeBlockCoder; 5] = [
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement),
];

/// Two pairs of components, unlike in depth, sign and sampling, with point
/// transforms before them and deadzones and trellises after them, in tiles from
/// odd places and with every block coder, progression, tile-part division,
/// optional marker, layer and region of interest.
#[test]
fn stages_go_with_the_rest_of_the_encoder() {
    let area = Area {
        origin: (5, 3),
        size: (71, 58),
    };
    let identity = [0, 255];
    let table = Transform::Table(GeneralEncodePointTable::new(8, &identity, 11));
    let own = [
        Own::default().with_point_transform(Transform::SignMagnitude),
        Own::default().with_point_transform(table),
        Own::default().with_deadzone(Deadzone::Derived(-9000)),
        Own::default().with_trellis(true),
    ];
    // Components 0 and 2 are a pair, and 1 and 3 another.
    let rotation = [0.6, 0.8, -0.8, 0.6];
    let collections = [
        Collection::new(&[0, 2], &[2, 0]).with_array(Array::Float32(&rotation)),
        Collection::new(&[1, 3], &[1, 3])
            .with_array(Array::Signed16(&[4, 0, 0, 1]))
            .with_offsets(Array::Signed16(&[1024, 128])),
    ];
    let stages = [Stage::new(&collections)];
    let part2 = Part2::default()
        .with_components(&own)
        .with_component_stages(&stages);
    // What the arrays make has 11 bits where a point transform brings it back
    // to 8, by eight codes a sample and more.
    let matrix = [
        [-0.8, 0.0, 0.6, 0.0],
        [0.0, 4.0 / 8.0, 0.0, 0.0],
        [0.6, 0.0, 0.8, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut planes = [
        Plane::new(area, 10, true, (1, 1), Content::Noise, 1),
        Plane::new(area, 8, false, (2, 2), Content::Smooth, 2),
        Plane::new(area, 12, false, (1, 1), Content::Extremes, 3),
        Plane::new(area, 8, false, (2, 2), Content::Extremes, 4),
    ];
    let found = depths(area, &planes, &part2);
    quantised(&mut planes, &found, 2);
    planes[2].deadzones = vec![-9000; 4];
    planes[3].trellis = true;
    let width = length(area.sampled((1, 1))[0]);
    let mask: Vec<u8> = (0..width * 58)
        .map(|place| u8::from(place % 7 < 3))
        .collect();
    let region = GeneralEncodeRegion::Mask {
        samples: &mask,
        stride_bytes: width,
    };
    let mut same = None;
    for coder in CODERS {
        for progression in PROGRESSIONS {
            for tile_parts in TILE_PARTS {
                let options = options(1)
                    .with_block_coder(coder)
                    .with_progression(progression)
                    .with_tile_parts(tile_parts)
                    .with_tile_size(33, 29)
                    .with_code_block_exponents(4, 3);
                let markers = with(part2)
                    .with_quality_layers(GeneralEncodeLayers::Passes(&[2, 5, 255]))
                    .with_tile_part_lengths(true)
                    .with_packet_lengths(true)
                    .with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders);
                within(area, &planes, &matrix, &options, &markers);
                let codestream = marked(area, &planes, &options, &markers);
                let found = decoded(area, &planes, &codestream).unwrap();
                assert!(found == *same.get_or_insert_with(|| found.clone()));
            }
        }
        // A region of the codestream's component 0 changes nothing where all
        // passes are kept.
        let options = options(1)
            .with_block_coder(coder)
            .with_tile_size(33, 29)
            .with_code_block_exponents(4, 3);
        let components: Vec<_> = planes
            .iter()
            .enumerate()
            .map(|(index, plane)| {
                let Coding::Derived(step) = plane.coding else {
                    panic!("each plane has a step");
                };
                let columns = length(area.sampled(plane.separation)[0]);
                let row = columns * usize::from(plane.bits.div_ceil(8));
                let component =
                    GeneralEncodeComponent::new(plane.bits, plane.signed, &plane.samples, row)
                        .with_separation(plane.separation.0, plane.separation.1)
                        .with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
                if index == 0 {
                    component.with_region(region)
                } else {
                    component
                }
            })
            .collect();
        let image = GeneralEncodeImage::new(area.size.0, area.size.1, &components)
            .with_origin(area.origin.0, area.origin.1);
        let codestream = encode_with_markers(&image, &options, &with(part2)).unwrap();
        let found = decoded(area, &planes, &codestream).unwrap();
        assert!(same.as_ref() == Some(&found), "{coder:?}");
    }
}

/// Every number of threads writes the same bytes, on tiles of their own and
/// on the code-blocks of one, with arrays derived from the image.
#[test]
fn threads_do_not_change_the_codestream() {
    let mut planes =
        [1, 2, 3].map(|seed| Plane::new((600, 500), 10, false, (1, 1), Content::Noise, seed));
    // The third is the first and a little of the second.
    let [one, two] = [0, 1].map(|index: usize| planes[index].values(&planes[index].samples));
    planes[2].samples = one
        .iter()
        .zip(two)
        .flat_map(|(one, two)| ((one * 7 + two) as u16 / 8).to_le_bytes())
        .collect();
    let components = planes.each_ref().map(|plane| {
        GeneralEncodeComponent::new(10, false, &plane.samples, 1200)
            .with_quantization(GeneralEncodeQuantization::ScalarDerived(step(12, 0)))
    });
    let image = GeneralEncodeImage::new(600, 500, &components);
    let control = GeneralEncodeControl::default();
    let arrays = decorrelation(&image, &Part2::default(), &[0, 1, 2], 3, &control).unwrap();
    let collections = [arrays.collection(&[0, 1, 2], &[0, 1, 2])];
    let stages = [Stage::new(&collections)];
    let staged = with(Part2::default().with_component_stages(&stages));
    let rated = staged.with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&[300, 2000]));
    let good =
        staged.with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&[20_000, 35_000]));
    for options in [options(3), options(3).with_tile_size(150, 250)] {
        for markers in [&staged, &rated, &good] {
            let encode = |threads| {
                let control = control.with_max_threads(threads);
                encode_with_control(&image, &options, markers, &control).unwrap()
            };
            let one = encode(1);
            for threads in [2, 3, 7] {
                assert!(encode(threads) == one, "{threads} threads");
            }
        }
    }
}
