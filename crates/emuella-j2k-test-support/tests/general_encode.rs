//! Round trips of the general encoder through the public decoder, at the
//! bounds of each parameter: exact without quantisation, and otherwise within
//! the error that the step sizes allow.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeError, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePacketHeaders,
    GeneralEncodeQuantization, GeneralEncodeStep as Step, GeneralEncodeTileParts,
    GeneralEncodeTileProgression, GeneralEncodeVolume, encode, encode_with_markers,
};
use emuella_j2k_core::{
    ComponentLayout, ComponentSelection, DecodeMode, DecodeOptions, ImageData, J2kError,
    PartialDecodeOptions, Region, ResolutionLevel, SampleEndian, TileSelection, decode,
    decode_partial,
};

/// Component stages of Part 2.
#[path = "general_encode/arrays.rs"]
mod arrays;
/// Part 2 beside everything above.
#[path = "general_encode/part2.rs"]
mod part2;
/// The bypass start of Part 2, and every extension beside every other.
#[path = "general_encode/together.rs"]
mod together;
/// Decompositions and kernels of Part 2.
#[path = "general_encode/wavelet.rs"]
mod wavelet;

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

const TILE_PARTS: [GeneralEncodeTileParts; 3] = [
    GeneralEncodeTileParts::Single,
    GeneralEncodeTileParts::ByResolution,
    GeneralEncodeTileParts::ByComponent,
];

/// Columns or rows from the first to before the second.
type Span = (u64, u64);

/// The multiples of `divisor` in a span, counted in units of it.
fn divided((start, end): Span, divisor: u64) -> Span {
    (start.div_ceil(divisor), end.div_ceil(divisor))
}

fn length((start, end): Span) -> usize {
    (end - start) as usize
}

/// The image area: its corner on the reference grid and its extent.
#[derive(Clone, Copy, Debug)]
struct Area {
    origin: (u32, u32),
    size: (u32, u32),
}

impl From<(u32, u32)> for Area {
    fn from(size: (u32, u32)) -> Self {
        Self {
            origin: (0, 0),
            size,
        }
    }
}

impl Area {
    /// Its columns and its rows.
    fn spans(self) -> [Span; 2] {
        [(self.origin.0, self.size.0), (self.origin.1, self.size.1)]
            .map(|(origin, size)| (origin.into(), u64::from(origin) + u64::from(size)))
    }

    /// The columns and the rows of a component's samples.
    fn sampled(self, separation: (u8, u8)) -> [Span; 2] {
        let [across, down] = self.spans();
        [
            divided(across, separation.0.into()),
            divided(down, separation.1.into()),
        ]
    }

    /// The columns and then the rows into which the tiles cut the area, found
    /// by walking the tile grid.
    fn tiles(self, options: &GeneralEncodeOptions) -> [Vec<Span>; 2] {
        let [across, down] = self.spans();
        let Some((width, height)) = options.tile_size else {
            return [vec![across], vec![down]];
        };
        [
            (across, options.tile_origin.0, u64::from(width)),
            (down, options.tile_origin.1, u64::from(height)),
        ]
        .map(|((start, end), origin, size)| {
            (u64::from(origin)..end)
                .step_by(size as usize)
                .map(|at| (at.max(start), (at + size).min(end)))
                .filter(|(from, to)| from < to)
                .collect()
        })
    }
}

/// One component's description and tightly packed samples.
#[derive(Clone)]
struct Plane {
    bits: u8,
    signed: bool,
    separation: (u8, u8),
    samples: Vec<u8>,
    coding: Coding,
    guard_bits: Option<u8>,
    /// How the component is coded, unless as the options say.
    own: Option<GeneralEncodeCoding>,
    /// The deadzone adjustment of each sub-band, or none.
    deadzones: Vec<i16>,
    /// Whether a trellis chose the indices.
    trellis: bool,
    /// How many times half its range a DC offset puts the samples from zero.
    reach: f64,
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
        area: impl Into<Area>,
        bits: u8,
        signed: bool,
        separation: (u8, u8),
        content: Content,
        seed: u32,
    ) -> Self {
        let [width, height] = area
            .into()
            .sampled(separation)
            .map(|span| length(span) as u32);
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
            own: None,
            deadzones: Vec::new(),
            trellis: false,
            reach: 1.0,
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

    fn with_own(mut self, own: GeneralEncodeCoding) -> Self {
        self.own = Some(own);
        self
    }

    /// The most steps by which a coefficient of a sub-band can be missed: half
    /// of one, or all of the zero bin on one side (Equation C-4 of Part 2, PDF
    /// page 55). A trellis has values of each parity a whole step from any
    /// coefficient at most, and small ones are decoded a sixteenth nearer to zero
    /// (D.4.1 of Part 2, PDF page 61).
    fn missed_steps(&self, band: usize) -> f64 {
        if self.trellis {
            return 17.0 / 16.0;
        }
        let adjustment = self.deadzones.get(band).copied().unwrap_or(0);
        (1.0 - f64::from(adjustment) / 32768.0).max(0.5)
    }

    fn levels(&self, options: &GeneralEncodeOptions) -> u8 {
        self.own
            .map_or(options.decomposition_levels, |own| own.decomposition_levels)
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

fn encoded(area: impl Into<Area>, planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<u8> {
    marked(
        area.into(),
        planes,
        options,
        &GeneralEncodeMarkers::default(),
    )
}

fn marked(
    area: Area,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Vec<u8> {
    tried(area, planes, options, markers)
        .unwrap_or_else(|error| panic!("{area:?} {options:?}: {error}"))
}

fn tried(
    area: Area,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<Vec<u8>, GeneralEncodeError> {
    let components: Vec<_> = planes
        .iter()
        .map(|plane| {
            let width = length(area.sampled(plane.separation)[0]);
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
            let component = match plane.guard_bits {
                Some(guard_bits) => component.with_guard_bits(guard_bits),
                None => component,
            };
            match &plane.own {
                Some(own) => component.with_coding(own),
                None => component,
            }
        })
        .collect();
    encode_with_markers(
        &GeneralEncodeImage::new(area.size.0, area.size.1, &components)
            .with_origin(area.origin.0, area.origin.1),
        options,
        markers,
    )
}

/// Encode, decode through the public API, compare every component
/// description and return the decoded planes.
fn round_trip(area: Area, planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<Vec<u8>> {
    decoded(area, planes, &encoded(area, planes, options))
        .unwrap_or_else(|error| panic!("{area:?} {options:?}: {error}"))
}

/// Decode an encoding of `planes` through the public API, compare every
/// component description and return the decoded planes.
fn decoded(area: Area, planes: &[Plane], codestream: &[u8]) -> Result<Vec<Vec<u8>>, J2kError> {
    let request = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let image = decode(codestream, &request)?;
    assert_eq!((image.info.width, image.info.height), area.size);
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
    Ok(decoded)
}

fn assert_round_trip(area: impl Into<Area>, planes: &[Plane], options: &GeneralEncodeOptions) {
    let area = area.into();
    let decoded = round_trip(area, planes, options);
    for (index, (decoded, plane)) in decoded.iter().zip(planes).enumerate() {
        assert!(
            *decoded == plane.samples,
            "component {index} of {} differs: {area:?} {} bits, {options:?}",
            planes.len(),
            plane.bits
        );
    }
}

/// Encode with markers, decode and compare every sample.
fn assert_marked_round_trip(
    area: impl Into<Area>,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) {
    let area = area.into();
    let decoded = decoded(area, planes, &marked(area, planes, options, markers))
        .unwrap_or_else(|error| panic!("{area:?} {options:?} {markers:?}: {error}"));
    for (index, (decoded, plane)) in decoded.iter().zip(planes).enumerate() {
        assert!(
            *decoded == plane.samples,
            "component {index} differs: {area:?} {options:?} {markers:?}"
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

fn step(exponent: u8, mantissa: u16) -> Step {
    Step::new(exponent, mantissa).unwrap()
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
                step(first.exponent() + level - levels, first.mantissa())
            })
            .collect(),
        Coding::Expounded(steps) => steps.clone(),
    }
}

/// One level of 9-7 synthesis of a line from coordinate `start`, straight
/// from F.3.6, F.3.8.2 and Table F.4 (PDF pages 140 to 142): halve a lone odd
/// sample, or else extend, scale and lift, even places first.
fn synthesise(start: u64, low: &[f64], high: &[f64]) -> Vec<f64> {
    const ALPHA: f64 = -1.586_134_342_059_924;
    const BETA: f64 = -0.052_980_118_572_961;
    const GAMMA: f64 = 0.882_911_075_530_934;
    const DELTA: f64 = 0.443_506_852_043_971;
    const K: f64 = 1.230_174_104_914_001;
    let length = low.len() + high.len();
    if length == 1 {
        return low
            .iter()
            .copied()
            .chain(high.iter().map(|value| value / 2.0))
            .collect();
    }
    // Four samples of whole-sample symmetric extension on each side.
    let is_even = |index: usize| (start + index as u64).is_multiple_of(2);
    let mut line: Vec<f64> = (-4..length as i64 + 4)
        .map(|place| {
            let period = 2 * (length as i64 - 1);
            let folded = place.rem_euclid(period);
            let place = start + folded.min(period - folded) as u64;
            if place.is_multiple_of(2) {
                K * low[(place / 2 - start.div_ceil(2)) as usize]
            } else {
                high[(place / 2 - start / 2) as usize] / K
            }
        })
        .collect();
    for (step, weight) in [DELTA, GAMMA, BETA, ALPHA].into_iter().enumerate() {
        for index in 1 + step..line.len() - 1 - step {
            if is_even(index) == step.is_multiple_of(2) {
                line[index] -= weight * (line[index - 1] + line[index + 1]);
            }
        }
    }
    line[4..4 + length].to_vec()
}

/// The filters pass a constant through the low band alone, unchanged, and an
/// alternation through the high band alone, doubled.
#[test]
fn the_reference_synthesis_has_the_filters_gains() {
    for start in 0..2_u64 {
        for length in 1..12 {
            let end = start + length;
            let low = (end.div_ceil(2) - start.div_ceil(2)) as usize;
            let high = length as usize - low;
            let near = |line: Vec<f64>, expected: &dyn Fn(u64) -> f64| {
                assert_eq!(line.len(), length as usize);
                for (place, value) in (start..).zip(line) {
                    assert!((value - expected(place)).abs() < 1e-9, "{start} {length}");
                }
            };
            if low > 0 {
                near(
                    synthesise(start, &vec![1.0; low], &vec![0.0; high]),
                    &|_| 1.0,
                );
            }
            if high > 0 {
                near(
                    synthesise(start, &vec![0.0; low], &vec![2.0; high]),
                    &|place| if place.is_multiple_of(2) { -1.0 } else { 1.0 },
                );
            }
        }
    }
}

/// How far an error of at most one in every coefficient of a band can move a
/// sample of a line: the largest sum of response magnitudes, for the low band
/// left after `levels` and then for the high band of each level from the
/// coarsest.
fn line_gains(line: Span, levels: u8) -> Vec<f64> {
    let spans: Vec<_> = (0..=levels)
        .map(|level| divided(line, 1 << level))
        .collect();
    let gain = |level: usize, high: bool| {
        let count = if high {
            length(spans[level - 1]) - length(spans[level])
        } else {
            length(spans[level])
        };
        let mut sums = vec![0.0_f64; length(line)];
        for at in 0..count {
            let mut line: Vec<_> = (0..count).map(|k| f64::from(u8::from(k == at))).collect();
            let mut band_is_high = high;
            for level in (1..=level).rev() {
                let joined = spans[level - 1];
                let other = vec![0.0; length(joined) - line.len()];
                line = if band_is_high {
                    synthesise(joined.0, &other, &line)
                } else {
                    synthesise(joined.0, &line, &other)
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
/// misses by up to some 32 parts in a million of the largest sample. The
/// bound is that of the worst tile. Without quantisation there is no error.
fn error_bounds(area: Area, planes: &[Plane], options: &GeneralEncodeOptions) -> Vec<f64> {
    let mut errors: Vec<f64> = planes
        .iter()
        .map(|plane| {
            if matches!(plane.coding, Coding::Reversible) {
                return 0.0;
            }
            let levels = plane.levels(options);
            // Of each tile's lines, the gains from every band and from the low
            // band that each level's high band joins, coarsest first.
            let gains = |spans: Vec<Span>, separation: u8| -> Vec<(Vec<f64>, Vec<f64>)> {
                let mut spans: Vec<_> = spans
                    .into_iter()
                    .map(|span| divided(span, separation.into()))
                    .filter(|(start, end)| start < end)
                    .collect();
                spans.dedup();
                spans
                    .into_iter()
                    .map(|span| {
                        let low = (1..=levels).rev().map(|level| line_gains(span, level)[0]);
                        (line_gains(span, levels), low.collect())
                    })
                    .collect()
            };
            let [columns, rows] = area.tiles(options);
            let (columns, rows) = (
                gains(columns, plane.separation.0),
                gains(rows, plane.separation.1),
            );
            let steps = sub_band_steps(&plane.coding, levels);
            let error = |(across, low_across): &(Vec<f64>, Vec<f64>),
                         (down, low_down): &(Vec<f64>, Vec<f64>)|
             -> f64 {
                steps
                    .iter()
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
                        let power = i32::from(plane.bits) + gain - i32::from(step.exponent());
                        let size = 2_f64.powi(power) * (1.0 + f64::from(step.mantissa()) / 2048.0);
                        size * plane.missed_steps(band) * spread
                    })
                    .sum()
            };
            columns
                .iter()
                .flat_map(|across| rows.iter().map(|down| error(across, down)))
                .fold(0.0, f64::max)
        })
        .collect();
    mix_errors(&mut errors, planes, options);
    errors
}

/// Pass the errors of three transformed components on to those they make.
fn mix_errors(errors: &mut [f64], planes: &[Plane], options: &GeneralEncodeOptions) {
    if options.component_transform && !matches!(planes[0].coding, Coding::Reversible) {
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
        let reach = planes[..3].iter().map(|plane| plane.reach);
        let largest_sample = 2_f64.powi(i32::from(planes[0].bits) - 1) * reach.fold(1.0, f64::max);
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
}

/// Encode, decode and hold every sample to its component's bound. Returns the
/// largest whole error each bound allows.
fn assert_within_bounds(
    area: impl Into<Area>,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
) -> Vec<i64> {
    let area = area.into();
    let decoded = round_trip(area, planes, options);
    within_bounds(area, planes, options, &decoded)
}

/// Hold every sample of `decoded` to its component's bound. Returns the largest
/// whole error each bound allows.
fn within_bounds(
    area: Area,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
    decoded: &[Vec<u8>],
) -> Vec<i64> {
    within_errors(
        planes,
        decoded,
        error_bounds(area, planes, options),
        &|| format!("{area:?} {options:?}"),
    )
}

/// Hold every sample of `decoded` to its component's error before rounding.
/// Returns the largest whole error each allows.
fn within_errors(
    planes: &[Plane],
    decoded: &[Vec<u8>],
    bounds: Vec<f64>,
    named: &dyn Fn() -> String,
) -> Vec<i64> {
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
                2_f64.powi(i32::from(plane.bits) - 20) * plane.reach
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
                "component {index} of {} is off by {largest}, over {allowed}: {} bits, {}",
                planes.len(),
                plane.bits,
                named()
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

fn precincts(sizes: &[(u8, u8)]) -> [(u8, u8); 33] {
    let mut exponents = [*sizes.last().unwrap(); 33];
    exponents[..sizes.len()].copy_from_slice(sizes);
    exponents
}

/// Every way to place a short line of samples, the tile grid's start and the
/// tiles' length within a few samples of one another, paired with a shuffle
/// of the same for the rows.
#[test]
fn every_small_origin_and_tile_round_trips() {
    let mut lines = Vec::new();
    for origin in 0..=4_u32 {
        for size in 1..=7 {
            for tile in 1..=6 {
                for tile_origin in (origin + 1).saturating_sub(tile)..=origin {
                    lines.push((origin, size, tile, tile_origin));
                }
            }
        }
    }
    let count = lines.len();
    assert_eq!(count, 490);
    for (index, across) in lines.iter().enumerate() {
        // 211 is prime to the count, so each row line serves once.
        let down = lines[(index * 211 + 97) % count];
        let area = Area {
            origin: (across.0, down.0),
            size: (across.1, down.1),
        };
        let separations = [(1, 1), (2, 3), (4, 1)]
            .into_iter()
            .filter(|separation| area.sampled(*separation).iter().all(|(a, b)| a < b));
        let planes = |coding: Coding| -> Vec<_> {
            separations
                .clone()
                .zip(1..)
                .map(|(separation, seed)| {
                    Plane::new(area, 8, seed == 2, separation, Content::Noise, seed)
                        .coded(coding.clone())
                })
                .collect()
        };
        for levels in [0, 1, 3] {
            let options = options(levels)
                .with_code_block_exponents(2, 2)
                .with_tile_origin(across.3, down.3)
                .with_tile_size(across.2, down.2);
            assert_round_trip(area, &planes(Coding::Reversible), &options);
            for exponent in [18, 8] {
                let planes = planes(Coding::Derived(step(exponent, 700)));
                let allowed = assert_within_bounds(area, &planes, &options);
                assert!(exponent == 8 || allowed.iter().all(|error| *error == 0));
            }
        }
    }
}

/// Precincts of every small size and shape, alike and unlike from one
/// resolution level to the next, under every progression and every division
/// into tile-parts, on tiles away from the origin. Components sampled by
/// powers of two suit every progression.
#[test]
fn precincts_and_tile_parts_round_trip_in_every_progression() {
    let area = Area {
        origin: (13, 7),
        size: (45, 38),
    };
    let planes = [
        Plane::new(area, 8, false, (1, 1), Content::Noise, 1),
        Plane::new(area, 12, true, (2, 1), Content::Noise, 2),
        Plane::new(area, 5, false, (4, 8), Content::Smooth, 3),
    ];
    let sizes = [
        precincts(&[(0, 0), (1, 1), (1, 1), (1, 1)]),
        precincts(&[(0, 1), (1, 2), (2, 1), (3, 4)]),
        precincts(&[(2, 0), (4, 3), (3, 3), (1, 5)]),
        precincts(&[(15, 15), (3, 2), (15, 4), (5, 15)]),
    ];
    for exponents in sizes {
        for levels in [0, 1, 3] {
            for progression in PROGRESSIONS {
                for division in TILE_PARTS {
                    let options = options(levels)
                        .with_code_block_exponents(3, 2)
                        .with_progression(progression)
                        .with_precinct_exponents(exponents)
                        .with_tile_origin(5, 3)
                        .with_tile_size(23, 17);
                    // Precincts of a sample or two give a position
                    // progression more tile-parts than a tile may have.
                    let division = if exponents[levels as usize].0 < 3 {
                        GeneralEncodeTileParts::Single
                    } else {
                        division
                    };
                    let options = options.with_tile_parts(division);
                    assert_round_trip(area, &planes, &options);
                }
            }
        }
    }
}

/// The component transforms work on each tile alone.
#[test]
fn component_transforms_round_trip_in_tiles() {
    let area = Area {
        origin: (31, 9),
        size: (40, 33),
    };
    let options = options(2)
        .with_component_transform(true)
        .with_tile_origin(30, 0)
        .with_tile_size(17, 11);
    for coding in [Coding::Reversible, Coding::Derived(step(20, 77))] {
        let planes = [1, 2, 3, 4].map(|seed| {
            Plane::new(area, 8, false, (1, 1), Content::Noise, seed).coded(coding.clone())
        });
        match coding {
            Coding::Reversible => assert_round_trip(area, &planes, &options),
            _ => assert_eq!(assert_within_bounds(area, &planes, &options), [0; 4]),
        }
    }
}

/// The far corner of the reference grid, where a tile or a precinct would end
/// past 2^32 - 1.
#[test]
fn an_image_at_the_end_of_the_reference_grid_round_trips() {
    let area = Area {
        origin: (u32::MAX - 41, u32::MAX - 30),
        size: (41, 30),
    };
    let planes = [(1, 1), (2, 2), (3, 5)]
        .map(|separation| Plane::new(area, 11, true, separation, Content::Noise, 8));
    for levels in [0, 2, 32] {
        let options = options(levels).with_tile_origin(u32::MAX - 50, u32::MAX - 33);
        for options in [
            options,
            options.with_tile_size(16, 9),
            options.with_tile_size(u32::MAX, u32::MAX),
        ] {
            assert_round_trip(area, &planes, &options);
            // The last tile alone, which ends past the grid.
            let [columns, rows] = area.tiles(&options);
            let (across, down) = (columns[columns.len() - 1], rows[rows.len() - 1]);
            let window = Area {
                origin: (across.0 as u32, down.0 as u32),
                size: (length(across) as u32, length(down) as u32),
            };
            // Of the components that have a sample there.
            let held: Vec<_> = (0..)
                .zip(&planes)
                .filter(|(_, plane)| {
                    let spans = window.sampled(plane.separation);
                    spans.iter().all(|(start, end)| start < end)
                })
                .collect();
            assert!(held.len() >= 2);
            let request = PartialDecodeOptions::default()
                .with_tile(Some(TileSelection {
                    tile_x: columns.len() as u32 - 1,
                    tile_y: rows.len() as u32 - 1,
                }))
                .with_components(ComponentSelection::Indices(
                    held.iter().map(|(index, _)| *index).collect(),
                ))
                .with_target_layout(ComponentLayout::Planar);
            let image = decode_partial(&encoded(area, &planes, &options), &request)
                .unwrap_or_else(|error| panic!("{request:?} {options:?}: {error}"));
            let ImageData::Planes(decoded) = image.data else {
                panic!("planar output was requested");
            };
            assert_eq!(decoded.len(), held.len());
            for (decoded, (_, plane)) in decoded.iter().zip(held) {
                let source = plane.values(&plane.samples);
                let expected = cropped(area, window, plane, &source, 0);
                assert!(plane.values(decoded) == expected, "{options:?}");
            }
        }
    }
}

/// The most tiles a codestream may have, one sample each.
#[test]
fn the_largest_tile_count_round_trips() {
    let area = Area {
        origin: (1, 2),
        size: (255, 257),
    };
    let planes = [Plane::new(area, 8, false, (1, 1), Content::Noise, 4)];
    let options = options(1).with_tile_origin(1, 2).with_tile_size(1, 1);
    assert_round_trip(area, &planes, &options);
}

/// Steps for each of the 94 or 97 sub-bands of 31 and 32 decompositions,
/// which only the expounded form can signal.
#[test]
fn expounded_steps_hold_at_the_most_decompositions() {
    for levels in [31, 32] {
        let bands = 1 + 3 * u16::from(levels);
        for (origin, size) in [
            ((0, 0), (61, 35)),
            ((0, 0), (1, 1)),
            ((7, 3), (40, 1)),
            ((3, 7), (1, 40)),
        ] {
            let area = Area { origin, size };
            for exponent in [20, 9] {
                let planes = [(8, false, 1), (10, true, 2)].map(|(bits, signed, seed)| {
                    let steps = (0..bands)
                        .map(|band| step(exponent + (band % 4) as u8, band * 21))
                        .collect();
                    Plane::new(area, bits, signed, (1, 1), Content::Noise, seed)
                        .coded(Coding::Expounded(steps))
                });
                let allowed = assert_within_bounds(area, &planes, &options(levels));
                assert!(exponent == 9 || allowed == [0; 2], "{allowed:?}");
            }
        }
    }
}

/// The low band of one level of 5-3 analysis of a line from coordinate
/// `start` (F.4.6 and equations F-9 and F-10, PDF pages 150 and 151).
fn low_pass(start: u64, line: &[i64]) -> Vec<i64> {
    let count = line.len() as i64;
    let first = (start % 2) as i64;
    if count == 1 {
        return line[first as usize..].to_vec();
    }
    let at = |place: i64| {
        let folded = place.rem_euclid(2 * count - 2);
        line[folded.min(2 * count - 2 - folded) as usize]
    };
    let high = |place| at(place) - (at(place - 1) + at(place + 1)).div_euclid(2);
    (first..count)
        .step_by(2)
        .map(|place| at(place) + (high(place - 1) + high(place + 1) + 2).div_euclid(4))
        .collect()
}

/// The image that a component's 5-3 low band gives after `levels`, tile by
/// tile and columns before rows, within the range of its samples.
fn reduced(area: Area, plane: &Plane, options: &GeneralEncodeOptions, levels: u8) -> Vec<i64> {
    let [(left, right), (top, _)] = area.sampled(plane.separation);
    let source = plane.values(&plane.samples);
    let scale = 1 << levels;
    let [(low_left, low_right), low_rows] = area
        .sampled(plane.separation)
        .map(|span| divided(span, scale));
    let width = length((low_left, low_right));
    let mut output = vec![0; width * length(low_rows)];
    let [columns, rows] = area.tiles(options);
    for down in &rows {
        for across in &columns {
            let mut across = divided(*across, plane.separation.0.into());
            let mut down = divided(*down, plane.separation.1.into());
            // The tile as columns.
            let mut tile: Vec<Vec<i64>> = (across.0..across.1)
                .map(|x| {
                    (down.0..down.1)
                        .map(|y| source[((y - top) * (right - left) + x - left) as usize])
                        .collect()
                })
                .collect();
            for _ in 0..levels {
                if length(across) == 0 || length(down) == 0 {
                    break;
                }
                for column in &mut tile {
                    *column = low_pass(down.0, column);
                }
                down = divided(down, 2);
                let rows: Vec<Vec<i64>> = (0..length(down))
                    .map(|y| {
                        let row: Vec<_> = tile.iter().map(|column| column[y]).collect();
                        low_pass(across.0, &row)
                    })
                    .collect();
                across = divided(across, 2);
                tile = (0..length(across))
                    .map(|x| rows.iter().map(|row| row[x]).collect())
                    .collect();
            }
            for (x, column) in (across.0..across.1).zip(&tile) {
                for (y, value) in (down.0..down.1).zip(column) {
                    output[(y - low_rows.0) as usize * width + (x - low_left) as usize] = *value;
                }
            }
        }
    }
    let least = if plane.signed {
        -(1 << (plane.bits - 1))
    } else {
        0
    };
    let most = least + (1 << plane.bits) - 1;
    output
        .iter()
        .map(|value| (*value).clamp(least, most))
        .collect()
}

/// The part of a component's reduced image that shows the grid's `window`.
fn cropped(area: Area, window: Area, plane: &Plane, image: &[i64], levels: u8) -> Vec<i64> {
    let spans = |area: Area| {
        area.sampled(plane.separation)
            .map(|s| divided(s, 1 << levels))
    };
    let ([across, down], [columns, rows]) = (spans(area), spans(window));
    (rows.0..rows.1)
        .flat_map(|y| {
            let row = (y - down.0) as usize * length(across);
            let start = row + (columns.0 - across.0) as usize;
            &image[start..start + length(columns)]
        })
        .copied()
        .collect()
}

/// Whole images, single tiles and regions at every reduction. A reversible
/// component must match the low band worked out here from the source; a
/// quantised one must match its own decode of the whole image, which other
/// tests hold to its error bound.
#[test]
fn regions_tiles_and_reductions_decode_from_tiled_images() {
    let area = Area {
        origin: (13, 7),
        size: (64, 50),
    };
    let separations = [(1, 1), (2, 1), (2, 3)];
    let options = options(3)
        .with_code_block_exponents(2, 3)
        .with_precinct_exponents(precincts(&[(1, 2), (2, 2), (3, 3), (4, 3)]))
        .with_tile_origin(5, 3)
        .with_tile_size(23, 17);
    // The image starts within the first tile, which leaves it one more column
    // and row of tiles than its size alone would.
    let [columns, rows] = area.tiles(&options);
    assert_eq!((columns.len(), rows.len()), (4, 4));
    let codings = [
        Coding::Reversible,
        Coding::Expounded((0..10).map(|band| step(9, 100 * band)).collect()),
    ];
    for (coding, (progression, division)) in codings.into_iter().zip([
        (ProgressionOrder::Lrcp, GeneralEncodeTileParts::ByResolution),
        (ProgressionOrder::Cprl, GeneralEncodeTileParts::ByComponent),
    ]) {
        // The decoder describes components of one form and of several apart.
        let mixed = matches!(coding, Coding::Reversible);
        let planes: Vec<_> = separations
            .into_iter()
            .zip(1..)
            .map(|(separation, seed)| {
                Plane::new(
                    area,
                    9,
                    mixed && seed == 2,
                    separation,
                    Content::Noise,
                    seed,
                )
                .coded(coding.clone())
            })
            .collect();
        let options = options
            .with_progression(progression)
            .with_tile_parts(division);
        let codestream = encoded(area, &planes, &options);
        for discard_levels in 0..=3 {
            let decode = |request: PartialDecodeOptions| -> Option<Vec<Vec<i64>>> {
                let request = request
                    .with_resolution(match discard_levels {
                        0 => ResolutionLevel::Full,
                        _ => ResolutionLevel::Reduced { discard_levels },
                    })
                    .with_target_layout(ComponentLayout::Planar);
                let image = match decode_partial(&codestream, &request) {
                    Ok(image) => image,
                    Err(J2kError::InvalidParameter { .. }) => return None,
                    Err(error) => panic!("{request:?}: {error}"),
                };
                let ImageData::Planes(decoded) = image.data else {
                    panic!("planar output was requested");
                };
                let values = decoded
                    .iter()
                    .zip(&planes)
                    .map(|(samples, plane)| plane.values(samples))
                    .collect();
                Some(values)
            };
            let whole = decode(PartialDecodeOptions::default()).unwrap();
            if matches!(coding, Coding::Reversible) {
                for (decoded, plane) in whole.iter().zip(&planes) {
                    let expected = reduced(area, plane, &options, discard_levels);
                    assert!(*decoded == expected, "{discard_levels} levels fewer");
                }
            }
            let check = |request: PartialDecodeOptions, window: Area| {
                let expected: Vec<_> = planes
                    .iter()
                    .zip(&whole)
                    .map(|(plane, whole)| cropped(area, window, plane, whole, discard_levels))
                    .collect();
                // A component may have no sample of a small window left.
                let found = decode(request);
                if expected.iter().any(Vec::is_empty) {
                    assert_eq!(found, None, "{window:?} at {discard_levels} fewer");
                } else {
                    assert!(
                        found == Some(expected),
                        "{window:?} at {discard_levels} fewer"
                    );
                }
            };
            for (tile_y, down) in (0..).zip(&rows) {
                for (tile_x, across) in (0..).zip(&columns) {
                    let window = Area {
                        origin: (across.0 as u32, down.0 as u32),
                        size: (length(*across) as u32, length(*down) as u32),
                    };
                    let tile = TileSelection { tile_x, tile_y };
                    check(
                        PartialDecodeOptions::default().with_tile(Some(tile)),
                        window,
                    );
                }
            }
            // From within one tile to across all sixteen, at odd places.
            for (x, y, width, height) in [
                (0, 0, 24, 24),
                (17, 3, 25, 31),
                (1, 1, 63, 49),
                (33, 21, 24, 24),
            ] {
                let window = Area {
                    origin: (area.origin.0 + x, area.origin.1 + y),
                    size: (width, height),
                };
                let region = Region {
                    x,
                    y,
                    width,
                    height,
                };
                check(
                    PartialDecodeOptions::default().with_region(Some(region)),
                    window,
                );
            }
        }
    }
}

const PACKET_HEADERS: [GeneralEncodePacketHeaders; 3] = [
    GeneralEncodePacketHeaders::BitStream,
    GeneralEncodePacketHeaders::MainHeader,
    GeneralEncodePacketHeaders::TilePartHeaders,
];

/// Volumes that cut the resolution levels of components 0 to 2 up unevenly,
/// each in another progression, some of them with nothing left to place.
fn uneven_volumes() -> [GeneralEncodeVolume; 6] {
    let volume = GeneralEncodeVolume::new;
    [
        volume(ProgressionOrder::Pcrl)
            .with_resolutions(0, 2)
            .with_components(1, 3),
        volume(ProgressionOrder::Rlcp).with_resolutions(0, 1),
        volume(ProgressionOrder::Rlcp)
            .with_resolutions(0, 1)
            .with_components(0, 1),
        volume(ProgressionOrder::Cprl)
            .with_resolutions(1, 4)
            .with_components(0, 2),
        volume(ProgressionOrder::Lrcp).with_resolutions(20, 33),
        volume(ProgressionOrder::Rpcl),
    ]
}

/// Every combination of the optional markers with every place for the packet
/// headers, division into tile-parts and progression, with and without
/// progression order changes for the image and for one tile.
#[test]
fn every_marker_combination_round_trips() {
    let area = Area {
        origin: (13, 7),
        size: (33, 20),
    };
    let planes = [
        Plane::new(area, 8, false, (1, 1), Content::Noise, 1),
        Plane::new(area, 12, true, (2, 1), Content::Noise, 2),
        Plane::new(area, 5, false, (4, 8), Content::Smooth, 3),
    ];
    let volumes = uneven_volumes();
    let [_, _, _, _, _, last] = volumes;
    let own = [last.with_components(2, 3), volumes[1], last];
    let tiles = [GeneralEncodeTileProgression::new(2, &own)];
    let comments = [
        GeneralEncodeComment::Latin(b"round trip"),
        GeneralEncodeComment::Binary(&[0xff, 0x90, 0, 10]),
    ];
    let none = GeneralEncodeMarkers::default();
    let changes = [
        none,
        none.with_progression_volumes(&volumes),
        none.with_tile_progressions(&tiles),
        none.with_progression_volumes(&volumes)
            .with_tile_progressions(&tiles)
            .with_comments(&comments),
    ];
    for progression in PROGRESSIONS {
        for division in TILE_PARTS {
            let options = options(3)
                .with_code_block_exponents(3, 2)
                .with_progression(progression)
                .with_precinct_exponents(precincts(&[(2, 2), (4, 3), (3, 3), (3, 5)]))
                .with_tile_origin(5, 3)
                .with_tile_size(23, 17)
                .with_tile_parts(division);
            for (packet_headers, markers) in PACKET_HEADERS
                .into_iter()
                .flat_map(|packet_headers| changes.map(|markers| (packet_headers, markers)))
            {
                // Volumes for the whole image replace the progression.
                if progression != PROGRESSIONS[0] && !markers.progression_volumes.is_empty() {
                    continue;
                }
                for chosen in 0..16 {
                    let markers = markers
                        .with_packet_headers(packet_headers)
                        .with_start_of_packet(chosen & 1 != 0)
                        .with_end_of_packet_header(chosen & 2 != 0)
                        .with_tile_part_lengths(chosen & 4 != 0)
                        .with_packet_lengths(chosen & 8 != 0);
                    assert_marked_round_trip(area, &planes, &options, &markers);
                }
            }
        }
    }
}

/// The last tile-parts of a tile may hold packet headers in PPT marker
/// segments and no data at all: only component 0 has any here.
#[test]
fn packed_headers_of_tile_parts_without_data_round_trip() {
    let grid = (20, 9);
    let planes: Vec<_> = (0..4)
        .map(|seed| {
            let mut plane = Plane::new(grid, 8, false, (1, 1), Content::Noise, seed);
            if seed > 0 {
                plane.samples.fill(128);
            }
            plane
        })
        .collect();
    let options = options(2)
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent);
    for packet_headers in PACKET_HEADERS {
        let markers = GeneralEncodeMarkers::default().with_packet_headers(packet_headers);
        for markers in [markers, markers.with_packet_lengths(true)] {
            assert_marked_round_trip(grid, &planes, &options, &markers);
        }
    }
}

/// Partial decodes, which may use the pointers to skip, give what they give
/// without markers.
#[test]
fn markers_do_not_change_partial_decodes() {
    let area = Area {
        origin: (13, 7),
        size: (64, 50),
    };
    let planes = [
        Plane::new(area, 9, false, (1, 1), Content::Noise, 1),
        Plane::new(area, 9, false, (2, 1), Content::Noise, 2),
        Plane::new(area, 9, false, (2, 2), Content::Noise, 3),
    ];
    let volumes = uneven_volumes();
    for division in TILE_PARTS {
        let options = options(3)
            .with_code_block_exponents(2, 3)
            .with_precinct_exponents(precincts(&[(2, 2), (3, 2), (3, 3), (4, 3)]))
            .with_tile_origin(5, 3)
            .with_tile_size(23, 17)
            .with_tile_parts(division);
        let plain = encoded(area, &planes, &options);
        for packet_headers in PACKET_HEADERS {
            let markers = GeneralEncodeMarkers::default()
                .with_progression_volumes(&volumes)
                .with_start_of_packet(true)
                .with_end_of_packet_header(true)
                .with_tile_part_lengths(true)
                .with_packet_lengths(true)
                .with_packet_headers(packet_headers);
            let marked = marked(area, &planes, &options, &markers);
            for discard_levels in 0..=3 {
                let request = PartialDecodeOptions::default()
                    .with_resolution(match discard_levels {
                        0 => ResolutionLevel::Full,
                        _ => ResolutionLevel::Reduced { discard_levels },
                    })
                    .with_target_layout(ComponentLayout::Planar);
                let tile = TileSelection {
                    tile_x: 1,
                    tile_y: 2,
                };
                let region = Region {
                    x: 17,
                    y: 3,
                    width: 25,
                    height: 31,
                };
                for request in [
                    request.clone(),
                    request.clone().with_tile(Some(tile)),
                    request.with_region(Some(region)),
                ] {
                    let expected = decode_partial(&plain, &request).unwrap();
                    let found = decode_partial(&marked, &request)
                        .unwrap_or_else(|error| panic!("{markers:?} {request:?}: {error}"));
                    assert_eq!(found.info, expected.info);
                    assert!(found.data == expected.data, "{markers:?} {request:?}");
                }
            }
        }
    }
}

/// Series of several marker segments: a tile of 65792 packets, whose numbers
/// wrap, and as many tiles as there may be, for TLM and for PPM.
#[test]
fn markers_round_trip_in_several_segments() {
    let all = GeneralEncodeMarkers::default()
        .with_start_of_packet(true)
        .with_end_of_packet_header(true)
        .with_tile_part_lengths(true)
        .with_packet_lengths(true);
    let packets = (257, 256);
    let plane = [Plane::new(packets, 3, false, (1, 1), Content::Noise, 1)];
    let one_sample = options(0).with_precinct_exponents(precincts(&[(0, 0)]));
    for packet_headers in PACKET_HEADERS {
        let markers = all.with_packet_headers(packet_headers);
        assert_marked_round_trip(packets, &plane, &one_sample, &markers);
    }
    let tiles = (255, 257);
    let plane = [Plane::new(tiles, 8, false, (1, 1), Content::Noise, 4)];
    let markers = all.with_packet_headers(GeneralEncodePacketHeaders::MainHeader);
    assert_marked_round_trip(tiles, &plane, &options(1).with_tile_size(1, 1), &markers);
}

/// Progression order changes for every component there may be, in the two-byte
/// form of their fields, and on both sides of where that form starts.
#[test]
fn progression_changes_round_trip_over_many_components() {
    for count in [256_u16, 257, 16_384] {
        let grid = (3, 2);
        let planes: Vec<_> = (0..count)
            .map(|seed| Plane::new(grid, 6, false, (1, 1), Content::Noise, seed.into()))
            .collect();
        let volumes = [
            GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_components(count - 1, 16_384),
            GeneralEncodeVolume::new(ProgressionOrder::Rpcl).with_components(100, count),
            GeneralEncodeVolume::new(ProgressionOrder::Rlcp),
        ];
        let markers = GeneralEncodeMarkers::default()
            .with_progression_volumes(&volumes)
            .with_packet_lengths(true);
        assert_marked_round_trip(grid, &planes, &options(1), &markers);
    }
}

/// The styles whose bits of Table A.19 (PDF page 49) are set in `chosen`.
fn styles(chosen: u8) -> GeneralEncodeCodeBlockStyle {
    [
        GeneralEncodeCodeBlockStyle::BYPASS,
        GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
        GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
        GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
        GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
        GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
    ]
    .into_iter()
    .enumerate()
    .filter(|(bit, _)| chosen & (1 << bit) != 0)
    .fold(GeneralEncodeCodeBlockStyle::NONE, |styles, (_, style)| {
        styles.with(style)
    })
}

/// Every combination of the code-block styles, over code-blocks from the
/// smallest to the largest, bit-planes from one to beyond where the bypass
/// starts and full, dense and nearly empty sub-bands.
#[test]
fn every_code_block_style_round_trips() {
    let grid = (45, 38);
    for chosen in 0..64 {
        for (seed, (bits, signed, content)) in (0..).zip([
            (12, false, Content::Noise),
            (27, true, Content::Noise),
            (9, true, Content::Extremes),
            (8, false, Content::Smooth),
            (1, false, Content::Noise),
        ]) {
            let planes = [Plane::new(grid, bits, signed, (1, 1), content, seed)];
            for (levels, (width, height)) in [
                (0, (2, 2)),
                (1, (4, 3)),
                (3, (3, 5)),
                (2, (6, 6)),
                (1, (10, 2)),
            ] {
                let options = options(levels)
                    .with_code_block_exponents(width, height)
                    .with_code_block_style(styles(chosen));
                assert_round_trip(grid, &planes, &options);
            }
        }
    }
}

/// Every combination of styles again, under both component transforms and in
/// tiles, with the markers and the places for packet headers taken in turn.
#[test]
fn styles_combine_with_transforms_tiles_and_markers() {
    let area = Area {
        origin: (13, 7),
        size: (45, 38),
    };
    let steps: Vec<_> = (0..7).map(|band| step(17, 300 * band)).collect();
    for chosen in 0..64_u8 {
        let turn = usize::from(chosen);
        let options = options(2)
            .with_code_block_exponents(3, 4)
            .with_code_block_style(styles(chosen))
            .with_component_transform(true)
            .with_progression(PROGRESSIONS[turn % 5])
            .with_tile_parts(TILE_PARTS[turn % 3])
            .with_tile_origin(5, 3)
            .with_tile_size(31, 27);
        let markers = GeneralEncodeMarkers::default()
            .with_packet_headers(PACKET_HEADERS[turn / 3 % 3])
            .with_start_of_packet(turn % 7 < 4)
            .with_end_of_packet_header(turn % 11 < 6)
            .with_tile_part_lengths(true)
            .with_packet_lengths(true);
        let planes = |coding: Coding| {
            [1, 2, 3, 4].map(|seed| {
                Plane::new(area, 10, seed % 2 == 0, (1, 1), Content::Noise, seed)
                    .coded(coding.clone())
            })
        };
        assert_marked_round_trip(area, &planes(Coding::Reversible), &options, &markers);
        let planes = planes(Coding::Expounded(steps.clone()));
        assert_within_bounds(area, &planes, &options);
    }
}

/// Components that differ from one another in everything COC says, in
/// `coding` order: levels, code-blocks, styles and precincts.
fn unlike_codings(options: &GeneralEncodeOptions) -> [GeneralEncodeCoding; 4] {
    let coding = options.coding();
    [
        coding
            .with_decomposition_levels(5)
            .with_code_block_exponents(5, 3)
            .with_code_block_style(styles(0b00_0101)),
        coding
            .with_decomposition_levels(1)
            .with_code_block_exponents(2, 6)
            .with_code_block_style(styles(0b11_1010))
            .with_precinct_exponents(precincts(&[(4, 5), (5, 4)])),
        coding
            .with_decomposition_levels(3)
            .with_code_block_exponents(4, 4)
            .with_code_block_style(styles(0b01_0001))
            .with_precinct_exponents(precincts(&[(3, 3), (15, 15), (4, 5), (5, 5)])),
        coding
            .with_decomposition_levels(0)
            .with_code_block_exponents(10, 2)
            .with_code_block_style(styles(0b11_1111)),
    ]
}

/// Components of both wavelets and of unlike codings, with some that follow
/// the options, in every progression and division into tile-parts, with and
/// without either component transform.
#[test]
fn components_may_differ_in_everything_they_are_coded_by() {
    let area = Area {
        origin: (13, 7),
        size: (61, 47),
    };
    let volumes = uneven_volumes();
    for (turn, progression) in PROGRESSIONS.into_iter().enumerate() {
        for (division, transform) in TILE_PARTS
            .into_iter()
            .flat_map(|division| [None, Some(false), Some(true)].map(|lossy| (division, lossy)))
        {
            let options = options(2)
                .with_progression(progression)
                .with_tile_parts(division)
                .with_component_transform(transform.is_some())
                .with_tile_origin(5, 3)
                .with_tile_size(41, 37);
            let [deep, shallow, middle, none] = unlike_codings(&options);
            let lossy = |index: usize| match transform {
                Some(lossy) if index < 3 => lossy,
                _ => index % 2 == 1,
            };
            let codings = [
                None,
                Some(deep),
                Some(shallow),
                Some(middle),
                Some(none),
                None,
            ];
            let planes: Vec<_> = codings
                .into_iter()
                .enumerate()
                .map(|(index, own)| {
                    let form = match (transform, index) {
                        (Some(_), 0..3) => (9, (1, 1)),
                        _ => [
                            (8, (1, 1)),
                            (12, (2, 1)),
                            (16, (1, 1)),
                            (5, (2, 4)),
                            (11, (1, 2)),
                            (20, (4, 4)),
                        ][index],
                    };
                    let seed = index as u32 + 1;
                    let signed = index % 3 == 1;
                    let plane = Plane::new(area, form.0, signed, form.1, Content::Noise, seed);
                    let plane = match own {
                        Some(own) => plane.with_own(own),
                        None => plane,
                    };
                    let coding = match (lossy(index), index % 4) {
                        (false, _) => Coding::Reversible,
                        (true, 1) => Coding::Derived(step(form.0 + 3, 700)),
                        (true, _) => {
                            let bands = 1 + 3 * u16::from(plane.levels(&options));
                            Coding::Expounded(
                                (0..bands).map(|band| step(form.0 + 2, 90 * band)).collect(),
                            )
                        }
                    };
                    plane.coded(coding)
                })
                .collect();
            assert_within_bounds(area, &planes, &options);
            // Volumes over the levels of the deepest component, and packet
            // headers of unlike codings gathered apart from their data.
            let markers = GeneralEncodeMarkers::default()
                .with_progression_volumes(&volumes)
                .with_packet_headers(PACKET_HEADERS[turn % 3])
                .with_packet_lengths(true);
            let plain = decoded(area, &planes, &encoded(area, &planes, &options)).unwrap();
            let marked = marked(area, &planes, &options, &markers);
            assert!(decoded(area, &planes, &marked).unwrap() == plain);
        }
    }
}

/// Reductions and regions of components with unlike numbers of levels, as far
/// as every component has a level to leave out.
#[test]
fn components_of_unlike_levels_decode_in_part() {
    let area = Area {
        origin: (13, 7),
        size: (64, 50),
    };
    let options = options(3)
        .with_code_block_style(styles(0b00_0100))
        .with_tile_origin(5, 3)
        .with_tile_size(41, 37);
    let coding = options.coding();
    let planes = [
        Plane::new(area, 9, false, (1, 1), Content::Noise, 1),
        Plane::new(area, 9, false, (1, 1), Content::Noise, 2).with_own(
            coding
                .with_decomposition_levels(2)
                .with_code_block_exponents(3, 3),
        ),
        Plane::new(area, 9, false, (2, 2), Content::Noise, 3).with_own(
            coding
                .with_decomposition_levels(5)
                .with_code_block_style(styles(0b10_0011)),
        ),
    ];
    let codestream = encoded(area, &planes, &options);
    for discard_levels in 0..=3_u8 {
        let request = PartialDecodeOptions::default()
            .with_resolution(match discard_levels {
                0 => ResolutionLevel::Full,
                _ => ResolutionLevel::Reduced { discard_levels },
            })
            .with_target_layout(ComponentLayout::Planar);
        let values = |request: &PartialDecodeOptions| -> Vec<Vec<i64>> {
            let image = decode_partial(&codestream, request)
                .unwrap_or_else(|error| panic!("{request:?}: {error}"));
            let ImageData::Planes(decoded) = image.data else {
                panic!("planar output was requested");
            };
            let planes = decoded.iter().zip(&planes);
            planes
                .map(|(samples, plane)| plane.values(samples))
                .collect()
        };
        if discard_levels == 3 {
            // Component 1 has only two.
            assert!(decode_partial(&codestream, &request).is_err());
            continue;
        }
        let expected: Vec<_> = planes
            .iter()
            .map(|plane| reduced(area, plane, &options, discard_levels))
            .collect();
        assert!(
            values(&request) == expected,
            "{discard_levels} levels fewer"
        );
        let region = Region {
            x: 17,
            y: 3,
            width: 25,
            height: 31,
        };
        let window = Area {
            origin: (30, 10),
            size: (25, 31),
        };
        let found = values(&request.with_region(Some(region)));
        for ((found, whole), plane) in found.iter().zip(&expected).zip(&planes) {
            assert!(*found == cropped(area, window, plane, whole, discard_levels));
        }
    }
}

/// A COC for all but one of the components on both sides of where their index
/// widens, and for as many as there may be.
#[test]
fn many_components_with_codings_of_their_own_round_trip() {
    let grid = (3, 2);
    let options = options(1);
    let coding = options.coding();
    for count in [256_u32, 257, 16_384] {
        let planes: Vec<_> = (0..count)
            .map(|index| {
                let own = coding
                    .with_decomposition_levels((index % 3) as u8)
                    .with_code_block_style(styles((index % 64) as u8));
                Plane::new(grid, 6, false, (1, 1), Content::Noise, index).with_own(own)
            })
            .collect();
        assert_round_trip(grid, &planes, &options);
    }
}

/// The coders that write HT code-blocks: always, or where they are shorter.
const HT_CODERS: [GeneralEncodeBlockCoder; 4] = [
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement),
];

/// HT code-blocks at every precision, with either choice of passes, either
/// style they allow and either wavelet transform, with and without the
/// component transform.
#[test]
fn high_throughput_blocks_hold_every_precision() {
    let grid = (37, 29);
    for bits in 1..=27_u8 {
        for (signed, content) in [
            (false, Content::Noise),
            (true, Content::Extremes),
            (true, Content::Smooth),
        ] {
            let planes: Vec<_> = (0..3)
                .map(|seed| Plane::new(grid, bits, signed, (1, 1), content, seed))
                .collect();
            for block_coder in HT_CODERS {
                for style in [
                    GeneralEncodeCodeBlockStyle::NONE,
                    GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
                ] {
                    for component_transform in [false, true] {
                        let options = options(3)
                            .with_code_block_exponents(4, 3)
                            .with_code_block_style(style)
                            .with_component_transform(component_transform)
                            .with_block_coder(block_coder);
                        assert_round_trip(grid, &planes, &options);
                        for exponent in [(bits + 10).min(29), bits.max(2), 3] {
                            let coding = Coding::Derived(step(exponent, 0x2a5));
                            let planes: Vec<_> = planes
                                .iter()
                                .map(|plane| plane.clone().coded(coding.clone()))
                                .collect();
                            assert_within_bounds(grid, &planes, &options);
                        }
                    }
                }
            }
        }
    }
}

/// HT code-blocks of every size, whose edges cut the sub-bands anywhere.
#[test]
fn high_throughput_blocks_round_trip_at_every_size() {
    let area = Area {
        origin: (5, 3),
        size: (150, 77),
    };
    for block_coder in HT_CODERS {
        for style in [
            GeneralEncodeCodeBlockStyle::NONE,
            GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
        ] {
            let options = options(2)
                .with_code_block_style(style)
                .with_block_coder(block_coder);
            for (bits, content) in [(3, Content::Noise), (12, Content::Smooth)] {
                let planes = [Plane::new(area, bits, false, (1, 1), content, 7)];
                for width in 2..=10 {
                    for height in 2..=12 - width {
                        let options = options.with_code_block_exponents(width, height);
                        assert_round_trip(area, &planes, &options);
                    }
                }
            }
            for width in 1..=9 {
                for height in 1..=9 {
                    let grid = (width, height);
                    let planes = [Plane::new(grid, 8, false, (1, 1), Content::Noise, 7)];
                    assert_round_trip(grid, &planes, &options);
                }
            }
        }
    }
}

/// Every combination of the styles that components of both kinds of code-block
/// allow, though HT ones take only one of them.
#[test]
fn components_of_both_kinds_round_trip_in_every_style() {
    let grid = (45, 38);
    for chosen in (0..64).filter(|chosen| chosen & 0b101 == 0) {
        for (seed, (bits, signed, content)) in (0..).zip([
            (12, false, Content::Noise),
            (27, true, Content::Noise),
            (9, true, Content::Extremes),
            (8, false, Content::Smooth),
            (1, false, Content::Noise),
        ]) {
            let plane = Plane::new(grid, bits, signed, (1, 1), content, seed);
            let quantised = plane
                .clone()
                .coded(Coding::Derived(step(bits.max(2), 0x2a5)));
            for (levels, (width, height)) in [(0, (2, 2)), (1, (4, 3)), (3, (3, 5)), (2, (6, 6))] {
                for passes in [
                    GeneralEncodeHtPasses::Cleanup,
                    GeneralEncodeHtPasses::Refinement,
                ] {
                    let options = options(levels)
                        .with_code_block_exponents(width, height)
                        .with_code_block_style(styles(chosen))
                        .with_block_coder(GeneralEncodeBlockCoder::Mixed(passes));
                    assert_round_trip(grid, core::slice::from_ref(&plane), &options);
                    assert_within_bounds(grid, core::slice::from_ref(&quantised), &options);
                }
            }
        }
    }
}

/// HT code-blocks in tiles, precincts and tile-parts, in every progression
/// and under every optional marker, beside classic components and alone.
#[test]
fn high_throughput_blocks_combine_with_tiles_and_markers() {
    let area = Area {
        origin: (13, 7),
        size: (64, 50),
    };
    let volumes = uneven_volumes();
    let [_, _, _, _, _, last] = volumes;
    let own = [last];
    let tiles = [GeneralEncodeTileProgression::new(2, &own)];
    let none = GeneralEncodeMarkers::default()
        .with_start_of_packet(true)
        .with_end_of_packet_header(true)
        .with_tile_part_lengths(true)
        .with_packet_lengths(true);
    let base = options(3)
        .with_code_block_exponents(3, 2)
        .with_precinct_exponents(precincts(&[(2, 2), (4, 3), (3, 3), (3, 5)]))
        .with_tile_origin(5, 3)
        .with_tile_size(23, 17);
    let classic = base.coding();
    for block_coder in HT_CODERS {
        let plane = |bits, separation, seed| {
            Plane::new(area, bits, false, separation, Content::Noise, seed)
        };
        let other = classic
            .with_decomposition_levels(2)
            .with_block_coder(HT_CODERS[0])
            .with_code_block_style(GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL);
        let images = [
            [
                plane(8, (1, 1), 1),
                plane(12, (2, 1), 2).with_own(other),
                plane(1, (4, 8), 3),
            ],
            [
                plane(8, (1, 1), 1).with_own(classic),
                plane(12, (2, 1), 2),
                plane(5, (4, 8), 3).with_own(classic.with_code_block_style(styles(0b10_0101))),
            ],
        ];
        for planes in &images {
            for progression in PROGRESSIONS {
                for division in TILE_PARTS {
                    let options = base
                        .with_block_coder(block_coder)
                        .with_progression(progression)
                        .with_tile_parts(division);
                    assert_round_trip(area, planes, &options);
                    for packet_headers in PACKET_HEADERS {
                        for markers in [
                            none,
                            none.with_progression_volumes(&volumes),
                            none.with_tile_progressions(&tiles),
                        ] {
                            let markers = markers.with_packet_headers(packet_headers);
                            assert_marked_round_trip(area, planes, &options, &markers);
                        }
                    }
                }
            }
        }
    }
}

/// The kind of code-block and the choice of passes change no decoded sample,
/// at any resolution or in any region.
#[test]
fn high_throughput_blocks_decode_in_part_as_classic_ones() {
    let area = Area {
        origin: (13, 7),
        size: (64, 50),
    };
    let reversible = Plane::new(area, 9, false, (1, 1), Content::Noise, 1);
    let planes = [
        reversible.clone(),
        reversible.coded(Coding::Derived(step(9, 0x2a5))),
    ];
    let options = options(3)
        .with_code_block_exponents(3, 4)
        .with_tile_origin(5, 3)
        .with_tile_size(41, 37);
    let classic = encoded(area, &planes, &options);
    for block_coder in HT_CODERS {
        let high_throughput = encoded(area, &planes, &options.with_block_coder(block_coder));
        for discard_levels in 0..=3 {
            let request = PartialDecodeOptions::default()
                .with_resolution(match discard_levels {
                    0 => ResolutionLevel::Full,
                    _ => ResolutionLevel::Reduced { discard_levels },
                })
                .with_target_layout(ComponentLayout::Planar);
            let region = Region {
                x: 17,
                y: 3,
                width: 25,
                height: 31,
            };
            for request in [request.clone(), request.with_region(Some(region))] {
                let expected = decode_partial(&classic, &request).unwrap();
                let found = decode_partial(&high_throughput, &request).unwrap();
                assert!(found.data == expected.data, "{block_coder:?} {request:?}");
            }
        }
    }
}
