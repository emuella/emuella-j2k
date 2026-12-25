//! The inverse non-linear point transformations (ISO/IEC 15444-2:2021
//! Annex K), resolved from parsed signalling and evaluated for one sample.
//!
//! [`PointTransforms::resolve`] checks the NLT segments in force for every
//! tile against the components that they transform, and
//! [`PointTransforms::curve`] finds the one that a component of a tile takes,
//! after any component transform (Figure K.1). Nothing is expanded for each
//! tile or component, so the storage follows the marker segments.
//!
//! The readings chosen where Annex K misprints an equation or is silent are
//! recorded in `docs/part2-point-transforms.md`.

use crate::{HeaderItems, HeaderMap, filled};

use super::segments::{NLT, Part2ComponentDepth, Part2NonLinearity, Part2SegmentContent};
use super::{Part2Header, Part2Signalling};
use crate::general_part1::round_ties_even_f64_to_i64;
use crate::{
    CodestreamError, ComponentParameters, Result, SizMarker, UnsupportedConstruct, invalid,
    unsupported,
};

pub(super) mod power;

use power::power;

/// Dmin and Dmax are fractions of this, and gamma parameters have a fraction
/// of [`FRACTION`] (Tables A.45 and A.46).
const INTERVAL: u64 = u32::MAX as u64;
const FRACTION: u64 = u16::MAX as u64;

/// The largest depth that the general path returns.
const MAX_OUTPUT_BITS: u8 = 32;

/// The point transforms of a codestream's tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PointTransforms {
    /// SIZ with the reconstructed image components: those of CBD where the
    /// codestream uses a component transform, otherwise its own.
    reconstructed: SizMarker,
    /// The same components with the depths that the transforms give them
    /// (K.1.3).
    image_siz: SizMarker,
    main: Definitions,
    tiles: HeaderMap<u16, Definitions>,
}

/// One NLT marker segment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Definition {
    offset: usize,
    depth: Part2ComponentDepth,
    transform: Part2NonLinearity,
}

/// The NLT marker segments of one header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Definitions {
    all: Option<Definition>,
    components: HeaderMap<u16, Definition>,
}

impl Definitions {
    fn new(header: &Part2Header) -> Result<Self> {
        let mut definitions = Self::default();
        for segment in &header.segments {
            let Part2SegmentContent::NonLinearity {
                component,
                depth,
                transform,
            } = &segment.content
            else {
                continue;
            };
            let definition = Definition {
                offset: segment.offset,
                depth: *depth,
                transform: match transform {
                    Part2NonLinearity::LookUpTable {
                        minimum,
                        maximum,
                        precision,
                        values,
                    } => Part2NonLinearity::LookUpTable {
                        minimum: *minimum,
                        maximum: *maximum,
                        precision: *precision,
                        values: values.iter().copied().collect_header()?,
                    },
                    other => other.clone(),
                },
            };
            match component {
                Some(index) => {
                    definitions.components.set(*index, definition)?;
                }
                None => definitions.all = Some(definition),
            }
        }
        Ok(definitions)
    }

    fn get(&self, component: u16) -> Option<&Definition> {
        self.components.get(&component).or(self.all.as_ref())
    }

    fn is_empty(&self) -> bool {
        self.all.is_none() && self.components.is_empty()
    }

    /// Whether any segment transforms a component.
    fn transforms(&self) -> bool {
        self.all
            .iter()
            .chain(self.components.values())
            .any(|definition| definition.transform != Part2NonLinearity::None)
    }
}

fn depth(component: &ComponentParameters) -> Part2ComponentDepth {
    Part2ComponentDepth {
        bits_per_sample: component.bits_per_sample,
        signed: component.signed,
    }
}

impl PointTransforms {
    /// The transforms of `signalling` for the image components of
    /// `reconstructed` in the `tiles` tiles of the codestream, or `None` when
    /// no segment transforms a component.
    pub(crate) fn resolve(
        signalling: &Part2Signalling,
        reconstructed: &SizMarker,
        tiles: usize,
    ) -> Result<Option<Self>> {
        let main = Definitions::new(&signalling.main)?;
        let mut own = HeaderMap::default();
        for header in &signalling.tile_parts {
            if let Some(tile) = header.tile_index
                && header.tile_part_index == 0
            {
                let definitions = Definitions::new(header)?;
                if !definitions.is_empty() {
                    own.set(tile, definitions)?;
                }
            }
        }
        if !main.transforms() && !own.values().any(Definitions::transforms) {
            return Ok(None);
        }
        let mut image_siz = reconstructed.try_copy()?;
        for (component, depth) in image_siz
            .components
            .iter_mut()
            .zip(signalling.decoded_depths())
        {
            component.bits_per_sample = depth.bits_per_sample;
            component.signed = depth.signed;
        }
        // The tiles that replace the main header's segment for a component.
        let mut replaced = filled(reconstructed.components.len(), 0_usize)?;
        for definitions in own.values() {
            let mut check = |index: u16| -> Result<()> {
                let at = usize::from(index);
                let (Some(definition), Some(input), Some(image), Some(replaced)) = (
                    definitions.get(index),
                    reconstructed.components.get(at),
                    image_siz.components.get(at),
                    replaced.get_mut(at),
                ) else {
                    return Err(CodestreamError::SizeOverflow);
                };
                *replaced += 1;
                definition.check(depth(input), depth(image))
            };
            if definitions.all.is_some() {
                (0..reconstructed.component_count()).try_for_each(&mut check)?;
            } else {
                definitions
                    .components
                    .entries()
                    .map(|(&component, _)| component)
                    .try_for_each(&mut check)?;
            }
        }
        for (((index, input), image), replaced) in (0..)
            .zip(&reconstructed.components)
            .zip(&image_siz.components)
            .zip(replaced)
        {
            if let Some(definition) = main.get(index)
                && replaced < tiles
            {
                definition.check(depth(input), depth(image))?;
            }
        }
        Ok(Some(Self {
            reconstructed: reconstructed.try_copy()?,
            image_siz,
            main,
            tiles: own,
        }))
    }

    /// SIZ with the components that a decode returns.
    pub(crate) fn image_siz(&self) -> &SizMarker {
        &self.image_siz
    }

    /// The transform of image component `component` in tile `tile_index`, or
    /// `None` where it has none. A segment of the tile precedes those of the
    /// main header, and in each header one for the component precedes one for
    /// all components (A.3.10).
    pub(crate) fn curve(&self, tile_index: u16, component: u16) -> Option<Curve<'_>> {
        let definition = self
            .tiles
            .get(&tile_index)
            .and_then(|definitions| definitions.get(component))
            .or_else(|| self.main.get(component))?;
        if definition.transform == Part2NonLinearity::None {
            return None;
        }
        Some(Curve {
            input: depth(self.reconstructed.components.get(usize::from(component))?),
            output: definition.depth,
            function: PointFunction::from(&definition.transform),
        })
    }
}

impl Definition {
    /// Check the segment for a component of depth `input` that the main header
    /// leaves with depth `image`.
    fn check(&self, input: Part2ComponentDepth, image: Part2ComponentDepth) -> Result<()> {
        let refused = |construct, message| {
            Err(unsupported(
                Some(self.offset),
                Some(NLT),
                construct,
                message,
            ))
        };
        let malformed = |message| Err(invalid(Some(self.offset), Some(NLT), message));
        let output = match self.transform {
            Part2NonLinearity::None => input,
            _ => self.depth,
        };
        match &self.transform {
            Part2NonLinearity::None => {}
            Part2NonLinearity::Gamma(_) if input.signed || output.signed => {
                return refused(UnsupportedConstruct::Part2Capabilities, SIGNED_GAMMA);
            }
            Part2NonLinearity::Gamma(_) => {}
            Part2NonLinearity::LookUpTable {
                minimum,
                maximum,
                values,
                ..
            } => {
                if maximum <= minimum {
                    return malformed("the NLT table must end above the input where it starts");
                }
                if values.len() as u64 > 1_u64 << input.bits_per_sample {
                    return malformed(
                        "an NLT table must not hold more values than its component can take",
                    );
                }
            }
            Part2NonLinearity::SignMagnitude if input != output => {
                return malformed(
                    "an NLT conversion to sign-magnitude must keep the depth and sign of its component",
                );
            }
            Part2NonLinearity::SignMagnitude => {}
        }
        if output.bits_per_sample > MAX_OUTPUT_BITS {
            return refused(
                UnsupportedConstruct::SamplePrecision,
                "decoded image components above 32 bits are not implemented",
            );
        }
        if output != image {
            return refused(
                UnsupportedConstruct::SamplePrecision,
                "a tile that gives an image component another depth than the main header is not implemented",
            );
        }
        Ok(())
    }
}

const SIGNED_GAMMA: &str = "a gamma point transformation of signed components has no settled scale (ISO/IEC 15444-2 Equation K-3)";

/// An inverse point transform, with its table borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointFunction<'a> {
    None,
    /// E, S, T, A and B of Table A.45 as the segment holds them.
    Gamma([u32; 5]),
    LookUpTable {
        minimum: u32,
        maximum: u32,
        precision: u8,
        values: &'a [u32],
    },
    SignMagnitude,
}

impl<'a> From<&'a Part2NonLinearity> for PointFunction<'a> {
    fn from(transform: &'a Part2NonLinearity) -> Self {
        match transform {
            Part2NonLinearity::None => Self::None,
            Part2NonLinearity::Gamma(parameters) => Self::Gamma(*parameters),
            Part2NonLinearity::LookUpTable {
                minimum,
                maximum,
                precision,
                values,
            } => Self::LookUpTable {
                minimum: *minimum,
                maximum: *maximum,
                precision: *precision,
                values,
            },
            Part2NonLinearity::SignMagnitude => Self::SignMagnitude,
        }
    }
}

/// The point transform of one component of a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Curve<'a> {
    /// The depth of the reconstructed component.
    pub(crate) input: Part2ComponentDepth,
    /// The depth of the decoded component.
    pub(crate) output: Part2ComponentDepth,
    pub(crate) function: PointFunction<'a>,
}

impl Curve<'_> {
    /// The decoded sample for the reconstructed sample `sample`, which must
    /// lie within the depth of the component.
    pub(crate) fn at(&self, sample: i64) -> i64 {
        match self.function {
            PointFunction::None => sample,
            PointFunction::Gamma(parameters) => self.gamma(parameters, sample),
            PointFunction::LookUpTable {
                minimum,
                maximum,
                precision,
                values,
            } => self.look_up(
                u64::from(minimum),
                u64::from(maximum),
                largest(precision),
                values,
                sample,
            ),
            PointFunction::SignMagnitude if sample < 0 => -self.input.half() - sample - 1,
            PointFunction::SignMagnitude => sample,
        }
    }

    /// Whether a gamma or table never falls as its input rises, so that an
    /// encoder can search it. Each piece of a gamma rises by itself, so only
    /// the step from the linear piece to the other can fall.
    pub(crate) fn is_rising(&self) -> bool {
        match self.function {
            PointFunction::None => true,
            PointFunction::Gamma([_, _, threshold, ..]) => {
                let input = largest(self.input.bits_per_sample);
                let last_linear = numerator(threshold) * input / FRACTION;
                last_linear >= input
                    || self.at(last_linear as i64) <= self.at(last_linear as i64 + 1)
            }
            PointFunction::LookUpTable { values, .. } => values.is_sorted(),
            PointFunction::SignMagnitude => !self.input.signed,
        }
    }

    /// Equations K-3 to K-5 for an unsigned sample.
    fn gamma(&self, parameters: [u32; 5], sample: i64) -> i64 {
        let [exponent, slope, threshold, a, b] = parameters.map(numerator);
        let input = largest(self.input.bits_per_sample);
        let output = largest(self.output.bits_per_sample);
        let sample = u64::try_from(sample).unwrap_or(0).min(input);
        // Both sides of each comparison and ratio carry the same factors of
        // the full input scale and of the fraction of the parameters.
        let scaled = sample * FRACTION;
        let value = if scaled <= threshold * input {
            rounded_ratio(wide(scaled, output), wide(slope, input), 0)
        } else if exponent == FRACTION {
            rounded_ratio(wide(scaled + b * input, output), wide(a, input), 0)
        } else {
            let base = (scaled + b * input) as f64 / (a * input) as f64;
            let normalised = power(base, FRACTION as f64 / exponent as f64);
            let value = (normalised * output as f64).min(output as f64);
            round_ties_even_f64_to_i64(value).unwrap_or(output as i64)
        };
        value.min(output as i64)
    }

    /// Equations K-6 to K-9.
    fn look_up(
        &self,
        minimum: u64,
        maximum: u64,
        table_scale: u64,
        values: &[u32],
        sample: i64,
    ) -> i64 {
        let input = largest(self.input.bits_per_sample);
        let output = largest(self.output.bits_per_sample);
        let shift = |depth: Part2ComponentDepth| if depth.signed { depth.half() } else { 0 };
        let sample = u64::try_from(sample + shift(self.input))
            .unwrap_or(0)
            .min(input);
        // Positions are multiples of 1 / (INTERVAL * input).
        let position = (sample * INTERVAL).clamp(minimum * input, maximum * input);
        let intervals = values.len() as u64 - 1;
        let step = (maximum - minimum) * input;
        let along = wide(position - minimum * input, intervals);
        let index = (along / u128::from(step)) as usize;
        let after = along % u128::from(step);
        let value = |index: usize| values.get(index).copied().map_or(0, u128::from);
        // `after` is zero at the last value, the only one without another
        // after it.
        let sum = value(index) * (u128::from(step) - after) + value(index + 1) * after;
        rounded_ratio(
            sum * u128::from(output),
            wide(step, table_scale),
            shift(self.output),
        )
    }
}

impl Part2ComponentDepth {
    /// Half of the range of a component.
    pub(crate) fn half(self) -> i64 {
        1 << (self.bits_per_sample - 1)
    }
}

/// The largest unsigned value of `bits` bits, from 1 to 32.
fn largest(bits: u8) -> u64 {
    (1 << bits) - 1
}

/// A gamma parameter as a multiple of 1 / [`FRACTION`].
fn numerator(parameter: u32) -> u64 {
    u64::from(parameter >> 16) * FRACTION + u64::from(parameter & 0xffff)
}

fn wide(left: u64, right: u64) -> u128 {
    u128::from(left) * u128::from(right)
}

/// `numerator / denominator - shift` rounded to the nearest integer, ties to
/// even.
fn rounded_ratio(numerator: u128, denominator: u128, shift: i64) -> i64 {
    let below = (numerator / denominator) as i64 - shift;
    let above = numerator % denominator;
    match above.cmp(&(denominator - above)) {
        core::cmp::Ordering::Less => below,
        core::cmp::Ordering::Equal => below + (below & 1),
        core::cmp::Ordering::Greater => below + 1,
    }
}

#[cfg(test)]
pub(super) mod tests;
