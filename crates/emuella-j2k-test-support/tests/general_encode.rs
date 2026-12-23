//! Round trips of the general encoder through the public decoder, at the
//! bounds of each parameter: exact without quantisation, and otherwise within
//! the error that the step sizes allow.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, GeneralEncodeQuantization,
    encode,
};
use emuella_j2k_codestream::transform::IrreversibleQuantizationStep as Step;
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
    coding: Coding,
    guard_bits: Option<u8>,
}

#[derive(Clone)]
enum Coding {
    Reversible,
    Derived(Step),
    Expounded(Vec<Step>),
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
            coding: Coding::Reversible,
            guard_bits: None,
        }
    }

    fn coded(mut self, coding: Coding) -> Self {
        self.coding = coding;
        self
    }

    fn guarded(mut self, guard_bits: u8) -> Self {
        self.guard_bits = Some(guard_bits);
        self
    }

    fn size(&self, grid: (u32, u32)) -> (usize, usize) {
        (
            grid.0.div_ceil(self.separation.0.into()) as usize,
            grid.1.div_ceil(self.separation.1.into()) as usize,
        )
    }

    /// Tightly packed samples of this plane's form as integers.
    fn values(&self, samples: &[u8]) -> Vec<i64> {
        let bytes = usize::from(self.bits.div_ceil(8));
        samples
            .chunks(bytes)
            .map(|sample| {
                let mut word = [0; 8];
                word[..bytes].copy_from_slice(sample);
                let unused = 64 - 8 * bytes as u32;
                let word = i64::from_le_bytes(word) << unused;
                if self.signed {
                    word >> unused
                } else {
                    (word as u64 >> unused) as i64
                }
            })
            .collect()
    }
}

fn encoded(grid: (u32, u32), planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<u8> {
    let components: Vec<_> = planes
        .iter()
        .map(|plane| {
            let width = grid.0.div_ceil(plane.separation.0.into()) as usize;
            let component = GeneralEncodeComponent::new(
                plane.bits,
                plane.signed,
                &plane.samples,
                width * usize::from(plane.bits.div_ceil(8)),
            )
            .with_separation(plane.separation.0, plane.separation.1)
            .with_quantization(match &plane.coding {
                Coding::Reversible => GeneralEncodeQuantization::Reversible,
                Coding::Derived(step) => GeneralEncodeQuantization::ScalarDerived(*step),
                Coding::Expounded(steps) => GeneralEncodeQuantization::ScalarExpounded(steps),
            });
            match plane.guard_bits {
                Some(guard_bits) => component.with_guard_bits(guard_bits),
                None => component,
            }
        })
        .collect();
    encode(
        &GeneralEncodeImage::new(grid.0, grid.1, &components),
        options,
    )
    .unwrap_or_else(|error| panic!("{grid:?} {options:?}: {error}"))
}

/// Encode, decode through the public API, compare every component
/// description and return the decoded planes.
fn round_trip(grid: (u32, u32), planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<Vec<u8>> {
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
    for (index, (info, plane)) in image.component_info.iter().zip(planes).enumerate() {
        assert_eq!(info.source_component, Some(index as u16));
        assert_eq!(info.sample_format.bits_per_sample, plane.bits);
        assert_eq!(info.sample_format.signed, plane.signed);
        assert_ne!(info.sample_format.byte_order, Some(SampleEndian::Big));
        assert_eq!(
            (info.horizontal_separation, info.vertical_separation),
            plane.separation
        );
    }
    decoded
}

fn assert_round_trip(grid: (u32, u32), planes: &[Plane], options: &GeneralEncodeOptions) {
    let decoded = round_trip(grid, planes, options);
    for (index, (decoded, plane)) in decoded.iter().zip(planes).enumerate() {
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

/// The reversible component transform over components that share sampling
/// other than one to one, and that differ in sign, before a fourth of its
/// own form.
#[test]
fn the_reversible_component_transform_allows_shared_sampling_and_mixed_signs() {
    let grid = (61, 47);
    for separation in [(2, 2), (1, 3), (255, 1)] {
        for signs in [[true, false, true], [false, true, true]] {
            for bits in [1, 8, 13, 26] {
                let mut planes: Vec<_> = signs
                    .into_iter()
                    .zip(1..)
                    .map(|(signed, seed)| {
                        Plane::new(grid, bits, signed, separation, Content::Noise, seed)
                    })
                    .collect();
                planes.push(Plane::new(grid, 9, true, (4, 1), Content::Noise, 9));
                assert_round_trip(grid, &planes, &options(2).with_component_transform(true));
            }
        }
    }
}

const fn step(exponent: u8, mantissa: u16) -> Step {
    Step { exponent, mantissa }
}

/// The exponent and mantissa in force in each sub-band, LL first and then HL,
/// LH and HH from the coarsest level (equation E-5, PDF page 130).
fn sub_band_steps(coding: &Coding, levels: u8) -> Vec<Step> {
    match coding {
        Coding::Reversible => panic!("a reversible component has no steps"),
        Coding::Derived(first) => (0..1 + 3 * levels)
            .map(|band| {
                let level = if band == 0 {
                    levels
                } else {
                    levels - (band - 1) / 3
                };
                step(first.exponent + level - levels, first.mantissa)
            })
            .collect(),
        Coding::Expounded(steps) => steps.clone(),
    }
}

/// One level of 9-7 synthesis of a line from coordinate zero, straight from
/// F.3.8.2 and Table F.4 (PDF pages 141 and 142): extend, scale and lift.
fn synthesise(low: &[f64], high: &[f64]) -> Vec<f64> {
    const ALPHA: f64 = -1.586_134_342_059_924;
    const BETA: f64 = -0.052_980_118_572_961;
    const GAMMA: f64 = 0.882_911_075_530_934;
    const DELTA: f64 = 0.443_506_852_043_971;
    const K: f64 = 1.230_174_104_914_001;
    let length = low.len() + high.len();
    if length == 1 {
        return low.to_vec();
    }
    // Four samples of whole-sample symmetric extension on each side.
    let mut line: Vec<f64> = (-4..length as i64 + 4)
        .map(|place| {
            let period = 2 * (length as i64 - 1);
            let folded = place.rem_euclid(period);
            let place = folded.min(period - folded) as usize;
            if place.is_multiple_of(2) {
                K * low[place / 2]
            } else {
                high[place / 2] / K
            }
        })
        .collect();
    for (first, weight) in [(1, DELTA), (2, GAMMA), (3, BETA), (4, ALPHA)] {
        for place in (first..line.len() - first).step_by(2) {
            line[place] -= weight * (line[place - 1] + line[place + 1]);
        }
    }
    line[4..4 + length].to_vec()
}

/// How far an error of at most one in every coefficient of a band can move a
/// sample of a line: the largest sum of response magnitudes, for the low band
/// left after `levels` and then for the high band of each level from the
/// coarsest.
fn line_gains(length: usize, levels: u8) -> Vec<f64> {
    let lengths: Vec<_> = (0..=levels)
        .map(|level| length.div_ceil(1_usize.checked_shl(level.into()).unwrap()))
        .collect();
    let gain = |level: usize, high: bool| {
        let count = if high {
            lengths[level - 1] - lengths[level]
        } else {
            lengths[level]
        };
        let mut sums = vec![0.0_f64; length];
        for at in 0..count {
            let impulse: Vec<_> = (0..count).map(|k| f64::from(u8::from(k == at))).collect();
            let mut line = impulse;
            let mut band_is_high = high;
            for level in (1..=level).rev() {
                let other = vec![0.0; lengths[level - 1] - line.len()];
                line = if band_is_high {
                    synthesise(&other, &line)
                } else {
                    synthesise(&line, &other)
                };
                band_is_high = false;
            }
            for (sum, value) in sums.iter_mut().zip(line) {
                *sum += value.abs();
            }
        }
        sums.into_iter().fold(0.0, f64::max)
    };
    let levels = usize::from(levels);
    core::iter::once(gain(levels, false))
        .chain((1..=levels).rev().map(|level| gain(level, true)))
        .collect()
}

/// The most by which each component's reconstruction can miss its samples
/// before rounding. Truncation towards zero puts a coefficient less than one
/// step from its index's, and reconstruction halfway into the next step
/// leaves at most half a step, or a whole one at index zero (equations E-6
/// and E-9, PDF page 130). Synthesis and the inverse component transform
/// (equations G-12 to G-14, PDF page 155) add those up at worst by the
/// magnitudes of their weights. The coefficients of that transform are
/// rounded, so that undoing it (equations G-9 to G-11, PDF page 154) also
/// misses by up to some 32 parts in a million of the largest sample.
fn error_bounds(grid: (u32, u32), planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<f64> {
    let levels = options.decomposition_levels;
    let mut errors: Vec<f64> = planes
        .iter()
        .map(|plane| {
            let (width, height) = plane.size(grid);
            let across = line_gains(width, levels);
            // The low band that a level's high band joins, by level.
            let low = |length| -> Vec<f64> {
                (1..=levels)
                    .rev()
                    .map(|level| line_gains(length, level)[0])
                    .collect()
            };
            let (down, low_across, low_down) =
                (line_gains(height, levels), low(width), low(height));
            sub_band_steps(&plane.coding, levels)
                .into_iter()
                .enumerate()
                .map(|(band, step)| {
                    let place = band.saturating_sub(1) / 3;
                    let (gain, spread) = match (band, band % 3) {
                        (0, _) => (0, across[0] * down[0]),
                        (_, 1) => (1, across[place + 1] * low_down[place]),
                        (_, 2) => (1, low_across[place] * down[place + 1]),
                        _ => (2, across[place + 1] * down[place + 1]),
                    };
                    // Equations E-3 and E-4 (PDF pages 129 and 130).
                    let power = i32::from(plane.bits) + gain - i32::from(step.exponent);
                    let size = 2_f64.powi(power) * (1.0 + f64::from(step.mantissa) / 2048.0);
                    size * spread
                })
                .sum()
        })
        .collect();
    if options.component_transform {
        const FORWARD: [[f64; 3]; 3] = [
            [0.299, 0.587, 0.114],
            [-0.168_75, -0.331_26, 0.5],
            [0.5, -0.418_69, -0.081_31],
        ];
        const INVERSE: [[f64; 3]; 3] = [
            [1.0, 0.0, 1.402],
            [1.0, -0.344_13, -0.714_14],
            [1.0, 1.772, 0.0],
        ];
        let quantisation = [errors[0], errors[1], errors[2]];
        let largest_sample = 2_f64.powi(i32::from(planes[0].bits) - 1);
        for (output, weights) in INVERSE.iter().enumerate() {
            let weighted: f64 = weights
                .iter()
                .zip(quantisation)
                .map(|(w, error)| w.abs() * error)
                .sum();
            let missed: f64 = (0..3)
                .map(|input| {
                    let through: f64 = weights
                        .iter()
                        .zip(FORWARD)
                        .map(|(w, row)| w * row[input])
                        .sum();
                    (through - f64::from(u8::from(input == output))).abs()
                })
                .sum();
            errors[output] = weighted + missed * largest_sample;
        }
    }
    errors
}

/// Encode, decode and hold every sample to its component's bound. Returns the
/// largest whole error each bound allows.
fn assert_within_bounds(
    grid: (u32, u32),
    planes: &[Plane],
    options: &GeneralEncodeOptions,
) -> Vec<i64> {
    let decoded = round_trip(grid, planes, options);
    let bounds = error_bounds(grid, planes, options);
    decoded
        .iter()
        .zip(planes)
        .zip(bounds)
        .enumerate()
        .map(|(index, ((decoded, plane), bound))| {
            // The decoder reconstructs up to 16 bits in `f32`, whose
            // rounding of a coefficient four times the samples' range is at
            // most 2^(bits - 23). Allow eight of them, and nothing worth
            // counting in `f64`.
            let arithmetic = if planes.iter().all(|plane| plane.bits <= 16) {
                2_f64.powi(i32::from(plane.bits) - 20)
            } else {
                0.0
            };
            let allowed = (bound + 0.5 + arithmetic).floor() as i64;
            let largest = plane
                .values(decoded)
                .into_iter()
                .zip(plane.values(&plane.samples))
                .map(|(decoded, original)| (decoded - original).abs())
                .max()
                .unwrap();
            assert!(
                largest <= allowed,
                "component {index} of {} is off by {largest}, over {allowed}: {grid:?} {} bits, {options:?}",
                planes.len(),
                plane.bits
            );
            allowed
        })
        .collect()
}

/// Every precision, both signs and both ways to signal steps, with and
/// without the component transform, from steps that leave no error to steps
/// that leave a great deal.
#[test]
fn every_precision_stays_within_its_steps_error() {
    let grid = (37, 29);
    for bits in 1..=27_u8 {
        for signed in [false, true] {
            for content in [Content::Noise, Content::Extremes, Content::Smooth] {
                // Step sizes in LL near 1/1024, 1 and 2^(bits - 3).
                for exponent in [(bits + 10).min(29), bits.max(2), 3] {
                    let expounded = (0..10).map(|band| step(exponent, 200 * band)).collect();
                    for coding in [
                        Coding::Derived(step(exponent, 0x2a5)),
                        Coding::Expounded(expounded),
                    ] {
                        let planes: Vec<_> = (0..3)
                            .map(|seed| {
                                Plane::new(grid, bits, signed, (1, 1), content, seed)
                                    .coded(coding.clone())
                            })
                            .collect();
                        for transform in [false, true] {
                            let options = options(3)
                                .with_code_block_exponents(4, 3)
                                .with_component_transform(transform);
                            let allowed = assert_within_bounds(grid, &planes, &options);
                            // From 15 bits the component transform alone can
                            // cost a whole level.
                            if exponent == bits + 10 && !(transform && bits > 14) {
                                assert_eq!(allowed, [0; 3], "the finest steps leave no error");
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Steps unlike in every sub-band and component, each fine enough to leave no
/// error: a step used in another's place would.
#[test]
fn each_sub_band_uses_its_own_step() {
    let grid = (83, 59);
    let planes: Vec<_> = [(8, false), (8, true), (8, false), (12, true)]
        .into_iter()
        .zip(0_u16..)
        .map(|((bits, signed), component)| {
            let steps = (0..16_u16)
                .map(|band| {
                    let spread = (band * 7 + component * 5) % 9;
                    step(
                        bits + 10 + spread as u8,
                        (band * 311 + component * 97) % 2048,
                    )
                })
                .collect();
            Plane::new(grid, bits, signed, (1, 1), Content::Noise, component.into())
                .coded(Coding::Expounded(steps))
        })
        .collect();
    for transform in [false, true] {
        let options = options(5).with_component_transform(transform);
        assert_eq!(assert_within_bounds(grid, &planes, &options), [0; 4]);
    }
}

/// Every number of decompositions with derived steps, whose exponents fall
/// with each level, on images that run out of samples to split. Past 30
/// levels no first exponent leaves every sub-band 1 to 30 bit-planes.
#[test]
fn derived_steps_hold_at_every_decomposition_count() {
    for levels in 0..=30_u8 {
        for grid in [(61, 35), (1, 1), (1, 40), (40, 1)] {
            for exponent in [levels.saturating_sub(1).max(2), 29] {
                let planes = [
                    Plane::new(grid, 8, false, (1, 1), Content::Noise, 5),
                    Plane::new(grid, 14, true, (2, 1), Content::Extremes, 6),
                ]
                .map(|plane| plane.coded(Coding::Derived(step(exponent, 1000))));
                assert_within_bounds(grid, &planes, &options(levels));
            }
        }
    }
}

/// Every count of guard bits for both transforms. Mid-grey variations of a
/// few levels leave room for none.
#[test]
fn every_guard_bit_count_round_trips() {
    let grid = (45, 38);
    for guard_bits in 0..=7 {
        let plane = |separation, seed| {
            let mut plane = Plane::new(grid, 10, false, separation, Content::Noise, seed);
            for sample in plane.samples.chunks_mut(2) {
                let value = 512 - 40 + u16::from(sample[0]) % 80;
                sample.copy_from_slice(&value.to_le_bytes());
            }
            plane.guarded(guard_bits)
        };
        let planes = [plane((1, 1), 1), plane((2, 1), 2)];
        assert_round_trip(grid, &planes, &options(3));
        for coding in [
            Coding::Derived(step(20, 3)),
            Coding::Expounded(
                (0..10)
                    .map(|band| step(22 - band as u8 % 3, 9 * band))
                    .collect(),
            ),
        ] {
            let planes =
                [plane((1, 1), 1), plane((2, 1), 2)].map(|plane| plane.coded(coding.clone()));
            let allowed = assert_within_bounds(grid, &planes, &options(3));
            assert_eq!(allowed, [0; 2], "{guard_bits} guard bits");
        }
    }
}

/// Quantised components of unlike sampling, precision, sign and steps under
/// every progression, and the irreversible component transform over shared
/// sampling and mixed signs.
#[test]
fn quantised_components_mix_with_every_progression() {
    let grid = (131, 77);
    let coding = |bits: u8, seed: u16| {
        if seed.is_multiple_of(2) {
            Coding::Derived(step(bits + 1, 100 * seed))
        } else {
            Coding::Expounded(
                (0..7)
                    .map(|band| step(bits + 2, 60 * band * seed))
                    .collect(),
            )
        }
    };
    let forms = [
        ((2, 2), 8, false),
        ((2, 2), 8, true),
        ((2, 2), 8, false),
        ((1, 4), 16, true),
        ((128, 64), 20, false),
    ];
    let planes: Vec<_> = forms
        .into_iter()
        .zip(1..)
        .map(|((separation, bits, signed), seed)| {
            Plane::new(grid, bits, signed, separation, Content::Noise, seed.into())
                .coded(coding(bits, seed))
        })
        .collect();
    for progression in PROGRESSIONS {
        for transform in [false, true] {
            let options = options(2)
                .with_code_block_exponents(3, 4)
                .with_progression(progression)
                .with_component_transform(transform);
            assert_within_bounds(grid, &planes, &options);
        }
    }
}
