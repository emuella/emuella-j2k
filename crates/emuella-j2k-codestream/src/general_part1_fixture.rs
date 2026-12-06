//! Project-authored synthetic Part 1 encoder for general-path tests.
//!
//! The encoder exists to exercise the general decode path with constructs the
//! profile-scoped encoders never emit: every progression order, main-header
//! POC volumes, explicit precincts, several quality layers with code-block
//! contributions split across them, SOP and EPH markers, every code-block
//! style, main-header QCC, odd image and tile origins, component subsampling,
//! the reversible 5-3 and irreversible 9-7 transforms with derived or
//! expounded scalar quantisation, and both component transforms. The 5-3 path
//! is lossless, so decoded samples must equal the input samples exactly; the
//! 9-7 path quantises finely enough that each decoded sample is within one of
//! its input.
//!
//! It is written from ISO/IEC 15444-1:2024 (retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`): Annex A for marker syntax;
//! Annex B, B.2–B.12 (PDF pages 79–100) for the reference grid,
//! tile-components, sub-band, precinct and code-block partitions, tag trees,
//! packet headers and progression, including the position tests of
//! B.12.1.3–B.12.1.5 (pages 97–98); Annex E, E.1 (pages 129–130) for scalar
//! quantisation and the derived exponents of equation E-5; Annex F, F.4
//! (pages 143–153) for the forward transforms on absolute coordinates with
//! periodic symmetric extension, the length-one rule and the 9-7 lifting
//! parameters of Table F.4; and Annex G for the DC level shift and the forward
//! reversible component transform. The forward irreversible component
//! transform is the exact numerical inverse of the decoder matrix of
//! equations G-12 to G-14, so the round trip isolates the wavelet path.
//! Tier-1 coding uses the crate's own classic encoder. Inputs are
//! test-controlled; misuse panics.

use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;

use crate::ProgressionOrder;
use crate::tier1;

/// One component's original samples, in raster order over its
/// tile-component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticComponent {
    pub bits_per_sample: u8,
    pub signed: bool,
    pub samples: Vec<i32>,
}

/// One main-header POC progression volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticPoc {
    pub resolution_start: u8,
    pub component_start: u16,
    pub layer_end: u16,
    pub resolution_end: u8,
    pub component_end: u16,
    pub progression: ProgressionOrder,
}

/// Scalar quantisation style for the irreversible transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntheticQuantisation {
    /// One step for the lowest sub-band; the others follow equation E-5.
    Derived,
    /// One step per sub-band.
    Expounded,
}

/// Coding parameters for one synthetic single-tile codestream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticSpec {
    /// Image width and height on the reference grid.
    pub width: u32,
    pub height: u32,
    /// Image origin (XOsiz, YOsiz).
    pub image_origin: (u32, u32),
    /// Tile origin (XTOsiz, YTOsiz), at or before the image origin. The tile
    /// size is chosen so that one tile covers the image.
    pub tile_origin: (u32, u32),
    /// Per-component (XRsiz, YRsiz); empty means unit sampling everywhere.
    pub sampling: Vec<(u8, u8)>,
    pub decomposition_levels: u8,
    /// Log2 nominal code-block width and height, each 2 to 10.
    pub code_block_exponents: (u8, u8),
    /// Explicit (PPx, PPy) per resolution, lowest first; `None` selects the
    /// default maximal precincts.
    pub precincts: Option<Vec<(u8, u8)>>,
    pub layers: u16,
    pub progression: ProgressionOrder,
    pub pocs: Vec<SyntheticPoc>,
    pub sop: bool,
    pub eph: bool,
    pub code_block_style: u8,
    /// Use the irreversible 9-7 transform rather than the reversible 5-3.
    pub irreversible: bool,
    /// Quantisation style used with the irreversible transform.
    pub quantisation: SyntheticQuantisation,
    /// Apply the component transform that matches the wavelet: the
    /// reversible transform with 5-3 and the irreversible one with 9-7.
    pub component_transform: bool,
    /// Emit one main-header QCC per component with component-specific
    /// steps. Otherwise one QCD carries steps for every component.
    pub component_qcc: bool,
    /// Emit one main-header COC per component repeating the COD style.
    pub redundant_coc: bool,
    /// Minimum guard bits; the irreversible path raises it when the
    /// quantised magnitudes need more.
    pub guard_bits: u8,
}

impl SyntheticSpec {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            image_origin: (0, 0),
            tile_origin: (0, 0),
            sampling: Vec::new(),
            decomposition_levels: 2,
            code_block_exponents: (4, 4),
            precincts: None,
            layers: 1,
            progression: ProgressionOrder::Lrcp,
            pocs: Vec::new(),
            sop: false,
            eph: false,
            code_block_style: 0,
            irreversible: false,
            quantisation: SyntheticQuantisation::Expounded,
            component_transform: false,
            component_qcc: false,
            redundant_coc: false,
            guard_bits: 2,
        }
    }

    fn precinct_exponents(&self, resolution: u8) -> (u8, u8) {
        self.precincts
            .as_ref()
            .map_or((15, 15), |list| list[usize::from(resolution)])
    }

    fn separation(&self, component: usize) -> (u64, u64) {
        let (x, y) = self.sampling.get(component).copied().unwrap_or((1, 1));
        (u64::from(x), u64::from(y))
    }

    fn reference_rect(&self) -> Rect {
        let (x0, y0) = (
            u64::from(self.image_origin.0),
            u64::from(self.image_origin.1),
        );
        Rect {
            x0,
            y0,
            x1: x0 + u64::from(self.width),
            y1: y0 + u64::from(self.height),
        }
    }

    /// Absolute tile-component bounds (B-12): the single tile is the image.
    fn component_rect(&self, component: usize) -> Rect {
        let image = self.reference_rect();
        let (separation_x, separation_y) = self.separation(component);
        Rect {
            x0: image.x0.div_ceil(separation_x),
            y0: image.y0.div_ceil(separation_y),
            x1: image.x1.div_ceil(separation_x),
            y1: image.y1.div_ceil(separation_y),
        }
    }

    /// Width and height of one component's sample array.
    pub fn component_dimensions(&self, component: usize) -> (u32, u32) {
        let rect = self.component_rect(component);
        (rect.width() as u32, rect.height() as u32)
    }

    fn resolution_rect(&self, component: usize, resolution: u8) -> Rect {
        let scale = 1_u64 << (self.decomposition_levels - resolution);
        let rect = self.component_rect(component);
        Rect {
            x0: rect.x0.div_ceil(scale),
            y0: rect.y0.div_ceil(scale),
            x1: rect.x1.div_ceil(scale),
            y1: rect.y1.div_ceil(scale),
        }
    }
}

/// Half-open absolute rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x0: u64,
    y0: u64,
    x1: u64,
    y1: u64,
}

impl Rect {
    fn width(self) -> u64 {
        self.x1 - self.x0
    }

    fn height(self) -> u64 {
        self.y1 - self.y0
    }

    fn intersect(self, other: Self) -> Self {
        let x0 = self.x0.max(other.x0);
        let y0 = self.y0.max(other.y0);
        Self {
            x0,
            y0,
            x1: self.x1.min(other.x1).max(x0),
            y1: self.y1.min(other.y1).max(y0),
        }
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

/// Deterministic pseudo-random component samples spanning the full range.
pub fn synthetic_component(
    bits_per_sample: u8,
    signed: bool,
    width: u32,
    height: u32,
    seed: u32,
) -> SyntheticComponent {
    let count = width as usize * height as usize;
    let mut state = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    let range = 1_i64 << bits_per_sample;
    let low = if signed { -(range / 2) } else { 0 };
    let mut samples = Vec::with_capacity(count);
    for index in 0..count {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        // Mix a smooth ramp with noise so sub-bands carry varied magnitudes.
        let x = (index % width as usize) as i64;
        let y = (index / width as usize) as i64;
        let ramp = (x * 7 + y * 3) * range / (i64::from(width) * 7 + i64::from(height) * 3 + 1);
        let noise = i64::from(state % 64) * range / 256;
        let value = (ramp + noise).rem_euclid(range) + low;
        samples.push(value as i32);
    }
    SyntheticComponent {
        bits_per_sample,
        signed,
        samples,
    }
}

/// Encode `components` as one single-tile Part 1 codestream.
pub fn encode(spec: &SyntheticSpec, components: &[SyntheticComponent]) -> Vec<u8> {
    let levels = spec.decomposition_levels;
    assert!(!components.is_empty());
    assert!(spec.tile_origin.0 <= spec.image_origin.0);
    assert!(spec.tile_origin.1 <= spec.image_origin.1);
    let rects: Vec<Rect> = (0..components.len())
        .map(|index| spec.component_rect(index))
        .collect();
    let shifted: Vec<Vec<i32>> = components
        .iter()
        .zip(&rects)
        .map(|(component, rect)| {
            assert_eq!(component.samples.len() as u64, rect.width() * rect.height());
            let shift = if component.signed {
                0
            } else {
                1_i32 << (component.bits_per_sample - 1)
            };
            component
                .samples
                .iter()
                .map(|value| value - shift)
                .collect()
        })
        .collect();
    if spec.component_transform {
        assert!(components.len() >= 3);
        assert!(rects[0] == rects[1] && rects[0] == rects[2]);
    }

    let band_count = 1 + 3 * usize::from(levels);
    let (bands, quantisation, shared): (Vec<Vec<Band<i32>>>, Vec<Quantisation>, Quantisation) =
        if spec.irreversible {
            let mut planes: Vec<Vec<f64>> = shifted
                .iter()
                .map(|plane| plane.iter().map(|value| f64::from(*value)).collect())
                .collect();
            if spec.component_transform {
                forward_irreversible_component_transform(&mut planes);
            }
            let real: Vec<Vec<Band<f64>>> = planes
                .iter()
                .zip(&rects)
                .map(|(plane, rect)| forward_dwt(plane, *rect, levels, analyse_9_7))
                .collect();
            irreversible_quantisation(spec, components, &real)
        } else {
            let mut planes = shifted;
            if spec.component_transform {
                forward_reversible_component_transform(&mut planes);
            }
            let bands: Vec<Vec<Band<i32>>> = planes
                .iter()
                .zip(&rects)
                .map(|(plane, rect)| forward_dwt(plane, *rect, levels, analyse_5_3))
                .collect();
            let own: Vec<Quantisation> = bands
                .iter()
                .map(|component_bands| Quantisation {
                    guard_bits: spec.guard_bits,
                    style: 0,
                    steps: component_bands
                        .iter()
                        .map(|band| {
                            let magnitude =
                                band.data.iter().map(|value| value.unsigned_abs()).max();
                            let needed = 32 - magnitude.unwrap_or(0).leading_zeros() as i32;
                            let guard = i32::from(spec.guard_bits);
                            ((needed + 1 - guard).max(2 - guard).max(0) as u8, 0)
                        })
                        .collect(),
                })
                .collect();
            let shared = Quantisation {
                guard_bits: spec.guard_bits,
                style: 0,
                steps: (0..band_count)
                    .map(|band| {
                        let exponent = own.iter().map(|list| list.steps[band].0).max();
                        (exponent.unwrap_or(0), 0)
                    })
                    .collect(),
            };
            (bands, own, shared)
        };

    let mut serial = 0_usize;
    let mut precincts: Vec<Vec<Vec<Precinct>>> = Vec::new();
    let mut precinct_grid: Vec<Vec<(u64, u64)>> = Vec::new();
    for (component, component_bands) in bands.iter().enumerate() {
        let effective = if spec.component_qcc {
            &quantisation[component]
        } else {
            &shared
        };
        let mut component_precincts = Vec::new();
        let mut component_grid = Vec::new();
        for resolution in 0..=levels {
            let (grid, list) = build_resolution(
                spec,
                component,
                component_bands,
                effective,
                resolution,
                &mut serial,
            );
            component_grid.push(grid);
            component_precincts.push(list);
        }
        precincts.push(component_precincts);
        precinct_grid.push(component_grid);
    }

    let order = packet_order(spec, components.len(), &precinct_grid);
    let mut tile_data = Vec::new();
    for (sequence, (layer, resolution, component, precinct)) in order.into_iter().enumerate() {
        if spec.sop {
            tile_data.extend_from_slice(&[0xff, 0x91, 0x00, 0x04]);
            tile_data.extend_from_slice(&((sequence % 65_536) as u16).to_be_bytes());
        }
        let target = &mut precincts[component][usize::from(resolution)][precinct];
        let (header, body) = target.packet(layer);
        tile_data.extend_from_slice(&header);
        if spec.eph {
            tile_data.extend_from_slice(&[0xff, 0x92]);
        }
        tile_data.extend_from_slice(&body);
    }

    assemble(spec, components, &shared, &quantisation, &tile_data)
}

/// G.2 forward reversible component transform on components 0 to 2.
fn forward_reversible_component_transform(planes: &mut [Vec<i32>]) {
    let [first, second, third, ..] = planes else {
        unreachable!("three components were asserted");
    };
    for ((red, green), blue) in first
        .iter_mut()
        .zip(second.iter_mut())
        .zip(third.iter_mut())
    {
        let (r, g, b) = (*red, *green, *blue);
        *red = (r + 2 * g + b) >> 2;
        *green = b - g;
        *blue = r - g;
    }
}

/// Forward irreversible component transform as the inverse of the decoder
/// matrix of equations G-12 to G-14.
fn forward_irreversible_component_transform(planes: &mut [Vec<f64>]) {
    // Rows give (R, G, B) from (Y, Cb, Cr).
    let decoder = [
        [1.0, 0.0, 1.402],
        [1.0, -0.344_13, -0.714_14],
        [1.0, 1.772, 0.0],
    ];
    let encoder = invert_3x3(decoder);
    let [first, second, third, ..] = planes else {
        unreachable!("three components were asserted");
    };
    for ((red, green), blue) in first
        .iter_mut()
        .zip(second.iter_mut())
        .zip(third.iter_mut())
    {
        let rgb = [*red, *green, *blue];
        let row = |index: usize| -> f64 {
            encoder[index]
                .iter()
                .zip(rgb)
                .map(|(weight, value)| weight * value)
                .sum()
        };
        (*red, *green, *blue) = (row(0), row(1), row(2));
    }
}

fn invert_3x3(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let cofactor = |row: usize, column: usize| -> f64 {
        let (r0, r1) = ((row + 1) % 3, (row + 2) % 3);
        let (c0, c1) = ((column + 1) % 3, (column + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let determinant: f64 = (0..3)
        .map(|column| m[0][column] * cofactor(0, column))
        .sum();
    let mut inverse = [[0.0; 3]; 3];
    for (row, values) in inverse.iter_mut().enumerate() {
        for (column, value) in values.iter_mut().enumerate() {
            *value = cofactor(column, row) / determinant;
        }
    }
    inverse
}

/// Quantisation parameters carried by one QCD or QCC.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Quantisation {
    guard_bits: u8,
    /// Sqcd style: 0 none, 1 scalar derived, 2 scalar expounded.
    style: u8,
    /// (exponent, mantissa) per sub-band in QCD order.
    steps: Vec<(u8, u16)>,
}

/// How many fractional bits of the nominal range each 9-7 step resolves.
const FINE_STEP_BITS: u8 = 2;

fn subband_gain(kind: u8) -> u8 {
    match kind {
        0 => 0,
        1 | 2 => 1,
        _ => 2,
    }
}

/// Steps for one QCD or QCC whose components have at most `precision` bits.
/// Every step is at most a quarter of a sample, whatever the sub-band.
fn irreversible_steps(spec: &SyntheticSpec, bands: &[Band<f64>], precision: u8) -> Vec<(u8, u16)> {
    let levels = spec.decomposition_levels;
    match spec.quantisation {
        SyntheticQuantisation::Expounded => bands
            .iter()
            .enumerate()
            .map(|(index, band)| {
                let exponent = precision + subband_gain(band.kind) + FINE_STEP_BITS;
                (exponent, ((index * 397 + 211) % 2048) as u16)
            })
            .collect(),
        SyntheticQuantisation::Derived => {
            // E-5: exponent_b = exponent_0 - NL + n_b. The finest level has
            // n_b = 1 and the largest gain, two.
            let base = precision + levels + 1 + FINE_STEP_BITS;
            bands
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    let level = if index == 0 {
                        levels
                    } else {
                        levels - ((index as u8 - 1) / 3)
                    };
                    (base - levels + level, 0x2a5)
                })
                .collect()
        }
    }
}

fn irreversible_quantisation(
    spec: &SyntheticSpec,
    components: &[SyntheticComponent],
    real: &[Vec<Band<f64>>],
) -> (Vec<Vec<Band<i32>>>, Vec<Quantisation>, Quantisation) {
    let style = match spec.quantisation {
        SyntheticQuantisation::Derived => 1,
        SyntheticQuantisation::Expounded => 2,
    };
    let widest = components
        .iter()
        .map(|component| component.bits_per_sample)
        .max()
        .unwrap_or(1);
    let shared_steps = irreversible_steps(spec, &real[0], widest);
    let own_steps: Vec<Vec<(u8, u16)>> = components
        .iter()
        .zip(real)
        .map(|(component, bands)| irreversible_steps(spec, bands, component.bits_per_sample))
        .collect();
    let mut quantised = Vec::new();
    let mut needed_guard = Vec::new();
    for ((component, bands), own) in components.iter().zip(real).zip(&own_steps) {
        let steps = if spec.component_qcc {
            own
        } else {
            &shared_steps
        };
        let mut guard = spec.guard_bits;
        let mut component_bands = Vec::new();
        for (band, (exponent, mantissa)) in bands.iter().zip(steps) {
            assert!(*exponent <= 31, "synthetic quantisation exponent");
            // E-3: the step from the nominal range R_I + gain_b.
            let power = i32::from(component.bits_per_sample) + i32::from(subband_gain(band.kind))
                - i32::from(*exponent);
            let delta = 2_f64.powi(power) * (1.0 + f64::from(*mantissa) / 2048.0);
            // E-2: sign-magnitude quantisation towards zero.
            let data: Vec<i32> = band
                .data
                .iter()
                .map(|value| {
                    let magnitude = (value.abs() / delta).floor() as i32;
                    if *value < 0.0 { -magnitude } else { magnitude }
                })
                .collect();
            let magnitude = data.iter().map(|value| value.unsigned_abs()).max();
            let bits = 32 - magnitude.unwrap_or(0).leading_zeros() as i32;
            guard = guard.max((bits + 1 - i32::from(*exponent)).max(0) as u8);
            component_bands.push(Band {
                kind: band.kind,
                rect: band.rect,
                data,
            });
        }
        assert!(
            guard <= 7,
            "synthetic quantisation needs too many guard bits"
        );
        needed_guard.push(guard);
        quantised.push(component_bands);
    }
    let shared_guard = if spec.component_qcc {
        spec.guard_bits
    } else {
        needed_guard
            .iter()
            .copied()
            .max()
            .unwrap_or(spec.guard_bits)
    };
    let own = own_steps
        .into_iter()
        .zip(needed_guard)
        .map(|(steps, guard_bits)| Quantisation {
            guard_bits,
            style,
            steps,
        })
        .collect();
    let shared = Quantisation {
        guard_bits: shared_guard,
        style,
        steps: shared_steps,
    };
    (quantised, own, shared)
}

#[derive(Debug, Clone)]
struct Band<T> {
    /// 0 for LL, 1 for HL, 2 for LH and 3 for HH.
    kind: u8,
    /// Absolute sub-band bounds (B-15).
    rect: Rect,
    data: Vec<T>,
}

/// One-dimensional analysis of a signal whose first sample sits at absolute
/// coordinate `i0`. Returns the low-pass then the high-pass samples.
type Analysis<T> = fn(&[T], i64) -> (Vec<T>, Vec<T>);

/// Forward 2D analysis on absolute coordinates (F.4.2): each level runs the
/// vertical then the horizontal 1D analysis. Returns bands in QCD order: the
/// lowest LL first, then HL, LH and HH from the deepest level outwards.
fn forward_dwt<T: Copy + Default>(
    plane: &[T],
    rect: Rect,
    levels: u8,
    analyse: Analysis<T>,
) -> Vec<Band<T>> {
    let mut current = plane.to_vec();
    let mut current_rect = rect;
    let mut details: Vec<[Band<T>; 3]> = Vec::new();
    for _ in 0..levels {
        let Rect { x0, y0, x1, y1 } = current_rect;
        let width = current_rect.width() as usize;
        let height = current_rect.height() as usize;
        let low_rect = Rect {
            x0: x0.div_ceil(2),
            y0: y0.div_ceil(2),
            x1: x1.div_ceil(2),
            y1: y1.div_ceil(2),
        };
        let high_rect = Rect {
            x0: x0 / 2,
            y0: y0 / 2,
            x1: x1 / 2,
            y1: y1 / 2,
        };
        let low_height = low_rect.height() as usize;
        let mut vertical = vec![T::default(); width * height];
        for x in 0..width {
            let column: Vec<T> = (0..height).map(|y| current[y * width + x]).collect();
            let (low, high) = analyse(&column, y0 as i64);
            for (y, value) in low.iter().chain(high.iter()).enumerate() {
                vertical[y * width + x] = *value;
            }
        }
        let low_width = low_rect.width() as usize;
        let high_width = high_rect.width() as usize;
        let high_height = high_rect.height() as usize;
        let mut quadrants = [
            Vec::with_capacity(low_width * low_height),
            Vec::with_capacity(high_width * low_height),
            Vec::with_capacity(low_width * high_height),
            Vec::with_capacity(high_width * high_height),
        ];
        for y in 0..height {
            let row = &vertical[y * width..(y + 1) * width];
            let (low, high) = analyse(row, x0 as i64);
            let (low_target, high_target) = if y < low_height { (0, 1) } else { (2, 3) };
            quadrants[low_target].extend_from_slice(&low);
            quadrants[high_target].extend_from_slice(&high);
        }
        let [low_low, high_low, low_high, high_high] = quadrants;
        let band = |kind: u8, rect: Rect, data: Vec<T>| Band { kind, rect, data };
        details.push([
            band(
                1,
                Rect {
                    x0: high_rect.x0,
                    y0: low_rect.y0,
                    x1: high_rect.x1,
                    y1: low_rect.y1,
                },
                high_low,
            ),
            band(
                2,
                Rect {
                    x0: low_rect.x0,
                    y0: high_rect.y0,
                    x1: low_rect.x1,
                    y1: high_rect.y1,
                },
                low_high,
            ),
            band(3, high_rect, high_high),
        ]);
        current = low_low;
        current_rect = low_rect;
    }
    let mut bands = vec![Band {
        kind: 0,
        rect: current_rect,
        data: current,
    }];
    for level in details.into_iter().rev() {
        bands.extend(level);
    }
    bands
}

/// Periodic symmetric extension (F-4): the source index of absolute
/// coordinate `i` for a signal of `length` samples starting at `i0`.
fn extension_index(i: i64, i0: i64, length: usize) -> usize {
    let period = 2 * (length as i64 - 1);
    let offset = (i - i0).rem_euclid(period);
    offset.min(period - offset) as usize
}

/// Split `y`, indexed from absolute coordinate `first`, into the even
/// (low-pass) and odd (high-pass) samples of `[i0, i0 + length)`.
fn deinterleave<T: Copy>(y: &[T], first: i64, i0: i64, length: usize) -> (Vec<T>, Vec<T>) {
    let mut low = Vec::new();
    let mut high = Vec::new();
    for i in i0..i0 + length as i64 {
        let value = y[(i - first) as usize];
        if i.rem_euclid(2) == 0 {
            low.push(value);
        } else {
            high.push(value);
        }
    }
    (low, high)
}

/// F.4.8.1 reversible 5-3 analysis with the F.4.6 length-one rule.
fn analyse_5_3(signal: &[i32], i0: i64) -> (Vec<i32>, Vec<i32>) {
    let length = signal.len();
    match length {
        0 => return (Vec::new(), Vec::new()),
        1 if i0.rem_euclid(2) == 0 => return (vec![signal[0]], Vec::new()),
        1 => return (Vec::new(), vec![2 * signal[0]]),
        _ => {}
    }
    let i1 = i0 + length as i64;
    let first = i0 - 2;
    let x = |i: i64| i64::from(signal[extension_index(i, i0, length)]);
    let mut y = vec![0_i64; length + 4];
    for i in (i0 - 1)..(i1 + 1) {
        if i.rem_euclid(2) == 1 {
            y[(i - first) as usize] = x(i) - (x(i - 1) + x(i + 1)).div_euclid(2);
        }
    }
    for i in i0..i1 {
        if i.rem_euclid(2) == 0 {
            let at = (i - first) as usize;
            y[at] = x(i) + (y[at - 1] + y[at + 1] + 2).div_euclid(4);
        }
    }
    let y: Vec<i32> = y.into_iter().map(|value| value as i32).collect();
    deinterleave(&y, first, i0, length)
}

/// Table F.4 lifting parameters.
const ALPHA: f64 = -1.586_134_342_059_924;
const BETA: f64 = -0.052_980_118_572_961;
const GAMMA: f64 = 0.882_911_075_530_934;
const DELTA: f64 = 0.443_506_852_043_971;
const K: f64 = 1.230_174_104_914_001;

/// F.4.8.2 irreversible 9-7 analysis with the F.4.6 length-one rule.
fn analyse_9_7(signal: &[f64], i0: i64) -> (Vec<f64>, Vec<f64>) {
    let length = signal.len();
    match length {
        0 => return (Vec::new(), Vec::new()),
        1 if i0.rem_euclid(2) == 0 => return (vec![signal[0]], Vec::new()),
        1 => return (Vec::new(), vec![2.0 * signal[0]]),
        _ => {}
    }
    let i1 = i0 + length as i64;
    let first = i0 - 4;
    let mut y: Vec<f64> = (first..i1 + 4)
        .map(|i| signal[extension_index(i, i0, length)])
        .collect();
    let at = |i: i64| (i - first) as usize;
    let lift = |y: &mut Vec<f64>, from: i64, to: i64, parity: i64, weight: f64| {
        for i in from..to {
            if i.rem_euclid(2) == parity {
                y[at(i)] += weight * (y[at(i - 1)] + y[at(i + 1)]);
            }
        }
    };
    lift(&mut y, i0 - 3, i1 + 3, 1, ALPHA);
    lift(&mut y, i0 - 2, i1 + 2, 0, BETA);
    lift(&mut y, i0 - 1, i1 + 1, 1, GAMMA);
    lift(&mut y, i0, i1, 0, DELTA);
    for i in i0..i1 {
        if i.rem_euclid(2) == 1 {
            y[at(i)] *= K;
        } else {
            y[at(i)] /= K;
        }
    }
    deinterleave(&y, first, i0, length)
}

#[derive(Debug, Clone)]
struct CodeBlock {
    data: Vec<u8>,
    /// Pass ranges of each independently terminated codeword segment.
    segments: Vec<(u16, u16, usize)>,
    missing_bitplanes: u8,
    /// Passes contributed in each layer.
    layer_passes: Vec<u16>,
    included: bool,
    passes_sent: u16,
    bytes_sent: usize,
    lblock: u32,
}

impl CodeBlock {
    fn first_layer(&self) -> u32 {
        self.layer_passes
            .iter()
            .position(|passes| *passes > 0)
            .map_or(u32::MAX, |layer| layer as u32)
    }
}

#[derive(Debug, Clone)]
struct PrecinctBand {
    blocks: Vec<CodeBlock>,
    inclusion: TagTree,
    zero_bitplanes: TagTree,
}

#[derive(Debug, Clone)]
struct Precinct {
    bands: Vec<PrecinctBand>,
}

fn build_resolution(
    spec: &SyntheticSpec,
    component: usize,
    bands: &[Band<i32>],
    quantisation: &Quantisation,
    resolution: u8,
    serial: &mut usize,
) -> ((u64, u64), Vec<Precinct>) {
    let rect = spec.resolution_rect(component, resolution);
    let (ppx, ppy) = spec.precinct_exponents(resolution);
    // B-16: the precinct partition is anchored at the resolution's origin.
    let (first_x, first_y, columns, rows) = if rect.is_empty() {
        (0, 0, 0, 0)
    } else {
        let first_x = rect.x0 >> ppx;
        let first_y = rect.y0 >> ppy;
        (
            first_x,
            first_y,
            rect.x1.div_ceil(1 << ppx) - first_x,
            rect.y1.div_ceil(1 << ppy) - first_y,
        )
    };
    let (band_ppx, band_ppy, band_indices) = if resolution == 0 {
        (ppx, ppy, vec![0_usize])
    } else {
        let first = 1 + 3 * usize::from(resolution - 1);
        (ppx - 1, ppy - 1, vec![first, first + 1, first + 2])
    };
    let block_x = spec.code_block_exponents.0.min(band_ppx);
    let block_y = spec.code_block_exponents.1.min(band_ppy);
    let mut precincts = Vec::new();
    let mut scratch = tier1::CodeBlockEncodeScratch::default();
    for row in 0..rows {
        for column in 0..columns {
            let mut precinct_bands = Vec::new();
            for &band_index in &band_indices {
                let band = &bands[band_index];
                let band_width = band.rect.width() as usize;
                // The precinct in sub-band coordinates, clipped to the band.
                let region = band.rect.intersect(Rect {
                    x0: (first_x + column) << band_ppx,
                    y0: (first_y + row) << band_ppy,
                    x1: (first_x + column + 1) << band_ppx,
                    y1: (first_y + row + 1) << band_ppy,
                });
                let (first_block_x, first_block_y, end_x, end_y) = if region.is_empty() {
                    (0, 0, 0, 0)
                } else {
                    (
                        region.x0 >> block_x,
                        region.y0 >> block_y,
                        region.x1.div_ceil(1 << block_x),
                        region.y1.div_ceil(1 << block_y),
                    )
                };
                let block_columns = (end_x - first_block_x) as usize;
                let block_rows = (end_y - first_block_y) as usize;
                let mut blocks = Vec::new();
                for block_row in first_block_y..end_y {
                    for block_column in first_block_x..end_x {
                        let block = region.intersect(Rect {
                            x0: block_column << block_x,
                            y0: block_row << block_y,
                            x1: (block_column + 1) << block_x,
                            y1: (block_row + 1) << block_y,
                        });
                        let mut coefficients = Vec::new();
                        for y in block.y0..block.y1 {
                            let start = (y - band.rect.y0) as usize * band_width
                                + (block.x0 - band.rect.x0) as usize;
                            coefficients.extend_from_slice(
                                &band.data[start..start + block.width() as usize],
                            );
                        }
                        let available =
                            quantisation.guard_bits + quantisation.steps[band_index].0 - 1;
                        blocks.push(encode_block(
                            spec,
                            &coefficients,
                            (block.width() as usize, block.height() as usize),
                            band.kind,
                            available,
                            *serial,
                            &mut scratch,
                        ));
                        *serial += 1;
                    }
                }
                let inclusion = TagTree::new(
                    block_columns,
                    block_rows,
                    &blocks
                        .iter()
                        .map(CodeBlock::first_layer)
                        .collect::<Vec<_>>(),
                );
                let zero_bitplanes = TagTree::new(
                    block_columns,
                    block_rows,
                    &blocks
                        .iter()
                        .map(|block| u32::from(block.missing_bitplanes))
                        .collect::<Vec<_>>(),
                );
                precinct_bands.push(PrecinctBand {
                    blocks,
                    inclusion,
                    zero_bitplanes,
                });
            }
            precincts.push(Precinct {
                bands: precinct_bands,
            });
        }
    }
    ((columns, rows), precincts)
}

fn encode_block(
    spec: &SyntheticSpec,
    coefficients: &[i32],
    (width, height): (usize, usize),
    kind: u8,
    available_bitplanes: u8,
    serial: usize,
    scratch: &mut tier1::CodeBlockEncodeScratch,
) -> CodeBlock {
    let subband = match kind {
        0 => tier1::Subband::LowLow,
        1 => tier1::Subband::HighLow,
        2 => tier1::Subband::LowHigh,
        _ => tier1::Subband::HighHigh,
    };
    let mut data = Vec::new();
    let mut lengths = Vec::new();
    let encoded = tier1::encode_baseline_code_block_segments_with_scratch(
        coefficients,
        tier1::CodeBlockEncodeSpec {
            dimensions: tier1::CodeBlockDimensions::new(width as u16, height as u16)
                .expect("synthetic code-block dimensions"),
            subband,
            available_bitplanes,
            code_block_style: spec.code_block_style,
        },
        &mut data,
        &mut lengths,
        scratch,
    )
    .expect("synthetic code-block encode");
    let layers = usize::from(spec.layers);
    let mut layer_passes = vec![0_u16; layers];
    let mut segments = Vec::new();
    if encoded.included && encoded.pass_count > 0 {
        let passes = encoded.pass_count;
        let bounds = segment_bounds(spec.code_block_style, passes);
        assert_eq!(bounds.len(), lengths.len(), "segment count");
        assert_eq!(lengths.iter().sum::<usize>(), data.len());
        segments = bounds
            .into_iter()
            .zip(lengths)
            .map(|((start, end), length)| (start, end, length))
            .collect();
        // Vary the first contributing layer and spread passes over the rest.
        let first = serial % layers;
        let span = (layers - first) as u16;
        for (offset, slot) in layer_passes[first..].iter_mut().enumerate() {
            let offset = offset as u16;
            *slot = passes / span + u16::from(offset < passes % span);
        }
    }
    CodeBlock {
        data,
        segments,
        missing_bitplanes: encoded.missing_bitplanes,
        layer_passes,
        included: false,
        passes_sent: 0,
        bytes_sent: 0,
        lblock: 3,
    }
}

/// Pass ranges of the terminated codeword segments for a code-block style.
fn segment_bounds(style: u8, passes: u16) -> Vec<(u16, u16)> {
    const BYPASS: u8 = 0x01;
    const TERMINATE_EACH_PASS: u8 = 0x04;
    if style & TERMINATE_EACH_PASS != 0 {
        return (0..passes).map(|pass| (pass, pass + 1)).collect();
    }
    if style & BYPASS == 0 || passes <= 10 {
        return vec![(0, passes)];
    }
    let mut bounds = vec![(0, 10)];
    let mut start = 10;
    let mut raw = true;
    while start < passes {
        let end = (start + if raw { 2 } else { 1 }).min(passes);
        bounds.push((start, end));
        start = end;
        raw = !raw;
    }
    bounds
}

impl Precinct {
    fn packet(&mut self, layer: u16) -> (Vec<u8>, Vec<u8>) {
        let layer_index = usize::from(layer);
        let mut writer = BitWriter::default();
        let mut body = Vec::new();
        let any = self.bands.iter().any(|band| {
            band.blocks
                .iter()
                .any(|block| block.layer_passes[layer_index] > 0)
        });
        writer.bit(any);
        if any {
            for band in &mut self.bands {
                for index in 0..band.blocks.len() {
                    let block = &mut band.blocks[index];
                    let passes = block.layer_passes[layer_index];
                    if block.included {
                        writer.bit(passes > 0);
                    } else {
                        band.inclusion
                            .encode(index, u32::from(layer) + 1, &mut writer);
                        if passes == 0 {
                            continue;
                        }
                        let zero = u32::from(block.missing_bitplanes);
                        band.zero_bitplanes.encode(index, zero + 1, &mut writer);
                        block.included = true;
                    }
                    if passes == 0 {
                        continue;
                    }
                    write_pass_count(&mut writer, passes);
                    let pieces = contribution_pieces(block, passes);
                    let needed = pieces
                        .iter()
                        .map(|(piece_passes, length)| {
                            let bits = usize::BITS - length.leading_zeros();
                            bits.saturating_sub(piece_passes.ilog2())
                        })
                        .max()
                        .unwrap_or(0);
                    while block.lblock < needed {
                        writer.bit(true);
                        block.lblock += 1;
                    }
                    writer.bit(false);
                    for (piece_passes, length) in &pieces {
                        let bits = block.lblock + piece_passes.ilog2();
                        writer.bits(*length as u32, bits);
                        let start = block.bytes_sent;
                        body.extend_from_slice(&block.data[start..start + length]);
                        block.bytes_sent += length;
                    }
                    block.passes_sent += passes;
                }
            }
        }
        (writer.finish(), body)
    }
}

/// Split one layer's passes at segment terminations. A segment that spans
/// layers is divided in proportion to its passes; the final layer that
/// touches it receives the remainder.
fn contribution_pieces(block: &CodeBlock, passes: u16) -> Vec<(u16, usize)> {
    let start = block.passes_sent;
    let end = start + passes;
    let mut pieces = Vec::new();
    for &(segment_start, segment_end, length) in &block.segments {
        let from = start.max(segment_start);
        let to = end.min(segment_end);
        if from >= to {
            continue;
        }
        let span = usize::from(segment_end - segment_start);
        let offset = |pass: u16| length * usize::from(pass - segment_start) / span;
        pieces.push((to - from, offset(to) - offset(from)));
    }
    pieces
}

fn write_pass_count(writer: &mut BitWriter, passes: u16) {
    match passes {
        1 => writer.bit(false),
        2 => writer.bits(0b10, 2),
        3..=5 => writer.bits(0b1100 | u32::from(passes - 3), 4),
        6..=36 => writer.bits((0b1111 << 5) | u32::from(passes - 6), 9),
        37..=164 => writer.bits((0b1_1111_1111 << 7) | u32::from(passes - 37), 16),
        _ => panic!("pass count outside Part 1 range"),
    }
}

#[derive(Debug, Clone)]
struct TagTree {
    /// (width, height, first node) per level, leaves first.
    levels: Vec<(usize, usize, usize)>,
    value: Vec<u32>,
    low: Vec<u32>,
    known: Vec<bool>,
}

impl TagTree {
    fn new(width: usize, height: usize, leaves: &[u32]) -> Self {
        let mut levels = Vec::new();
        let (mut level_width, mut level_height, mut first) = (width, height, 0);
        loop {
            levels.push((level_width, level_height, first));
            first += level_width * level_height;
            if level_width <= 1 && level_height <= 1 {
                break;
            }
            level_width = level_width.div_ceil(2);
            level_height = level_height.div_ceil(2);
        }
        let mut value = vec![u32::MAX; first];
        value[..leaves.len()].copy_from_slice(leaves);
        for level in 1..levels.len() {
            let (child_width, child_height, child_first) = levels[level - 1];
            let (parent_width, _, parent_first) = levels[level];
            for y in 0..child_height {
                for x in 0..child_width {
                    let parent = parent_first + (y / 2) * parent_width + x / 2;
                    let child = value[child_first + y * child_width + x];
                    value[parent] = value[parent].min(child);
                }
            }
        }
        Self {
            levels,
            low: vec![0; first],
            known: vec![false; first],
            value,
        }
    }

    fn encode(&mut self, leaf: usize, threshold: u32, writer: &mut BitWriter) {
        let (leaf_width, _, _) = self.levels[0];
        let (x, y) = (leaf % leaf_width, leaf / leaf_width);
        let path: Vec<usize> = self
            .levels
            .iter()
            .enumerate()
            .map(|(level, (width, _, first))| first + (y >> level) * width + (x >> level))
            .collect();
        let mut low = 0;
        for &node in path.iter().rev() {
            if self.low[node] < low {
                self.low[node] = low;
            } else {
                low = self.low[node];
            }
            while low < threshold {
                if low >= self.value[node] {
                    if !self.known[node] {
                        writer.bit(true);
                        self.known[node] = true;
                    }
                    break;
                }
                writer.bit(false);
                low += 1;
            }
            self.low[node] = low;
        }
    }
}

/// Packet-header bit writer with the Annex B bit-stuffing rule: a byte that
/// follows 0xFF carries only seven bits.
#[derive(Debug, Default)]
struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    filled: u8,
    stuffed: bool,
}

impl BitWriter {
    fn bit(&mut self, value: bool) {
        self.current = (self.current << 1) | u8::from(value);
        self.filled += 1;
        let capacity = if self.stuffed { 7 } else { 8 };
        if self.filled == capacity {
            self.bytes.push(self.current);
            self.stuffed = self.current == 0xff;
            self.current = 0;
            self.filled = 0;
        }
    }

    fn bits(&mut self, value: u32, count: u32) {
        for shift in (0..count).rev() {
            self.bit((value >> shift) & 1 == 1);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.filled > 0 {
            let capacity = if self.stuffed { 7 } else { 8 };
            self.bytes.push(self.current << (capacity - self.filled));
            self.stuffed = false;
        }
        if self.stuffed {
            self.bytes.push(0);
        }
        self.bytes
    }
}

fn packet_order(
    spec: &SyntheticSpec,
    component_count: usize,
    grid: &[Vec<(u64, u64)>],
) -> Vec<(u16, u8, usize, usize)> {
    let levels = spec.decomposition_levels;
    let volumes: Vec<SyntheticPoc> = if spec.pocs.is_empty() {
        vec![SyntheticPoc {
            resolution_start: 0,
            component_start: 0,
            layer_end: spec.layers,
            resolution_end: levels + 1,
            component_end: component_count as u16,
            progression: spec.progression,
        }]
    } else {
        spec.pocs.clone()
    };
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    let mut emit = |layer: u16, resolution: u8, component: usize, precinct: usize| {
        if layer < spec.layers
            && resolution <= levels
            && component < component_count
            && seen.insert((layer, resolution, component, precinct))
        {
            order.push((layer, resolution, component, precinct));
        }
    };
    let precinct_count = |component: usize, resolution: u8| {
        let (columns, rows) = grid[component][usize::from(resolution)];
        (columns * rows) as usize
    };
    // B.12.1.3: the precinct, if any, that starts at reference-grid position
    // (x, y) for this component and resolution, numbered by equation B-20.
    let precinct_at = |resolution: u8, x: u64, y: u64, component: usize| -> Option<usize> {
        let (ppx, ppy) = spec.precinct_exponents(resolution);
        let (separation_x, separation_y) = spec.separation(component);
        let rect = spec.resolution_rect(component, resolution);
        let image = spec.reference_rect();
        let reduction = u32::from(levels - resolution);
        let starts = |position: u64, origin: u64, separation: u64, exponent: u8, low: u64| {
            let scale = 1_u64 << (u32::from(exponent) + reduction);
            position.is_multiple_of(separation * scale)
                || (position == origin && !low.is_multiple_of(1 << exponent))
        };
        if !starts(x, image.x0, separation_x, ppx, rect.x0)
            || !starts(y, image.y0, separation_y, ppy, rect.y0)
        {
            return None;
        }
        let index = |position: u64, separation: u64, exponent: u8, low: u64| {
            (position.div_ceil(separation << reduction) >> exponent) - (low >> exponent)
        };
        let (columns, rows) = grid[component][usize::from(resolution)];
        let column = index(x, separation_x, ppx, rect.x0);
        let row = index(y, separation_y, ppy, rect.y0);
        (column < columns && row < rows).then(|| (row * columns + column) as usize)
    };
    let image = spec.reference_rect();
    let positions: Vec<(u64, u64)> = (image.y0..image.y1)
        .flat_map(|y| (image.x0..image.x1).map(move |x| (x, y)))
        .collect();
    for volume in volumes {
        let layers = 0..volume.layer_end.min(spec.layers);
        let resolutions = volume.resolution_start..volume.resolution_end.min(levels + 1);
        let components = usize::from(volume.component_start)
            ..usize::from(volume.component_end).min(component_count);
        match volume.progression {
            ProgressionOrder::Lrcp => {
                for layer in layers.clone() {
                    for resolution in resolutions.clone() {
                        for component in components.clone() {
                            for precinct in 0..precinct_count(component, resolution) {
                                emit(layer, resolution, component, precinct);
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Rlcp => {
                for resolution in resolutions.clone() {
                    for layer in layers.clone() {
                        for component in components.clone() {
                            for precinct in 0..precinct_count(component, resolution) {
                                emit(layer, resolution, component, precinct);
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Rpcl => {
                for resolution in resolutions.clone() {
                    for &(x, y) in &positions {
                        for component in components.clone() {
                            if let Some(precinct) = precinct_at(resolution, x, y, component) {
                                for layer in layers.clone() {
                                    emit(layer, resolution, component, precinct);
                                }
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Pcrl => {
                for &(x, y) in &positions {
                    for component in components.clone() {
                        for resolution in resolutions.clone() {
                            if let Some(precinct) = precinct_at(resolution, x, y, component) {
                                for layer in layers.clone() {
                                    emit(layer, resolution, component, precinct);
                                }
                            }
                        }
                    }
                }
            }
            ProgressionOrder::Cprl => {
                for component in components.clone() {
                    for &(x, y) in &positions {
                        for resolution in resolutions.clone() {
                            if let Some(precinct) = precinct_at(resolution, x, y, component) {
                                for layer in layers.clone() {
                                    emit(layer, resolution, component, precinct);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    order
}

fn progression_code(progression: ProgressionOrder) -> u8 {
    match progression {
        ProgressionOrder::Lrcp => 0,
        ProgressionOrder::Rlcp => 1,
        ProgressionOrder::Rpcl => 2,
        ProgressionOrder::Pcrl => 3,
        ProgressionOrder::Cprl => 4,
    }
}

fn push_segment(out: &mut Vec<u8>, marker: u16, payload: &[u8]) {
    out.extend_from_slice(&marker.to_be_bytes());
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(payload);
}

fn push_component_index(payload: &mut Vec<u8>, component_count: usize, index: usize) {
    if component_count < 257 {
        payload.push(index as u8);
    } else {
        payload.extend_from_slice(&(index as u16).to_be_bytes());
    }
}

fn coding_parameters(spec: &SyntheticSpec) -> Vec<u8> {
    let mut payload = vec![
        spec.decomposition_levels,
        spec.code_block_exponents.0 - 2,
        spec.code_block_exponents.1 - 2,
        spec.code_block_style,
        u8::from(!spec.irreversible),
    ];
    if let Some(precincts) = &spec.precincts {
        payload.extend(precincts.iter().map(|(ppx, ppy)| (ppy << 4) | ppx));
    }
    payload
}

fn quantisation_payload(quantisation: &Quantisation) -> Vec<u8> {
    let mut payload = vec![(quantisation.guard_bits << 5) | quantisation.style];
    match quantisation.style {
        0 => payload.extend(quantisation.steps.iter().map(|(exponent, _)| exponent << 3)),
        1 => {
            let (exponent, mantissa) = quantisation.steps[0];
            payload.extend_from_slice(&((u16::from(exponent) << 11) | mantissa).to_be_bytes());
        }
        _ => {
            for (exponent, mantissa) in &quantisation.steps {
                payload.extend_from_slice(&((u16::from(*exponent) << 11) | mantissa).to_be_bytes());
            }
        }
    }
    payload
}

fn assemble(
    spec: &SyntheticSpec,
    components: &[SyntheticComponent],
    shared: &Quantisation,
    quantisation: &[Quantisation],
    tile_data: &[u8],
) -> Vec<u8> {
    let component_count = components.len();
    let mut out = vec![0xff, 0x4f];

    let image = spec.reference_rect();
    let (tile_x, tile_y) = spec.tile_origin;
    let mut siz = Vec::new();
    siz.extend_from_slice(&0_u16.to_be_bytes());
    for value in [
        image.x1 as u32,
        image.y1 as u32,
        spec.image_origin.0,
        spec.image_origin.1,
        image.x1 as u32 - tile_x,
        image.y1 as u32 - tile_y,
        tile_x,
        tile_y,
    ] {
        siz.extend_from_slice(&value.to_be_bytes());
    }
    siz.extend_from_slice(&(component_count as u16).to_be_bytes());
    for (index, component) in components.iter().enumerate() {
        let (separation_x, separation_y) = spec.separation(index);
        siz.push((u8::from(component.signed) << 7) | (component.bits_per_sample - 1));
        siz.extend_from_slice(&[separation_x as u8, separation_y as u8]);
    }
    push_segment(&mut out, 0xff51, &siz);

    let mut cod = vec![
        u8::from(spec.precincts.is_some()) | (u8::from(spec.sop) << 1) | (u8::from(spec.eph) << 2),
        progression_code(spec.progression),
    ];
    cod.extend_from_slice(&spec.layers.to_be_bytes());
    cod.push(u8::from(spec.component_transform));
    cod.extend_from_slice(&coding_parameters(spec));
    push_segment(&mut out, 0xff52, &cod);

    if spec.redundant_coc {
        for index in 0..component_count {
            let mut coc = Vec::new();
            push_component_index(&mut coc, component_count, index);
            coc.push(u8::from(spec.precincts.is_some()));
            coc.extend_from_slice(&coding_parameters(spec));
            push_segment(&mut out, 0xff53, &coc);
        }
    }

    push_segment(&mut out, 0xff5c, &quantisation_payload(shared));
    if spec.component_qcc {
        for (index, component) in quantisation.iter().enumerate() {
            let mut qcc = Vec::new();
            push_component_index(&mut qcc, component_count, index);
            qcc.extend_from_slice(&quantisation_payload(component));
            push_segment(&mut out, 0xff5d, &qcc);
        }
    }

    if !spec.pocs.is_empty() {
        let mut poc = Vec::new();
        for volume in &spec.pocs {
            poc.push(volume.resolution_start);
            push_component_index(
                &mut poc,
                component_count,
                usize::from(volume.component_start),
            );
            poc.extend_from_slice(&volume.layer_end.to_be_bytes());
            poc.push(volume.resolution_end);
            let end = usize::from(volume.component_end);
            if component_count < 257 {
                poc.push(if end == 256 { 0 } else { end as u8 });
            } else {
                poc.extend_from_slice(&(end as u16).to_be_bytes());
            }
            poc.push(progression_code(volume.progression));
        }
        push_segment(&mut out, 0xff5f, &poc);
    }

    let tile_part_length = (12 + 2 + tile_data.len()) as u32;
    let mut sot = Vec::new();
    sot.extend_from_slice(&0_u16.to_be_bytes());
    sot.extend_from_slice(&tile_part_length.to_be_bytes());
    sot.extend_from_slice(&[0, 1]);
    push_segment(&mut out, 0xff90, &sot);
    out.extend_from_slice(&[0xff, 0x93]);
    out.extend_from_slice(tile_data);
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}
