//! The general JPEG 2000 Part 1 encoder.
//!
//! [`encode`] writes a raw codestream from caller-described component planes,
//! by construct rather than by profile. It writes one quality layer, for any
//! component count, sampling, precision from 1 to [`MAX_PRECISION`] bits and
//! signedness, image and tile origin, tile grid, 0 to 32 decompositions,
//! every precinct and code-block size and all five progressions, with or
//! without the component transform, each tile in one tile-part or several.
//! Each component's [`GeneralEncodeQuantization`] chooses between the
//! reversible 5-3 transform, which decodes to the samples given, and the
//! irreversible 9-7 transform with step sizes the caller sets.
//! [`encode_with_markers`] adds progression order changes, comments, and the
//! markers that point to packets or gather their headers.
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
mod markers;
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
use geometry::{Band, Orientation, Rect, TileComponent, TileGrid};
use markers::{Schedule, Schedules, Series, put_comments, put_progression_changes};
use packet::{CodedBlock, PrecinctBand, write_packet_header};

pub use markers::{
    GeneralEncodeComment, GeneralEncodeMarkers, GeneralEncodePacketHeaders,
    GeneralEncodeTileProgression, GeneralEncodeVolume, MAX_COMMENT_BYTES,
};

/// The most components a codestream may have (Table A.9, PDF page 42).
pub const MAX_COMPONENTS: usize = 16_384;
/// The widest component precision encoded, in bits. The reversible transform
/// of a wider one can need more than [`MAX_MAGNITUDE_BITPLANES`].
pub const MAX_PRECISION: u8 = 27;
/// The most magnitude bit-planes a sub-band may declare, as the general
/// decoder admits.
pub const MAX_MAGNITUDE_BITPLANES: u8 = 30;
/// The most tiles an image may have (Table A.5, PDF page 40).
pub const MAX_TILES: u64 = 65_535;
/// The most tiles times components, as the general decoder admits.
pub const MAX_TILE_COMPONENTS: u64 = 1 << 22;
/// The most tile-parts a tile may have (Table A.5, PDF page 40).
pub const MAX_TILE_PARTS: u64 = 255;
/// The most packets in one tile, as the general decoder admits.
pub const MAX_PACKETS: u64 = 1 << 22;
/// The most code-blocks in one sub-band of a tile, as the general decoder
/// admits.
pub const MAX_SUBBAND_CODE_BLOCKS: u64 = 1 << 20;

const MAX_DECOMPOSITION_LEVELS: u8 = 32;
/// Guard bits written when the caller names none and the sub-bands leave room
/// for them. Two hold any input: E.2 (PDF page 131) calls one and two
/// typical, and both filters' worst-case gains stay below what two provide,
/// at the edges of a tile as inside it.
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
    /// Guard bits, 0 to 7, or `None` for the encoder's choice: two, which
    /// hold any input, or one or none where the sub-bands lack the room. A
    /// sub-band has its exponent plus the guard bits less one magnitude
    /// bit-planes (equation E-2, PDF page 129), which must be 1 to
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

/// The image to encode: its area on the reference grid and its components.
///
/// A component has a sample at each multiple of its separations inside the
/// area, so its own columns run from `origin.0` to `origin.0 + width`, each
/// divided by the horizontal separation and rounded up (equation B-1, PDF
/// page 80), and its rows likewise. With an origin of zero that is `width`
/// over the separation, rounded up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeImage<'a> {
    /// Reference-grid width of the image area.
    pub width: u32,
    /// Reference-grid height of the image area.
    pub height: u32,
    /// Column and row of the area's first point on the reference grid. The
    /// area must end at or before 2^32 - 1, and every component must have a
    /// sample in it.
    pub origin: (u32, u32),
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
            origin: (0, 0),
            components,
        }
    }

    /// Returns this image with its area moved to start at column `x` and row
    /// `y` of the reference grid.
    #[must_use]
    pub const fn with_origin(mut self, x: u32, y: u32) -> Self {
        self.origin = (x, y);
        self
    }
}

/// Where a tile's packets divide into tile-parts. The packets keep their
/// order, so a division puts one resolution level or component in one
/// tile-part only where the progression keeps its packets together. A tile
/// may have at most [`MAX_TILE_PARTS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeTileParts {
    /// Nowhere: each tile is one tile-part.
    Single,
    /// Wherever a packet's resolution level differs from the last one's.
    ByResolution,
    /// Wherever a packet's component differs from the last one's.
    ByComponent,
}

/// The precinct exponents of a codestream that declares none (Table A.13,
/// PDF page 47): precincts of 2^15 samples a side at every resolution level.
pub const MAXIMUM_PRECINCTS: [(u8, u8); 33] = [(15, 15); 33];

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
    /// Tile width and height on the reference grid, or `None` for one tile
    /// that ends with the image.
    pub tile_size: Option<(u32, u32)>,
    /// Column and row of the tile grid's corner. It must not be past the
    /// image's origin, and the first tile must reach beyond that origin
    /// (equations B-3 and B-4, PDF page 81).
    pub tile_origin: (u32, u32),
    /// Base-2 logarithms of the precinct width and height for each resolution
    /// level from the lowest, each 1 to 15, or 0 at the lowest level alone.
    /// Those past `decomposition_levels` are not used. A precinct limits the
    /// code-blocks in it: to its own size at the lowest level, and to half
    /// its width and height above (equations B-17 and B-18, PDF page 87).
    pub precinct_exponents: [(u8, u8); 33],
    /// How each tile divides into tile-parts.
    pub tile_parts: GeneralEncodeTileParts,
}

impl Default for GeneralEncodeOptions {
    /// Five decompositions, 64 by 64 code-blocks, layer-resolution-component-
    /// position order, no component transform, one tile in one tile-part and
    /// precincts of the maximum size.
    fn default() -> Self {
        Self {
            decomposition_levels: 5,
            code_block_exponents: (6, 6),
            progression: ProgressionOrder::Lrcp,
            component_transform: false,
            tile_size: None,
            tile_origin: (0, 0),
            precinct_exponents: MAXIMUM_PRECINCTS,
            tile_parts: GeneralEncodeTileParts::Single,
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

    /// Returns these options with tiles of `width` by `height` grid points.
    #[must_use]
    pub const fn with_tile_size(mut self, width: u32, height: u32) -> Self {
        self.tile_size = Some((width, height));
        self
    }

    /// Returns these options with `tile_origin` replaced.
    #[must_use]
    pub const fn with_tile_origin(mut self, x: u32, y: u32) -> Self {
        self.tile_origin = (x, y);
        self
    }

    /// Returns these options with `precinct_exponents` replaced.
    #[must_use]
    pub const fn with_precinct_exponents(mut self, exponents: [(u8, u8); 33]) -> Self {
        self.precinct_exponents = exponents;
        self
    }

    /// Returns these options with `tile_parts` replaced.
    #[must_use]
    pub const fn with_tile_parts(mut self, tile_parts: GeneralEncodeTileParts) -> Self {
        self.tile_parts = tile_parts;
        self
    }

    /// The precinct exponents of the resolution levels in use.
    fn precincts(&self) -> &[(u8, u8)] {
        &self.precinct_exponents[..=usize::from(self.decomposition_levels)]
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
    /// A sample does not fit its component's precision and signedness. `x`
    /// and `y` count from the start of the component's plane.
    SampleOutOfRange { component: u16, x: u32, y: u32 },
    /// A component's coefficients need more magnitude bit-planes than its
    /// guard bits provide. When the encoder chooses those, this arises only
    /// where [`MAX_MAGNITUDE_BITPLANES`] leave no room for two. Without
    /// quantisation that is in [`MAX_PRECISION`]-bit components under the
    /// component transform, at the far extremes of their range; they encode
    /// without that transform. With it, a step whose exponent is 30 or 31 can
    /// be too fine for the coefficients.
    MagnitudeOverflow { component: u16 },
    /// The image needs more of a counted resource than this encoder admits.
    /// `requested` is the whole image's count of tiles or tile-components, or
    /// the count in the first tile, sub-band, tile-part, header or marker
    /// segment over the limit.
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

/// Encode an image as a raw Part 1 codestream, without optional markers.
///
/// The output depends on the arguments alone. Working storage holds one
/// component of one tile, or components 0 to 2 of it together under the
/// component transform, and one tile's coded data besides the output;
/// `docs/general-encode.md` gives the sizes.
///
/// # Errors
/// Refuses parameters outside [`GeneralEncodeImage`] and
/// [`GeneralEncodeOptions`]'s documented ranges, short planes and images over
/// a limit before allocating working storage, then samples outside their
/// declared precision and coefficients outside their bit-planes. Returns no
/// partial codestream.
pub fn encode(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> Result<Vec<u8>> {
    encode_with_markers(image, options, &GeneralEncodeMarkers::default())
}

/// Encode an image as [`encode`] does, with the progression order changes and
/// optional markers that `markers` names.
///
/// # Errors
/// As [`encode`], and refuses markers outside [`GeneralEncodeMarkers`]'s
/// documented ranges and volumes that leave out a packet, before allocating
/// working storage. The room in TLM, PPM and PPT marker segments depends on
/// the coded data, so a codestream that needs more is refused as
/// [`GeneralEncodeError::LimitExceeded`] once that is known.
pub fn encode_with_markers(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<Vec<u8>> {
    check_options(options)?;
    let grid = check_grid(image, options)?;
    markers.check(image.components.len(), grid.count())?;
    check_components(image, options, markers, &grid)?;
    let mut schedules = Schedules::new(
        markers,
        image.components.len(),
        usize::from(options.decomposition_levels) + 1,
    )?;
    check_packets(image, options, &mut schedules, &grid)?;
    write_codestream(image, options, markers, &mut schedules, &grid)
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

fn check_limit(resource: &'static str, requested: u64, limit: u64) -> Result<()> {
    if requested > limit {
        return Err(GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        });
    }
    Ok(())
}

/// The ranges of Tables A.15, A.18 and A.21 (PDF pages 48 and 49).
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
    let [lowest, higher @ ..] = options.precincts() else {
        return Err(GeneralEncodeError::Internal {
            message: "there is always a lowest resolution level",
        });
    };
    if lowest.0 > 15
        || lowest.1 > 15
        || higher
            .iter()
            .any(|(x, y)| !(1..=15).contains(x) || !(1..=15).contains(y))
    {
        return Err(invalid(
            "precinct_exponents",
            "each exponent must be 1 to 15, or 0 at the lowest resolution level",
        ));
    }
    Ok(())
}

/// Check the image area and its tiles, before the components that both count.
fn check_grid(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> Result<TileGrid> {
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
    let (x, y) = image.origin;
    let (Some(right), Some(bottom)) = (x.checked_add(image.width), y.checked_add(image.height))
    else {
        return Err(invalid(
            "image origin",
            "the image must end within the largest reference grid, 2^32 - 1",
        ));
    };
    let (tile_x, tile_y) = options.tile_origin;
    if tile_x > x || tile_y > y {
        return Err(invalid(
            "tile_origin",
            "the tile grid must not start past the image",
        ));
    }
    let tile_size = options
        .tile_size
        .unwrap_or((right - tile_x, bottom - tile_y));
    if tile_size.0 == 0 || tile_size.1 == 0 {
        return Err(invalid("tile_size", "a tile must not be empty"));
    }
    if tile_size.0 <= x - tile_x || tile_size.1 <= y - tile_y {
        return Err(invalid(
            "tile_origin",
            "the first tile must hold part of the image",
        ));
    }
    let grid = TileGrid {
        image: Rect {
            x0: x.into(),
            y0: y.into(),
            x1: right.into(),
            y1: bottom.into(),
        },
        tile_size: (tile_size.0.into(), tile_size.1.into()),
        tile_origin: (tile_x.into(), tile_y.into()),
    };
    check_limit("tiles", grid.count(), MAX_TILES)?;
    check_limit(
        "tile-components",
        grid.count() * image.components.len() as u64,
        MAX_TILE_COMPONENTS,
    )?;
    Ok(grid)
}

/// Component indices of an admitted image, with their components.
fn numbered<'a>(
    image: &GeneralEncodeImage<'a>,
) -> impl Iterator<Item = (u16, &'a GeneralEncodeComponent<'a>)> {
    (0_u16..).zip(image.components)
}

fn check_components(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    grid: &TileGrid,
) -> Result<()> {
    let positional = markers
        .progressions()
        .chain([options.progression])
        .any(|order| matches!(order, ProgressionOrder::Rpcl | ProgressionOrder::Pcrl));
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
        if positional && !(x.is_power_of_two() && y.is_power_of_two()) {
            // B.12.1.3 and B.12.1.4 (PDF page 97).
            return refuse(
                "separation",
                "RPCL and PCRL need power-of-two sampling separations",
            );
        }
        let rect = grid.image.sampled(component.separation());
        if rect.is_empty() {
            return refuse("separation", "no sample of the component is in the image");
        }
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

fn tile_component(
    tile: Rect,
    options: &GeneralEncodeOptions,
    component: &GeneralEncodeComponent<'_>,
) -> TileComponent {
    TileComponent {
        rect: tile.sampled(component.separation()),
        levels: options.decomposition_levels,
        code_block: options.code_block_exponents,
        precincts: options.precinct_exponents,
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

/// Check every tile's counts of code-blocks, packets and tile-parts, and that
/// its schedule places every packet.
fn check_packets(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    schedules: &mut Schedules<'_>,
    grid: &TileGrid,
) -> Result<()> {
    for (tile, index) in grid.tiles().zip(0_u16..) {
        let schedule = schedules.tile(index)?;
        if options.tile_parts == GeneralEncodeTileParts::Single {
            count_packets(image, options, schedule, tile)?;
        } else {
            let packets = plan_packets(image, options, schedule, tile)?;
            let count = tile_parts(options, &packets).count() as u64;
            check_limit("tile-parts", count, MAX_TILE_PARTS)?;
        }
    }
    Ok(())
}

/// Count a tile's packets, checking that number, each sub-band's code-blocks
/// and that the schedule places every packet. An empty resolution level has no
/// packets (B.6, PDF page 86).
fn count_packets(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    schedule: Option<&Schedule>,
    tile: Rect,
) -> Result<u64> {
    // One precinct a sample can saturate the count, which is then over the
    // limit all the same.
    let mut count = 0_u64;
    for (index, component) in numbered(image) {
        let geometry = tile_component(tile, options, component);
        for resolution in 0..=geometry.levels {
            let precincts = geometry.precincts(resolution);
            if !precincts.is_empty()
                && schedule.is_some_and(|schedule| schedule.volume(index, resolution).is_none())
            {
                // B.12.2 (PDF page 98).
                return Err(GeneralEncodeError::InvalidParameter {
                    parameter: "volumes",
                    component: Some(index),
                    message: "progression order volumes must cover every packet of a tile",
                });
            }
            count = count.saturating_add(precincts.width().saturating_mul(precincts.height()));
            for band in geometry.bands(resolution) {
                check_limit(
                    "code-blocks in a sub-band",
                    geometry.band_code_blocks(resolution, &band),
                    MAX_SUBBAND_CODE_BLOCKS,
                )?;
            }
        }
    }
    check_limit("packets", count, MAX_PACKETS)?;
    Ok(count)
}

/// List a tile's packets in codestream order, volume by volume where there is
/// a schedule, making the checks of [`count_packets`] first.
fn plan_packets(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    schedule: Option<&Schedule>,
    tile: Rect,
) -> Result<Vec<Packet>> {
    let count = count_packets(image, options, schedule, tile)?;
    let mut packets = Vec::new();
    reserve(&mut packets, to_usize(count)?)?;
    let mut first_block = 0_usize;
    for (index, component) in numbered(image) {
        let geometry = tile_component(tile, options, component);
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
                        (tile.x0, tile.y0),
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
    packets.sort_unstable_by_key(|packet| {
        let (volume, progression) = schedule
            .and_then(|schedule| schedule.volume(packet.component, packet.resolution))
            .unwrap_or((0, options.progression));
        (volume, packet.order(progression))
    });
    Ok(packets)
}

/// The packets of each of a tile's tile-parts. A tile without packets still
/// has one, which A.4.2 (PDF page 39) needs to name the tile.
fn tile_parts<'a>(
    options: &GeneralEncodeOptions,
    packets: &'a [Packet],
) -> impl Iterator<Item = &'a [Packet]> {
    let division = options.tile_parts;
    packets
        .is_empty()
        .then_some(packets)
        .into_iter()
        .chain(packets.chunk_by(move |last, next| match division {
            GeneralEncodeTileParts::Single => true,
            GeneralEncodeTileParts::ByResolution => last.resolution == next.resolution,
            GeneralEncodeTileParts::ByComponent => last.component == next.component,
        }))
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

impl<'a> Quantization<'a> {
    /// An admitted component's quantisation, with the guard bits the caller
    /// set or else those preferred, as near as the sub-bands allow.
    fn new(
        index: u16,
        component: &GeneralEncodeComponent<'a>,
        options: &GeneralEncodeOptions,
    ) -> Self {
        let steps = Steps::new(index, component, options);
        let allowed = steps.guard_bit_range(options.decomposition_levels);
        let preferred = PREFERRED_GUARD_BITS.min(*allowed.end());
        Self {
            guard_bits: component
                .guard_bits
                .unwrap_or(preferred.max(*allowed.start())),
            steps,
        }
    }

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

    /// Whether every sub-band of `plane` fits its bit-planes.
    fn holds(&self, geometry: &TileComponent, plane: &[i32], stride: usize) -> Result<bool> {
        for resolution in 0..=geometry.levels {
            for band in geometry.bands(resolution) {
                if band.rect.is_empty() {
                    continue;
                }
                let magnitudes = band_rows(&band, band.rect, plane, stride)?
                    .flatten()
                    .fold(0, |bits, coefficient| bits | coefficient.unsigned_abs());
                let needed = u32::BITS - magnitudes.leading_zeros();
                if needed > self.bitplanes(resolution, band.orientation).into() {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// The coded data of a tile, in component, resolution, precinct, sub-band and
/// code-block order whatever the progression.
#[derive(Default)]
struct CodedTile {
    blocks: Vec<CodedBlock>,
    data: Vec<u8>,
}

/// Storage used again from tile-component to tile-component.
#[derive(Default)]
struct Workspace {
    lines: Vec<i32>,
    real_lines: Vec<f64>,
    tier1: CodeBlockEncodeScratch,
}

/// Code a tile in place of whatever `coded` held.
fn code_tile(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    grid: &TileGrid,
    tile: Rect,
    workspace: &mut Workspace,
    coded: &mut CodedTile,
) -> Result<()> {
    coded.blocks.clear();
    coded.data.clear();
    // Admission lets no image mix the two transforms.
    let reversible = image.components[0].quantization.is_reversible();
    let transformed = if options.component_transform { 3 } else { 0 };
    if options.component_transform && reversible {
        let mut planes = [Vec::new(), Vec::new(), Vec::new()];
        for (plane, part) in planes.iter_mut().zip(parts(image, options, tile)) {
            *plane = load_plane(grid, &part)?;
        }
        let [red, green, blue] = &mut planes;
        forward_reversible_color_transform(red, green, blue)?;
        for (part, plane) in parts(image, options, tile).zip(planes) {
            code_reversible(&part, plane, workspace, coded)?;
        }
    } else if options.component_transform {
        let mut planes = [Vec::new(), Vec::new(), Vec::new()];
        for (plane, part) in planes.iter_mut().zip(parts(image, options, tile)) {
            *plane = widen(load_plane(grid, &part)?)?;
        }
        let [red, green, blue] = &mut planes;
        forward_irreversible_color_transform_f64(red, green, blue)?;
        for (part, plane) in parts(image, options, tile).zip(planes) {
            code_irreversible(&part, plane, workspace, coded)?;
        }
    }
    for part in parts(image, options, tile).skip(transformed) {
        let plane = load_plane(grid, &part)?;
        if reversible {
            code_reversible(&part, plane, workspace, coded)?;
        } else {
            code_irreversible(&part, widen(plane)?, workspace, coded)?;
        }
    }
    Ok(())
}

/// One component of a tile, with how it is coded.
struct Part<'a> {
    index: u16,
    component: &'a GeneralEncodeComponent<'a>,
    geometry: TileComponent,
    quantization: Quantization<'a>,
}

fn parts<'a>(
    image: &GeneralEncodeImage<'a>,
    options: &GeneralEncodeOptions,
    tile: Rect,
) -> impl Iterator<Item = Part<'a>> {
    numbered(image).map(move |(index, component)| Part {
        index,
        component,
        geometry: tile_component(tile, options, component),
        quantization: Quantization::new(index, component, options),
    })
}

/// Read a tile-component's samples, shifting unsigned ones to be symmetric
/// about zero (G.1, PDF page 153).
fn load_plane(grid: &TileGrid, part: &Part<'_>) -> Result<Vec<i32>> {
    let component = part.component;
    let whole = grid.image.sampled(component.separation());
    let rect = part.geometry.rect;
    let mut plane = Vec::new();
    if rect.is_empty() {
        return Ok(plane);
    }
    let (width, height) = (to_usize(rect.width())?, to_usize(rect.height())?);
    reserve(
        &mut plane,
        width
            .checked_mul(height)
            .ok_or(GeneralEncodeError::SizeOverflow)?,
    )?;
    let sample_bytes = component.sample_bytes();
    // Admission measured the whole plane, so nothing inside it overflows.
    let first_column = to_usize(rect.x0 - whole.x0)?;
    let first_row = to_usize(rect.y0 - whole.y0)?;
    let half = 1_i32 << (component.bits_per_sample - 1);
    let sign_shift = 32 - 8 * sample_bytes as u32;
    for (y, row) in (first_row..).zip(
        component
            .samples
            .chunks(component.stride_bytes)
            .skip(first_row)
            .take(height),
    ) {
        let row = &row[first_column * sample_bytes..][..width * sample_bytes];
        for (x, bytes) in (first_column..).zip(row.chunks(sample_bytes)) {
            let mut word = [0; 4];
            word[..sample_bytes].copy_from_slice(bytes);
            let stored = i32::from_le_bytes(word);
            let shifted = if component.signed {
                (stored << sign_shift) >> sign_shift
            } else {
                stored.wrapping_sub(half)
            };
            if !(-half..half).contains(&shifted) {
                // A plane has at most 2^32 - 1 columns and rows.
                return Err(GeneralEncodeError::SampleOutOfRange {
                    component: part.index,
                    x: x as u32,
                    y: y as u32,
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

fn code_reversible(
    part: &Part<'_>,
    mut plane: Vec<i32>,
    workspace: &mut Workspace,
    coded: &mut CodedTile,
) -> Result<()> {
    let stride = to_usize(part.geometry.rect.width())?;
    forward_wavelet(&part.geometry, &mut plane, stride, &mut workspace.lines)?;
    code_coefficients(part, &plane, stride, &mut workspace.tier1, coded)
}

fn code_irreversible(
    part: &Part<'_>,
    mut plane: Vec<f64>,
    workspace: &mut Workspace,
    coded: &mut CodedTile,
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
    code_coefficients(part, &coefficients, stride, &mut workspace.tier1, coded)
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
                .quantization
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

/// Code the code-blocks of one tile-component's coefficients.
fn code_coefficients(
    part: &Part<'_>,
    plane: &[i32],
    stride: usize,
    scratch: &mut CodeBlockEncodeScratch,
    coded: &mut CodedTile,
) -> Result<()> {
    let geometry = &part.geometry;
    if !part.quantization.holds(geometry, plane, stride)? {
        return Err(GeneralEncodeError::MagnitudeOverflow {
            component: part.index,
        });
    }
    for resolution in 0..=geometry.levels {
        for precinct in raster(geometry.precincts(resolution)) {
            for band in geometry.bands(resolution) {
                let blocks = geometry.code_blocks(resolution, precinct, &band);
                let count = blocks.cells.width() * blocks.cells.height();
                reserve(&mut coded.blocks, to_usize(count)?)?;
                for block in blocks.iter() {
                    let block = code_block(
                        &band,
                        block,
                        part.quantization.bitplanes(resolution, band.orientation),
                        plane,
                        stride,
                        scratch,
                        &mut coded.data,
                    )?;
                    coded.blocks.push(block);
                }
            }
        }
    }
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
    for area in level_areas(geometry) {
        let area @ [x0, y0, width, height] = area?;
        let config = Reversible53Config {
            width,
            height,
            stride,
            edges: Reversible53Edges::from_tile_origin(x0, y0, width, height),
            sample_range: ComponentSampleRange::signed(32),
        };
        grow(lines, config.scratch_len())?;
        with_lone_samples_doubled(
            area,
            plane,
            stride,
            |sample| *sample *= 2,
            |plane| forward_reversible_5_3(plane, config, lines),
        )?;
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
    for area in level_areas(geometry) {
        let area @ [x0, y0, width, height] = area?;
        let config = Irreversible97Config {
            width,
            height,
            stride,
            edges: Irreversible97Edges::from_tile_origin(x0, y0, width, height),
        };
        grow(lines, config.scratch_len())?;
        with_lone_samples_doubled(
            area,
            plane,
            stride,
            |sample| *sample *= 2.0,
            |plane| forward_irreversible_9_7_f64(plane, config, lines),
        )?;
    }
    Ok(())
}

/// Split one level with `split`, which transforms columns and then rows
/// (F.4.2, PDF page 145) but leaves a line of one sample as it is. At an odd
/// coordinate that sample is a high-pass coefficient of twice its value
/// (F.4.6, PDF page 150), which this makes it: before the split where the
/// columns are such lines, after it where the rows are.
fn with_lone_samples_doubled<T>(
    [x0, y0, width, height]: [usize; 4],
    plane: &mut [T],
    stride: usize,
    double: impl Fn(&mut T),
    split: impl FnOnce(&mut [T]) -> core::result::Result<(), TransformError>,
) -> Result<()> {
    if height == 1 && !y0.is_multiple_of(2) {
        plane[..width].iter_mut().for_each(&double);
    }
    split(plane)?;
    if width == 1 && !x0.is_multiple_of(2) {
        plane
            .iter_mut()
            .step_by(stride)
            .take(height)
            .for_each(&double);
    }
    Ok(())
}

/// Origin, width and height of what each level splits, from the finest, as
/// long as there is anything: the low-pass band of one sample at an odd
/// coordinate is empty.
fn level_areas(geometry: &TileComponent) -> impl Iterator<Item = Result<[usize; 4]>> {
    let rect = geometry.rect;
    (0..geometry.levels)
        .map(move |level| rect.reduced(level))
        .take_while(|area| !area.is_empty())
        .map(|area| {
            Ok([
                to_usize(area.x0)?,
                to_usize(area.y0)?,
                to_usize(area.width())?,
                to_usize(area.height())?,
            ])
        })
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
const SOP: u16 = 0xff91;
const EPH: u16 = 0xff92;
const SOD: u16 = 0xff93;
const EOC: u16 = 0xffd9;

fn write_codestream(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    schedules: &mut Schedules<'_>,
    grid: &TileGrid,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    write_main_header(&mut output, image, options, markers, grid)?;
    let main_header_end = output.len();
    let mut workspace = Workspace::default();
    let mut coded = CodedTile::default();
    let mut index = PacketIndex::default();
    for (tile, number) in grid.tiles().zip(0_u16..) {
        code_tile(image, options, grid, tile, &mut workspace, &mut coded)?;
        let packets = plan_packets(image, options, schedules.tile(number)?, tile)?;
        let tile = Tile {
            image,
            options,
            markers,
            tile,
            number,
            coded: &coded,
        };
        tile.write(&packets, &mut index, &mut output)?;
    }
    let mut pointers = Vec::new();
    if markers.tile_part_lengths {
        markers::put_tile_part_lengths(&mut pointers, &index.tile_parts)?;
    }
    index.main_headers.put_main_packet_headers(&mut pointers)?;
    insert(&mut output, main_header_end, &pointers)?;
    reserve(&mut output, 2)?;
    put_u16(&mut output, EOC);
    Ok(output)
}

/// Insert `bytes` at `place`, moving what follows within the same storage.
fn insert(output: &mut Vec<u8>, place: usize, bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let end = output.len();
    reserve(output, bytes.len())?;
    output.resize(end + bytes.len(), 0);
    output.copy_within(place..end, place + bytes.len());
    output[place..][..bytes.len()].copy_from_slice(bytes);
    Ok(())
}

/// What the tile-parts written so far leave for headers to hold.
#[derive(Default)]
struct PacketIndex {
    /// Tile and Psot of every tile-part, when TLM asks for them.
    tile_parts: Vec<(u16, u32)>,
    /// Packet headers for PPM.
    main_headers: Series,
    /// Packet headers, and lengths for PLT, of one tile-part.
    headers: Series,
    lengths: Series,
}

/// A coded tile, with what its tile-parts are written from.
struct Tile<'a> {
    image: &'a GeneralEncodeImage<'a>,
    options: &'a GeneralEncodeOptions,
    markers: &'a GeneralEncodeMarkers<'a>,
    tile: Rect,
    number: u16,
    coded: &'a CodedTile,
}

impl Tile<'_> {
    /// Write the tile-parts that divide `packets`.
    fn write(
        &self,
        packets: &[Packet],
        index: &mut PacketIndex,
        output: &mut Vec<u8>,
    ) -> Result<()> {
        let markers = self.markers;
        let count = u8::try_from(tile_parts(self.options, packets).count())
            .map_err(|_| GeneralEncodeError::SizeOverflow)?;
        reserve(output, self.coded.data.len())?;
        let mut first_packet = 0_usize;
        for (packets, part) in tile_parts(self.options, packets).zip(0_u8..) {
            self.write_headers(packets, index)?;
            let start = output.len();
            reserve(output, 12)?;
            put_u16(output, SOT);
            put_u16(output, 10);
            put_u16(output, self.number); // Isot
            let length_field = output.len();
            put_u32(output, 0); // Psot, below
            output.extend([part, count]); // TPsot and TNsot
            if part == 0 {
                let volumes = markers.tile_volumes(self.number).unwrap_or_default();
                put_progression_changes(output, volumes, self.image.components.len())?;
            }
            index.lengths.put_packet_lengths(output)?;
            match markers.packet_headers {
                GeneralEncodePacketHeaders::BitStream => {}
                GeneralEncodePacketHeaders::MainHeader => {
                    index.main_headers.push_tile_part(&index.headers)?;
                }
                GeneralEncodePacketHeaders::TilePartHeaders => {
                    index.headers.put_tile_part_packet_headers(output)?;
                }
            }
            reserve(output, 2)?;
            put_u16(output, SOD);
            for (packet, number) in packets.iter().zip(0..) {
                // Packets count from 0 in the tile, modulo 2^16 (Table A.40,
                // PDF page 61).
                self.write_packet(
                    output,
                    packet,
                    (first_packet + number) as u16,
                    index.headers.item(number),
                )?;
            }
            first_packet += packets.len();
            // A.4.2 (PDF page 39): from the SOT marker to the end of the data.
            let length = tile_part_length(output.len() - start)?;
            output[length_field..length_field + 4].copy_from_slice(&length.to_be_bytes());
            if markers.tile_part_lengths {
                reserve(&mut index.tile_parts, 1)?;
                index.tile_parts.push((self.number, length));
            }
        }
        Ok(())
    }

    /// Write the headers of a tile-part's packets, and the packet lengths if
    /// PLT asks for them, in place of whatever the index held of either.
    fn write_headers(&self, packets: &[Packet], index: &mut PacketIndex) -> Result<()> {
        index.headers.clear();
        index.lengths.clear();
        for packet in packets {
            let bands = self.bands(packet)?;
            let headers = &mut index.headers.bytes;
            let start = headers.len();
            // A code-block's share of the header is under 40 bytes: two
            // tag-tree paths of at most 31 zeros and a one a node, amortised
            // over the leaves, its passes and its length.
            let blocks: usize = bands.iter().map(|band| band.blocks.len()).sum();
            reserve(headers, 40 * blocks + 18)?;
            write_packet_header(headers, &bands)?;
            if self.markers.end_of_packet_header {
                put_u16(headers, EPH);
            }
            let mut length = headers.len() - start;
            index.headers.end_item()?;
            if self.markers.packet_lengths {
                if self.markers.packet_headers != GeneralEncodePacketHeaders::BitStream {
                    // A.7.3 (PDF page 59).
                    length = 0;
                }
                if self.markers.start_of_packet {
                    length += 6;
                }
                length += included(&bands)
                    .map(|block| block.length as usize)
                    .sum::<usize>();
                index.lengths.push_packet_length(length)?;
            }
        }
        Ok(())
    }

    /// Write what the bit stream holds of one packet: the SOP marker segment,
    /// the header and the code-blocks' bytes (A.8.1, B.9 and B.10).
    fn write_packet(
        &self,
        output: &mut Vec<u8>,
        packet: &Packet,
        number: u16,
        header: &[u8],
    ) -> Result<()> {
        let bands = self.bands(packet)?;
        let body: usize = included(&bands).map(|block| block.length as usize).sum();
        reserve(output, 6 + header.len() + body)?;
        if self.markers.start_of_packet {
            put_u16(output, SOP);
            put_u16(output, 4);
            put_u16(output, number);
        }
        if self.markers.packet_headers == GeneralEncodePacketHeaders::BitStream {
            output.extend_from_slice(header);
        }
        for block in included(&bands) {
            output.extend_from_slice(&self.coded.data[block.offset..][..block.length as usize]);
        }
        Ok(())
    }

    /// The code-blocks of a packet, by sub-band.
    fn bands(&self, packet: &Packet) -> Result<[PrecinctBand<'_>; 3]> {
        let component = &self.image.components[usize::from(packet.component)];
        let geometry = tile_component(self.tile, self.options, component);
        let mut next = packet.first_block;
        let mut bands = core::array::from_fn(|_| PrecinctBand {
            columns: 0,
            blocks: &[],
        });
        for (slot, band) in bands.iter_mut().zip(geometry.bands(packet.resolution)) {
            let cells = geometry
                .code_blocks(packet.resolution, packet.precinct, &band)
                .cells;
            let columns = to_usize(cells.width())?;
            let end = next + columns * to_usize(cells.height())?;
            *slot =
                PrecinctBand {
                    columns,
                    blocks: self.coded.blocks.get(next..end).ok_or(
                        GeneralEncodeError::Internal {
                            message: "a packet names code-blocks that were not coded",
                        },
                    )?,
                };
            next = end;
        }
        Ok(bands)
    }
}

/// The code-blocks of a packet that have data in it.
fn included<'a>(bands: &[PrecinctBand<'a>; 3]) -> impl Iterator<Item = &'a CodedBlock> {
    bands
        .each_ref()
        .into_iter()
        .flat_map(|band| band.blocks)
        .filter(|block| block.passes > 0)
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

/// Write SOC, SIZ (A.5.1), COD (A.6.1), QCD (A.6.4), for each component that
/// differs from component 0 QCC (A.6.5), and any POC and COM. TLM and PPM
/// follow once the tile-parts are written.
fn write_main_header(
    output: &mut Vec<u8>,
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    grid: &TileGrid,
) -> Result<()> {
    let components = image.components.len();
    let count = u16::try_from(components).map_err(|_| GeneralEncodeError::SizeOverflow)?;
    let levels = options.decomposition_levels;
    let quantization =
        || numbered(image).map(|(index, component)| Quantization::new(index, component, options));
    let default = quantization().next().ok_or(GeneralEncodeError::Internal {
        message: "an image without components was admitted",
    })?;
    // At most 6 bytes and its quantisation in every component's QCC, 3 bytes
    // in its SIZ entry, and under 128 bytes besides, 33 of them precincts.
    let values: usize = quantization()
        .map(|quantization| usize::from(quantization.marker_bytes(levels)))
        .sum();
    reserve(output, 128 + 9 * components + values)?;

    put_u16(output, SOC);

    put_u16(output, SIZ);
    put_u16(output, 38 + 3 * count);
    put_u16(output, 0); // Rsiz: no capability beyond Part 1
    let area = grid.image;
    for (x, y) in [
        (area.x1, area.y1),
        (area.x0, area.y0),
        grid.tile_size,
        grid.tile_origin,
    ] {
        for value in [x, y] {
            let value = u32::try_from(value).map_err(|_| GeneralEncodeError::SizeOverflow)?;
            put_u32(output, value);
        }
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
    // Table A.13 (PDF page 47): precinct sizes follow unless all are maximum.
    let precincts = if options.precincts() == &MAXIMUM_PRECINCTS[..=usize::from(levels)] {
        &[]
    } else {
        options.precincts()
    };
    put_u16(output, 12 + precincts.len() as u16);
    output.push(
        u8::from(!precincts.is_empty())
            | u8::from(markers.start_of_packet) << 1
            | u8::from(markers.end_of_packet_header) << 2,
    );
    output.push(progression_code(options.progression));
    put_u16(output, 1); // layers
    output.extend([
        u8::from(options.component_transform),
        levels,
        options.code_block_exponents.0 - 2,
        options.code_block_exponents.1 - 2,
        0,                                                          // code-block style
        u8::from(image.components[0].quantization.is_reversible()), // 9-7 or 5-3
    ]);
    // Table A.21 (PDF page 49).
    output.extend(precincts.iter().map(|(x, y)| (y << 4) | x));

    put_u16(output, QCD);
    put_u16(output, 2 + default.marker_bytes(levels));
    put_quantization(output, levels, &default);

    let wide_index = components >= 257;
    for (index, quantization) in (0_u16..).zip(quantization()) {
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
        put_quantization(output, levels, &quantization);
    }
    put_progression_changes(output, markers.progression_volumes, components)?;
    put_comments(output, markers.comments)
}

/// The progression orders of Table A.16 (PDF page 48).
fn progression_code(progression: ProgressionOrder) -> u8 {
    match progression {
        ProgressionOrder::Lrcp => 0,
        ProgressionOrder::Rlcp => 1,
        ProgressionOrder::Rpcl => 2,
        ProgressionOrder::Pcrl => 3,
        ProgressionOrder::Cprl => 4,
    }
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

#[cfg(test)]
#[path = "general_encode/tests.rs"]
mod tests;
