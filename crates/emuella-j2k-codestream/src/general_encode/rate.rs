//! Quality layers of a target size, by rate-distortion optimisation in the
//! sense of ISO/IEC 15444-1:2024 J.13 (PDF pages 213 to 215, informative).
//!
//! Every tile is coded in full and kept, with where each coding pass could end
//! its code-block and what it is worth. A layer then takes every pass that
//! lowers the error by at least some amount a byte. That amount is searched
//! for, and each trial measured with the packet headers as they would be, so
//! that what is chosen has been seen to fit. `docs/general-encode.md` gives
//! the order of the work.

use alloc::vec::Vec;
use core::mem::size_of;
use core::ops::Range;

use super::cinema::{COMPONENTS, ComponentLimit};
use super::distortion::{Energies, component_weight};
use super::layers::{Detail, bytes};
use super::packet::FIRST_INDICATOR;
use super::sets::{self, SetPass};
use super::trellis;
use super::wavelet::Filter;
use super::{
    CodeBlockDistortionScratch, CodeBlockEncodeCut, CodeBlockEncodeDetail, CodeBlockEncodeSpec,
    CodedBlock, CodedEnds, CodedTile, Demand, Encoder, Execution, GeneralEncodeError,
    GeneralEncodeMarkers, GeneralEncodePacketHeaders, Indices, Layers, MAX_DECOMPOSITION_LEVELS,
    Packet, Part, PrecinctHeaders, Result, Segment, Steps, Store, SubBand, Tier1Workspace, Tile,
    TileCoder, encode_code_block_with_bypass_from, for_each_precinct, reserve, share, to_usize,
};
use crate::tier1::{
    code_block_pass_squared_errors_by, code_block_pass_squared_errors_with_region,
    end_code_block_after_cut,
};

/// The [`Segment::layer`] of a pass that no layer has.
pub(super) const NO_LAYER: u16 = u16::MAX;

/// The least [`RatedPass::slope`] of a pass that refines a region of interest,
/// in an image that has one.
const REGION: u16 = 1 << 15;

/// What errors in the sub-bands of one tile-component are worth.
#[derive(Clone, Copy)]
pub(super) struct Weights<'a> {
    reversible: bool,
    /// The square of the range of the component's samples.
    range: f64,
    /// What a quarter of a squared unit in the component is worth.
    component: f64,
    /// By resolution level and orientation, for the sub-bands of Part 1.
    bands: [[f64; 4]; MAX_DECOMPOSITION_LEVELS as usize + 1],
    /// What finds that of any other sub-band: the filter, the steps and the
    /// component's precision.
    others: Option<(&'a Filter, Steps<'a>, u8)>,
    region_shift: Option<u8>,
}

/// What errors in one sub-band are worth.
#[derive(Debug, Clone, Copy)]
pub(super) struct Weight {
    reversible: bool,
    /// For a quarter of a squared step, in fractions of the range.
    error: f64,
    /// The square of the range.
    range: f64,
    /// How many bit-planes the component's region of interest is scaled up by,
    /// or zero without one, in an image that has any.
    pub(super) region_shift: Option<u8>,
}

impl Weight {
    /// What a quarter of a squared step is worth in squared units of the
    /// component's samples.
    pub(super) fn in_samples(&self) -> f64 {
        self.error * self.range
    }

    /// The weighted error, in fractions of the range, of so many quarters of a
    /// squared step.
    pub(super) fn of(&self, error: u128) -> f64 {
        error as f64 * self.error
    }

    #[cfg(test)]
    pub(super) fn unit(reversible: bool) -> Self {
        Self {
            reversible,
            error: 1.0,
            range: 1.0,
            region_shift: None,
        }
    }

    pub(super) fn is_reversible(&self) -> bool {
        self.reversible
    }

    /// What errors are worth in the unit that a trellis counts them in.
    pub(super) fn of_trellis(self) -> Self {
        let squares = (1_u64 << trellis::SQUARE_BITS) as f64;
        Self {
            error: self.error / squares,
            ..self
        }
    }
}

impl<'a> Weights<'a> {
    pub(super) fn new(part: &Part<'a>) -> Result<Self> {
        let reversible = part.component.quantization.is_reversible();
        let geometry = &part.geometry;
        // Errors count in fractions of the component's range, so that a
        // component of many bits does not outweigh one of few. Every power of
        // two here is exact.
        // Where arrays make the image's components of this one, its errors count
        // as those that they become there.
        let range = part.range.unwrap_or_else(|| {
            let range = (1_u64 << part.coded.depth.bits_per_sample) as f64;
            range * range
        });
        let mut component = 0.25 / range;
        if part.transformed {
            component *= component_weight(reversible, part.index.into())?;
        }
        let mut bands = [[0.0; 4]; MAX_DECOMPOSITION_LEVELS as usize + 1];
        let others = geometry.shape.map(|shape| {
            let bits = part.coded.depth.bits_per_sample;
            (&shape.filter, part.quantization.steps, bits)
        });
        if others.is_some() {
            for band in geometry.sub_bands().all().filter(|_| !reversible) {
                part.step_size(&band)?;
            }
        } else {
            let energies = Energies::new(reversible, geometry.levels)?;
            for (resolution, bands) in (0..=geometry.levels).zip(&mut bands) {
                for band in geometry.sub_bands().of(resolution) {
                    let step = if reversible {
                        1.0
                    } else {
                        part.step_size(&band)?
                    };
                    bands[band.orientation as usize] =
                        component * energies.band_weight(resolution, band.orientation, step);
                }
            }
        }
        Ok(Self {
            reversible,
            range,
            component,
            bands,
            others,
            region_shift: part.has_regions.then_some(part.quantization.region_shift),
        })
    }

    pub(super) fn band(&self, band: &SubBand) -> Weight {
        let error = match self.others {
            None => self.bands[usize::from(band.resolution)][band.orientation as usize],
            Some((filter, steps, bits)) => {
                let step = if self.reversible {
                    1.0
                } else {
                    // `new` made sure that there is one.
                    let step = steps.step(band).size(bits, band.log2_gain);
                    step.unwrap_or(0.0)
                };
                self.component * filter.band_weight(band, step)
            }
        };
        Weight {
            reversible: self.reversible,
            error,
            range: self.range,
            region_shift: self.region_shift,
        }
    }
}

/// One coding pass of a code-block that was coded in full.
#[derive(Clone, Copy)]
pub(super) struct RatedPass {
    pub(super) cut: Cut,
    /// How much error the pass takes away a byte: the logarithm to base 2, in
    /// steps of a 256th or finer, from an arbitrary zero. It never rises from
    /// pass to pass of a block, and is zero where no error is taken away. In an
    /// image with a region of interest, the passes that refine it have the
    /// upper half of the range.
    pub(super) slope: u16,
    /// The error before and after it, weighted. For a pass of an HT set, that
    /// of no pass and that after it.
    #[cfg(test)]
    errors: [f64; 2],
}

impl RatedPass {
    /// A pass whose slope is still to be found.
    pub(super) fn new(cut: Cut, #[cfg(test)] errors: [f64; 2]) -> Self {
        Self {
            cut,
            slope: 0,
            #[cfg(test)]
            errors,
        }
    }
}

/// What it takes to end a code-block with a pass.
#[derive(Clone, Copy)]
pub(super) enum Cut {
    Classic(CodeBlockEncodeCut),
    HighThroughput(SetPass),
}

impl Cut {
    fn classic(&self) -> Option<&CodeBlockEncodeCut> {
        match self {
            Self::Classic(cut) => Some(cut),
            Self::HighThroughput(_) => None,
        }
    }
}

/// Storage used again from code-block to code-block.
#[derive(Default)]
pub(super) struct Workspace {
    cuts: Vec<CodeBlockEncodeCut>,
    errors: Vec<u128>,
    scratch: CodeBlockDistortionScratch,
    slopes: Slopes<u128>,
}

/// What [`find_slopes`] works with, and the slopes it found.
pub(super) struct Slopes<E> {
    pub(super) slopes: Vec<u16>,
    hull: Vec<Vertex<E>>,
}

impl<E> Default for Slopes<E> {
    fn default() -> Self {
        Self {
            slopes: Vec::new(),
            hull: Vec::new(),
        }
    }
}

/// Code a block in full and append it to `coded`, whose storage has room.
pub(super) fn code(
    indices: Indices<'_>,
    spec: CodeBlockEncodeSpec,
    bypass_from: u8,
    weight: Weight,
    tier1: &mut Tier1Workspace,
    coded: &mut CodedTile<'_>,
) -> Result<()> {
    let workspace = &mut tier1.rated;
    let Indices {
        values: coefficients,
        stride,
        trellis,
    } = indices;
    let offset = coded.data.len();
    let block = encode_code_block_with_bypass_from(
        coefficients,
        stride,
        spec,
        bypass_from,
        &mut coded.data,
        CodeBlockEncodeDetail::Cuts(&mut workspace.cuts),
        &mut tier1.scratch,
    )?;
    // For another end than the last.
    coded.data.extend([0; CodeBlockEncodeCut::MAX_TAIL_BYTES]);
    let region_shift = weight.region_shift.unwrap_or(0);
    let (errors, scratch) = (&mut workspace.errors, &mut workspace.scratch);
    if let Some(block) = trellis {
        let error = |(place, _): (usize, u32), plane| block.squared_error(place, plane);
        code_block_pass_squared_errors_by(coefficients, stride, spec, error, errors, scratch)?;
        // The last pass settles the ways through the trellis.
        if let Some(last) = errors.last_mut() {
            *last = block.complete_error();
        }
    } else {
        code_block_pass_squared_errors_with_region(
            coefficients,
            stride,
            spec,
            weight.reversible,
            region_shift,
            errors,
            scratch,
        )?;
    }
    let cuts = &workspace.cuts;
    if workspace.errors.len() != cuts.len() + 1 {
        return Err(GeneralEncodeError::Internal {
            message: "Tier-1 coded other passes than it measured",
        });
    }
    let ends = [0]
        .into_iter()
        .chain(cuts.iter().map(|cut| cut.ended_len()));
    find_slopes(
        ends.zip(workspace.errors.iter().copied()),
        |before, after| (before - after) as f64,
        false,
        weight.error,
        // The last bit-planes, of three passes each, are the background's.
        weight.region_shift.map(|shift| match shift {
            0 => 0,
            shift => cuts.len().saturating_sub(3 * usize::from(shift)),
        }),
        &mut workspace.slopes,
    );
    if coded.detail == Detail::CutsAndErrors {
        let weight = weight.in_samples();
        coded.errors.room(workspace.errors.len())?;
        let errors = workspace.errors.iter().map(|error| *error as f64 * weight);
        coded.errors.extend(errors);
    }
    let first_segment = coded.segments.len();
    coded.cuts.room(cuts.len())?;
    #[cfg_attr(not(test), allow(unused_variables))]
    for (number, (&cut, &slope)) in cuts.iter().zip(&workspace.slopes.slopes).enumerate() {
        coded.cuts.push(RatedPass {
            slope,
            ..RatedPass::new(
                Cut::Classic(cut),
                #[cfg(test)]
                [number, number + 1].map(|at| weight.of(workspace.errors[at])),
            )
        });
        coded.segments.push(Segment {
            length: 0,
            passes: 1,
            terminated: false,
            layer: NO_LAYER,
        });
    }
    coded.blocks.push(CodedBlock {
        offset,
        length: u32::try_from(block.byte_len).map_err(|_| GeneralEncodeError::SizeOverflow)?,
        first_segment,
        // At most three passes a bit-plane.
        segments: cuts.len() as u8,
        passes: cuts.len() as u8,
        zero_planes: block.missing_bitplanes,
        told_apart: false,
    });
    Ok(())
}

/// A number of passes that lies on the convex hull of length and error.
#[derive(Clone, Copy)]
struct Vertex<E> {
    passes: usize,
    length: usize,
    error: E,
    /// Error taken away a byte since the vertex before.
    slope: f64,
}

/// Give each pass the slope of the convex hull's edge that it is under, given
/// the length and the error after every number of passes from none. `fall` is
/// how far one error is above another. With `shorter` a number of passes that
/// leaves as much error as a longer one before it takes that one's place, as an
/// HT set may.
///
/// `of_region` is how many of the first passes refine a region of interest, in
/// an image that has one. All of them come before any others, whatever either
/// are worth.
pub(super) fn find_slopes<E: Copy + PartialOrd>(
    points: impl Iterator<Item = (usize, E)>,
    fall: impl Fn(E, E) -> f64,
    shorter: bool,
    weight: f64,
    of_region: Option<usize>,
    workspace: &mut Slopes<E>,
) {
    let is_of_region = |passes| of_region.is_some_and(|count| passes <= count);
    let Slopes { slopes, hull } = workspace;
    hull.clear();
    slopes.clear();
    for (passes, (length, error)) in points.enumerate() {
        if passes > 0 {
            slopes.push(0);
        }
        let slope = loop {
            let Some(last) = hull.last() else {
                break f64::INFINITY;
            };
            let as_good = shorter && error == last.error && length < last.length;
            if error >= last.error && !as_good {
                break 0.0;
            }
            let slope = match length.checked_sub(last.length) {
                None | Some(0) => f64::INFINITY,
                Some(bytes) => fall(last.error, error) / bytes as f64,
            };
            // The first vertex, of no passes, stays, and so do those of the
            // region before others.
            if hull.len() == 1
                || slope < last.slope
                || is_of_region(last.passes) && !is_of_region(passes)
            {
                break slope;
            }
            hull.pop();
        };
        // The last of the region is an end of its own, even if it takes nothing.
        if slope > 0.0 || of_region == Some(passes) {
            hull.push(Vertex {
                passes,
                length,
                error,
                slope,
            });
        }
    }
    for edge in hull.windows(2) {
        let level = slope_level(edge[1].slope * weight);
        let level = match of_region {
            None => level,
            // The upper half of the levels, or the lower.
            Some(_) if is_of_region(edge[1].passes) => REGION | level >> 1,
            Some(_) => (level >> 1).max(1),
        };
        slopes[edge[0].passes..edge[1].passes].fill(level);
    }
}

/// The exponent and the first eight bits of a positive slope, in `f32` form:
/// close to a logarithm, in the same order as the slopes, and never zero.
pub(super) fn slope_level(slope: f64) -> u16 {
    (((slope as f32).to_bits() >> 15) as u16).max(1)
}

/// The sizes of a codestream's quality layers, as far as geometry and markers
/// decide, and what targets leave.
pub(super) struct Sizes {
    /// What there is of any layers: the main header without TLM and PPM, the
    /// tiles' own progressions and EOC.
    fixed: u64,
    tiles: u64,
    precincts: u64,
    most_precincts: u64,
    /// Tile-parts with a packet of each layer or one before it.
    tile_parts: Vec<u64>,
    /// The most bytes up to each layer that leave every later one room for its
    /// headers, and so its target for the last.
    most: Vec<u64>,
    in_bit_stream: bool,
    start_of_packet: bool,
    end_of_packet_header: bool,
    packet_lengths: bool,
    tile_part_lengths: bool,
    main_header: bool,
    /// What a profile allows a component.
    pub(super) limit: Option<ComponentLimit>,
}

/// Bytes of the packets of some layers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Totals {
    /// What the bit stream holds.
    stream: u64,
    /// Packet headers held elsewhere, and the longest.
    headers: u64,
    longest_header: u64,
    /// Packet lengths for PLT.
    lengths: u64,
    /// The most of all these in any tile.
    most_in_tile: u64,
    /// The packets, with their lengths for PLT, that a [`ComponentLimit`] is
    /// about, by component.
    pub(super) parts: [u64; COMPONENTS],
}

/// Bytes of SOT and SOD in a tile-part.
const TILE_PART_BYTES: u64 = 14;
/// The most bytes of the items of a PLT, PPT or PPM marker segment, and those
/// of the rest of it.
const SERIES_BYTES: u64 = u16::MAX as u64 - 3;
const SERIES_OVERHEAD: u64 = 5;

/// The most marker segments that `series` series of so many `bytes` take in
/// all, none of whose items is above `longest`. Every segment but the last of
/// a series is too full for one more item.
fn most_segments(series: u64, bytes: u64, longest: u64) -> u64 {
    let filled = (SERIES_BYTES + 1).saturating_sub(longest).max(1);
    series + bytes / filled
}

impl Sizes {
    /// Start on the sizes, if the layers have targets.
    pub(super) fn new(encoder: Encoder<'_>, demand: &Demand) -> Result<Option<Self>> {
        let &Layers::Rated { count, .. } = encoder.layers else {
            return Ok(None);
        };
        let GeneralEncodeMarkers {
            start_of_packet,
            end_of_packet_header,
            tile_part_lengths,
            packet_lengths,
            packet_headers,
            ..
        } = *encoder.markers;
        let zeros = || {
            let mut zeros = Vec::new();
            reserve(&mut zeros, count.into())?;
            zeros.resize(usize::from(count), 0);
            Ok::<_, GeneralEncodeError>(zeros)
        };
        Ok(Some(Self {
            fixed: 0,
            tiles: encoder.grid.count(),
            precincts: demand.precincts,
            most_precincts: demand.most_precincts,
            tile_parts: zeros()?,
            most: zeros()?,
            in_bit_stream: packet_headers == GeneralEncodePacketHeaders::BitStream,
            start_of_packet,
            end_of_packet_header,
            packet_lengths,
            tile_part_lengths,
            main_header: packet_headers == GeneralEncodePacketHeaders::MainHeader,
            // One PLT marker segment has room for the lengths of all packets
            // of a component in any profile with a limit.
            limit: ComponentLimit::new(
                encoder,
                TILE_PART_BYTES + SERIES_OVERHEAD * u64::from(packet_lengths),
            ),
        }))
    }

    /// Count a tile-part of these packets, or of all of a tile if there are
    /// none.
    pub(super) fn add_tile_part(&mut self, packets: &[Packet]) {
        let first = packets.iter().map(|packet| packet.layer).min();
        self.tile_parts[usize::from(first.unwrap_or(0))] += 1;
    }

    /// Set the targets, once every tile-part is counted. None may be above
    /// `limit`.
    ///
    /// # Errors
    /// [`GeneralEncodeError::LayerTargetTooSmall`] for the first layer whose
    /// target has no room for the headers.
    pub(super) fn set_targets(
        &mut self,
        layers: &Layers<'_>,
        samples: u64,
        fixed: usize,
        limit: Option<u64>,
    ) -> Result<()> {
        let &Layers::Rated { targets, .. } = layers else {
            return Ok(());
        };
        self.fixed = fixed as u64;
        let mut sum = 0;
        for count in &mut self.tile_parts {
            sum += *count;
            *count = sum;
        }
        for layer in 0..layers.count() {
            let needed = self.without_passes(layer);
            let target = targets.bytes(layer, samples);
            let target = limit.map_or(target, |limit| target.min(limit));
            self.most[usize::from(layer)] =
                target
                    .checked_sub(needed)
                    .ok_or(GeneralEncodeError::LayerTargetTooSmall {
                        layer,
                        needed,
                        target,
                    })?;
        }
        // The least that any target from a layer on has to spare.
        let mut spare = u64::MAX;
        for layer in (0..layers.count()).rev() {
            let needed = self.without_passes(layer);
            let most = &mut self.most[usize::from(layer)];
            spare = spare.min(*most);
            *most = needed + spare;
        }
        Ok(())
    }

    /// The codestream's bytes up to `layer` when no packet holds a pass.
    fn without_passes(&self, layer: u16) -> u64 {
        let layers = u64::from(layer) + 1;
        let mut totals = Totals::default();
        self.add_empty_layers(layers, &mut totals);
        self.size(layer, &totals)
    }

    /// Add so many layers of packets that hold no pass, which are a zero bit
    /// each.
    fn add_empty_layers(&self, layers: u64, totals: &mut Totals) {
        let mut in_tile = totals.most_in_tile;
        let most = self.most_precincts.saturating_mul(layers);
        self.add_packets(most, 1, 0, &mut Totals::default(), &mut in_tile);
        let packets = self.precincts.saturating_mul(layers);
        self.add_packets(packets, 1, 0, totals, &mut 0);
        totals.most_in_tile = in_tile;
    }

    /// Add so many packets, each of a header and a body of so many bytes, to
    /// the totals and to the bytes of their tile.
    fn add_packets(
        &self,
        packets: u64,
        header: u64,
        body: u64,
        totals: &mut Totals,
        tile: &mut u64,
    ) {
        let header = header + 2 * u64::from(self.end_of_packet_header);
        let mut stream = body + 6 * u64::from(self.start_of_packet);
        let mut length = 0;
        if self.in_bit_stream {
            stream += header;
        } else {
            totals.headers = totals
                .headers
                .saturating_add(packets.saturating_mul(header));
            totals.longest_header = totals.longest_header.max(header);
        }
        if self.packet_lengths {
            length = u64::from((u64::BITS - stream.leading_zeros()).div_ceil(7).max(1));
        }
        totals.stream = totals.stream.saturating_add(packets.saturating_mul(stream));
        totals.lengths += packets.saturating_mul(length);
        *tile = tile.saturating_add(packets.saturating_mul(header + stream + length));
    }

    /// The codestream's bytes up to `layer`, whose packets take `totals`. It
    /// is exact unless a tile-part, or all of them for PPM, needs several
    /// marker segments in one series, or TLM could need its wide fields; then
    /// it is as few bytes too many as is simple to tell.
    fn size(&self, layer: u16, totals: &Totals) -> u64 {
        let tile_parts = self.tile_parts[usize::from(layer)];
        let mut markers = tile_parts * TILE_PART_BYTES;
        if self.packet_lengths {
            // A length has at most five bytes: the bit stream is in a
            // tile-part of under 2^32.
            markers +=
                totals.lengths + SERIES_OVERHEAD * most_segments(tile_parts, totals.lengths, 5);
        }
        if self.main_header {
            // Nppm is four bytes a tile-part, and goes with a header.
            let bytes = totals.headers.saturating_add(4 * tile_parts);
            let longest = totals.longest_header + 4;
            markers = markers
                .saturating_add(bytes)
                .saturating_add(SERIES_OVERHEAD * most_segments(1, bytes, longest));
        } else if !self.in_bit_stream {
            let segments = most_segments(tile_parts, totals.headers, totals.longest_header);
            markers = markers
                .saturating_add(totals.headers)
                .saturating_add(SERIES_OVERHEAD * segments);
        }
        if self.tile_part_lengths {
            let tile_field = match self.tiles {
                tiles if tiles == tile_parts => 0,
                ..=255 => 1,
                _ => 2,
            };
            // A tile-part's header adds its own markers, of which one POC may
            // be long.
            let wide = totals.most_in_tile.saturating_add(self.fixed) > 65_000;
            let field = tile_field + if wide { 4 } else { 2 };
            let segments = tile_parts.div_ceil((SERIES_BYTES - 1) / field);
            markers += field * tile_parts + 6 * segments;
        }
        self.fixed
            .saturating_add(totals.stream)
            .saturating_add(markers)
    }

    /// Check a finished codestream against the last target, which the search
    /// has seen it to keep.
    pub(super) fn check_written(&self, bytes: usize) -> Result<()> {
        if self.most.last().is_some_and(|most| bytes as u64 > *most) {
            return Err(GeneralEncodeError::Internal {
                message: "the codestream is larger than its quality layers were measured",
            });
        }
        Ok(())
    }
}

/// Working bytes that the search holds for the whole image, less those that
/// grow with the coded data: the sizes and targets by layer, the state of the
/// packet headers by precinct and code-block, and the table of the tiles.
pub(super) fn search_bytes(demand: &Demand, layers: u16, tiles: u64) -> Result<usize> {
    [
        (u64::from(layers), 2 * size_of::<u64>()),
        (demand.precincts, size_of::<u16>()),
        (demand.code_blocks, size_of::<u8>() + size_of::<Uncut>()),
        (tiles, size_of::<CodedTile<'_>>() + size_of::<u64>()),
    ]
    .into_iter()
    .try_fold(0_u64, |sum, (items, bytes)| {
        sum.checked_add(items.checked_mul(bytes as u64)?)
    })
    .ok_or(GeneralEncodeError::SizeOverflow)
    .and_then(to_usize)
}

/// Code every tile and keep it, on as many threads as writing takes.
pub(super) fn code_tiles<'e>(encoder: Encoder<'e>, demand: &Demand) -> Result<Vec<CodedTile<'e>>> {
    let Encoder {
        image,
        options,
        markers,
        arrays,
        grid,
        execution,
        ..
    } = encoder;
    let count = to_usize(encoder.grid.count())?;
    let mut tiles = Vec::new();
    reserve(&mut tiles, count)?;
    tiles.resize_with(count, || CodedTile::new(execution, encoder.layers.detail()));
    let (threads, run) = encoder.tile_threads(demand, count);
    let code = |coder: &mut TileCoder<'e>, tile| {
        coder.code(image, options, markers.part2, arrays, grid, tile)?;
        let mut own = CodedTile::new(execution, encoder.layers.detail());
        if count == 1 {
            core::mem::swap(&mut own, &mut coder.coded);
            return Ok(own);
        }
        // In storage of its own size.
        own.append(&coder.coded, CodedEnds::default(), coder.coded.ends())?;
        own.components.append(&coder.coded.components)?;
        Ok::<_, GeneralEncodeError>(own)
    };
    if threads == 1 {
        let mut coder = TileCoder::new(execution, encoder.threads, encoder.layers.detail());
        for (place, tile) in tiles.iter_mut().zip(grid.tiles()) {
            execution.check()?;
            *place = code(&mut coder, tile)?;
        }
        return Ok(tiles);
    }
    let mut workers = Vec::new();
    reserve(&mut workers, threads)?;
    for number in 0..threads {
        // The encode itself holds what one thread needs.
        let working = if number == 0 { 0 } else { demand.working };
        workers.push((
            TileCoder::new(execution, 1, encoder.layers.detail()),
            Store::new(execution),
            execution.hold(working)?,
        ));
    }
    share(
        &mut workers,
        count.div_ceil(run),
        |(coder, done, _), queue| {
            let mut rest = grid.tiles();
            let mut next = 0;
            while let Some(number) = queue.take() {
                let start = number * run;
                for (tile, place) in rest.by_ref().skip(start - next).take(run).zip(start..) {
                    execution.check()?;
                    let coded = code(coder, tile)?;
                    done.room(1)?;
                    done.push((place, coded));
                }
                next = start + run;
            }
            Ok(())
        },
    )?;
    for (_, done, _) in &mut workers {
        for (place, tile) in done.drain(..) {
            tiles[place] = tile;
        }
    }
    Ok(tiles)
}

/// The limits, of those that a search for a [`Choice`] may be given, for which
/// it sees the same choices fit and not, and so comes to the same.
#[derive(Debug, Clone, Copy)]
struct Ways {
    from: u64,
    /// The first after them.
    to: u64,
}

impl Ways {
    const ALL: Self = Self {
        from: 0,
        to: u64::MAX,
    };
    const NONE: Self = Self { from: 0, to: 0 };

    fn has(self, limit: u64) -> bool {
        (self.from..self.to).contains(&limit)
    }
}

/// Passes worth more than a slope, and in the first `blocks` code-blocks of
/// the image also those worth just that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Choice {
    pub(super) slope: u16,
    pub(super) blocks: u64,
}

impl Choice {
    pub(super) const ALL: Self = Self {
        slope: 0,
        blocks: u64::MAX,
    };
    pub(super) const NONE: Self = Self {
        slope: u16::MAX,
        blocks: 0,
    };

    pub(super) fn has(&self, slope: u16, block: u64) -> bool {
        slope > self.slope || slope == self.slope && block < self.blocks
    }
}

/// What a [`Choice`] gives a layer.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Given {
    passes: u64,
    /// In the packets' bodies.
    bytes: u64,
}

impl Given {
    /// Count the segments of a code-block that `layer` adds.
    fn add(&mut self, segments: &[Segment], layer: u16) {
        for segment in segments.iter().filter(|segment| segment.layer == layer) {
            self.passes += 1;
            self.bytes += u64::from(segment.length);
        }
    }
}

/// The choice that a search came to.
pub(super) struct Found {
    pub(super) choice: Choice,
    /// Of a layer with it.
    size: u64,
    ways: Ways,
}

/// Assign the coding passes of all tiles to the layers that `sizes` allow.
///
/// Where a code-block ends has a say in the bytes before its end, so the ends
/// are chosen first, for the last layer, as if it were the only one with
/// passes. The other layers then take what fits them in order, and the last
/// one the rest. If that is too much, because several layers need longer
/// headers than one, the ends are chosen again for fewer bytes. How many
/// fewer is not to be told from the excess, so that number is searched for
/// too, between the least that was too much and the most that was not.
///
/// An HT code-block may end with any set that it was coded in, so the last
/// layer goes on to fill what the classic ones leave with sets of HT ones.
/// Without classic code-blocks no end has to be chosen first, and each layer
/// takes what fits it in order.
///
/// The packets of a later layer may cost more than its own bytes, because the
/// lengths before them need wider fields or more marker segments. Fewer bytes
/// for the ends of classic code-blocks would only give HT ones more in the
/// layers before, so there those layers are to leave room.
pub(super) fn choose_layers<'e>(
    encoder: Encoder<'e>,
    sizes: &Sizes,
    tiles: &mut [CodedTile<'e>],
) -> Result<()> {
    let mut search = Search::new(encoder, sizes, tiles)?;
    if let Some(limit) = &sizes.limit {
        limit.apply(&mut search)?;
    }
    // The bytes that block ends are chosen for: a number that leads to layers
    // that fit, and a higher one that does not. No bytes mean no classic pass,
    // and HT ones only as far as they fit: `Sizes::set_targets` has seen that
    // the layers do without any pass.
    let (mut fits, mut exceeds) = (0, u64::MAX);
    let mut most = search.last_target();
    // What every layer but the last is to leave free for those after it.
    let mut left = 0_u64;
    let (mut failures, mut overflows) = (0_u32, 0_u32);
    let doubled = |excess: u64, times: u32| excess.saturating_mul(1 << times.min(63));
    // The last try. The search still has its layers.
    let mut last: Option<Try> = None;
    loop {
        let mut step = 0;
        let known = last.filter(|last| last.ways.has(most) && last.left == left);
        let tried = match known {
            Some(tried) => tried,
            None => search.try_layers(most, left)?,
        };
        last = Some(tried);
        let fit = tried.fit;
        let no_less = match fit {
            Fit::All { .. } => false,
            Fit::EarlyExceeds(_) => left == u64::MAX,
            Fit::LastExceeds { .. } => most == 0,
        };
        if no_less {
            return Err(GeneralEncodeError::Internal {
                message: "packets without a pass are larger than they were measured",
            });
        }
        match fit {
            Fit::All { spare } => {
                if failures == 0 || spare <= search.last_target() / CLOSE {
                    return Ok(());
                }
                fits = most;
            }
            Fit::EarlyExceeds(excess) => {
                left = left.saturating_add(doubled(excess, overflows));
                overflows += 1;
                fits = 0;
                if search.has_sets {
                    // What was too much may fit now.
                    (exceeds, failures) = (u64::MAX, 0);
                    most = search.last_target();
                }
                continue;
            }
            Fit::LastExceeds { ended, excess } => {
                exceeds = ended.min(most);
                step = doubled(excess, failures);
                failures += 1;
            }
        }
        let close = exceeds.saturating_sub(fits) <= exceeds / CLOSE + 1;
        if most == fits && close {
            return Ok(());
        }
        most = if close {
            fits
        } else if step > 0 {
            fits.midpoint(exceeds).max(exceeds.saturating_sub(step))
        } else {
            fits.midpoint(exceeds)
        };
    }
}

/// The part of the bytes that is not worth another try to fill it.
const CLOSE: u64 = 128;

/// A try to fill all layers.
#[derive(Clone, Copy)]
struct Try {
    /// The numbers of bytes that end the code-blocks just as they were ended.
    ways: Ways,
    /// What every layer but the last was to leave free.
    left: u64,
    fit: Fit,
}

/// What came of a try to fill all layers.
#[derive(Clone, Copy)]
enum Fit {
    /// Every layer, with so many bytes left of the last target.
    All { spare: u64 },
    /// A layer but the last is so many bytes too large.
    EarlyExceeds(u64),
    /// The last is, where one layer of `ended` bytes ends the code-blocks.
    LastExceeds { ended: u64, excess: u64 },
}

/// What it takes to end a code-block after more passes than it was ended
/// after.
#[derive(Debug, Clone, Copy)]
pub(super) struct Uncut {
    /// How many passes it has in all.
    passes: u8,
    /// The bytes that [`ending`] is about, before they were changed.
    bytes: [u8; CodeBlockEncodeCut::MAX_TAIL_BYTES],
}

/// Where the last bytes of a code-block's code are, the only ones that ending
/// it there has changed.
fn ending(block: &CodedBlock) -> Range<usize> {
    let end = block.offset + block.length as usize;
    end - (block.length as usize).min(CodeBlockEncodeCut::MAX_TAIL_BYTES)..end
}

impl Uncut {
    fn new(block: &CodedBlock, data: &[u8]) -> Self {
        let mut uncut = Self {
            passes: block.segments,
            bytes: Default::default(),
        };
        uncut.keep(block, data);
        uncut
    }

    /// Keep what ending `block` at its length is to change.
    fn keep(&mut self, block: &CodedBlock, data: &[u8]) {
        for (kept, byte) in self.bytes.iter_mut().zip(&data[ending(block)]) {
            *kept = *byte;
        }
    }

    /// Leave `block`, which has not been ended, the passes of `cuts` alone.
    pub(super) fn shorten(&mut self, block: &mut CodedBlock, cuts: &[RatedPass], data: &[u8]) {
        let ended = cuts.last().and_then(|pass| pass.cut.classic());
        block.length = ended.map_or(0, |cut| cut.ended_len() as u32);
        block.segments = cuts.len() as u8;
        block.passes = block.segments;
        *self = Self::new(block, data);
    }

    /// Give `block` all its passes and their bytes again.
    fn restore(&self, block: &mut CodedBlock, data: &mut [u8]) {
        for (byte, kept) in data[ending(block)].iter_mut().zip(self.bytes) {
            *byte = kept;
        }
        block.segments = self.passes;
        block.passes = self.passes;
    }
}

/// The state of a search: which layers are chosen is in the segments of the
/// tiles.
pub(super) struct Search<'s, 'e> {
    pub(super) encoder: Encoder<'e>,
    sizes: &'s Sizes,
    pub(super) tiles: &'s mut [CodedTile<'e>],
    blocks: u64,
    /// Whether there are classic code-blocks and HT ones.
    has_classic: bool,
    has_sets: bool,
    /// Whether any component has a region of interest.
    has_regions: bool,
    slopes: Slopes<f64>,
    /// Of each code-block.
    pub(super) uncut: Vec<Uncut>,
    /// Of the layers chosen so far: their bytes, by tile and together, and
    /// where they leave the packet headers of each precinct (its tag trees
    /// have told of so many layers) and code-block (its length indicator).
    totals: Totals,
    in_tiles: Vec<u64>,
    told: Vec<u16>,
    indicators: Vec<u8>,
    /// Room to write packet headers in.
    headers: Store<'e, u8>,
}

impl<'s, 'e> Search<'s, 'e> {
    fn new(encoder: Encoder<'e>, sizes: &'s Sizes, tiles: &'s mut [CodedTile<'e>]) -> Result<Self> {
        let blocks = tiles.iter().map(|tile| tile.blocks.len()).sum();
        let (mut in_tiles, mut told, mut indicators) = (Vec::new(), Vec::new(), Vec::new());
        reserve(&mut in_tiles, tiles.len())?;
        in_tiles.resize(tiles.len(), 0);
        let precincts = to_usize(sizes.precincts)?;
        reserve(&mut told, precincts)?;
        told.resize(precincts, 0);
        reserve(&mut indicators, blocks)?;
        indicators.resize(blocks, FIRST_INDICATOR);
        let mut uncut = Vec::new();
        reserve(&mut uncut, blocks)?;
        for tile in &*tiles {
            uncut.extend(
                tile.blocks
                    .iter()
                    .map(|block| Uncut::new(block, &tile.data)),
            );
        }
        let has = |kind: fn(&[RatedPass]) -> bool| {
            let mut tiles = tiles.iter();
            tiles.any(|tile| {
                let mut blocks = tile.blocks.iter();
                blocks.any(|block| kind(&tile.cuts[own_passes(block)]))
            })
        };
        Ok(Self {
            has_classic: has(|own| !own.is_empty() && !sets::is_high_throughput(own)),
            has_sets: has(sets::is_high_throughput),
            has_regions: encoder.image.has_regions(),
            slopes: Slopes::default(),
            encoder,
            sizes,
            tiles,
            blocks: blocks as u64,
            uncut,
            totals: Totals::default(),
            in_tiles,
            told,
            indicators,
            headers: Store::new(encoder.execution),
        })
    }

    fn last_target(&self) -> u64 {
        self.sizes.most[usize::from(self.encoder.layers.count() - 1)]
    }

    /// End the code-blocks for one layer of `most` bytes and fill the layers
    /// with their passes, every layer but the last to `left` bytes less than
    /// it may have.
    fn try_layers(&mut self, most: u64, left: u64) -> Result<Try> {
        self.restart();
        let ended = match self.has_classic {
            true => self.end_blocks(most)?,
            false => Found {
                choice: Choice::NONE,
                size: 0,
                ways: Ways::ALL,
            },
        };
        let fit = self.fill_layers(&ended, left)?;
        let ways = ended.ways;
        Ok(Try { ways, left, fit })
    }

    /// Fill the layers of [`try_layers`](Self::try_layers) once the code-blocks
    /// are `ended`.
    fn fill_layers(&mut self, ended: &Found, left: u64) -> Result<Fit> {
        let last = self.encoder.layers.count() - 1;
        let (end, ended) = (ended.choice, ended.size);
        // Where the classic ones end before the regions of interest do, HT ones
        // have nothing beyond them in any layer either.
        let least = match end.slope {
            REGION.. if self.has_regions && self.has_classic => REGION,
            _ => 0,
        };
        for layer in 0..last {
            let most = self.sizes.most[usize::from(layer)];
            let none = (Choice::NONE, most);
            let size = self.fill_layer(layer, most.saturating_sub(left), none, least, false)?;
            if size > most {
                return Ok(Fit::EarlyExceeds(size - most));
            }
        }
        let most = self.last_target();
        if self.has_classic && self.has_sets {
            self.choose(last, Choice::NONE, false)?;
            let empty = self.sizes.size(last, &self.measure(last, false)?);
            if empty > most {
                return Ok(Fit::EarlyExceeds(empty - most));
            }
        }
        self.choose(last, end, true)?;
        let size = self.measure(last, !self.has_sets)?;
        let mut size = self.sizes.size(last, &size);
        if size <= most && self.has_sets {
            size = self.fill_layer(last, most, (end, size), least, true)?;
        }
        Ok(match size.saturating_sub(most) {
            0 => Fit::All { spare: most - size },
            // No end of a classic code-block makes room.
            excess if !self.has_classic => Fit::EarlyExceeds(excess),
            excess => Fit::LastExceeds { ended, excess },
        })
    }

    /// Take every pass from its layer again, and give every code-block back
    /// those after its end.
    fn restart(&mut self) {
        self.totals = Totals::default();
        self.in_tiles.fill(0);
        self.told.fill(0);
        self.indicators.fill(FIRST_INDICATOR);
        let mut uncut = self.uncut.iter();
        for tile in &mut *self.tiles {
            for segment in tile.segments.iter_mut() {
                segment.layer = NO_LAYER;
            }
            for (block, uncut) in tile.blocks.iter_mut().zip(&mut uncut) {
                uncut.restore(block, &mut tile.data);
            }
        }
        if self.has_sets {
            sets::rate_all(self.tiles, &mut self.slopes);
        }
    }

    /// Give `layer` those passes of `choice` that no earlier one has, or all of
    /// classic code-blocks up to their ends if it is the `rest`.
    fn choose(&mut self, layer: u16, choice: Choice, rest: bool) -> Result<Given> {
        let classic = if rest { Choice::ALL } else { choice };
        assign(self.encoder.execution, self.tiles, layer, choice, classic)
    }

    /// Give the first layer the passes of `choice` in the code-blocks `among`
    /// those of the only tile, and none besides.
    pub(super) fn choose_among(&mut self, among: &Range<usize>, choice: Choice) -> Result<Given> {
        let mut given = Given::default();
        let tile = &mut self.tiles[0];
        for (number, block) in tile.blocks.iter().enumerate() {
            self.encoder.execution.check()?;
            let own = own_passes(block);
            for (segment, pass) in tile.segments[own.clone()].iter_mut().zip(&tile.cuts[own]) {
                let has = among.contains(&number) && choice.has(pass.slope, number as u64);
                segment.layer = if has { 0 } else { NO_LAYER };
                given.passes += u64::from(has);
            }
        }
        given.bytes = self.set_whole_lengths()?;
        Ok(given)
    }

    /// End every code-block where one layer of at most `most` bytes ends it,
    /// if the packets of the layers after it were empty, and find the lengths
    /// that its passes then have. Returns the bytes of that one layer and the
    /// empty packets, after the choice for it.
    fn end_blocks(&mut self, most: u64) -> Result<Found> {
        let last = self.encoder.layers.count() - 1;
        let later = u64::from(last);
        let none = (Choice::NONE, most);
        let choose = |search: &mut Self, choice| {
            let mut given = search.choose(0, choice, false)?;
            given.bytes = search.set_whole_lengths()?;
            Ok(given)
        };
        let found = self.best_choice(most, none, 0, choose, |search, given| {
            let least = search.least_size(last, given);
            if least > most {
                return Ok(least);
            }
            let mut totals = search.measure(0, false)?;
            search.sizes.add_empty_layers(later, &mut totals);
            let limit = &search.sizes.limit;
            if limit
                .as_ref()
                .is_some_and(|limit| !limit.is_kept(&totals.parts))
            {
                return Ok(u64::MAX);
            }
            Ok(search.sizes.size(last, &totals))
        })?;
        self.choose(0, found.choice, false)?;
        let mut uncut = self.uncut.iter_mut();
        end_code_blocks(self.encoder.execution, self.tiles, |block, data| {
            if let Some(uncut) = uncut.next() {
                uncut.keep(block, data);
            }
        })?;
        Ok(found)
    }

    /// Give the chosen passes of the first layer the lengths that they have
    /// together, if their code-block ends with them. Returns the sum of those.
    fn set_whole_lengths(&mut self) -> Result<u64> {
        let mut bytes = 0;
        for tile in &mut *self.tiles {
            for block in tile.blocks.iter() {
                self.encoder.execution.check()?;
                let own = own_passes(block);
                if sets::is_high_throughput(&tile.cuts[own.clone()]) {
                    // They have theirs from the choice.
                    continue;
                }
                let segments = &mut tile.segments[own.clone()];
                let kept = segments.partition_point(|pass| pass.layer == 0);
                let mut length = 0;
                for (number, (segment, pass)) in (1..).zip(segments.iter_mut().zip(&tile.cuts[own]))
                {
                    if number > kept {
                        break;
                    }
                    let Cut::Classic(cut) = pass.cut else {
                        continue;
                    };
                    segment.terminated = number == kept || cut.is_terminated();
                    segment.length = 0;
                    if segment.terminated {
                        segment.length = (cut.ended_len() - length) as u32;
                        length = cut.ended_len();
                    }
                }
                bytes += length as u64;
            }
        }
        Ok(bytes)
    }

    /// Fill a layer with the passes that are worth most, up to `most` bytes of
    /// the codestream, and go on from there. Returns its size. `known`,
    /// `least` and `rest` are as in [`best_choice`](Self::best_choice) and
    /// [`choose`](Self::choose).
    fn fill_layer(
        &mut self,
        layer: u16,
        most: u64,
        known: (Choice, u64),
        least: u16,
        rest: bool,
    ) -> Result<u64> {
        let choose = |search: &mut Self, choice| search.choose(layer, choice, rest);
        let found = self.best_choice(most, known, least, choose, |search, given| {
            let least = search.least_size(layer, given);
            if least > most {
                return Ok(least);
            }
            Ok(search.sizes.size(layer, &search.measure(layer, false)?))
        })?;
        self.choose(layer, found.choice, rest)?;
        let totals = self.measure(layer, true)?;
        if self.has_sets {
            sets::rate_all(self.tiles, &mut self.slopes);
        }
        Ok(self.sizes.size(layer, &totals))
    }

    /// The least that the codestream up to `layer` can take with what the layer
    /// is `given`: the bytes of its packets without their headers.
    fn least_size(&self, layer: u16, given: Given) -> u64 {
        let mut totals = self.totals;
        totals.stream += given.bytes;
        self.sizes.size(layer, &totals)
    }

    /// The choice of the lowest slope, `least` or higher, whose `size` is at
    /// most `most`, or what is `known` if none lower is. Sizes all but ascend
    /// with falling slopes, and no choice is made whose own size was not seen
    /// to fit. `choose` makes a choice, and `size` may give any number above
    /// `most` for one that is larger.
    pub(super) fn best_choice(
        &mut self,
        most: u64,
        known: (Choice, u64),
        least: u16,
        choose: impl Fn(&mut Self, Choice) -> Result<Given>,
        size: impl Fn(&mut Self, Given) -> Result<u64>,
    ) -> Result<Found> {
        let blocks = self.blocks;
        // Of two choices of classic passes, one has all of the other's, so they
        // are the same if they are as many. Every choice to come is between the
        // last that was too large and the last that was not, which are kept
        // here by their passes and sizes.
        let can_repeat = !self.has_sets;
        let mut latest = [None; 2];
        let mut ways = Ways::ALL;
        let mut fits = |choice| {
            let given = choose(self, choice)?;
            let same = |(passes, _): &&(u64, u64)| can_repeat && *passes == given.passes;
            let size = match latest.iter().flatten().find(same) {
                Some((_, size)) => *size,
                None => size(self, given)?,
            };
            let is_fit = size <= most;
            latest[usize::from(is_fit)] = Some((given.passes, size));
            if is_fit {
                ways.from = ways.from.max(size);
            } else {
                ways.to = ways.to.min(size);
            }
            Ok::<_, GeneralEncodeError>(is_fit.then_some((choice, size)))
        };
        let all = match least {
            0 => Choice::ALL,
            least => Choice {
                slope: least,
                blocks,
            },
        };
        if let Some((choice, size)) = fits(all)? {
            return Ok(Found { choice, size, ways });
        }
        let mut best = known;
        let mut below = least;
        while below < best.0.slope {
            let slope = below.midpoint(best.0.slope);
            if let Some(found) = fits(Choice { slope, blocks: 0 })? {
                best = found;
            } else {
                below = slope + 1;
            }
        }
        // Passes of no worth stay out, now that not all fit.
        let mut beyond = if best.0.slope > 0 { blocks } else { 0 };
        while best.0.blocks + 1 < beyond {
            let blocks = best.0.blocks.midpoint(beyond);
            if let Some(found) = fits(Choice { blocks, ..best.0 })? {
                best = found;
            } else {
                beyond = blocks;
            }
        }
        let (choice, size) = best;
        if best == known {
            // Its size need not be one that was seen here.
            ways = Ways::NONE;
        }
        Ok(Found { choice, size, ways })
    }

    /// The bytes of all packets up to those of `layer`, whose passes are
    /// chosen. `keep` goes on from there.
    pub(super) fn measure(&mut self, layer: u16, keep: bool) -> Result<Totals> {
        let Encoder {
            image,
            options,
            markers,
            layers,
            grid,
            execution,
            ..
        } = self.encoder;
        let mut totals = self.totals;
        let (mut told, mut indicators) = (&mut self.told[..], &mut self.indicators[..]);
        let tiles = grid.tiles().zip(&*self.tiles).zip(0_u16..);
        for (((tile, coded), number), before) in tiles.zip(&mut self.in_tiles) {
            let mut in_tile = *before;
            let tile = Tile {
                image,
                options,
                markers,
                layers,
                tile,
                number,
                coded,
                execution,
            };
            for_each_precinct(image, options, tile.tile, |packet| {
                execution.check()?;
                let bands = tile.bands(&packet)?;
                let (mut body, mut blocks, mut empty) = (0, 0, true);
                for block in bands.iter().flat_map(|band| band.blocks) {
                    let added = layers.added(block, &coded.segments, layer)?;
                    body += bytes(added) as u64;
                    empty &= added.is_empty();
                    blocks += 1;
                }
                let own_told;
                (own_told, told) = core::mem::take(&mut told).split_at_mut(1);
                let own;
                (own, indicators) = core::mem::take(&mut indicators).split_at_mut(blocks);
                // B.10.3 (PDF page 92).
                let mut header = 1;
                if !empty {
                    self.headers.clear();
                    let mut precinct = PrecinctHeaders::new(&bands, &coded.segments, layers)?
                        .resumed(own_told[0], own);
                    precinct.write(layer, &mut self.headers)?;
                    header = self.headers.len() as u64;
                    if keep {
                        let left = precinct.left();
                        own_told[0] = left.0;
                        own.iter_mut()
                            .zip(left.1)
                            .for_each(|(own, left)| *own = left);
                    }
                }
                let before = totals.stream + totals.lengths;
                self.sizes
                    .add_packets(1, header, body, &mut totals, &mut in_tile);
                if let Some(limit) = &self.sizes.limit {
                    let bytes = totals.stream + totals.lengths - before;
                    limit.add(&packet, bytes, &mut totals.parts);
                }
                Ok(())
            })?;
            totals.most_in_tile = totals.most_in_tile.max(in_tile);
            if keep {
                *before = in_tile;
            }
        }
        if keep {
            self.totals = totals;
        }
        Ok(totals)
    }
}

/// Give `layer` those passes that no earlier one has: of `classic` those of
/// classic code-blocks, and of `choice` those of HT ones. Returns what it then
/// has.
pub(super) fn assign(
    execution: &Execution<'_>,
    tiles: &mut [CodedTile<'_>],
    layer: u16,
    choice: Choice,
    classic: Choice,
) -> Result<Given> {
    let mut given = Given::default();
    let mut number = 0;
    for tile in tiles {
        for block in tile.blocks.iter_mut() {
            execution.check()?;
            let own = own_passes(block);
            let segments = &mut tile.segments[own.clone()];
            let passes = &tile.cuts[own];
            if sets::is_high_throughput(passes) {
                sets::assign(block, segments, passes, layer, |slope| {
                    choice.has(slope, number)
                });
                given.add(segments, layer);
            } else {
                // Slopes never rise from pass to pass, nor layers fall.
                let first = segments.partition_point(|segment| segment.layer < layer);
                for (segment, pass) in segments[first..].iter_mut().zip(&passes[first..]) {
                    if classic.has(pass.slope, number) {
                        segment.layer = layer;
                        given.add(core::slice::from_ref(segment), layer);
                    } else if segment.layer == NO_LAYER {
                        break;
                    } else {
                        segment.layer = NO_LAYER;
                    }
                }
            }
            number += 1;
        }
    }
    Ok(given)
}

/// End every classic code-block after its last pass that has a layer, and find
/// the lengths that its passes then have. `before` sees each block, at its new
/// length, and the data of its tile before that changes them.
pub(super) fn end_code_blocks(
    execution: &Execution<'_>,
    tiles: &mut [CodedTile<'_>],
    mut before: impl FnMut(&CodedBlock, &[u8]),
) -> Result<()> {
    let mut cuts: Vec<CodeBlockEncodeCut> = Vec::new();
    reserve(&mut cuts, u8::MAX.into())?;
    for tile in tiles {
        for block in tile.blocks.iter_mut() {
            execution.check()?;
            let own = own_passes(block);
            if sets::is_high_throughput(&tile.cuts[own.clone()]) {
                before(block, &tile.data);
                continue;
            }
            let kept = tile.segments[own.clone()].partition_point(|pass| pass.layer != NO_LAYER);
            let own = own.start..own.start + kept;
            block.segments = kept as u8;
            block.passes = kept as u8;
            cuts.clear();
            cuts.extend(
                tile.cuts[own.clone()]
                    .iter()
                    .filter_map(|pass| pass.cut.classic()),
            );
            block.length = cuts.last().map_or(0, |cut| cut.ended_len() as u32);
            before(block, &tile.data);
            let mut length = 0;
            let mut segments = tile.segments[own].iter_mut();
            end_code_block_after_cut(&mut tile.data[block.offset..], &cuts, |pass| {
                if let Some(segment) = segments.next() {
                    // Lengths fall nowhere: a pass needs no fewer bytes than
                    // the one before.
                    segment.length = (pass.byte_len - length) as u32;
                    segment.terminated = pass.terminated;
                    length = pass.byte_len;
                }
            })?;
            debug_assert_eq!(block.length as usize, length);
        }
    }
    Ok(())
}

/// Where the passes of a code-block are among the segments and the cuts.
pub(super) fn own_passes(block: &CodedBlock) -> Range<usize> {
    block.first_segment..block.first_segment + usize::from(block.segments)
}

#[cfg(test)]
pub(super) mod tests;
