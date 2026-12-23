//! Quality layers of a target PSNR. The coding passes are chosen as for a
//! target size, the most worth for their bytes first (`rate.rs`), but as many
//! as bring the error down to the target.
//!
//! The error is that of the coefficients, weighted as `distortion.rs` has it,
//! and not of a decoded image. `docs/general-encode.md` says what it leaves
//! out and how near it comes.

use alloc::vec::Vec;
use core::mem::size_of;

use super::rate::{Choice, NO_LAYER, Weights, end_code_blocks, own_passes};
use super::{
    CodedTile, Encoder, GeneralEncodeError, Part, Result, band_offset, numbered, reserve, to_usize,
};

/// Every coding pass, whatever the PSNR.
const EVERY_PASS: u32 = u32::MAX;

/// Components whose errors count together: those that the component transform
/// mixes, or one alone.
struct Group {
    samples: f64,
    /// The square of the largest value of the components' precision.
    peak: f64,
    /// The error that quantisation leaves in all samples together, in squared
    /// units of the samples.
    quantiser_error: f64,
    /// The same of the passes left out.
    pass_error: f64,
    rounding: Rounding,
}

/// The mean squared error that a decoder adds when it rounds to whole samples,
/// and in the reversible transforms to whole coefficients too.
///
/// It adds `most` to a large error, and to a small one less, because values
/// that are near whole numbers round back to them: half as much where the
/// error is `half`. `docs/general-encode.md` has the measurements behind the
/// numbers.
struct Rounding {
    most: f64,
    half: f64,
}

impl Rounding {
    fn new(reversible: bool, levels: u8, component_transform: bool) -> Self {
        if !reversible {
            // The variance of a value between two whole numbers.
            return Self {
                most: 1.0 / 12.0,
                half: 0.04,
            };
        }
        let mut most = if component_transform { 0.17 } else { 0.0 };
        // Each level adds as much, and spreads what those below it added over
        // more samples.
        let mut level = 0.4;
        for _ in 0..levels {
            most += level;
            level *= 0.5625;
        }
        Self { most, half: 0.25 }
    }

    /// What is added to a mean squared error of `error`.
    fn of(&self, error: f64) -> f64 {
        self.most * error / (error + self.half)
    }
}

/// The mean squared error, in fractions of the squared peak, of a PSNR in
/// thousandths of a decibel. Products alone make it, so that every machine has
/// the same.
fn mean_error(millidecibels: u32) -> f64 {
    // 10 to the power of -1/10000, for a thousandth, and then for 2, 4 and so
    // on.
    let mut power = 0.999_769_767_998_156_6_f64;
    let mut error = 1.0;
    let mut left = millidecibels;
    while left > 0 {
        if left & 1 != 0 {
            error *= power;
        }
        power *= power;
        left >>= 1;
    }
    error
}

/// The highest target that a mean error meets, below that of every pass.
fn millidecibels(error: f64) -> u32 {
    let (mut met, mut missed) = (0, EVERY_PASS);
    while met + 1 < missed {
        let middle = met.midpoint(missed);
        if error <= mean_error(middle) {
            met = middle;
        } else {
            missed = middle;
        }
    }
    met
}

/// Working bytes that the search holds for the whole image, less those that
/// grow with the coded data: what each layer takes, the groups of components
/// and the table of the tiles.
pub(super) fn search_bytes(components: usize, layers: u16, tiles: u64) -> Result<usize> {
    let bytes = |items: usize, size: usize| items.checked_mul(size);
    bytes(layers.into(), size_of::<Choice>())
        .zip(bytes(components, size_of::<Group>()))
        .zip(bytes(to_usize(tiles)?, size_of::<CodedTile<'_>>()))
        .and_then(|((layers, groups), tiles)| layers.checked_add(groups)?.checked_add(tiles))
        .ok_or(GeneralEncodeError::SizeOverflow)
}

/// The error that quantisation leaves in the samples of a tile-component, in
/// their squared units, when every coding pass is decoded.
///
/// An index stands for the middle of its interval (equation E-6, PDF page
/// 130), and zero for zero. `plane` has the coefficients and `indices` what
/// quantisation made of them.
pub(super) fn quantiser_error(
    part: &Part<'_>,
    plane: &[f64],
    indices: &[i32],
    stride: usize,
) -> Result<f64> {
    let weights = Weights::new(part)?;
    let geometry = &part.geometry;
    let mut sum = 0.0;
    for resolution in 0..=geometry.levels {
        for band in geometry.bands(resolution) {
            let step = part.step_size(resolution, band.orientation)?;
            let start = band_offset(&band, band.rect, stride)?;
            let width = to_usize(band.rect.width())?;
            let mut squares = 0.0;
            for row in 0..to_usize(band.rect.height())? {
                let start = start + row * stride;
                let row = plane[start..start + width].iter();
                for (value, index) in row.zip(&indices[start..start + width]) {
                    let place = match index.unsigned_abs() {
                        0 => 0.0,
                        index => f64::from(index) + 0.5,
                    };
                    // `f64::abs` is not in `core`.
                    let magnitude = if *value < 0.0 { -*value } else { *value } / step;
                    squares += (magnitude - place) * (magnitude - place);
                }
            }
            // The weight is that of a quarter.
            sum += 4.0 * squares * weights.band(resolution, band.orientation).in_samples();
        }
    }
    Ok(sum)
}

/// Assign the coding passes of all tiles to layers that each reach their
/// target, and end the code-blocks after the last.
///
/// What a pass is worth does not depend on the layers or on where its
/// code-block ends, so each layer's choice stands by itself, and holds that of
/// the layer before.
pub(super) fn choose_layers<'e>(
    encoder: Encoder<'e>,
    targets: &[u32],
    tiles: &mut [CodedTile<'e>],
) -> Result<()> {
    let mut search = Search::new(encoder, tiles)?;
    let mut choices = Vec::new();
    reserve(&mut choices, targets.len())?;
    let mut last = (Choice::NONE, search.error(Choice::NONE)?);
    for (&target, layer) in targets.iter().zip(0_u16..) {
        last = match target {
            // It asks for nothing: a coarse quantiser's error may exceed the
            // peak.
            0 => last,
            EVERY_PASS => (Choice::ALL, 0.0),
            _ => search
                .least_choice(last, mean_error(target))?
                .ok_or(())
                .or_else(|()| {
                    Err(GeneralEncodeError::LayerTargetTooHigh {
                        layer,
                        reached: millidecibels(search.error(WORTHY)?),
                        target,
                    })
                })?,
        };
        choices.push(last.0);
    }
    let mut number = 0;
    for tile in &mut *tiles {
        for block in tile.blocks.iter() {
            encoder.execution.check()?;
            let own = own_passes(block);
            for (segment, pass) in tile.segments[own.clone()].iter_mut().zip(&tile.cuts[own]) {
                let layer = choices.partition_point(|choice| !choice.has(pass.slope, number));
                segment.layer = if layer < choices.len() {
                    layer as u16
                } else {
                    NO_LAYER
                };
            }
            number += 1;
        }
    }
    end_code_blocks(encoder.execution, tiles, |_, _| {})
}

/// Every pass that takes error away.
const WORTHY: Choice = Choice {
    slope: 0,
    blocks: 0,
};

struct Search<'s, 'e> {
    encoder: Encoder<'e>,
    tiles: &'s [CodedTile<'e>],
    blocks: u64,
    groups: Vec<Group>,
    samples: f64,
}

impl<'s, 'e> Search<'s, 'e> {
    fn new(encoder: Encoder<'e>, tiles: &'s [CodedTile<'e>]) -> Result<Self> {
        let mut groups: Vec<Group> = Vec::new();
        reserve(&mut groups, encoder.image.components.len())?;
        let mut samples = 0.0;
        for (index, component) in numbered(encoder.image) {
            let rect = encoder.grid.image.sampled(component.separation());
            let own = (rect.width() * rect.height()) as f64;
            samples += own;
            if (1..3).contains(&index) && encoder.options.component_transform {
                groups[0].samples += own;
                continue;
            }
            let peak = ((1_u64 << component.bits_per_sample) - 1) as f64;
            groups.push(Group {
                samples: own,
                peak: peak * peak,
                quantiser_error: 0.0,
                pass_error: 0.0,
                rounding: Rounding::new(
                    component.quantization.is_reversible(),
                    component.coding(encoder.options).decomposition_levels,
                    index == 0 && encoder.options.component_transform,
                ),
            });
        }
        let mut search = Self {
            encoder,
            tiles,
            blocks: tiles.iter().map(|tile| tile.blocks.len() as u64).sum(),
            groups,
            samples,
        };
        for tile in tiles {
            for (index, component) in tile.components.iter().enumerate() {
                let group = search.group(index);
                search.groups[group].quantiser_error += component.quantiser_error;
            }
        }
        Ok(search)
    }

    /// The group of a component.
    fn group(&self, component: usize) -> usize {
        match self.encoder.options.component_transform {
            true => component.saturating_sub(2),
            false => component,
        }
    }

    /// The mean squared error of all samples, in fractions of their squared
    /// peaks, with the passes of `choice`.
    fn error(&mut self, choice: Choice) -> Result<f64> {
        for group in &mut self.groups {
            group.pass_error = 0.0;
        }
        let mut number = 0;
        for tile in self.tiles {
            let mut blocks = tile.blocks.iter().enumerate();
            let mut start = 0;
            for (index, component) in tile.components.iter().enumerate() {
                let mut sum = 0.0;
                for (place, block) in blocks.by_ref().take(component.end - start) {
                    self.encoder.execution.check()?;
                    let passes = &tile.cuts[own_passes(block)];
                    let held = passes.partition_point(|pass| choice.has(pass.slope, number));
                    // One for each pass before, and one for none of each block.
                    sum += tile.errors[block.first_segment + place + held];
                    number += 1;
                }
                start = component.end;
                let group = self.group(index);
                self.groups[group].pass_error += sum;
            }
        }
        Ok(self.groups.iter().map(Group::error).sum::<f64>() / self.samples)
    }

    /// The choice of fewest passes, from `least` on, whose error is at most
    /// `most`, with its error, if there is one. Errors fall with falling
    /// slopes, because all passes under one edge of a code-block's convex hull
    /// have the same.
    fn least_choice(&mut self, least: (Choice, f64), most: f64) -> Result<Option<(Choice, f64)>> {
        if least.1 <= most {
            return Ok(Some(least));
        }
        let all_blocks = self.blocks;
        let mut meets = |choice| {
            let error = self.error(choice)?;
            Ok::<_, GeneralEncodeError>((error <= most).then_some((choice, error)))
        };
        let Some(mut best) = meets(WORTHY)? else {
            return Ok(None);
        };
        // The passes above `best` meet it, those above `above` do not.
        let mut above = least.0.slope;
        while best.0.slope + 1 < above {
            let slope = best.0.slope.midpoint(above);
            match meets(Choice { slope, blocks: 0 })? {
                Some(found) => best = found,
                None => above = slope,
            }
        }
        // Of the passes of just the slope above, the first will do.
        let slope = best.0.slope + 1;
        let mut short = if slope == least.0.slope {
            least.0.blocks
        } else {
            0
        };
        let mut enough = all_blocks;
        while short + 1 < enough {
            let blocks = short.midpoint(enough);
            match meets(Choice { slope, blocks })? {
                Some(found) => {
                    best = found;
                    enough = blocks;
                }
                None => short = blocks,
            }
        }
        Ok(Some(best))
    }
}

impl Group {
    /// The squared error of the samples, in fractions of the squared peak.
    fn error(&self) -> f64 {
        let error = (self.quantiser_error + self.pass_error) / self.samples;
        (error + self.rounding.of(error)) * self.samples / self.peak
    }
}

#[cfg(test)]
mod tests;
