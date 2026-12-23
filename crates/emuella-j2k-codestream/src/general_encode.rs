//! The general JPEG 2000 Part 1 encoder.
//!
//! [`encode`] writes a raw codestream from caller-described component planes,
//! by construct rather than by profile. It writes one tile and one quality
//! layer, for any component count, sampling, precision from 1 to
//! [`MAX_PRECISION`] bits and signedness, 0 to 32 decompositions, every
//! code-block size and all five progressions, with or without the component
//! transform. Each component's [`GeneralEncodeQuantization`] chooses between
//! the reversible 5-3 transform, which decodes to the samples given, and the
//! irreversible 9-7 transform with step sizes the caller sets.
//!
//! `docs/general-encode.md` records the design, limits and staging. The
//! bounded encoders elsewhere in this crate keep their own code and output.
//!
//! Clauses and PDF pages cited in this module are those of
//! ISO/IEC 15444-1:2024, retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`.
//!
//! ```
//! use emuella_j2k_codestream::general_encode::{
//!     GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode,
//! };
//!
//! let samples = [0_u8, 64, 128, 255, 1, 2];
//! let component = GeneralEncodeComponent::new(8, false, &samples, 3);
//! let codestream = encode(
//!     &GeneralEncodeImage::new(3, 2, &[component]),
//!     &GeneralEncodeOptions::default(),
//! )?;
//! assert_eq!(codestream[..2], [0xff, 0x4f]);
//! # Ok::<(), emuella_j2k_codestream::general_encode::GeneralEncodeError>(())
//! ```

mod geometry;
mod packet;

use alloc::vec::Vec;
use core::fmt;
use core::ops::RangeInclusive;

use crate::ProgressionOrder;
use crate::tier1::{
    CodeBlockDimensions, CodeBlockEncodeScratch, CodeBlockEncodeSpec, Subband, Tier1Error,
    encode_baseline_code_block_with_strided_scratch,
};
use crate::transform::{
    ComponentSampleRange, Irreversible97Config, Irreversible97Edges, IrreversibleQuantizationStep,
    Reversible53Config, Reversible53Edges, TransformError, forward_irreversible_9_7_f64,
    forward_irreversible_color_transform_f64, forward_reversible_5_3,
    forward_reversible_color_transform,
};
use geometry::{Band, Orientation, Rect, TileComponent};
use packet::{CodedBlock, PrecinctBand, write_packet_header};

/// The most components a codestream may have (Table A.9, PDF page 42).
pub const MAX_COMPONENTS: usize = 16_384;
/// The widest component precision encoded, in bits. The reversible transform
/// of a wider one can need more than [`MAX_MAGNITUDE_BITPLANES`].
pub const MAX_PRECISION: u8 = 27;
/// The most magnitude bit-planes a sub-band may declare, as the general
/// decoder admits.
pub const MAX_MAGNITUDE_BITPLANES: u8 = 30;
/// The most packets in the tile, as the general decoder admits.
pub const MAX_PACKETS: u64 = 1 << 22;
/// The most code-blocks in one sub-band, as the general decoder admits.
pub const MAX_SUBBAND_CODE_BLOCKS: u64 = 1 << 20;

const MAX_DECOMPOSITION_LEVELS: u8 = 32;
/// Guard bits written when the caller names none and the sub-bands leave room
/// for them. Two hold any input: E.2 (PDF page 131) calls one and two
/// typical, and both filters' worst-case gains stay below what two provide.
const PREFERRED_GUARD_BITS: u8 = 2;
const MAX_GUARD_BITS: u8 = 7;

/// How a component's coefficients are quantised, which also chooses its
/// wavelet transform: Part 1 pairs the reversible 5-3 transform with no
/// quantisation and the irreversible 9-7 transform with scalar quantisation
/// (Tables A.28 to A.30, PDF page 53).
///
/// A step is the exponent and mantissa that the codestream carries. For a
/// component of `R` bits it stands for a step size of
/// `2^(R + g - exponent) * (1 + mantissa / 2048)` (equations E-3 and E-4, PDF
/// pages 129 and 130), where `g` is 0 in LL, 1 in HL and LH and 2 in HH. `R`
/// is the component's own precision with or without the component transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeQuantization<'a> {
    /// The 5-3 transform without quantisation, which loses nothing.
    Reversible,
    /// The 9-7 transform with one step, for LL. The other sub-bands follow
    /// from it: they keep the mantissa, and the exponent falls by one with
    /// each decomposition level finer than the coarsest (equation E-5, PDF
    /// page 130). It must not fall below zero.
    ScalarDerived(IrreversibleQuantizationStep),
    /// The 9-7 transform with a step for each sub-band: LL, then HL, LH and
    /// HH of each decomposition level from the coarsest to the finest.
    ScalarExpounded(&'a [IrreversibleQuantizationStep]),
}

impl GeneralEncodeQuantization<'_> {
    fn is_reversible(&self) -> bool {
        matches!(self, Self::Reversible)
    }
}

/// One component's native samples and how to code them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeComponent<'a> {
    /// Precision, 1 to [`MAX_PRECISION`] bits.
    pub bits_per_sample: u8,
    /// Whether samples are two's complement.
    pub signed: bool,
    /// Horizontal distance between samples on the reference grid.
    pub horizontal_separation: u8,
    /// Vertical distance between samples on the reference grid.
    pub vertical_separation: u8,
    /// The component's own rows, in little-endian samples of
    /// `bits_per_sample.div_ceil(8)` bytes, sign-extended when `signed`: the
    /// form in which the decoder returns native planes. A sample outside the
    /// declared precision is refused.
    pub samples: &'a [u8],
    /// Bytes from the start of one row to the next.
    pub stride_bytes: usize,
    /// Quantisation and wavelet transform. All components must use the same
    /// wavelet transform, but not the same steps.
    pub quantization: GeneralEncodeQuantization<'a>,
    /// Guard bits, 0 to 7, or `None` for the encoder's choice: two, unless
    /// the sub-bands lack the room or the coefficients need more. A sub-band
    /// has its exponent plus the guard bits less one magnitude bit-planes
    /// (equation E-2, PDF page 129), which must be 1 to
    /// [`MAX_MAGNITUDE_BITPLANES`]. Without quantisation the exponent is the
    /// precision plus the sub-band's `g` above, plus one in components 1 and
    /// 2 under the component transform.
    pub guard_bits: Option<u8>,
}

impl<'a> GeneralEncodeComponent<'a> {
    /// Describe a component with one sample at every reference-grid point,
    /// coded reversibly with the encoder's choice of guard bits.
    #[must_use]
    pub const fn new(
        bits_per_sample: u8,
        signed: bool,
        samples: &'a [u8],
        stride_bytes: usize,
    ) -> Self {
        Self {
            bits_per_sample,
            signed,
            horizontal_separation: 1,
            vertical_separation: 1,
            samples,
            stride_bytes,
            quantization: GeneralEncodeQuantization::Reversible,
            guard_bits: None,
        }
    }

    /// Returns this component with its sampling separations replaced.
    #[must_use]
    pub const fn with_separation(mut self, horizontal: u8, vertical: u8) -> Self {
        self.horizontal_separation = horizontal;
        self.vertical_separation = vertical;
        self
    }

    /// Returns this component with `quantization` replaced.
    #[must_use]
    pub const fn with_quantization(mut self, quantization: GeneralEncodeQuantization<'a>) -> Self {
        self.quantization = quantization;
        self
    }

    /// Returns this component with its guard bits set rather than chosen.
    #[must_use]
    pub const fn with_guard_bits(mut self, guard_bits: u8) -> Self {
        self.guard_bits = Some(guard_bits);
        self
    }

    fn sample_bytes(&self) -> usize {
        usize::from(self.bits_per_sample.div_ceil(8))
    }

    fn separation(&self) -> (u8, u8) {
        (self.horizontal_separation, self.vertical_separation)
    }
}

/// The image to encode: a reference grid and its components.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeImage<'a> {
    /// Reference-grid width. A component has `width` over its horizontal
    /// separation samples a row, rounded up.
    pub width: u32,
    /// Reference-grid height, divided in the same way.
    pub height: u32,
    /// The components, in codestream order.
    pub components: &'a [GeneralEncodeComponent<'a>],
}

impl<'a> GeneralEncodeImage<'a> {
    /// Describe an image whose origin is the reference grid's.
    #[must_use]
    pub const fn new(
        width: u32,
        height: u32,
        components: &'a [GeneralEncodeComponent<'a>],
    ) -> Self {
        Self {
            width,
            height,
            components,
        }
    }
}

/// How to code an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeOptions {
    /// Wavelet decomposition levels, 0 to 32.
    pub decomposition_levels: u8,
    /// Base-2 logarithms of the nominal code-block width and height, each 2
    /// to 10 and together at most 12.
    pub code_block_exponents: (u8, u8),
    /// Packet order.
    pub progression: ProgressionOrder,
    /// Apply the component transform to components 0 to 2: the reversible one
    /// before the 5-3 wavelet, the irreversible one before the 9-7. The
    /// second alone costs up to 32 parts in a million of the largest sample.
    pub component_transform: bool,
}

impl Default for GeneralEncodeOptions {
    /// Five decompositions, 64 by 64 code-blocks, layer-resolution-component-
    /// position order and no component transform.
    fn default() -> Self {
        Self {
            decomposition_levels: 5,
            code_block_exponents: (6, 6),
            progression: ProgressionOrder::Lrcp,
            component_transform: false,
        }
    }
}

impl GeneralEncodeOptions {
    /// Returns these options with `decomposition_levels` replaced.
    #[must_use]
    pub const fn with_decomposition_levels(mut self, levels: u8) -> Self {
        self.decomposition_levels = levels;
        self
    }

    /// Returns these options with `code_block_exponents` replaced.
    #[must_use]
    pub const fn with_code_block_exponents(mut self, width: u8, height: u8) -> Self {
        self.code_block_exponents = (width, height);
        self
    }

    /// Returns these options with `progression` replaced.
    #[must_use]
    pub const fn with_progression(mut self, progression: ProgressionOrder) -> Self {
        self.progression = progression;
        self
    }

    /// Returns these options with `component_transform` replaced.
    #[must_use]
    pub const fn with_component_transform(mut self, component_transform: bool) -> Self {
        self.component_transform = component_transform;
        self
    }
}

/// Why an image was not encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeError {
    /// A parameter, or a combination of them, that Part 1 does not allow or
    /// that this encoder does not write.
    InvalidParameter {
        parameter: &'static str,
        /// The component at fault, where one is.
        component: Option<u16>,
        message: &'static str,
    },
    /// A sample does not fit its component's precision and signedness.
    SampleOutOfRange { component: u16, x: u32, y: u32 },
    /// A component's coefficients need more magnitude bit-planes than its
    /// guard bits provide, or than [`MAX_MAGNITUDE_BITPLANES`] when the
    /// encoder chooses them. Without quantisation the second arises only for
    /// [`MAX_PRECISION`]-bit components under the component transform, at the
    /// far extremes of their range; they encode without that transform. With
    /// it, a step whose exponent is 30 or 31 can be too fine for the
    /// coefficients.
    MagnitudeOverflow { component: u16 },
    /// The image needs more of a counted resource than this encoder admits.
    /// `requested` is the whole image's count of packets, or the count in the
    /// first sub-band over the limit.
    LimitExceeded {
        resource: &'static str,
        requested: u64,
        limit: u64,
    },
    /// Working or output storage could not be allocated.
    AllocationFailed { bytes: usize },
    /// A size does not fit the platform or its codestream field.
    SizeOverflow,
    /// An encoder invariant failed. No input is meant to reach this.
    Internal { message: &'static str },
}

impl fmt::Display for GeneralEncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParameter {
                parameter,
                component: Some(component),
                message,
            } => write!(f, "invalid {parameter} of component {component}: {message}"),
            Self::InvalidParameter {
                parameter,
                component: None,
                message,
            } => write!(f, "invalid {parameter}: {message}"),
            Self::SampleOutOfRange { component, x, y } => write!(
                f,
                "sample at column {x}, row {y} of component {component} is outside its precision"
            ),
            Self::MagnitudeOverflow { component } => write!(
                f,
                "coefficients of component {component} need more magnitude bit-planes than its sub-bands may declare"
            ),
            Self::LimitExceeded {
                resource,
                requested,
                limit,
            } => write!(f, "image needs {requested} {resource}, more than {limit}"),
            Self::AllocationFailed { bytes } => {
                write!(f, "could not allocate {bytes} bytes for encoding")
            }
            Self::SizeOverflow => f.write_str("encoding size overflowed"),
            Self::Internal { message } => write!(f, "encoder invariant failed: {message}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for GeneralEncodeError {}

impl From<TransformError> for GeneralEncodeError {
    fn from(_error: TransformError) -> Self {
        Self::Internal {
            message: "a transform refused an admitted plane",
        }
    }
}

impl From<Tier1Error> for GeneralEncodeError {
    fn from(_error: Tier1Error) -> Self {
        Self::Internal {
            message: "Tier-1 refused an admitted code-block",
        }
    }
}

/// Result of a general encoding step.
pub type Result<T> = core::result::Result<T, GeneralEncodeError>;

/// Encode an image as a raw Part 1 codestream.
///
/// The output depends on the arguments alone. Working storage holds the
/// largest component's plane, or those of components 0 to 2 together under
/// the component transform, and the coded data besides the output;
/// `docs/general-encode.md` gives the sizes.
///
/// # Errors
/// Refuses parameters outside [`GeneralEncodeImage`] and
/// [`GeneralEncodeOptions`]'s documented ranges, short planes and images over
/// a limit before allocating working storage, then samples outside their
/// declared precision and coefficients outside their bit-planes. Returns no
/// partial codestream.
pub fn encode(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> Result<Vec<u8>> {
    check_options(options)?;
    check_image(image)?;
    check_components(image, options)?;
    let packets = plan_packets(image, options)?;
    let tile = code_tile(image, options)?;
    write_codestream(image, options, packets, &tile)
}

fn invalid(parameter: &'static str, message: &'static str) -> GeneralEncodeError {
    GeneralEncodeError::InvalidParameter {
        parameter,
        component: None,
        message,
    }
}

/// Room for `additional` more elements, or an error when there is none.
fn reserve<T>(vector: &mut Vec<T>, additional: usize) -> Result<()> {
    vector
        .try_reserve(additional)
        .map_err(|_| GeneralEncodeError::AllocationFailed {
            bytes: additional.saturating_mul(size_of::<T>()),
        })
}

fn to_usize(value: u64) -> Result<usize> {
    usize::try_from(value).map_err(|_| GeneralEncodeError::SizeOverflow)
}

/// The ranges of Tables A.15 and A.18 (PDF pages 48 and 49).
fn check_options(options: &GeneralEncodeOptions) -> Result<()> {
    if options.decomposition_levels > MAX_DECOMPOSITION_LEVELS {
        return Err(invalid(
            "decomposition_levels",
            "at most 32 decomposition levels are allowed",
        ));
    }
    let (width, height) = options.code_block_exponents;
    if !(2..=10).contains(&width) || !(2..=10).contains(&height) || width + height > 12 {
        return Err(invalid(
            "code_block_exponents",
            "each exponent must be 2 to 10 and their sum at most 12",
        ));
    }
    Ok(())
}

fn check_image(image: &GeneralEncodeImage<'_>) -> Result<()> {
    if image.width == 0 || image.height == 0 {
        return Err(invalid(
            "image size",
            "the reference grid must not be empty",
        ));
    }
    if image.components.is_empty() || image.components.len() > MAX_COMPONENTS {
        return Err(invalid(
            "component count",
            "an image has 1 to 16384 components",
        ));
    }
    Ok(())
}

/// Component indices of an admitted image, with their components.
fn numbered<'a>(
    image: &GeneralEncodeImage<'a>,
) -> impl Iterator<Item = (u16, &'a GeneralEncodeComponent<'a>)> {
    (0_u16..).zip(image.components)
}

fn check_components(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> Result<()> {
    for (index, component) in numbered(image) {
        let refuse = |parameter, message| {
            Err(GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(index),
                message,
            })
        };
        if !(1..=MAX_PRECISION).contains(&component.bits_per_sample) {
            return refuse("bits_per_sample", "precision must be 1 to 27 bits");
        }
        let (x, y) = component.separation();
        if x == 0 || y == 0 {
            return refuse("separation", "sampling separations must be 1 to 255");
        }
        if matches!(
            options.progression,
            ProgressionOrder::Rpcl | ProgressionOrder::Pcrl
        ) && !(x.is_power_of_two() && y.is_power_of_two())
        {
            // B.12.1.3 and B.12.1.4 (PDF page 97).
            return refuse(
                "separation",
                "RPCL and PCRL need power-of-two sampling separations",
            );
        }
        let rect = component_rect(image, component);
        let row_bytes = to_usize(rect.width())?
            .checked_mul(component.sample_bytes())
            .ok_or(GeneralEncodeError::SizeOverflow)?;
        if component.stride_bytes < row_bytes {
            return refuse("stride_bytes", "the stride is shorter than a row");
        }
        let needed = to_usize(rect.height() - 1)?
            .checked_mul(component.stride_bytes)
            .and_then(|bytes| bytes.checked_add(row_bytes))
            .ok_or(GeneralEncodeError::SizeOverflow)?;
        if component.samples.len() < needed {
            return refuse("samples", "the plane holds fewer rows than the component");
        }
        let reversible = component.quantization.is_reversible();
        if image.components[0].quantization.is_reversible() != reversible {
            return refuse(
                "quantization",
                "every component must use the same wavelet transform",
            );
        }
        let levels = options.decomposition_levels;
        let steps = Steps::new(index, component, options);
        if let Err(message) = steps.check(levels) {
            return refuse("quantization", message);
        }
        let allowed = steps.guard_bit_range(levels);
        match component.guard_bits {
            Some(guard_bits) if guard_bits > MAX_GUARD_BITS => {
                return refuse("guard_bits", "guard bits must be 0 to 7");
            }
            Some(guard_bits) if !allowed.contains(&guard_bits) => {
                return refuse(
                    "guard_bits",
                    "every sub-band must have 1 to 30 magnitude bit-planes",
                );
            }
            None if allowed.is_empty() => {
                return refuse(
                    "quantization",
                    "no guard bits give every sub-band 1 to 30 magnitude bit-planes",
                );
            }
            _ => {}
        }
    }
    if options.component_transform {
        // G.2 and G.3 (PDF page 154).
        let [first, second, third, ..] = image.components else {
            return Err(invalid(
                "component_transform",
                "the component transform needs three components",
            ));
        };
        if [second, third].iter().any(|component| {
            component.separation() != first.separation()
                || component.bits_per_sample != first.bits_per_sample
        }) {
            return Err(invalid(
                "component_transform",
                "components 0 to 2 must share their sampling and precision",
            ));
        }
    }
    Ok(())
}

/// The component's part of the image area (equation B-2, PDF page 80), with
/// the image at the grid origin. The one tile covers all of it.
fn component_rect(image: &GeneralEncodeImage<'_>, component: &GeneralEncodeComponent<'_>) -> Rect {
    Rect {
        x0: 0,
        y0: 0,
        x1: u64::from(image.width.div_ceil(component.horizontal_separation.into())),
        y1: u64::from(image.height.div_ceil(component.vertical_separation.into())),
    }
}

/// The reference-grid origin of the only tile.
const TILE_ORIGIN: (u64, u64) = (0, 0);

fn tile_component(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    component: &GeneralEncodeComponent<'_>,
) -> TileComponent {
    TileComponent {
        rect: component_rect(image, component),
        levels: options.decomposition_levels,
        code_block: options.code_block_exponents,
    }
}

/// One packet, with what places it in the progression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Packet {
    component: u16,
    resolution: u8,
    /// Precinct cell, and its position on the reference grid.
    precinct: (u64, u64),
    position: (u64, u64),
    /// Where the packet's code-blocks start in [`CodedTile::blocks`].
    first_block: usize,
}

impl Packet {
    /// The loop variables of B.12.1 (PDF pages 96 to 98), outermost first.
    /// Every precinct has one position, so sorting on these equals running
    /// the loops, and precincts of one resolution ascend with position.
    fn order(&self, progression: ProgressionOrder) -> [u64; 4] {
        let component = u64::from(self.component);
        let resolution = u64::from(self.resolution);
        let (x, y) = self.position;
        match progression {
            // One layer leaves these two alike.
            ProgressionOrder::Lrcp | ProgressionOrder::Rlcp => [resolution, component, y, x],
            ProgressionOrder::Rpcl => [resolution, y, x, component],
            ProgressionOrder::Pcrl => [y, x, component, resolution],
            ProgressionOrder::Cprl => [component, y, x, resolution],
        }
    }
}

/// Count the tile's packets, checking that number and each sub-band's
/// code-blocks. An empty resolution level has no packets (B.6, PDF page 86);
/// an admitted component has no empty one.
fn count_packets(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> Result<u64> {
    let exceeded = |resource, requested, limit| {
        if requested > limit {
            return Err(GeneralEncodeError::LimitExceeded {
                resource,
                requested,
                limit,
            });
        }
        Ok(())
    };
    // At most 16384 components of 33 levels, each of 2^34 precincts.
    let mut count = 0_u64;
    for component in image.components {
        let geometry = tile_component(image, options, component);
        for resolution in 0..=geometry.levels {
            let precincts = geometry.precincts(resolution);
            count += precincts.width() * precincts.height();
            for band in geometry.bands(resolution) {
                exceeded(
                    "code-blocks in a sub-band",
                    geometry.band_code_blocks(resolution, &band),
                    MAX_SUBBAND_CODE_BLOCKS,
                )?;
            }
        }
    }
    exceeded("packets", count, MAX_PACKETS)?;
    Ok(count)
}

/// List the tile's packets in progression order, checking the counts first.
fn plan_packets(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
) -> Result<Vec<Packet>> {
    let count = count_packets(image, options)?;
    let mut packets = Vec::new();
    reserve(&mut packets, to_usize(count)?)?;
    let mut first_block = 0_usize;
    for (index, component) in numbered(image) {
        let geometry = tile_component(image, options, component);
        for resolution in 0..=geometry.levels {
            for precinct in raster(geometry.precincts(resolution)) {
                packets.push(Packet {
                    component: index,
                    resolution,
                    precinct,
                    position: geometry.precinct_position(
                        resolution,
                        precinct,
                        component.separation(),
                        TILE_ORIGIN,
                    ),
                    first_block,
                });
                for band in geometry.bands(resolution) {
                    let cells = geometry.code_blocks(resolution, precinct, &band).cells;
                    first_block = to_usize(cells.width() * cells.height())?
                        .checked_add(first_block)
                        .ok_or(GeneralEncodeError::SizeOverflow)?;
                }
            }
        }
    }
    packets.sort_unstable_by_key(|packet| packet.order(options.progression));
    Ok(packets)
}

/// The cells of a grid rectangle in raster order.
fn raster(cells: Rect) -> impl Iterator<Item = (u64, u64)> {
    (cells.y0..cells.y1).flat_map(move |y| (cells.x0..cells.x1).map(move |x| (x, y)))
}

/// The step sizes that a component's quantisation marker segment carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Steps<'a> {
    /// Exponents alone, from the precision of the transformed samples.
    Reversible {
        precision: u8,
    },
    Derived(IrreversibleQuantizationStep),
    Expounded(&'a [IrreversibleQuantizationStep]),
}

impl<'a> Steps<'a> {
    fn new(
        index: u16,
        component: &GeneralEncodeComponent<'a>,
        options: &GeneralEncodeOptions,
    ) -> Self {
        match component.quantization {
            GeneralEncodeQuantization::Reversible => {
                // G.2.1 (PDF page 154): the difference components gain a bit.
                let difference = options.component_transform && matches!(index, 1 | 2);
                Self::Reversible {
                    precision: component.bits_per_sample + u8::from(difference),
                }
            }
            GeneralEncodeQuantization::ScalarDerived(step) => Self::Derived(step),
            GeneralEncodeQuantization::ScalarExpounded(steps) => Self::Expounded(steps),
        }
    }

    /// Whether the steps are values of Table A.30 (PDF page 53) for each
    /// sub-band of `levels` decompositions, or why not.
    fn check(&self, levels: u8) -> core::result::Result<(), &'static str> {
        let steps = match self {
            Self::Reversible { .. } => &[],
            Self::Derived(step) => {
                if step.exponent < levels.saturating_sub(1) {
                    return Err("the derived exponent falls below zero at the finest level");
                }
                core::slice::from_ref(step)
            }
            Self::Expounded(steps) => {
                if steps.len() != 1 + 3 * usize::from(levels) {
                    return Err("expounded quantisation needs a step for every sub-band");
                }
                steps
            }
        };
        if steps
            .iter()
            .any(|step| step.exponent > 31 || step.mantissa > 0x7ff)
        {
            return Err("a step has an exponent of 0 to 31 and a mantissa of 0 to 2047");
        }
        Ok(())
    }

    /// The exponent and mantissa of a sub-band. They must have passed
    /// [`check`](Self::check).
    fn step(&self, resolution: u8, orientation: Orientation) -> IrreversibleQuantizationStep {
        // Decomposition levels between the sub-band and the coarsest.
        let finer = resolution.saturating_sub(1);
        match self {
            // Equation E-10 (PDF page 131).
            Self::Reversible { precision } => IrreversibleQuantizationStep {
                exponent: precision + orientation.log2_gain(),
                mantissa: 0,
            },
            // Equation E-5 (PDF page 130).
            Self::Derived(step) => IrreversibleQuantizationStep {
                exponent: step.exponent - finer,
                mantissa: step.mantissa,
            },
            Self::Expounded(steps) => {
                let (high_x, high_y) = orientation.high();
                let place = usize::from(high_x) + 2 * usize::from(high_y);
                steps[3 * usize::from(finer) + place]
            }
        }
    }

    /// The steps of every sub-band, in codestream order (F.3.1, PDF page 133).
    fn every(&self, levels: u8) -> impl Iterator<Item = IrreversibleQuantizationStep> {
        core::iter::once(self.step(0, Orientation::Ll)).chain((1..=levels).flat_map(|resolution| {
            [Orientation::Hl, Orientation::Lh, Orientation::Hh]
                .map(|orientation| self.step(resolution, orientation))
        }))
    }

    /// The guard bits that give every sub-band 1 to
    /// [`MAX_MAGNITUDE_BITPLANES`] magnitude bit-planes; empty when none do.
    /// A sub-band without coefficients is declared all the same, so it counts.
    fn guard_bit_range(&self, levels: u8) -> RangeInclusive<u8> {
        let (least, most) = self
            .every(levels)
            .fold((0, MAX_GUARD_BITS), |(least, most), step| {
                (
                    least.max(2_u8.saturating_sub(step.exponent)),
                    most.min((MAX_MAGNITUDE_BITPLANES + 1).saturating_sub(step.exponent)),
                )
            });
        least..=most
    }
}

/// What one component's quantisation marker segment says (A.6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Quantization<'a> {
    guard_bits: u8,
    steps: Steps<'a>,
}

impl Quantization<'_> {
    /// The magnitude bit-planes of a sub-band, equation E-2 (PDF page 129).
    fn bitplanes(&self, resolution: u8, orientation: Orientation) -> u8 {
        self.steps.step(resolution, orientation).exponent + self.guard_bits - 1
    }

    /// The bytes that [`put_quantization`] writes: Table A.28's style and
    /// guard bits, then one or two bytes a step (Tables A.29 and A.30).
    fn marker_bytes(&self, levels: u8) -> u16 {
        let sub_bands = 1 + 3 * u16::from(levels);
        1 + match self.steps {
            Steps::Reversible { .. } => sub_bands,
            Steps::Derived(_) => 2,
            Steps::Expounded(_) => 2 * sub_bands,
        }
    }
}

/// The coded data of the tile, in component, resolution, precinct, sub-band
/// and code-block order whatever the progression.
#[derive(Default)]
struct CodedTile<'a> {
    quantization: Vec<Quantization<'a>>,
    blocks: Vec<CodedBlock>,
    data: Vec<u8>,
}

/// Storage used again from component to component.
#[derive(Default)]
struct Workspace {
    lines: Vec<i32>,
    real_lines: Vec<f64>,
    tier1: CodeBlockEncodeScratch,
}

fn code_tile<'a>(
    image: &GeneralEncodeImage<'a>,
    options: &GeneralEncodeOptions,
) -> Result<CodedTile<'a>> {
    let mut tile = CodedTile::default();
    reserve(&mut tile.quantization, image.components.len())?;
    let mut workspace = Workspace::default();
    // Admission lets no image mix the two transforms.
    let reversible = image.components[0].quantization.is_reversible();
    let transformed = if options.component_transform { 3 } else { 0 };
    if options.component_transform && reversible {
        let mut planes = [Vec::new(), Vec::new(), Vec::new()];
        for (plane, (index, component)) in planes.iter_mut().zip(numbered(image)) {
            *plane = load_plane(image, index, component)?;
        }
        let [red, green, blue] = &mut planes;
        forward_reversible_color_transform(red, green, blue)?;
        for (part, plane) in parts(image, options).zip(planes) {
            code_reversible(&part, plane, &mut workspace, &mut tile)?;
        }
    } else if options.component_transform {
        let mut planes = [Vec::new(), Vec::new(), Vec::new()];
        for (plane, (index, component)) in planes.iter_mut().zip(numbered(image)) {
            *plane = widen(load_plane(image, index, component)?)?;
        }
        let [red, green, blue] = &mut planes;
        forward_irreversible_color_transform_f64(red, green, blue)?;
        for (part, plane) in parts(image, options).zip(planes) {
            code_irreversible(&part, plane, &mut workspace, &mut tile)?;
        }
    }
    for part in parts(image, options).skip(transformed) {
        let plane = load_plane(image, part.index, part.component)?;
        if reversible {
            code_reversible(&part, plane, &mut workspace, &mut tile)?;
        } else {
            code_irreversible(&part, widen(plane)?, &mut workspace, &mut tile)?;
        }
    }
    Ok(tile)
}

/// One component of the tile, with how it is coded.
struct Part<'a> {
    index: u16,
    component: &'a GeneralEncodeComponent<'a>,
    geometry: TileComponent,
    steps: Steps<'a>,
}

fn parts<'a>(
    image: &GeneralEncodeImage<'a>,
    options: &GeneralEncodeOptions,
) -> impl Iterator<Item = Part<'a>> {
    numbered(image).map(|(index, component)| Part {
        index,
        component,
        geometry: tile_component(image, options, component),
        steps: Steps::new(index, component, options),
    })
}

/// Read a component's samples, shifting unsigned ones to be symmetric about
/// zero (G.1, PDF page 153).
fn load_plane(
    image: &GeneralEncodeImage<'_>,
    index: u16,
    component: &GeneralEncodeComponent<'_>,
) -> Result<Vec<i32>> {
    let rect = component_rect(image, component);
    let (width, height) = (to_usize(rect.width())?, to_usize(rect.height())?);
    let sample_bytes = component.sample_bytes();
    let mut plane = Vec::new();
    reserve(
        &mut plane,
        width
            .checked_mul(height)
            .ok_or(GeneralEncodeError::SizeOverflow)?,
    )?;
    let half = 1_i32 << (component.bits_per_sample - 1);
    let sign_shift = 32 - 8 * sample_bytes as u32;
    for (y, row) in (0..image.height).zip(
        component
            .samples
            .chunks(component.stride_bytes)
            .take(height),
    ) {
        for (x, bytes) in (0..image.width).zip(row[..width * sample_bytes].chunks(sample_bytes)) {
            let mut word = [0; 4];
            word[..sample_bytes].copy_from_slice(bytes);
            let stored = i32::from_le_bytes(word);
            let shifted = if component.signed {
                (stored << sign_shift) >> sign_shift
            } else {
                stored.wrapping_sub(half)
            };
            if !(-half..half).contains(&shifted) {
                return Err(GeneralEncodeError::SampleOutOfRange {
                    component: index,
                    x,
                    y,
                });
            }
            plane.push(shifted);
        }
    }
    Ok(plane)
}

/// The plane in `f64`, which holds every sample and its transforms' every
/// lifting step to far below the finest quantiser step.
fn widen(plane: Vec<i32>) -> Result<Vec<f64>> {
    let mut real = Vec::new();
    reserve(&mut real, plane.len())?;
    real.extend(plane.into_iter().map(f64::from));
    Ok(real)
}

fn code_reversible<'a>(
    part: &Part<'a>,
    mut plane: Vec<i32>,
    workspace: &mut Workspace,
    tile: &mut CodedTile<'a>,
) -> Result<()> {
    let stride = to_usize(part.geometry.rect.width())?;
    forward_wavelet(&part.geometry, &mut plane, stride, &mut workspace.lines)?;
    code_coefficients(part, &plane, stride, &mut workspace.tier1, tile)
}

fn code_irreversible<'a>(
    part: &Part<'a>,
    mut plane: Vec<f64>,
    workspace: &mut Workspace,
    tile: &mut CodedTile<'a>,
) -> Result<()> {
    let stride = to_usize(part.geometry.rect.width())?;
    forward_irreversible_wavelet(
        &part.geometry,
        &mut plane,
        stride,
        &mut workspace.real_lines,
    )?;
    let coefficients = quantize(part, &plane, stride)?;
    drop(plane);
    code_coefficients(part, &coefficients, stride, &mut workspace.tier1, tile)
}

/// Quantise every sub-band by its step size (equation E-9, PDF page 130).
fn quantize(part: &Part<'_>, plane: &[f64], stride: usize) -> Result<Vec<i32>> {
    let geometry = &part.geometry;
    let mut coefficients = Vec::new();
    reserve(&mut coefficients, plane.len())?;
    coefficients.resize(plane.len(), 0);
    for resolution in 0..=geometry.levels {
        for band in geometry.bands(resolution) {
            // R_I of equation E-4 is the SIZ precision, whatever the
            // component transform.
            let step = part
                .steps
                .step(resolution, band.orientation)
                .delta_f64(part.component.bits_per_sample, band.orientation.log2_gain())?;
            let start = band_offset(&band, band.rect, stride)?;
            let width = to_usize(band.rect.width())?;
            for row in 0..to_usize(band.rect.height())? {
                let start = start + row * stride;
                for (index, value) in coefficients[start..start + width]
                    .iter_mut()
                    .zip(&plane[start..start + width])
                {
                    // The cast truncates towards zero, as E-9 does. It
                    // saturates at a magnitude no guard bits admit.
                    *index = (value / step) as i32;
                }
            }
        }
    }
    Ok(coefficients)
}

/// Code the code-blocks of one component's coefficients.
fn code_coefficients<'a>(
    part: &Part<'a>,
    plane: &[i32],
    stride: usize,
    scratch: &mut CodeBlockEncodeScratch,
    tile: &mut CodedTile<'a>,
) -> Result<()> {
    let geometry = &part.geometry;
    let quantization = Quantization {
        guard_bits: choose_guard_bits(
            geometry,
            &part.steps,
            part.component.guard_bits,
            plane,
            stride,
        )?
        .ok_or(GeneralEncodeError::MagnitudeOverflow {
            component: part.index,
        })?,
        steps: part.steps,
    };
    for resolution in 0..=geometry.levels {
        for precinct in raster(geometry.precincts(resolution)) {
            for band in geometry.bands(resolution) {
                let blocks = geometry.code_blocks(resolution, precinct, &band);
                let count = blocks.cells.width() * blocks.cells.height();
                reserve(&mut tile.blocks, to_usize(count)?)?;
                for block in blocks.iter() {
                    let coded = code_block(
                        &band,
                        block,
                        quantization.bitplanes(resolution, band.orientation),
                        plane,
                        stride,
                        scratch,
                        &mut tile.data,
                    )?;
                    tile.blocks.push(coded);
                }
            }
        }
    }
    tile.quantization.push(quantization);
    Ok(())
}

/// Apply the forward 5-3 transform in place, level by level (F.4, PDF pages
/// 143 to 149), leaving each sub-band at its [`Band::plane_origin`].
fn forward_wavelet(
    geometry: &TileComponent,
    plane: &mut [i32],
    stride: usize,
    lines: &mut Vec<i32>,
) -> Result<()> {
    for level in 0..geometry.levels {
        let [x0, y0, width, height] = level_area(geometry, level)?;
        let config = Reversible53Config {
            width,
            height,
            stride,
            edges: Reversible53Edges::from_tile_origin(x0, y0, width, height),
            sample_range: ComponentSampleRange::signed(32),
        };
        grow(lines, config.scratch_len())?;
        forward_reversible_5_3(plane, config, lines)?;
    }
    Ok(())
}

/// Apply the forward 9-7 transform (F.4.8.2, PDF pages 151 and 152) as
/// [`forward_wavelet`] does the 5-3.
fn forward_irreversible_wavelet(
    geometry: &TileComponent,
    plane: &mut [f64],
    stride: usize,
    lines: &mut Vec<f64>,
) -> Result<()> {
    for level in 0..geometry.levels {
        let [x0, y0, width, height] = level_area(geometry, level)?;
        let config = Irreversible97Config {
            width,
            height,
            stride,
            edges: Irreversible97Edges::from_tile_origin(x0, y0, width, height),
        };
        grow(lines, config.scratch_len())?;
        forward_irreversible_9_7_f64(plane, config, lines)?;
    }
    Ok(())
}

/// Origin, width and height of what is left to split after `level` levels.
fn level_area(geometry: &TileComponent, level: u8) -> Result<[usize; 4]> {
    let rect = geometry.rect.reduced(level);
    Ok([
        to_usize(rect.x0)?,
        to_usize(rect.y0)?,
        to_usize(rect.width())?,
        to_usize(rect.height())?,
    ])
}

/// Make scratch storage at least `length` elements long.
fn grow<T: Copy + Default>(scratch: &mut Vec<T>, length: usize) -> Result<()> {
    reserve(scratch, length.saturating_sub(scratch.len()))?;
    scratch.resize(length.max(scratch.len()), T::default());
    Ok(())
}

/// The rows of a band rectangle in its component's plane.
fn band_rows<'a>(
    band: &Band,
    area: Rect,
    plane: &'a [i32],
    stride: usize,
) -> Result<impl Iterator<Item = &'a [i32]>> {
    let start = band_offset(band, area, stride)?;
    let width = to_usize(area.width())?;
    Ok((0..to_usize(area.height())?).map(move |row| {
        let start = start + row * stride;
        &plane[start..start + width]
    }))
}

/// Where the first coefficient of a band's `area` is in the plane.
fn band_offset(band: &Band, area: Rect, stride: usize) -> Result<usize> {
    let column = to_usize(band.plane_origin.0 + (area.x0 - band.rect.x0))?;
    let row = to_usize(band.plane_origin.1 + (area.y0 - band.rect.y0))?;
    Ok(row * stride + column)
}

/// The guard bits set by the caller, or else chosen, or `None` when a
/// sub-band's coefficients need more bit-planes than they or
/// [`MAX_MAGNITUDE_BITPLANES`] give it.
fn choose_guard_bits(
    geometry: &TileComponent,
    steps: &Steps<'_>,
    set: Option<u8>,
    plane: &[i32],
    stride: usize,
) -> Result<Option<u8>> {
    let allowed = steps.guard_bit_range(geometry.levels);
    let mut required = *allowed.start();
    for resolution in 0..=geometry.levels {
        for band in geometry.bands(resolution) {
            if band.rect.is_empty() {
                continue;
            }
            let magnitudes = band_rows(&band, band.rect, plane, stride)?
                .flatten()
                .fold(0, |bits, coefficient| bits | coefficient.unsigned_abs());
            let planes = (u32::BITS - magnitudes.leading_zeros()) as u8;
            let exponent = steps.step(resolution, band.orientation).exponent;
            required = required.max((planes + 1).saturating_sub(exponent));
        }
    }
    let chosen = set.unwrap_or(required.max(PREFERRED_GUARD_BITS.min(*allowed.end())));
    Ok((chosen >= required && allowed.contains(&chosen)).then_some(chosen))
}

/// Code one code-block, appending its bytes to `data`.
fn code_block(
    band: &Band,
    block: Rect,
    bitplanes: u8,
    plane: &[i32],
    stride: usize,
    scratch: &mut CodeBlockEncodeScratch,
    data: &mut Vec<u8>,
) -> Result<CodedBlock> {
    let side = |length: u64| u16::try_from(length).map_err(|_| GeneralEncodeError::SizeOverflow);
    let dimensions = CodeBlockDimensions::new(side(block.width())?, side(block.height())?)?;
    // Room for more than a block of incompressible coefficients takes, so
    // that growth happens here, where it can fail.
    reserve(data, dimensions.coefficient_count() * 8 + 64)?;
    let offset = data.len();
    let coded = encode_baseline_code_block_with_strided_scratch(
        &plane[band_offset(band, block, stride)?..],
        stride,
        CodeBlockEncodeSpec {
            dimensions,
            subband: match band.orientation {
                Orientation::Ll => Subband::LowLow,
                Orientation::Hl => Subband::HighLow,
                Orientation::Lh => Subband::LowHigh,
                Orientation::Hh => Subband::HighHigh,
            },
            available_bitplanes: bitplanes,
            code_block_style: 0,
        },
        data,
        scratch,
    )?;
    Ok(CodedBlock {
        offset,
        length: u32::try_from(coded.byte_len).map_err(|_| GeneralEncodeError::SizeOverflow)?,
        passes: if coded.included {
            u8::try_from(coded.pass_count).map_err(|_| GeneralEncodeError::SizeOverflow)?
        } else {
            0
        },
        zero_planes: coded.missing_bitplanes,
    })
}

const SOC: u16 = 0xff4f;
const SIZ: u16 = 0xff51;
const COD: u16 = 0xff52;
const QCD: u16 = 0xff5c;
const QCC: u16 = 0xff5d;
const SOT: u16 = 0xff90;
const SOD: u16 = 0xff93;
const EOC: u16 = 0xffd9;

fn write_codestream(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    packets: Vec<Packet>,
    tile: &CodedTile<'_>,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    write_main_header(&mut output, image, options, &tile.quantization)?;
    let tile_part = output.len();
    reserve(&mut output, tile.data.len())?;
    put_u16(&mut output, SOT);
    put_u16(&mut output, 10);
    put_u16(&mut output, 0); // Isot
    let length_field = output.len();
    put_u32(&mut output, 0); // Psot, below
    output.extend([0, 1]); // TPsot and TNsot
    put_u16(&mut output, SOD);
    for packet in packets {
        write_packet(&mut output, image, options, &packet, tile)?;
    }
    // A.4.2 (PDF page 39): from the SOT marker to the end of the data.
    let length = tile_part_length(output.len() - tile_part)?;
    output[length_field..length_field + 4].copy_from_slice(&length.to_be_bytes());
    put_u16(&mut output, EOC);
    Ok(output)
}

/// Psot, whose 32 bits limit a tile-part to 2^32 - 1 bytes.
fn tile_part_length(bytes: usize) -> Result<u32> {
    u32::try_from(bytes).map_err(|_| GeneralEncodeError::SizeOverflow)
}

fn put_u16(output: &mut Vec<u8>, value: u16) {
    output.extend(value.to_be_bytes());
}

fn put_u32(output: &mut Vec<u8>, value: u32) {
    output.extend(value.to_be_bytes());
}

/// Write SOC, SIZ (A.5.1), COD (A.6.1), QCD (A.6.4) and, for each component
/// that differs from component 0, QCC (A.6.5).
fn write_main_header(
    output: &mut Vec<u8>,
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    quantization: &[Quantization<'_>],
) -> Result<()> {
    let components = image.components.len();
    let count = u16::try_from(components).map_err(|_| GeneralEncodeError::SizeOverflow)?;
    let levels = options.decomposition_levels;
    let default = quantization.first().ok_or(GeneralEncodeError::Internal {
        message: "an image without components was coded",
    })?;
    // At most 6 bytes and its quantisation in every component's QCC, 3 bytes
    // in its SIZ entry, and under 128 bytes besides.
    let values: usize = quantization
        .iter()
        .map(|quantization| usize::from(quantization.marker_bytes(levels)))
        .sum();
    reserve(output, 128 + 9 * components + values)?;

    put_u16(output, SOC);

    put_u16(output, SIZ);
    put_u16(output, 38 + 3 * count);
    put_u16(output, 0); // Rsiz: no capability beyond Part 1
    for size in [image.width, image.height] {
        put_u32(output, size);
    }
    for origin in [0, 0] {
        put_u32(output, origin);
    }
    for tile_size in [image.width, image.height] {
        put_u32(output, tile_size);
    }
    for tile_origin in [0, 0] {
        put_u32(output, tile_origin);
    }
    put_u16(output, count);
    for component in image.components {
        output.extend([
            (component.bits_per_sample - 1) | (u8::from(component.signed) << 7),
            component.horizontal_separation,
            component.vertical_separation,
        ]);
    }

    put_u16(output, COD);
    put_u16(output, 12);
    output.push(0); // Scod: maximum precincts, no SOP or EPH
    output.push(match options.progression {
        ProgressionOrder::Lrcp => 0,
        ProgressionOrder::Rlcp => 1,
        ProgressionOrder::Rpcl => 2,
        ProgressionOrder::Pcrl => 3,
        ProgressionOrder::Cprl => 4,
    });
    put_u16(output, 1); // layers
    output.extend([
        u8::from(options.component_transform),
        levels,
        options.code_block_exponents.0 - 2,
        options.code_block_exponents.1 - 2,
        0,                                                          // code-block style
        u8::from(image.components[0].quantization.is_reversible()), // 9-7 or 5-3
    ]);

    put_u16(output, QCD);
    put_u16(output, 2 + default.marker_bytes(levels));
    put_quantization(output, levels, default);

    let wide_index = components >= 257;
    for (index, quantization) in (0_u16..).zip(quantization) {
        if quantization == default {
            continue;
        }
        put_u16(output, QCC);
        put_u16(
            output,
            3 + u16::from(wide_index) + quantization.marker_bytes(levels),
        );
        if wide_index {
            put_u16(output, index);
        } else {
            output.push(index as u8);
        }
        put_quantization(output, levels, quantization);
    }
    Ok(())
}

/// Write Sqcd and SPqcd (Tables A.28 to A.30, PDF page 53).
fn put_quantization(output: &mut Vec<u8>, levels: u8, quantization: &Quantization<'_>) {
    let guard_bits = quantization.guard_bits << 5;
    let steps = &quantization.steps;
    let packed = |step: IrreversibleQuantizationStep| {
        ((u16::from(step.exponent) << 11) | step.mantissa).to_be_bytes()
    };
    match steps {
        Steps::Reversible { .. } => {
            output.push(guard_bits);
            output.extend(steps.every(levels).map(|step| step.exponent << 3));
        }
        Steps::Derived(step) => {
            output.push(guard_bits | 1);
            output.extend(packed(*step));
        }
        Steps::Expounded(_) => {
            output.push(guard_bits | 2);
            output.extend(steps.every(levels).flat_map(packed));
        }
    }
}

/// Write one packet: its header and its code-blocks' bytes (B.9 and B.10).
fn write_packet(
    output: &mut Vec<u8>,
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    packet: &Packet,
    tile: &CodedTile<'_>,
) -> Result<()> {
    let component = &image.components[usize::from(packet.component)];
    let geometry = tile_component(image, options, component);
    let mut next = packet.first_block;
    let mut bands: [PrecinctBand<'_>; 3] = core::array::from_fn(|_| PrecinctBand {
        columns: 0,
        blocks: &[],
    });
    for (slot, band) in bands.iter_mut().zip(geometry.bands(packet.resolution)) {
        let cells = geometry
            .code_blocks(packet.resolution, packet.precinct, &band)
            .cells;
        let columns = to_usize(cells.width())?;
        let end = next + columns * to_usize(cells.height())?;
        *slot = PrecinctBand {
            columns,
            blocks: tile
                .blocks
                .get(next..end)
                .ok_or(GeneralEncodeError::Internal {
                    message: "a packet names code-blocks that were not coded",
                })?,
        };
        next = end;
    }
    let blocks = &tile.blocks[packet.first_block..next];
    let body: usize = blocks.iter().map(|block| block.length as usize).sum();
    // A code-block's share of the header is under 40 bytes: two tag-tree
    // paths of at most 31 zeros and a one a node, amortised over the leaves,
    // its passes and its length.
    reserve(output, body + 40 * blocks.len() + 16)?;
    write_packet_header(output, &bands)?;
    for block in blocks.iter().filter(|block| block.passes > 0) {
        output.extend_from_slice(&tile.data[block.offset..][..block.length as usize]);
    }
    Ok(())
}

#[cfg(test)]
#[path = "general_encode/tests.rs"]
mod tests;
