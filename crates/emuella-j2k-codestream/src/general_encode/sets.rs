//! The HT sets of a code-block that quality layers with targets choose from
//! (Part 15 B.1 to B.3, PDF pages 40 and 41).
//!
//! An HT set codes a block anew: its cleanup pass holds every bit-plane down
//! to one, and its two refinement passes most of the next. So a finer set takes
//! the place of a coarser one where a classic coding pass adds to those before
//! it, and a layer pays for all of a set even if an earlier one has another.
//!
//! Every set of a block is coded, from that of its first bit-plane on, and
//! kept as three passes of which any may be the last of a layer. What a pass is
//! worth then depends on where the layer before ended.

use alloc::vec::Vec;

use super::packet::{CodedBlock, Segment};
use super::rate::{Cut, NO_LAYER, RatedPass, Slopes, Weight, find_slopes, own_passes};
use super::trellis::Block;
use super::{
    CodedTile, Detail, Execution, GeneralEncodeError, HtRefinementEncodeRequest, Result,
    encode_ht_cleanup_block, encode_ht_refinement_segment, reserve,
};
use crate::tier1::coefficient_squared_error_with_region;

/// Coding passes of an HT set.
const SET: usize = 3;

/// One coding pass of an HT set that a layer may end with.
#[derive(Clone, Copy)]
pub(super) struct SetPass {
    /// The bytes that it adds to those of its set before it.
    length: u32,
    /// The weighted error left if it is the last, and that with no pass. Both
    /// are the region's alone for a pass that refines a region of interest,
    /// and otherwise those of the background, all that is then left.
    error: f32,
    unsent: f32,
    /// Bit-planes above the last one of the set's cleanup pass.
    zero_planes: u8,
    /// Whether it refines a region of interest, in an image that has one.
    of_region: Option<bool>,
}

/// The coefficients of a code-block and how to code them.
#[derive(Clone, Copy)]
pub(super) struct Coefficients<'a> {
    pub(super) values: &'a [i32],
    pub(super) stride: usize,
    pub(super) width: u16,
    pub(super) height: u16,
    /// Magnitude bit-planes of the sub-band.
    pub(super) bitplanes: u8,
    /// Whether to code refinement passes.
    pub(super) refined: bool,
    pub(super) vertically_causal: bool,
    /// What quantised the values, if it was a trellis.
    pub(super) trellis: Option<&'a Block>,
}

impl Coefficients<'_> {
    /// Where each coefficient is among the values, with its magnitude.
    fn magnitudes(&self) -> impl Iterator<Item = (usize, u32)> {
        let rows = self.values.chunks(self.stride).take(self.height.into());
        rows.enumerate().flat_map(|(y, row)| {
            (y * self.stride..)
                .zip(&row[..self.width.into()])
                .map(|(place, value)| (place, value.unsigned_abs()))
        })
    }

    /// Put the coefficients without their last `planes` bit-planes in
    /// `shifted`.
    fn shift(&self, planes: u32, shifted: &mut Vec<i32>) -> Result<()> {
        shifted.clear();
        reserve(shifted, usize::from(self.width) * usize::from(self.height))?;
        let rows = self.values.chunks(self.stride).take(self.height.into());
        for row in rows {
            // Division rounds towards zero, and so keeps signs apart.
            shifted.extend(
                row[..self.width.into()]
                    .iter()
                    .map(|value| value / (1 << planes)),
            );
        }
        Ok(())
    }
}

/// Code every HT set of a block and append it to `coded`, whose `blocks` have
/// room for it.
pub(super) fn code(
    block: &Coefficients<'_>,
    weight: Weight,
    shifted: &mut Vec<i32>,
    workspace: &mut Slopes<f64>,
    coded: &mut CodedTile<'_>,
) -> Result<()> {
    let reversible = weight.is_reversible();
    let region_shift = weight.region_shift.unwrap_or(0);
    // Each has a copy of the loops for its own measure.
    match block.trellis {
        Some(trellis) => {
            let error = |(place, magnitude): (usize, u32), plane| {
                trellis.squared_error(place, (magnitude >> plane != 0).then_some(plane))
            };
            // The last cleanup pass settles the ways through the trellis.
            let complete = Some(trellis.complete_error());
            code_by(block, weight, error, complete, shifted, workspace, coded)
        }
        None => {
            let error = |(_, magnitude): (usize, u32), plane| {
                coefficient_squared_error_with_region(magnitude, plane, reversible, region_shift)
            };
            code_by(block, weight, error, None, shifted, workspace, coded)
        }
    }
}

/// Do so with `error`, the squared error of a coefficient at a place among the
/// values, of a magnitude, known down to a bit-plane. `complete` is that of all
/// of them after the last cleanup pass, unless it is their sum.
fn code_by(
    block: &Coefficients<'_>,
    weight: Weight,
    error: impl Fn((usize, u32), u32) -> u128,
    complete: Option<u128>,
    shifted: &mut Vec<i32>,
    workspace: &mut Slopes<f64>,
    coded: &mut CodedTile<'_>,
) -> Result<()> {
    let region_shift = weight.region_shift.unwrap_or(0);
    let (mut maximum, mut unsent, mut background) = (0, 0, 0);
    for value in block.magnitudes() {
        maximum = maximum.max(value.1);
        // No bit-plane is above the 31st.
        let error = error(value, 31);
        unsent += error;
        if value.1 >> region_shift == 0 || region_shift == 0 {
            background += error;
        }
    }
    let planes = u32::BITS - maximum.leading_zeros();
    let count = SET * planes as usize;
    let offset = coded.data.len();
    let first_segment = coded.segments.len();
    coded.segments.room(count)?;
    coded.cuts.room(count)?;
    if coded.detail == Detail::CutsAndErrors {
        coded.errors.room(count + 1)?;
        coded.errors.push(unsent as f64 * weight.in_samples());
    }
    // Which planes there are is known of the block, which `quantization` held.
    let top = block.bitplanes - planes as u8;
    for (plane, zero_planes) in (0..planes).rev().zip(top..) {
        block.shift(plane, shifted)?;
        let cleanup = encode_ht_cleanup_block(
            shifted,
            block.width,
            block.height,
            block.width.into(),
            (block.bitplanes - plane as u8).max(2),
        )?
        .ok_or(GeneralEncodeError::Internal {
            message: "an HT set above a code-block's last bit-plane is empty",
        })?;
        coded.data.append(&cleanup.segment)?;
        let whole = match complete {
            Some(complete) if plane == 0 => complete,
            _ => block.magnitudes().map(|value| error(value, plane)).sum(),
        };
        let mut errors = [whole; SET];
        let mut lengths = [cleanup.segment.len(), 0, 0];
        if block.refined && plane > 0 {
            let next = plane - 1;
            block.shift(next, shifted)?;
            let refinement = encode_ht_refinement_segment(&HtRefinementEncodeRequest {
                coefficients: shifted,
                width: block.width,
                height: block.height,
                stride: block.width.into(),
                magnitude_refinement: true,
                vertically_causal: block.vertically_causal,
            })?;
            coded.data.append(&refinement.segment)?;
            lengths[1] = refinement.sigprop_len;
            lengths[2] = refinement.segment.len() - refinement.sigprop_len;
            // What the coefficients that the significance propagation pass does
            // not reach keep of their error. The error may rise instead, where a trellis gave a small
            // coefficient a large index, so a fall may be negative. 128 bits
            // hold the sum of 4096 of them, each the difference of two numbers
            // of 64 bits.
            let fall = |value| error(value, plane) as i128 - error(value, next) as i128;
            let unreached: i128 = refinement
                .unreached
                .iter()
                .map(|&place| {
                    let (x, y) = (place % block.width, place / block.width);
                    let place = usize::from(y) * block.stride + usize::from(x);
                    fall((place, block.values[place].unsigned_abs()))
                })
                .sum();
            let taken: i128 = block
                .magnitudes()
                .filter(|value| value.1 >> next == 1)
                .map(fall)
                .sum();
            let known: u128 = block.magnitudes().map(|value| error(value, next)).sum();
            // Every coefficient's error is in one or the other.
            errors[1] = errors[0].wrapping_add_signed(unreached - taken);
            errors[2] = known.wrapping_add_signed(unreached);
        }
        for (number, (length, error)) in lengths.into_iter().zip(errors).enumerate() {
            coded.segments.push(Segment {
                length: 0,
                passes: 1,
                // The refinement passes share a segment.
                terminated: number != 1,
                layer: NO_LAYER,
            });
            // The background has the last bit-planes, and the region none of
            // its error left once they begin.
            let of_region = weight.region_shift.map(|shift| {
                let last = plane.saturating_sub(u32::from(number > 0));
                shift > 0 && last >= shift.into()
            });
            let own = match of_region {
                Some(true) => [error, unsent].map(|error| error - background),
                _ => [error, background],
            };
            let [own_error, own_unsent] = own.map(|error| weight.of(error) as f32);
            let pass = SetPass {
                length: u32::try_from(length).map_err(|_| GeneralEncodeError::SizeOverflow)?,
                error: own_error,
                unsent: own_unsent,
                zero_planes,
                of_region,
            };
            coded.cuts.push(RatedPass::new(
                Cut::HighThroughput(pass),
                #[cfg(test)]
                [unsent, error].map(|error| weight.of(error)),
            ));
            if coded.detail == Detail::CutsAndErrors {
                coded.errors.push(error as f64 * weight.in_samples());
            }
        }
    }
    let own = first_segment..coded.segments.len();
    rate(
        &coded.segments[own.clone()],
        &mut coded.cuts[own],
        workspace,
    );
    coded.blocks.push(CodedBlock {
        offset,
        length: u32::try_from(coded.data.len() - offset)
            .map_err(|_| GeneralEncodeError::SizeOverflow)?,
        first_segment,
        // At most 30 bit-planes have three passes each.
        segments: count as u8,
        passes: count as u8,
        zero_planes: if planes == 0 { 0 } else { top },
        told_apart: false,
    });
    Ok(())
}

/// The passes of an HT block, which has nothing but these.
fn set_pass(pass: &RatedPass) -> SetPass {
    match pass.cut {
        Cut::HighThroughput(pass) => pass,
        // `is_high_throughput` has told.
        Cut::Classic(_) => SetPass {
            length: 0,
            error: 0.0,
            unsent: 0.0,
            zero_planes: 0,
            of_region: None,
        },
    }
}

/// Whether these passes are those of an HT block.
pub(super) fn is_high_throughput(passes: &[RatedPass]) -> bool {
    matches!(
        passes.first(),
        Some(RatedPass {
            cut: Cut::HighThroughput(_),
            ..
        })
    )
}

/// Find what each pass is worth that no layer has, after those that one has.
///
/// The first pass of the hull that a layer takes brings the whole set up to it,
/// and those of the set that the layer before ended in only what they add.
pub(super) fn rate(segments: &[Segment], passes: &mut [RatedPass], workspace: &mut Slopes<f64>) {
    let held = segments.partition_point(|segment| segment.layer != NO_LAYER);
    let (before, passes) = passes.split_at_mut(held);
    let Some(first) = passes.first().map(set_pass) else {
        return;
    };
    let refines_region = |pass: &RatedPass| set_pass(pass).of_region == Some(true);
    let of_region = passes
        .iter()
        .take_while(|pass| refines_region(pass))
        .count();
    // All of the error, which includes the background's under every pass of the
    // region.
    let background = passes
        .get(of_region)
        .map_or(0.0, |pass| set_pass(pass).unsent);
    let whole = |pass: SetPass, error: f32| match pass.of_region {
        Some(true) => f64::from(error) + f64::from(background),
        _ => f64::from(error),
    };
    let error = match before.last().map(set_pass) {
        Some(last) => whole(last, last.error),
        None => whole(first, first.unsent),
    };
    let mut length = 0;
    let ends = (held..).zip(&*passes).map(|(number, pass)| {
        let pass = set_pass(pass);
        if number % SET == 0 {
            length = 0;
        }
        length += pass.length as usize;
        (length, whole(pass, pass.error))
    });
    find_slopes(
        [(0, error)].into_iter().chain(ends),
        |before, after| before - after,
        true,
        1.0,
        first.of_region.map(|_| of_region),
        workspace,
    );
    for (pass, slope) in passes.iter_mut().zip(&workspace.slopes) {
        pass.slope = *slope;
    }
}

/// [`rate`] every HT block.
pub(super) fn rate_all(tiles: &mut [CodedTile<'_>], workspace: &mut Slopes<f64>) {
    for tile in tiles {
        for block in tile.blocks.iter() {
            let own = own_passes(block);
            if is_high_throughput(&tile.cuts[own.clone()]) {
                rate(&tile.segments[own.clone()], &mut tile.cuts[own], workspace);
            }
        }
    }
}

/// Give `layer` the passes of an HT block that it `has` by their slopes, in
/// place of what it and those after it had.
///
/// The passes stand for those of the codestream one by one. Those that the
/// layer goes past take no bytes: they end the set of the layer before, and are
/// sets that skip a bit-plane each (Part 15 B.3, NOTE 2). Before the first set
/// they are not in the codestream if the first layer has it. In a later layer
/// they are placeholder passes, because the packets before have told of the
/// least number of zero bit-planes in the precinct, which would depend on them.
pub(super) fn assign(
    block: &mut CodedBlock,
    segments: &mut [Segment],
    passes: &[RatedPass],
    layer: u16,
    has: impl Fn(u16) -> bool,
) {
    let start = segments.partition_point(|segment| segment.layer < layer);
    for segment in &mut segments[start..] {
        segment.layer = NO_LAYER;
        segment.length = 0;
        segment.passes = 1;
    }
    if start == 0 {
        block.zero_planes = set_pass(&passes[0]).zero_planes;
    }
    // Passes after the last vertex of the hull have no worth.
    let end = start + passes[start..].partition_point(|pass| pass.slope > 0 && has(pass.slope));
    if end == start {
        return;
    }
    let set = (end - 1) / SET * SET;
    if start == 0 {
        for segment in &mut segments[..set] {
            segment.passes = 0;
        }
        if layer == 0 {
            block.zero_planes = set_pass(&passes[set]).zero_planes;
        } else {
            // B.10.6 counts them, and they share the cleanup pass's codeword
            // segment (Part 15 B.2 and B.3). At most 30 sets.
            segments[set].passes = 1 + set as u8;
        }
    }
    for (number, segment) in segments[..end].iter_mut().enumerate().skip(start) {
        segment.layer = layer;
        if number >= set {
            segment.length = set_pass(&passes[number]).length;
        }
    }
}

/// Close up the bytes of every HT block that some layer has, once the layers
/// are chosen.
pub(super) fn close_up(execution: &Execution<'_>, tiles: &mut [CodedTile<'_>]) -> Result<()> {
    for tile in tiles {
        for block in tile.blocks.iter_mut() {
            let own = own_passes(block);
            let passes = &tile.cuts[own.clone()];
            if !is_high_throughput(passes) {
                continue;
            }
            execution.check()?;
            let (mut from, mut to) = (block.offset, block.offset);
            for (segment, pass) in tile.segments[own].iter().zip(passes) {
                let length = segment.length as usize;
                tile.data.copy_within(from..from + length, to);
                from += set_pass(pass).length as usize;
                to += length;
            }
            block.length = (to - block.offset) as u32;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
