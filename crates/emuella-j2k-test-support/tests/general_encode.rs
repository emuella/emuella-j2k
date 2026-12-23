//! Exact round trips of the general encoder through the public decoder, at
//! the bounds of each parameter.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode,
};
use emuella_j2k_core::{
    ComponentLayout, DecodeMode, DecodeOptions, ImageData, SampleEndian, decode,
};

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

/// One component's description and tightly packed samples.
struct Plane {
    bits: u8,
    signed: bool,
    separation: (u8, u8),
    samples: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Content {
    /// Independent samples over the whole range.
    Noise,
    /// The two ends of the range in alternation, so that high-pass sub-bands
    /// carry the largest magnitudes a checkerboard gives.
    Extremes,
    /// A slope whose sub-bands are mostly empty.
    Smooth,
}

impl Plane {
    fn new(
        grid: (u32, u32),
        bits: u8,
        signed: bool,
        separation: (u8, u8),
        content: Content,
        seed: u32,
    ) -> Self {
        let width = grid.0.div_ceil(separation.0.into());
        let height = grid.1.div_ceil(separation.1.into());
        let mask = (1_u32 << bits) - 1;
        let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
        let mut samples = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let level = match content {
                    Content::Noise => {
                        state ^= state << 13;
                        state ^= state >> 17;
                        state ^= state << 5;
                        (state >> 3) & mask
                    }
                    Content::Extremes => {
                        if (x + y + seed).is_multiple_of(2) {
                            mask
                        } else {
                            0
                        }
                    }
                    Content::Smooth => (x / 16 + y / 8 + seed) & mask,
                };
                let value = if signed {
                    i64::from(level) - (1 << (bits - 1))
                } else {
                    i64::from(level)
                };
                samples.extend(&value.to_le_bytes()[..usize::from(bits.div_ceil(8))]);
            }
        }
        Self {
            bits,
            signed,
            separation,
            samples,
        }
    }
}

fn encoded(grid: (u32, u32), planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<u8> {
    let components: Vec<_> = planes
        .iter()
        .map(|plane| {
            let width = grid.0.div_ceil(plane.separation.0.into()) as usize;
            GeneralEncodeComponent::new(
                plane.bits,
                plane.signed,
                &plane.samples,
                width * usize::from(plane.bits.div_ceil(8)),
            )
            .with_separation(plane.separation.0, plane.separation.1)
        })
        .collect();
    encode(
        &GeneralEncodeImage::new(grid.0, grid.1, &components),
        options,
    )
    .unwrap_or_else(|error| panic!("{grid:?} {options:?}: {error}"))
}

/// Encode, decode through the public API and compare every sample and
/// component description.
fn assert_round_trip(grid: (u32, u32), planes: &[Plane], options: &GeneralEncodeOptions) {
    let codestream = encoded(grid, planes, options);
    let request = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let image = decode(&codestream, &request)
        .unwrap_or_else(|error| panic!("{grid:?} {options:?}: {error}"));
    assert_eq!((image.info.width, image.info.height), grid);
    let ImageData::Planes(decoded) = image.data else {
        panic!("planar output was requested");
    };
    assert_eq!(decoded.len(), planes.len());
    for (index, ((decoded, info), plane)) in decoded
        .iter()
        .zip(&image.component_info)
        .zip(planes)
        .enumerate()
    {
        assert_eq!(info.source_component, Some(index as u16));
        assert_eq!(info.sample_format.bits_per_sample, plane.bits);
        assert_eq!(info.sample_format.signed, plane.signed);
        assert_ne!(info.sample_format.byte_order, Some(SampleEndian::Big));
        assert_eq!(
            (info.horizontal_separation, info.vertical_separation),
            plane.separation
        );
        assert!(
            *decoded == plane.samples,
            "component {index} of {} differs: {grid:?} {} bits, {options:?}",
            planes.len(),
            plane.bits
        );
    }
}

fn options(levels: u8) -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_decomposition_levels(levels)
}

/// Every precision, both signs, with and without the component transform.
#[test]
fn every_precision_round_trips() {
    let grid = (37, 29);
    for bits in 1..=27 {
        for signed in [false, true] {
            for content in [Content::Noise, Content::Extremes, Content::Smooth] {
                let planes: Vec<_> = (0..3)
                    .map(|seed| Plane::new(grid, bits, signed, (1, 1), content, seed))
                    .collect();
                for transform in [false, true] {
                    let options = options(3)
                        .with_code_block_exponents(4, 3)
                        .with_component_transform(transform);
                    assert_round_trip(grid, &planes, &options);
                }
            }
        }
    }
}

/// Every number of decompositions, on an image that runs out of samples to
/// split after six and on one that starts with a single sample.
#[test]
fn every_decomposition_count_round_trips() {
    for levels in 0..=32 {
        for grid in [(61, 35), (1, 1), (1, 40), (40, 1)] {
            let planes = [
                Plane::new(grid, 12, false, (1, 1), Content::Noise, 5),
                Plane::new(grid, 27, true, (1, 1), Content::Extremes, 6),
            ];
            assert_round_trip(grid, &planes, &options(levels));
        }
    }
}

/// Every pair of code-block exponents that A.6.1 allows, on an image wider
/// and higher than most of them and on two long enough for the longest.
#[test]
fn every_code_block_size_round_trips() {
    let mut sizes = 0;
    for width in 2..=10 {
        for height in (2..=10).filter(|height| width + height <= 12) {
            sizes += 1;
            for grid in [(150, 70), (1500, 9), (9, 1500)] {
                let planes = [Plane::new(grid, 9, false, (1, 1), Content::Noise, sizes)];
                for levels in [0, 2] {
                    let options = options(levels).with_code_block_exponents(width, height);
                    assert_round_trip(grid, &planes, &options);
                }
            }
        }
    }
    assert_eq!(sizes, 45);
}

/// Every progression over components of unlike sampling, precision and sign.
/// Separations that are not powers of two are limited to the progressions
/// that allow them.
#[test]
fn every_progression_round_trips_over_mixed_components() {
    let grid = (131, 77);
    let powers = [(1, 1), (2, 1), (2, 2), (1, 4), (128, 64)];
    let others = [(1, 1), (3, 5), (7, 2), (255, 255), (6, 1)];
    for (index, progression) in PROGRESSIONS.into_iter().enumerate() {
        for (separations, allowed) in [(powers, true), (others, !matches!(index, 2 | 3))] {
            if !allowed {
                continue;
            }
            let planes: Vec<_> = separations
                .into_iter()
                .zip([(8, false), (1, true), (16, true), (27, false), (20, true)])
                .zip(1..)
                .map(|((separation, (bits, signed)), seed)| {
                    Plane::new(grid, bits, signed, separation, Content::Noise, seed)
                })
                .collect();
            for levels in [0, 1, 5] {
                let options = options(levels)
                    .with_code_block_exponents(3, 4)
                    .with_progression(progression);
                assert_round_trip(grid, &planes, &options);
            }
        }
    }
}

/// Every image of up to nine by nine samples, where bands and packets empty
/// out in every combination.
#[test]
fn every_small_size_round_trips() {
    for width in 1..=9 {
        for height in 1..=9 {
            let grid = (width, height);
            let planes = [
                Plane::new(grid, 8, false, (1, 1), Content::Noise, width),
                Plane::new(grid, 8, false, (2, 3), Content::Noise, height),
            ];
            for levels in [0, 1, 2, 5] {
                let options = options(levels).with_code_block_exponents(2, 2);
                assert_round_trip(grid, &planes, &options);
            }
        }
    }
}

#[test]
fn component_counts_round_trip() {
    let grid = (3, 2);
    for count in [1, 2, 4, 5, 256, 257] {
        let planes: Vec<_> = (0..count)
            .map(|index| {
                let bits = 1 + (index % 27) as u8;
                Plane::new(grid, bits, index % 2 == 1, (1, 1), Content::Noise, index)
            })
            .collect();
        for progression in PROGRESSIONS {
            assert_round_trip(grid, &planes, &options(1).with_progression(progression));
        }
    }
}

/// The most components a codestream may have, one sample each.
#[test]
fn the_largest_component_count_round_trips() {
    let grid = (1, 1);
    let planes: Vec<_> = (0..16_384)
        .map(|index| Plane::new(grid, 8, false, (1, 1), Content::Noise, index))
        .collect();
    assert_round_trip(grid, &planes, &options(0));
}

/// Resolutions longer than a precinct of the maximum size, 32768 samples: the
/// one way several precincts arise without declaring any.
fn assert_long_image_round_trips(grid: (u32, u32)) {
    let planes = [
        Plane::new(grid, 8, false, (1, 1), Content::Noise, 1),
        Plane::new(grid, 10, true, (2, 2), Content::Smooth, 2),
    ];
    for progression in PROGRESSIONS {
        for levels in [0, 2] {
            assert_round_trip(
                grid,
                &planes,
                &options(levels).with_progression(progression),
            );
        }
    }
}

#[test]
fn a_wide_image_round_trips_in_several_precincts() {
    assert_long_image_round_trips((70_001, 3));
}

#[test]
fn a_tall_image_round_trips_in_several_precincts() {
    assert_long_image_round_trips((3, 70_001));
}

/// A plane may be a window of a larger one, and its last row needs no
/// padding.
#[test]
fn padding_between_rows_is_not_read() {
    let grid = (21, 13);
    let packed = [Plane::new(grid, 16, true, (1, 1), Content::Noise, 3)];
    let row = 21 * 2;
    let mut padded = Vec::new();
    for samples in packed[0].samples.chunks(row) {
        padded.extend(samples);
        padded.extend([0xa5; 11]);
    }
    padded.truncate(padded.len() - 11);
    let component = GeneralEncodeComponent::new(16, true, &padded, row + 11);
    let codestream = encode(
        &GeneralEncodeImage::new(grid.0, grid.1, &[component]),
        &options(2),
    )
    .unwrap();
    assert_eq!(codestream, encoded(grid, &packed, &options(2)));
}
