//! Project-authored synthetic Part 1 encoder for general-path tests.
//!
//! The encoder exists to exercise the general decode path with constructs the
//! profile-scoped encoders never emit: every progression order, main-header
//! POC volumes, explicit precincts, several quality layers with code-block
//! contributions split across them, SOP and EPH markers, every code-block
//! style, main-header QCC and the reversible component transform. It is
//! lossless, so decoded samples must equal the input samples exactly.
//!
//! It is written from ISO/IEC 15444-1:2024 (retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`): Annex A for marker syntax,
//! Annex B, B.6–B.12 (PDF pages 86–100) for partitions, tag trees, packet
//! headers and progression, Annex F, F.4 for the forward reversible
//! transform, whose order is the reverse of F.3.2 (page 134), and Annex G,
//! G.2 for the forward reversible component transform. Tier-1 coding uses
//! the crate's own classic encoder. Inputs are test-controlled; misuse panics.

use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;

use crate::ProgressionOrder;
use crate::tier1;

/// One component's original samples, in raster order.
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

/// Coding parameters for one synthetic single-tile codestream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticSpec {
    pub width: u32,
    pub height: u32,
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
    pub reversible_component_transform: bool,
    /// Emit one main-header QCC per component with component-specific
    /// exponents. Otherwise one QCD carries exponents for every component.
    pub component_qcc: bool,
    /// Emit one main-header COC per component repeating the COD style.
    pub redundant_coc: bool,
    pub guard_bits: u8,
}

impl SyntheticSpec {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            decomposition_levels: 2,
            code_block_exponents: (4, 4),
            precincts: None,
            layers: 1,
            progression: ProgressionOrder::Lrcp,
            pocs: Vec::new(),
            sop: false,
            eph: false,
            code_block_style: 0,
            reversible_component_transform: false,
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

/// Encode `components` losslessly as one single-tile Part 1 codestream.
pub fn encode(spec: &SyntheticSpec, components: &[SyntheticComponent]) -> Vec<u8> {
    let width = spec.width as usize;
    let height = spec.height as usize;
    let levels = spec.decomposition_levels;
    assert!(!components.is_empty());
    let mut planes: Vec<Vec<i32>> = components
        .iter()
        .map(|component| {
            assert_eq!(component.samples.len(), width * height);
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
    if spec.reversible_component_transform {
        assert!(components.len() >= 3);
        let [first, second, third, ..] = planes.as_mut_slice() else {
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

    let bands: Vec<Vec<Band>> = planes
        .iter()
        .map(|plane| forward_dwt(plane, width, height, levels))
        .collect();
    let band_count = 1 + 3 * usize::from(levels);
    let exponents: Vec<Vec<u8>> = bands
        .iter()
        .map(|component_bands| {
            component_bands
                .iter()
                .map(|band| {
                    let magnitude = band.data.iter().map(|value| value.unsigned_abs()).max();
                    let needed = 32 - magnitude.unwrap_or(0).leading_zeros() as i32;
                    let guard = i32::from(spec.guard_bits);
                    (needed + 1 - guard).max(2 - guard).max(0) as u8
                })
                .collect()
        })
        .collect();
    let shared_exponents: Vec<u8> = (0..band_count)
        .map(|band| exponents.iter().map(|list| list[band]).max().unwrap_or(0))
        .collect();

    let mut serial = 0_usize;
    let mut precincts: Vec<Vec<Vec<Precinct>>> = Vec::new();
    let mut precinct_grid: Vec<Vec<(u64, u64)>> = Vec::new();
    for (component, component_bands) in bands.iter().enumerate() {
        let component_exponents = if spec.component_qcc {
            &exponents[component]
        } else {
            &shared_exponents
        };
        let mut component_precincts = Vec::new();
        let mut component_grid = Vec::new();
        for resolution in 0..=levels {
            let (grid, list) = build_resolution(
                spec,
                component_bands,
                component_exponents,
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

    assemble(spec, components, &shared_exponents, &exponents, &tile_data)
}

#[derive(Debug, Clone)]
struct Band {
    /// 0 for LL, 1 for HL, 2 for LH and 3 for HH.
    kind: u8,
    width: usize,
    height: usize,
    data: Vec<i32>,
}

/// Forward reversible 5-3 analysis. Returns bands in QCD order: the lowest
/// LL first, then HL, LH and HH from the deepest level outwards.
fn forward_dwt(plane: &[i32], width: usize, height: usize, levels: u8) -> Vec<Band> {
    let mut current = plane.to_vec();
    let (mut current_width, mut current_height) = (width, height);
    let mut details: Vec<[Band; 3]> = Vec::new();
    for _ in 0..levels {
        let low_height = current_height.div_ceil(2);
        let high_height = current_height / 2;
        let mut vertical = vec![0; current_width * current_height];
        for x in 0..current_width {
            let column: Vec<i32> = (0..current_height)
                .map(|y| current[y * current_width + x])
                .collect();
            let (low, high) = analyse(&column);
            for (y, value) in low.iter().chain(high.iter()).enumerate() {
                vertical[y * current_width + x] = *value;
            }
        }
        let low_width = current_width.div_ceil(2);
        let high_width = current_width / 2;
        let mut quadrants = [
            vec![0; low_width * low_height],
            vec![0; high_width * low_height],
            vec![0; low_width * high_height],
            vec![0; high_width * high_height],
        ];
        for y in 0..current_height {
            let row = &vertical[y * current_width..(y + 1) * current_width];
            let (low, high) = analyse(row);
            let (low_target, high_target, row_index) = if y < low_height {
                (0, 1, y)
            } else {
                (2, 3, y - low_height)
            };
            quadrants[low_target][row_index * low_width..(row_index + 1) * low_width]
                .copy_from_slice(&low);
            quadrants[high_target][row_index * high_width..(row_index + 1) * high_width]
                .copy_from_slice(&high);
        }
        let [low_low, high_low, low_high, high_high] = quadrants;
        details.push([
            Band {
                kind: 1,
                width: high_width,
                height: low_height,
                data: high_low,
            },
            Band {
                kind: 2,
                width: low_width,
                height: high_height,
                data: low_high,
            },
            Band {
                kind: 3,
                width: high_width,
                height: high_height,
                data: high_high,
            },
        ]);
        current = low_low;
        current_width = low_width;
        current_height = low_height;
    }
    let mut bands = vec![Band {
        kind: 0,
        width: current_width,
        height: current_height,
        data: current,
    }];
    for level in details.into_iter().rev() {
        bands.extend(level);
    }
    bands
}

/// One-dimensional reversible 5-3 analysis of a signal starting at an even
/// coordinate, with whole-sample symmetric extension.
fn analyse(signal: &[i32]) -> (Vec<i32>, Vec<i32>) {
    let length = signal.len();
    if length == 1 {
        return (vec![signal[0]], Vec::new());
    }
    let extended = |index: isize| -> i32 {
        let last = length as isize - 1;
        let mirrored = if index < 0 {
            -index
        } else if index > last {
            2 * last - index
        } else {
            index
        };
        signal[mirrored as usize]
    };
    let high: Vec<i32> = (0..length / 2)
        .map(|k| {
            let centre = 2 * k as isize + 1;
            extended(centre) - ((extended(centre - 1) + extended(centre + 1)) >> 1)
        })
        .collect();
    let detail = |k: isize| -> i32 {
        // Odd position 2k+1, mirrored into the signal like the samples.
        let position = 2 * k + 1;
        let last = length as isize - 1;
        let mirrored = if position < 0 {
            -position
        } else if position > last {
            2 * last - position
        } else {
            position
        };
        high[((mirrored - 1) / 2) as usize]
    };
    let low = (0..length.div_ceil(2))
        .map(|k| {
            let k = k as isize;
            signal[2 * k as usize] + ((detail(k - 1) + detail(k) + 2) >> 2)
        })
        .collect();
    (low, high)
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
    bands: &[Band],
    exponents: &[u8],
    resolution: u8,
    serial: &mut usize,
) -> ((u64, u64), Vec<Precinct>) {
    let levels = spec.decomposition_levels;
    let scale = levels - resolution;
    let resolution_width = (u64::from(spec.width)).div_ceil(1 << scale);
    let resolution_height = (u64::from(spec.height)).div_ceil(1 << scale);
    let (ppx, ppy) = spec.precinct_exponents(resolution);
    let columns = resolution_width.div_ceil(1 << ppx);
    let rows = resolution_height.div_ceil(1 << ppy);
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
                let x0 = ((column << band_ppx) as usize).min(band.width);
                let x1 = (((column + 1) << band_ppx) as usize).min(band.width);
                let y0 = ((row << band_ppy) as usize).min(band.height);
                let y1 = (((row + 1) << band_ppy) as usize).min(band.height);
                let first_x = x0 >> block_x;
                let first_y = y0 >> block_y;
                let end_x = if x1 > x0 {
                    x1.div_ceil(1 << block_x)
                } else {
                    first_x
                };
                let end_y = if y1 > y0 {
                    y1.div_ceil(1 << block_y)
                } else {
                    first_y
                };
                let block_columns = end_x - first_x;
                let mut blocks = Vec::new();
                for block_row in first_y..end_y {
                    for block_column in first_x..end_x {
                        let bx0 = (block_column << block_x).max(x0);
                        let bx1 = ((block_column + 1) << block_x).min(x1);
                        let by0 = (block_row << block_y).max(y0);
                        let by1 = ((block_row + 1) << block_y).min(y1);
                        let mut coefficients = Vec::new();
                        for y in by0..by1 {
                            coefficients.extend_from_slice(
                                &band.data[y * band.width + bx0..y * band.width + bx1],
                            );
                        }
                        let available = spec.guard_bits + exponents[band_index] - 1;
                        blocks.push(encode_block(
                            spec,
                            &coefficients,
                            (bx1 - bx0, by1 - by0),
                            band.kind,
                            available,
                            *serial,
                            &mut scratch,
                        ));
                        *serial += 1;
                    }
                }
                let block_rows = end_y - first_y;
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
    // Position test for the position-driven orders at zero origin.
    let precinct_at = |resolution: u8, x: u64, y: u64, component: usize| -> Option<usize> {
        let (ppx, ppy) = spec.precinct_exponents(resolution);
        let shift_x = u32::from(ppx) + u32::from(levels - resolution);
        let shift_y = u32::from(ppy) + u32::from(levels - resolution);
        if !x.is_multiple_of(1 << shift_x) || !y.is_multiple_of(1 << shift_y) {
            return None;
        }
        let (columns, _) = grid[component][usize::from(resolution)];
        Some(((y >> shift_y) * columns + (x >> shift_x)) as usize)
    };
    let width = u64::from(spec.width);
    let height = u64::from(spec.height);
    for volume in volumes {
        let layers = 0..volume.layer_end.min(spec.layers);
        let resolutions = volume.resolution_start..volume.resolution_end.min(levels + 1);
        let components = usize::from(volume.component_start)
            ..usize::from(volume.component_end).min(component_count);
        let positions: Vec<(u64, u64)> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .collect();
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
        1,
    ];
    if let Some(precincts) = &spec.precincts {
        payload.extend(precincts.iter().map(|(ppx, ppy)| (ppy << 4) | ppx));
    }
    payload
}

fn assemble(
    spec: &SyntheticSpec,
    components: &[SyntheticComponent],
    shared_exponents: &[u8],
    exponents: &[Vec<u8>],
    tile_data: &[u8],
) -> Vec<u8> {
    let component_count = components.len();
    let mut out = vec![0xff, 0x4f];

    let mut siz = Vec::new();
    siz.extend_from_slice(&0_u16.to_be_bytes());
    for value in [spec.width, spec.height, 0, 0, spec.width, spec.height, 0, 0] {
        siz.extend_from_slice(&value.to_be_bytes());
    }
    siz.extend_from_slice(&(component_count as u16).to_be_bytes());
    for component in components {
        siz.push((u8::from(component.signed) << 7) | (component.bits_per_sample - 1));
        siz.extend_from_slice(&[1, 1]);
    }
    push_segment(&mut out, 0xff51, &siz);

    let mut cod = vec![
        u8::from(spec.precincts.is_some()) | (u8::from(spec.sop) << 1) | (u8::from(spec.eph) << 2),
        progression_code(spec.progression),
    ];
    cod.extend_from_slice(&spec.layers.to_be_bytes());
    cod.push(u8::from(spec.reversible_component_transform));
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

    let quantisation = |list: &[u8]| -> Vec<u8> {
        let mut payload = vec![spec.guard_bits << 5];
        payload.extend(list.iter().map(|exponent| exponent << 3));
        payload
    };
    push_segment(&mut out, 0xff5c, &quantisation(shared_exponents));
    if spec.component_qcc {
        for (index, list) in exponents.iter().enumerate() {
            let mut qcc = Vec::new();
            push_component_index(&mut qcc, component_count, index);
            qcc.extend_from_slice(&quantisation(list));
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
