//! The general JPEG 2000 Part 1 encoder.
//!
//! [`encode`] writes a raw codestream from caller-described component planes,
//! by construct rather than by profile. It takes any component count,
//! sampling, precision from 1 to [`MAX_PRECISION`] bits and signedness, image
//! and tile origin, tile grid, 0 to 32 decompositions, every precinct and
//! code-block size, every classic code-block style and all five progressions,
//! with or without the component transform, each tile in one tile-part or
//! several. A component's code-blocks are the classic ones of Part 1, the
//! high-throughput (HT) ones of Part 15 or some of each, as its
//! [`GeneralEncodeBlockCoder`] says.
//! Each component's [`GeneralEncodeQuantization`] chooses between the
//! reversible 5-3 transform, which decodes to the samples given, and the
//! irreversible 9-7 transform with step sizes the caller sets, and its
//! [`GeneralEncodeCoding`] may differ from the other components'.
//! [`encode_with_markers`] adds progression order changes, quality layers by
//! coding passes, by size or by quality ([`GeneralEncodeLayers`]), comments,
//! and the markers that point to packets or gather their headers, and
//! [`encode_with_control`] limits, threads and a way to stop.
//!
//! `docs/general-encode.md` records the design, limits and staging. The
//! bounded encoders elsewhere in this crate keep their own code and output.
//!
//! Clauses and PDF pages cited in this module are those of
//! ISO/IEC 15444-1:2024, retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`. Those that name Part 15 are of
//! ISO/IEC 15444-15:2019.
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

mod arrays;
mod cinema;
mod decomposition;
mod decorrelation;
mod distortion;
mod execution;
mod geometry;
mod layers;
#[cfg(feature = "std")]
mod lines;
mod markers;
mod packet;
mod part2;
mod quality;
mod rate;
mod region;
mod sets;
mod trellis;
mod wavelet;

use alloc::vec::Vec;
use core::fmt;
use core::mem::size_of;
use core::ops::{Range, RangeInclusive};

use crate::ProgressionOrder;
use crate::ht::{
    HtCleanupBlockError, HtCleanupEncodeError, HtRefinementEncodeError, HtRefinementEncodeRequest,
    encode_ht_refinement_segment, try_encode_ht_cleanup_block,
};
use crate::tier1::{
    CodeBlockDimensions, CodeBlockDistortionScratch, CodeBlockEncodeCut, CodeBlockEncodeDetail,
    CodeBlockEncodePass, CodeBlockEncodeScratch, CodeBlockEncodeSpec, Subband, Tier1Error,
    encode_code_block_with_bypass_from,
};
use crate::transform::{
    ComponentSampleRange, Irreversible97Config, Irreversible97Edges, IrreversibleQuantizationStep,
    Reversible53Config, Reversible53Edges, TransformError, forward_irreversible_9_7_f64,
    forward_irreversible_color_transform_f64, forward_reversible_5_3,
    forward_reversible_color_transform,
};
use decomposition::{Shapes, SubBands};
use execution::{Charge, Execution, Queue, Store, THREAD_GRAIN, share};
use geometry::{Band, Orientation, Rect, SubBand, TileComponent, TileGrid};
use layers::{Contribution, Detail, Layers};
use markers::{Schedule, Schedules, Series, put_comments, put_progression_changes};
use packet::{CodedBlock, PrecinctBand, PrecinctHeaders, Segment};
use part2::Coded;
use rate::{RatedPass, Sizes};

pub use arrays::{
    GeneralEncodeArray, GeneralEncodeComponentCollection, GeneralEncodeComponentStage,
    component_depths,
};
pub use cinema::{GeneralEncodeFrameRate, GeneralEncodeProfile};
pub use decomposition::{
    GeneralEncodeDecomposition, GeneralEncodeIrreversibleKernel, GeneralEncodeKernel,
    GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep, GeneralEncodeSplit,
};
pub use decorrelation::{GeneralEncodeDecorrelation, decorrelation};
pub use execution::GeneralEncodeControl;
pub use layers::GeneralEncodeLayers;
pub use markers::{
    GeneralEncodeComment, GeneralEncodeMarkers, GeneralEncodePacketHeaders,
    GeneralEncodeTileProgression, GeneralEncodeVolume, MAX_COMMENT_BYTES,
};
pub use part2::{
    GeneralEncodeBypassStart, GeneralEncodeDcOffsets, GeneralEncodeDeadzone, GeneralEncodeGamma,
    GeneralEncodePart2, GeneralEncodePart2Component, GeneralEncodePointTable,
    GeneralEncodePointTransform,
};
pub use region::GeneralEncodeRegion;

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
/// Those of a component that may have HT code-blocks. Part 1 allows zero to
/// seven (Table A.28, PDF page 53). FFmpeg takes some HT blocks that use every
/// bit-plane their sub-band declares for damaged ones, and the third guard bit
/// leaves the topmost plane unused, for one more missing plane a block.
const PREFERRED_HT_GUARD_BITS: u8 = 3;
const MAX_GUARD_BITS: u8 = 7;

/// The size of a quantisation step, as the exponent and mantissa that the
/// codestream carries (Table A.30, PDF page 53).
///
/// For a component of `R` bits it stands for a step size of
/// `2^(R + g - exponent) * (1 + mantissa / 2048)` (equations E-3 and E-4, PDF
/// pages 129 and 130), where `g` is 0 in LL, 1 in HL and LH and 2 in HH. `R`
/// is the component's own precision with or without the component transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneralEncodeStep {
    exponent: u8,
    mantissa: u16,
}

impl GeneralEncodeStep {
    /// A step of an exponent of 0 to 31 and a mantissa of 0 to 2047, the
    /// values that their five and eleven bits hold.
    pub const fn new(
        exponent: u8,
        mantissa: u16,
    ) -> core::result::Result<Self, GeneralEncodeStepError> {
        if exponent > 31 {
            return Err(GeneralEncodeStepError::ExponentOutOfRange { exponent });
        }
        if mantissa > 0x7ff {
            return Err(GeneralEncodeStepError::MantissaOutOfRange { mantissa });
        }
        Ok(Self { exponent, mantissa })
    }

    /// The step for [`ScalarDerived`](GeneralEncodeQuantization::ScalarDerived)
    /// that is nearest to `size`, in sample values, for a component of
    /// `bits_per_sample` and `decomposition_levels`.
    ///
    /// `bits_per_sample` is the coded depth: that of the caller's samples, or
    /// what a point transform makes of it, or with component stages the depth
    /// that [`component_depths`] gives for the component.
    /// (`general_encode_component_depths` is its name in `emuella-j2k`.)
    ///
    /// `size` is that of the finest level before the gain of its sub-bands,
    /// which multiplies it by 2 or 4. Each coarser level has half the size of
    /// the one before (equations E-3 to E-5, PDF pages 129 and 130). An error
    /// of that size then counts for about as much in the image from any
    /// sub-band. Without decomposition, `size` is that of LL.
    ///
    /// ```
    /// use emuella_j2k_codestream::general_encode::GeneralEncodeStep;
    /// let step = GeneralEncodeStep::derived_for_size(0.5, 8, 5)?;
    /// assert_eq!((step.exponent(), step.mantissa()), (13, 0));
    /// # Ok::<(), emuella_j2k_codestream::general_encode::GeneralEncodeStepError>(())
    /// ```
    ///
    /// # Errors
    /// [`GeneralEncodeStepError::SizeOutOfRange`] when no exponent of 0 to 31
    /// gives the size to every level, or it is not a number above zero.
    pub const fn derived_for_size(
        size: f64,
        bits_per_sample: u8,
        decomposition_levels: u8,
    ) -> core::result::Result<Self, GeneralEncodeStepError> {
        const FRACTION_BITS: u32 = 52;
        // Smaller sizes than this, and so every subnormal number, are out of
        // range whatever the precision.
        if !(size > f64::MIN_POSITIVE && size < f64::MAX) {
            return Err(GeneralEncodeStepError::SizeOutOfRange);
        }
        let bits = size.to_bits();
        let mut power = (bits >> FRACTION_BITS) as i32 - 1023;
        // The 11 most significant bits of the fraction, and a half added.
        let fraction = bits & ((1 << FRACTION_BITS) - 1);
        let mut mantissa = (fraction + (1 << (FRACTION_BITS - 12))) >> (FRACTION_BITS - 11);
        if mantissa > 0x7ff {
            mantissa = 0;
            power += 1;
        }
        let finest = bits_per_sample as i32 - power;
        let coarser = decomposition_levels.saturating_sub(1) as i32;
        if finest < 0 || finest + coarser > 31 {
            return Err(GeneralEncodeStepError::SizeOutOfRange);
        }
        Self::new((finest + coarser) as u8, mantissa as u16)
    }

    pub const fn exponent(self) -> u8 {
        self.exponent
    }

    pub const fn mantissa(self) -> u16 {
        self.mantissa
    }

    /// The step size in a sub-band of gain `log2_gain` (equation E-3).
    fn size(self, bits_per_sample: u8, log2_gain: u8) -> Result<f64> {
        let step = IrreversibleQuantizationStep::new(self.exponent, self.mantissa)?;
        // The equation has the two only as a sum. The gains of Part 2 go
        // further than the transform crate's.
        Ok(step.delta_f64(bits_per_sample + log2_gain, 0)?)
    }
}

/// Why a [`GeneralEncodeStep`] cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeStepError {
    /// The exponent is more than 31.
    ExponentOutOfRange { exponent: u8 },
    /// The mantissa is more than 2047.
    MantissaOutOfRange { mantissa: u16 },
    /// No exponent gives a step of the size asked for.
    SizeOutOfRange,
}

impl fmt::Display for GeneralEncodeStepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExponentOutOfRange { exponent } => {
                write!(f, "step exponent {exponent} is more than 31")
            }
            Self::MantissaOutOfRange { mantissa } => {
                write!(f, "step mantissa {mantissa} is more than 2047")
            }
            Self::SizeOutOfRange => f.write_str(
                "no exponent of 0 to 31 gives a step of this size at this precision and number of levels",
            ),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for GeneralEncodeStepError {}

/// How a component's coefficients are quantised, which also chooses its
/// wavelet transform: Part 1 pairs the reversible 5-3 transform with no
/// quantisation and the irreversible 9-7 transform with scalar quantisation
/// (Tables A.28 to A.30, PDF page 53).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeQuantization<'a> {
    /// The 5-3 transform without quantisation, which loses nothing.
    Reversible,
    /// The 9-7 transform with one step, for LL. The other sub-bands follow
    /// from it: they keep the mantissa, and the exponent falls by one with
    /// each decomposition level finer than the coarsest (equation E-5, PDF
    /// page 130). It must not fall below zero.
    ScalarDerived(GeneralEncodeStep),
    /// The 9-7 transform with a step for each sub-band: LL, then HL, LH and
    /// HH of each decomposition level from the coarsest to the finest.
    ScalarExpounded(&'a [GeneralEncodeStep]),
}

impl GeneralEncodeQuantization<'_> {
    fn is_reversible(&self) -> bool {
        matches!(self, Self::Reversible)
    }
}

/// The code-block styles of Table A.19 (PDF page 49), alone or together. None
/// changes what the codestream decodes to; each trades size for something
/// else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GeneralEncodeCodeBlockStyle(u8);

impl GeneralEncodeCodeBlockStyle {
    /// No style: each code-block is one arithmetic codeword.
    pub const NONE: Self = Self(0);
    /// Write the significance and refinement passes after the tenth pass as
    /// raw bits instead of arithmetic coding them (D.6, PDF page 125).
    pub const BYPASS: Self = Self(1);
    /// Start every coding pass with the contexts' initial states.
    pub const RESET_CONTEXTS: Self = Self(1 << 1);
    /// End the codeword after every coding pass, so that each has a length of
    /// its own in the packet header (D.4, PDF page 124).
    pub const TERMINATE_EACH_PASS: Self = Self(1 << 2);
    /// Form no context from the stripe below, so that stripes decode without
    /// it (D.7, PDF page 126).
    pub const VERTICALLY_CAUSAL: Self = Self(1 << 3);
    /// End every codeword as D.4.2 (PDF page 125) and D.6 prescribe, so that
    /// a decoder can detect some errors in it.
    pub const PREDICTABLE_TERMINATION: Self = Self(1 << 4);
    /// End every cleanup pass with a fixed symbol, from which a decoder can
    /// detect some errors in that bit-plane (D.5, PDF page 125).
    pub const SEGMENTATION_SYMBOLS: Self = Self(1 << 5);

    /// Returns these styles and `other`'s together.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether `other`'s styles are all among these.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether the codeword ends after a coding pass, counted from zero, that
    /// is not the block's last (Tables D.8 and D.9, PDF pages 124 and 125).
    /// A bypass starts in the bit-plane numbered `bypass_from`, counted from
    /// one, which is the fifth in Part 1.
    const fn terminates_after(self, pass: u8, bypass_from: u8) -> bool {
        // Pass 0 is a cleanup pass, and three passes make a bit-plane.
        let significance = pass % 3 == 1;
        self.contains(Self::TERMINATE_EACH_PASS)
            || self.contains(Self::BYPASS) && pass / 3 + 2 >= bypass_from && !significance
    }
}

/// The kind of a component's code-blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum GeneralEncodeBlockCoder {
    /// The arithmetic-coded blocks of Part 1, in any
    /// [`GeneralEncodeCodeBlockStyle`].
    #[default]
    Classic,
    /// The high-throughput blocks of Part 15. A codestream with any declares
    /// so in its header, and a decoder needs Part 15 to read it. The one style
    /// they may take is
    /// [`GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL`].
    HighThroughput(GeneralEncodeHtPasses),
    /// Whichever of the two gives fewer bytes, block by block: each is coded
    /// both ways, as a high-throughput one with these passes, and that is kept
    /// when the two are the same length. The packet header's few bits a block
    /// do not count. The codestream needs a decoder that takes both kinds in
    /// one component. Neither [`GeneralEncodeCodeBlockStyle::BYPASS`] nor
    /// [`GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS`] is allowed; of the
    /// other styles, high-throughput blocks take the vertically causal one
    /// alone.
    Mixed(GeneralEncodeHtPasses),
}

/// The coding passes of a high-throughput code-block. With every pass, as
/// without quality layers, neither choice changes what the codestream decodes
/// to. Layers of a target size or quality have more places to end with
/// [`Refinement`](Self::Refinement).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum GeneralEncodeHtPasses {
    /// A cleanup pass that holds every bit-plane.
    #[default]
    Cleanup,
    /// A cleanup pass without the last bit-plane, which a significance
    /// propagation and a magnitude refinement pass then code. These passes
    /// cannot code a coefficient of magnitude 1 that has no significant
    /// neighbour, so a code-block with one takes a cleanup pass alone, as
    /// does one with no larger magnitude.
    Refinement,
}

/// How to divide a component's samples into code-blocks and code those.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeCoding {
    /// As [`GeneralEncodeOptions::decomposition_levels`].
    pub decomposition_levels: u8,
    /// As [`GeneralEncodeOptions::code_block_exponents`].
    pub code_block_exponents: (u8, u8),
    /// As [`GeneralEncodeOptions::code_block_style`].
    pub code_block_style: GeneralEncodeCodeBlockStyle,
    /// As [`GeneralEncodeOptions::block_coder`].
    pub block_coder: GeneralEncodeBlockCoder,
    /// As [`GeneralEncodeOptions::precinct_exponents`], up to this coding's
    /// decomposition levels.
    pub precinct_exponents: [(u8, u8); 33],
}

impl Default for GeneralEncodeCoding {
    /// The coding of [`GeneralEncodeOptions::default`].
    fn default() -> Self {
        GeneralEncodeOptions::default().coding()
    }
}

impl GeneralEncodeCoding {
    /// Returns this coding with `decomposition_levels` replaced.
    #[must_use]
    pub const fn with_decomposition_levels(mut self, levels: u8) -> Self {
        self.decomposition_levels = levels;
        self
    }

    /// Returns this coding with `code_block_exponents` replaced.
    #[must_use]
    pub const fn with_code_block_exponents(mut self, width: u8, height: u8) -> Self {
        self.code_block_exponents = (width, height);
        self
    }

    /// Returns this coding with `code_block_style` replaced.
    #[must_use]
    pub const fn with_code_block_style(mut self, style: GeneralEncodeCodeBlockStyle) -> Self {
        self.code_block_style = style;
        self
    }

    /// Returns this coding with `block_coder` replaced.
    #[must_use]
    pub const fn with_block_coder(mut self, block_coder: GeneralEncodeBlockCoder) -> Self {
        self.block_coder = block_coder;
        self
    }

    /// Returns this coding with `precinct_exponents` replaced.
    #[must_use]
    pub const fn with_precinct_exponents(mut self, exponents: [(u8, u8); 33]) -> Self {
        self.precinct_exponents = exponents;
        self
    }

    /// The precinct exponents of the resolution levels in use.
    fn precincts(&self) -> &[(u8, u8)] {
        &self.precinct_exponents[..=usize::from(self.decomposition_levels)]
    }

    /// The precinct exponents to declare: none when all are the largest,
    /// which is what their absence means (Table A.13, PDF page 47).
    fn declared_precincts(&self) -> &[(u8, u8)] {
        let precincts = self.precincts();
        if precincts == &MAXIMUM_PRECINCTS[..precincts.len()] {
            &[]
        } else {
            precincts
        }
    }
}

/// One component's native samples and how to code them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeComponent<'a> {
    /// Precision, 1 to [`MAX_PRECISION`] bits, or 1 to 32 under a gamma or
    /// table of [`GeneralEncodePointTransform`], which has the coded precision.
    pub bits_per_sample: u8,
    /// Whether samples are two's complement.
    pub signed: bool,
    /// Horizontal distance between samples on the reference grid.
    pub horizontal_separation: u8,
    /// Vertical distance between samples on the reference grid.
    pub vertical_separation: u8,
    /// The component's own rows, in samples of `bits_per_sample.div_ceil(8)`
    /// bytes, sign-extended when `signed`. A sample outside the declared
    /// precision is refused.
    pub samples: &'a [u8],
    /// Bytes from the start of one row to the next.
    pub stride_bytes: usize,
    /// Bytes from the start of one sample to the next in its row, or `None`
    /// where they follow one another. A larger step reads one component of
    /// interleaved samples.
    pub step_bytes: Option<usize>,
    /// Whether the most significant byte of a sample comes first, rather than
    /// last as in the native planes that the decoder returns.
    pub big_endian: bool,
    /// Quantisation and wavelet transform. Components 0 to 2 must use the
    /// same wavelet transform under the component transform; no other
    /// quantisation setting of a component need agree with another's.
    pub quantization: GeneralEncodeQuantization<'a>,
    /// Guard bits, 0 to 7, or `None` for the encoder's choice: two, which
    /// hold any input, and three in a component that may have HT code-blocks,
    /// for readers that need the room, or fewer where the sub-bands lack it. A
    /// sub-band has its exponent plus the guard bits less one magnitude
    /// bit-planes (equation E-2, PDF page 129), which must be 1 to
    /// [`MAX_MAGNITUDE_BITPLANES`]. Without quantisation the exponent is the
    /// precision plus the `g` of [`GeneralEncodeStep`], plus one in components
    /// 1 and 2 under the component transform.
    pub guard_bits: Option<u8>,
    /// How to code this component, or `None` for the way of the options.
    /// Those must be ones that Part 1 allows even when no component follows
    /// them.
    pub coding: Option<&'a GeneralEncodeCoding>,
    /// The samples to code before all others, or `None` where all matter
    /// alike. It doubles the magnitude bit-planes, so each sub-band may have 15
    /// at most. Under the reversible transform those hold samples of 12 bits
    /// with two guard bits, of 13 with one and of 14 with none, and one bit less
    /// in components 1 and 2 under the component transform. With fewer than two
    /// guard bits, samples near the ends of their range can meet
    /// [`GeneralEncodeError::MagnitudeOverflow`]; without any, one sample at
    /// the lower end does.
    pub region: Option<GeneralEncodeRegion<'a>>,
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
            step_bytes: None,
            big_endian: false,
            quantization: GeneralEncodeQuantization::Reversible,
            guard_bits: None,
            coding: None,
            region: None,
        }
    }

    /// Returns this component with its sampling separations replaced.
    #[must_use]
    pub const fn with_separation(mut self, horizontal: u8, vertical: u8) -> Self {
        self.horizontal_separation = horizontal;
        self.vertical_separation = vertical;
        self
    }

    /// Returns this component with its samples `step_bytes` apart in a row.
    #[must_use]
    pub const fn with_step_bytes(mut self, step_bytes: usize) -> Self {
        self.step_bytes = Some(step_bytes);
        self
    }

    /// Returns this component with `big_endian` replaced.
    #[must_use]
    pub const fn with_big_endian(mut self, big_endian: bool) -> Self {
        self.big_endian = big_endian;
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

    /// Returns this component with a coding of its own.
    #[must_use]
    pub const fn with_coding(mut self, coding: &'a GeneralEncodeCoding) -> Self {
        self.coding = Some(coding);
        self
    }

    /// Returns this component with a region of interest.
    #[must_use]
    pub const fn with_region(mut self, region: GeneralEncodeRegion<'a>) -> Self {
        self.region = Some(region);
        self
    }

    /// The most magnitude bit-planes that a sub-band may have.
    fn most_bitplanes(&self) -> u8 {
        match self.region {
            Some(_) => region::MAX_BITPLANES,
            None => MAX_MAGNITUDE_BITPLANES,
        }
    }

    /// The coding in force: the component's own, or that of the options.
    fn coding(&self, options: &GeneralEncodeOptions) -> GeneralEncodeCoding {
        self.coding.copied().unwrap_or_else(|| options.coding())
    }

    fn sample_bytes(&self) -> usize {
        usize::from(self.bits_per_sample.div_ceil(8))
    }

    fn step(&self) -> usize {
        self.step_bytes.unwrap_or(self.sample_bytes())
    }

    /// Bytes from the start of a row of `width` samples to the end of its
    /// last one.
    fn row_bytes(&self, width: u64) -> Result<usize> {
        to_usize(width.saturating_sub(1))?
            .checked_mul(self.step())
            .and_then(|bytes| bytes.checked_add(self.sample_bytes()))
            .ok_or(GeneralEncodeError::SizeOverflow)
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

    /// Whether any component has a region of interest.
    fn has_regions(&self) -> bool {
        let mut components = self.components.iter();
        components.any(|component| component.region.is_some())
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

/// How to code an image. A component with a [`GeneralEncodeCoding`] of its own
/// takes the levels, code-blocks and precincts from there instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeOptions {
    /// Wavelet decomposition levels, 0 to 32.
    pub decomposition_levels: u8,
    /// Base-2 logarithms of the nominal code-block width and height, each 2
    /// to 10 and together at most 12.
    pub code_block_exponents: (u8, u8),
    /// How to code the code-blocks.
    pub code_block_style: GeneralEncodeCodeBlockStyle,
    /// Which kind of code-blocks to code.
    pub block_coder: GeneralEncodeBlockCoder,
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
    /// The profile that the codestream is to declare and keep, whose
    /// constraints limit every other parameter here and elsewhere.
    pub profile: GeneralEncodeProfile,
}

impl Default for GeneralEncodeOptions {
    /// Five decompositions, 64 by 64 classic code-blocks without a style, layer-
    /// resolution-component-position order, no component transform, one tile
    /// in one tile-part, precincts of the maximum size and no profile.
    fn default() -> Self {
        Self {
            decomposition_levels: 5,
            code_block_exponents: (6, 6),
            code_block_style: GeneralEncodeCodeBlockStyle::NONE,
            block_coder: GeneralEncodeBlockCoder::Classic,
            progression: ProgressionOrder::Lrcp,
            component_transform: false,
            tile_size: None,
            tile_origin: (0, 0),
            precinct_exponents: MAXIMUM_PRECINCTS,
            tile_parts: GeneralEncodeTileParts::Single,
            profile: GeneralEncodeProfile::Unrestricted,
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

    /// Returns these options with `code_block_style` replaced.
    #[must_use]
    pub const fn with_code_block_style(mut self, style: GeneralEncodeCodeBlockStyle) -> Self {
        self.code_block_style = style;
        self
    }

    /// Returns these options with `block_coder` replaced.
    #[must_use]
    pub const fn with_block_coder(mut self, block_coder: GeneralEncodeBlockCoder) -> Self {
        self.block_coder = block_coder;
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

    /// Returns these options with `profile` replaced.
    #[must_use]
    pub const fn with_profile(mut self, profile: GeneralEncodeProfile) -> Self {
        self.profile = profile;
        self
    }

    /// The coding of the components without one of their own, from which to
    /// derive one that differs in part.
    #[must_use]
    pub const fn coding(&self) -> GeneralEncodeCoding {
        GeneralEncodeCoding {
            decomposition_levels: self.decomposition_levels,
            code_block_exponents: self.code_block_exponents,
            code_block_style: self.code_block_style,
            block_coder: self.block_coder,
            precinct_exponents: self.precinct_exponents,
        }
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
    /// where [`MAX_MAGNITUDE_BITPLANES`], or the half of them that a
    /// [region](GeneralEncodeComponent::region) allows, leave no room for two.
    /// Without quantisation or a region that is in [`MAX_PRECISION`]-bit
    /// components under the component transform, at the far extremes of their
    /// range; they encode without that transform. With quantisation, a step
    /// whose exponent is 30 or 31 can be too fine for the coefficients. A
    /// [DC offset](GeneralEncodePart2::dc_offsets) can move samples so far that
    /// they need more than the seven guard bits that there are. So can a
    /// [kernel](GeneralEncodePart2Component::kernel) of large coefficients.
    MagnitudeOverflow { component: u16 },
    /// The image needs more of a counted resource than this encoder admits.
    /// `requested` is the whole image's count of tiles or tile-components, or
    /// the count in the first tile, sub-band, tile-part, header or marker
    /// segment over the limit. Of the "working bytes" and "output bytes" that
    /// a [`GeneralEncodeControl`] limits, it is as many as were asked for when
    /// the limit was met; the whole encode may need more. Of the "cinema frame
    /// bytes" and "cinema component bytes" that a [`GeneralEncodeProfile`]
    /// limits, it is what the finished codestream has.
    LimitExceeded {
        resource: &'static str,
        requested: u64,
        limit: u64,
    },
    /// The first `layer` + 1 quality layers cannot be as few bytes as their
    /// target asks: without a single coding pass they need `needed`, which
    /// the headers and markers take. `target` is the frame limit of a cinema
    /// [`GeneralEncodeProfile`] where that is less than was asked for.
    LayerTargetTooSmall {
        layer: u16,
        needed: u64,
        target: u64,
    },
    /// The first `layer` + 1 quality layers cannot be as good as their target
    /// asks: with every coding pass their PSNR is `reached`. That is the
    /// encoder's estimate, not a measurement of a decoded image, which can be
    /// far better where a quantiser step is finer than a sample. Both numbers
    /// are thousandths of a decibel, as in
    /// [`GeneralEncodeLayers::PsnrMillidecibels`]. An image whose components
    /// are all reversible reaches every target.
    LayerTargetTooHigh {
        layer: u16,
        reached: u32,
        target: u32,
    },
    /// Working or output storage could not be allocated.
    AllocationFailed { bytes: usize },
    /// The caller set the stop flag of its [`GeneralEncodeControl`].
    Cancelled,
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
            Self::LayerTargetTooSmall {
                layer,
                needed,
                target,
            } => write!(
                f,
                "the codestream up to quality layer {layer} needs {needed} bytes for headers alone, more than its target of {target}"
            ),
            Self::LayerTargetTooHigh {
                layer,
                reached,
                target,
            } => write!(
                f,
                "quality layer {layer} reaches {reached} thousandths of a decibel with every coding pass, less than its target of {target}"
            ),
            Self::AllocationFailed { bytes } => {
                write!(f, "could not allocate {bytes} bytes for encoding")
            }
            Self::Cancelled => f.write_str("encoding was cancelled"),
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
    fn from(error: Tier1Error) -> Self {
        if let Some(bytes) = error.allocation_bytes() {
            return Self::AllocationFailed { bytes };
        }
        Self::Internal {
            message: "Tier-1 refused an admitted code-block",
        }
    }
}

impl From<HtCleanupBlockError> for GeneralEncodeError {
    fn from(error: HtCleanupBlockError) -> Self {
        match error {
            HtCleanupBlockError::AllocationFailed { bytes } => Self::AllocationFailed { bytes },
            HtCleanupBlockError::Coding(error) => error.into(),
            _ => Self::Internal {
                message: "unexpected HT cleanup refusal",
            },
        }
    }
}

impl From<HtCleanupEncodeError> for GeneralEncodeError {
    fn from(_error: HtCleanupEncodeError) -> Self {
        Self::Internal {
            message: "the HT cleanup pass refused an admitted code-block",
        }
    }
}

impl From<HtRefinementEncodeError> for GeneralEncodeError {
    fn from(error: HtRefinementEncodeError) -> Self {
        if let HtRefinementEncodeError::AllocationFailed { bytes } = error {
            return Self::AllocationFailed { bytes };
        }
        Self::Internal {
            message: "the HT refinement passes refused an admitted code-block",
        }
    }
}

/// Result of a general encoding step.
pub type Result<T> = core::result::Result<T, GeneralEncodeError>;

/// Encode an image as a raw codestream, without optional markers.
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
/// working storage, but for what these checks need: the matrices of component
/// stages, the sub-bands and weights of decompositions and kernels, the packet
/// schedules that volumes make, and the packets of one tile at a time where
/// tiles divide into tile-parts. The room in TLM, PPM and PPT marker segments
/// depends on the coded data, so a codestream that needs more is refused as
/// [`GeneralEncodeError::LimitExceeded`] once that is known.
pub fn encode_with_markers(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<Vec<u8>> {
    let control = GeneralEncodeControl::default().with_max_threads(1);
    encode_with_control(image, options, markers, &control)
}

/// Encode an image as [`encode_with_markers`] does, within the threads and
/// storage that `control` allows and until its stop flag is set.
///
/// # Errors
/// As [`encode_with_markers`], and [`GeneralEncodeError::Cancelled`] when
/// stopped. As [`GeneralEncodeError::LimitExceeded`], refuses an image whose
/// [`requirements`] exceed the working bytes, before allocating any but the
/// matrices of component stages and what decompositions and kernels come to.
/// The requirements include those, and they are reserved within the same
/// limit. Comments that alone exceed the output bytes are refused before any
/// is copied. An image whose main header, without its comments, or coded data
/// exceeds what is left of the working bytes, or whose codestream exceeds the
/// output bytes, is refused once that is known.
pub fn encode_with_control(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    control: &GeneralEncodeControl<'_>,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    encode_into(image, options, markers, control, &mut output)?;
    Ok(output)
}

/// Encode an image as [`encode_with_control`] does, appending the codestream
/// to `output`. Storage that `output` already has is used first, and
/// `max_output_bytes` counts the codestream alone.
///
/// # Errors
/// As [`encode_with_control`]. `output` then keeps what it held before.
pub fn encode_into(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    control: &GeneralEncodeControl<'_>,
    output: &mut Vec<u8>,
) -> Result<()> {
    let layers = markers.quality_layers.checked();
    encode_layers_into(image, options, markers, layers, control, output)
}

/// [`encode_into`] with the quality layers that `markers` asks for, or an
/// error if there are none such.
fn encode_layers_into(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    layers: Result<Layers<'_>>,
    control: &GeneralEncodeControl<'_>,
    output: &mut Vec<u8>,
) -> Result<()> {
    let execution = Execution::new(control)?;
    let arrays = &arrays::Plan::new(image, options, markers, &execution)?;
    let coded = arrays.as_ref().map(|plan| plan.coded(markers));
    let (image, markers) = match &coded {
        Some((image, markers)) => (image, markers),
        None => (image, markers),
    };
    let arrays = arrays.as_ref();
    let shapes = &Shapes::new(image, options, &markers.part2, &execution)?;
    let options = &Settings { options, shapes };
    let grid = check_image(image, options, markers)?;
    // Many comments can borrow the same bytes, so what they come to is not
    // bounded by what the caller holds.
    execution.check_output(markers::comment_bytes(markers.comments))?;
    let layers = &layers?;
    check_samples(image, arrays, &grid)?;
    let demand = Demand::new(image, options, markers, arrays, layers, &grid, &execution)?;
    let _fixed = execution.hold(demand.working)?;
    let _rate = execution.hold(demand.rate)?;
    let (held, capacity) = (output.len(), output.capacity());
    let mut stream = Store::output(&execution, core::mem::take(output));
    let mut encoder = Encoder {
        image,
        options,
        markers,
        arrays,
        layers,
        grid: &grid,
        execution: &execution,
        threads: execution.threads,
        coded: None,
    };
    let mut result = encoder.write_codestream(&demand, &mut stream);
    if encoder.threads > 1 && !matches!(result, Ok(()) | Err(GeneralEncodeError::Cancelled)) {
        // Several threads need more storage than one, and may meet another
        // error first. One of them decides, so that their number has no say,
        // and starts from the storage that one alone would.
        stream.truncate(held);
        stream.shrink_to(capacity);
        encoder.threads = 1;
        result = encoder.write_codestream(&demand, &mut stream);
    }
    *output = stream.into_vec();
    if result.is_err() {
        output.truncate(held);
    }
    result
}

/// What an image needs to be encoded, as far as its samples have no say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeRequirements {
    /// Samples in all components together.
    pub component_samples: u64,
    /// Code-blocks in all tile-components together.
    pub code_blocks: u64,
    /// The working bytes, on one thread, of planes, transforms, block coding,
    /// packet order and the search for quality layers of a target size or
    /// quality. The coded data of one tile adds to them, or that of all tiles
    /// where the layers have targets, and so do the marker segments of the
    /// main header, with any tables of point transforms and arrays of
    /// component stages. So an encode needs a larger
    /// [`max_working_bytes`](GeneralEncodeControl::max_working_bytes) than
    /// this.
    pub working_bytes: u64,
}

/// Tell what an image needs, making every check of [`encode_with_markers`]
/// that comes before the samples. `samples` may be empty in every component.
///
/// # Errors
/// As [`encode_with_markers`] for parameters, markers and counts.
pub fn requirements(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<GeneralEncodeRequirements> {
    preflight(image, options, markers, |needs, _, _| Ok(needs))
}

/// The tile for which this build of the decoder counts the most packet state.
/// A tile over the bound is still a valid choice for the encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodePacketState {
    /// Zero-based tile index in raster order, the first in a tie.
    pub tile_index: u16,
    /// Packet-state bytes for all coded components of this tile.
    pub bytes: u64,
    /// The decoder refuses the tile if `bytes` exceeds this many bytes.
    /// Other decoder limits apply independently.
    pub maximum: u64,
}

/// Run [`requirements`] and ask the decoder to count the packet state of
/// the planned geometry. Neither step needs samples.
///
/// # Errors
/// The outer result reports the encoder's planning errors. The inner result
/// reports a failure to read or count the geometry in the planned headers.
/// Exceeding the decoder's packet-state bound is a successful measurement.
pub fn decoder_packet_state(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<crate::Result<GeneralEncodePacketState>> {
    preflight(image, options, markers, |_, encoder, mut header| {
        // Only ADS references add tile-specific coding styles. The encoder
        // writes the same ones in every tile, so one header suffices.
        if encoder.options.shapes.has_tile_styles() {
            header.room(12)?;
            put_u16(&mut header, SOT);
            put_u16(&mut header, 10);
            put_u16(&mut header, 0);
            put_u32(&mut header, 0);
            header.extend([0, 1]);
            put_tile_styles(&mut header, encoder.image, encoder.options)?;
        }
        header.append(&SOD.to_be_bytes())?;
        Ok(crate::packet_state::for_encode(&header))
    })
}

/// Keep the extra walk over tile geometry opt-in. Some bindings call
/// [`requirements`] on every encode before copying the samples.
fn preflight<T>(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    finish: impl FnOnce(GeneralEncodeRequirements, Encoder<'_>, Store<'_, u8>) -> Result<T>,
) -> Result<T> {
    let execution = Execution::new(&GeneralEncodeControl::default())?;
    let arrays = &arrays::Plan::new(image, options, markers, &execution)?;
    let coded = arrays.as_ref().map(|plan| plan.coded(markers));
    let (image, markers) = match &coded {
        Some((image, markers)) => (image, markers),
        None => (image, markers),
    };
    let arrays = arrays.as_ref();
    let shapes = &Shapes::new(image, options, &markers.part2, &execution)?;
    let options = &Settings { options, shapes };
    let grid = check_image(image, options, markers)?;
    let layers = markers.quality_layers.checked()?;
    let demand = Demand::new(image, options, markers, arrays, &layers, &grid, &execution)?;
    let encoder = Encoder {
        image,
        options,
        markers,
        arrays,
        layers: &layers,
        grid: &grid,
        execution: &execution,
        threads: 1,
        coded: None,
    };
    let (_, header, _) = encoder.plan(&demand)?;
    // What the plan of component stages takes, then that of decompositions and
    // kernels, and then what both keep beside the rest.
    let (peak, kept) = arrays.map_or((0, 0), |plan| (plan.peak, plan.kept));
    let peak = peak.max(kept + shapes.peak);
    let kept = kept + shapes.kept;
    let working = kept as u64 + demand.working as u64 + demand.rate as u64;
    let needs = GeneralEncodeRequirements {
        component_samples: demand.samples,
        code_blocks: demand.code_blocks,
        working_bytes: working.max(peak as u64),
    };
    finish(needs, encoder, header)
}

/// How to encode an image whose decompositions and kernels are resolved.
#[derive(Clone, Copy)]
struct Settings<'a> {
    options: &'a GeneralEncodeOptions,
    shapes: &'a Shapes<'a>,
}

impl core::ops::Deref for Settings<'_> {
    type Target = GeneralEncodeOptions;

    fn deref(&self) -> &GeneralEncodeOptions {
        self.options
    }
}

#[cfg(test)]
impl<'a> Settings<'a> {
    /// Those of an image whose components are all transformed as under Part 1.
    pub(crate) fn plain(options: &'a GeneralEncodeOptions) -> Self {
        use alloc::boxed::Box;

        let execution = Box::leak(Box::new(Execution::unlimited()));
        let shapes = Box::leak(Box::new(Shapes::none(execution)));
        Self { options, shapes }
    }
}

/// Make the checks that need neither samples nor storage.
fn check_image(
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<TileGrid> {
    check_coding(None, &options.coding())?;
    let grid = check_grid(image, options)?;
    markers.check(image.components.len(), grid.count())?;
    markers
        .part2
        .check(image, options, markers.quality_layers)?;
    check_components(image, options, markers, &grid)?;
    cinema::check(image, options, markers, &grid)?;
    Ok(grid)
}

/// Working bytes that coding one code-block and writing one packet take
/// besides the storage counted elsewhere, for the largest code-block and with
/// some to spare: `general_encode_allocations`, in `emuella-j2k-test-support`,
/// measures them.
const CODER_BYTES: usize = 1 << 17;

// `requirements` adds up what is held while an image is coded. What finding the
// filter of a kernel takes for a while, beside the shapes made by then, is not
// more only because it is less than this.
const _: () = assert!(wavelet::MOST_PEAK <= CODER_BYTES);

/// What an image needs of a thread that codes it alone, found from its
/// geometry.
#[derive(Default)]
struct Demand {
    samples: u64,
    code_blocks: u64,
    /// Working bytes for any one tile, less its coded data and headers.
    working: usize,
    /// Working bytes that quality layers of a target size or quality take once
    /// for the whole image, less its coded data.
    rate: usize,
    /// Precincts in all tiles together, and in the tile that has the most.
    precincts: u64,
    most_precincts: u64,
}

impl Demand {
    /// Measure an admitted image, checking every tile's counts of code-blocks
    /// and packets.
    fn new(
        image: &GeneralEncodeImage<'_>,
        options: &Settings<'_>,
        markers: &GeneralEncodeMarkers<'_>,
        arrays: Option<&arrays::Plan<'_>>,
        layers: &Layers<'_>,
        grid: &TileGrid,
        execution: &Execution<'_>,
    ) -> Result<Self> {
        let mut demand = Self::default();
        // Bytes at their most in any tile. Those of the planes and those of
        // the packets are not held together.
        let (mut planes, mut lines, mut packets) = (0_u64, [0_u64; 3], 0_u64);
        // One for each component at a time while its samples are loaded.
        let mut table = 0_u64;
        for tile in grid.tiles() {
            execution.check()?;
            let count = count_packets(image, options, layers, None, tile, execution)?;
            let precincts = count / u64::from(layers.count());
            demand.precincts += precincts;
            demand.most_precincts = demand.most_precincts.max(precincts);
            let mut most_blocks = 0;
            for (index, component) in numbered(image) {
                execution.check()?;
                let geometry = tile_component(tile, options, index, component);
                let (width, height) = (geometry.rect.width(), geometry.rect.height());
                // As many as three sub-bands of the most code-blocks.
                let bands = geometry.sub_bands().most().div_ceil(3) as u64;
                let samples = width * height;
                demand.samples = demand.samples.saturating_add(samples);
                for resolution in 0..=geometry.levels {
                    for band in geometry.bands(resolution) {
                        let blocks = geometry.band_code_blocks(&band);
                        demand.code_blocks += blocks;
                        most_blocks = most_blocks.max(blocks.saturating_mul(bands));
                    }
                }
                // The coefficients in 32 bits, before those the samples in 64
                // where the transform is the irreversible one; see
                // `code_tile`.
                let transformed = options.component_transform && index < 3;
                let reversible = component.quantization.is_reversible();
                let sample_bytes = match (transformed, reversible) {
                    (false, true) => 4,
                    (false, false) => 4 + 8,
                    (true, true) => 3 * 4,
                    (true, false) => 4 + 3 * 8,
                };
                // The other transform's samples in 64 bits are gone by then.
                let sample_bytes = match component.region {
                    Some(_) if reversible => sample_bytes + region::MASK_BYTES,
                    _ => sample_bytes,
                };
                planes = planes.max(samples.saturating_mul(sample_bytes));
                let bits = component.bits_per_sample;
                table = table.max(markers.part2.table_bytes(index, bits, samples));
                let line = &mut lines[usize::from(reversible)];
                let line_bytes = if reversible { 3 * 4 } else { 2 * 8 };
                *line = width.max(height).saturating_mul(line_bytes).max(*line);
                if geometry.shape.is_some() {
                    lines[2] = lines[2].max(wavelet::line_bytes(width.max(height)));
                }
            }
            if let Some(plan) = arrays {
                planes = planes.max(plan.plane_bytes(tile));
                for (index, component) in numbered(&plan.image) {
                    let rect = tile.sampled(component.separation());
                    let samples = rect.width() * rect.height();
                    let bits = component.bits_per_sample;
                    table = table.max(plan.part2.table_bytes(index, bits, samples));
                }
            }
            packets = packets
                .max(count * size_of::<Packet>() as u64 + packet::precinct_bytes(most_blocks));
        }
        let schedules = markers::schedule_bytes(markers, image, options);
        let mut components = image.components.len();
        if let Some(plan) = arrays {
            // The samples of the image, which the targets of layers count.
            let samples = |(_, component): (u16, &GeneralEncodeComponent<'_>)| {
                let rect = grid.image.sampled(component.separation());
                rect.width() * rect.height()
            };
            demand.samples = numbered(&plan.image)
                .map(samples)
                .fold(0, u64::saturating_add);
            table += arrays::table_bytes(plan.image.components.len()) as u64;
            components += plan.image.components.len();
        }
        demand.working = [
            planes.max(packets),
            lines[0],
            lines[1],
            lines[2],
            table,
            schedules,
            CODER_BYTES as u64,
        ]
        .into_iter()
        .try_fold(0_u64, u64::checked_add)
        .ok_or(GeneralEncodeError::SizeOverflow)
        .and_then(to_usize)?;
        demand.rate = match layers {
            Layers::Rated { .. } => rate::search_bytes(&demand, layers.count(), grid.count())?,
            Layers::Quality { .. } => {
                quality::search_bytes(components, layers.count(), grid.count())?
            }
            _ => 0,
        };
        Ok(demand)
    }
}

fn invalid(parameter: &'static str, message: &'static str) -> GeneralEncodeError {
    GeneralEncodeError::InvalidParameter {
        parameter,
        component: None,
        message,
    }
}

/// Room for `additional` more elements, or an error when there is none. The
/// storage is a part of [`Demand`]; what grows with the coded data is in a
/// [`Store`].
fn reserve<T>(vector: &mut Vec<T>, additional: usize) -> Result<()> {
    vector
        .try_reserve_exact(additional)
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

/// The ranges of Tables A.15, A.18 and A.21 (PDF pages 48 and 49), for the
/// options or for the component that sets its own.
fn check_coding(component: Option<u16>, coding: &GeneralEncodeCoding) -> Result<()> {
    let refuse = |parameter, message| {
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            message,
        })
    };
    if coding.decomposition_levels > MAX_DECOMPOSITION_LEVELS {
        return refuse(
            "decomposition_levels",
            "at most 32 decomposition levels are allowed",
        );
    }
    let (width, height) = coding.code_block_exponents;
    if !(2..=10).contains(&width) || !(2..=10).contains(&height) || width + height > 12 {
        return refuse(
            "code_block_exponents",
            "each exponent must be 2 to 10 and their sum at most 12",
        );
    }
    let allowed = |(resolution, (x, y)): (usize, &(u8, u8))| {
        let range = u8::from(resolution > 0)..=15;
        range.contains(x) && range.contains(y)
    };
    if !coding.precincts().iter().enumerate().all(allowed) {
        return refuse(
            "precinct_exponents",
            "each exponent must be 1 to 15, or 0 at the lowest resolution level",
        );
    }
    let style = coding.code_block_style;
    match coding.block_coder {
        // Part 15 A.4, Table A.3 (PDF page 37).
        GeneralEncodeBlockCoder::HighThroughput(_)
            if !GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL.contains(style) =>
        {
            refuse(
                "code_block_style",
                "high-throughput code-blocks allow no style but the vertically causal one",
            )
        }
        // Part 15 A.4 (PDF page 38).
        GeneralEncodeBlockCoder::Mixed(_)
            if style.contains(GeneralEncodeCodeBlockStyle::BYPASS)
                || style.contains(GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS) =>
        {
            refuse(
                "code_block_style",
                "a component of both kinds of code-block allows neither bypass nor termination on each pass",
            )
        }
        _ => Ok(()),
    }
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
    options: &Settings<'_>,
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
        // The depth that is coded, which is another under a point transform.
        let coded = markers.part2.coded(index, image, options);
        let bits = coded.depth.bits_per_sample;
        let rect = check_plane(index, component, bits, positional, grid)?;
        if let Some(coding) = component.coding {
            check_coding(Some(index), coding)?;
        }
        let bands = SubBands {
            levels: component.coding(options).decomposition_levels,
            shape: options.shapes.of(index),
        };
        let steps = Steps::new(index, component, options, bits);
        if let Err(message) = steps.check(&bands) {
            return refuse("quantization", message);
        }
        if let Some(Err(message)) = component.region.map(|region| region.check(rect)) {
            return refuse("region", message);
        }
        let allowed = steps.guard_bit_range(&bands, component.most_bitplanes());
        match component.guard_bits {
            Some(guard_bits) if guard_bits > MAX_GUARD_BITS => {
                return refuse("guard_bits", "guard bits must be 0 to 7");
            }
            Some(guard_bits) if !allowed.contains(&guard_bits) && component.region.is_some() => {
                return refuse(
                    "guard_bits",
                    "with a region every sub-band must have 1 to 15 magnitude bit-planes",
                );
            }
            Some(guard_bits) if !allowed.contains(&guard_bits) => {
                return refuse(
                    "guard_bits",
                    "every sub-band must have 1 to 30 magnitude bit-planes",
                );
            }
            None if allowed.is_empty() && component.region.is_some() => {
                return refuse(
                    "region",
                    "no guard bits give every sub-band 1 to 15 magnitude bit-planes",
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
        let bits = |index| {
            let coded = markers.part2.coded(index, image, options);
            coded.depth.bits_per_sample
        };
        if [second, third]
            .iter()
            .any(|component| component.separation() != first.separation())
            || [1, 2].map(bits) != [bits(0); 2]
        {
            return Err(invalid(
                "component_transform",
                "components 0 to 2 must share their sampling and precision",
            ));
        }
        if [second, third].iter().any(|component| {
            component.quantization.is_reversible() != first.quantization.is_reversible()
        }) {
            return Err(invalid(
                "component_transform",
                "components 0 to 2 must share their wavelet transform",
            ));
        }
    }
    Ok(())
}

/// Check what a component of `bits` coded bits says of its plane, but not that
/// the samples are there, and return the area of its samples. `positional` is
/// whether any progression goes by position.
fn check_plane(
    index: u16,
    component: &GeneralEncodeComponent<'_>,
    bits: u8,
    positional: bool,
    grid: &TileGrid,
) -> Result<Rect> {
    let refuse = |parameter, message| {
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component: Some(index),
            message,
        })
    };
    if !(1..=MAX_PRECISION).contains(&bits) {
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
    if component.step() < component.sample_bytes() {
        return refuse("step_bytes", "the step is shorter than a sample");
    }
    if component.stride_bytes < component.row_bytes(rect.width())? {
        return refuse("stride_bytes", "the stride is shorter than a row");
    }
    Ok(rect)
}

/// Check that the plane of a component has all samples of `rect`.
fn check_plane_samples(
    index: u16,
    component: &GeneralEncodeComponent<'_>,
    rect: Rect,
) -> Result<()> {
    let needed = to_usize(rect.height() - 1)?
        .checked_mul(component.stride_bytes)
        .and_then(|bytes| bytes.checked_add(component.row_bytes(rect.width()).ok()?))
        .ok_or(GeneralEncodeError::SizeOverflow)?;
    if component.samples.len() < needed {
        return Err(GeneralEncodeError::InvalidParameter {
            parameter: "samples",
            component: Some(index),
            message: "the plane holds fewer rows than the component",
        });
    }
    Ok(())
}

/// Check that every plane of an otherwise admitted image has all its samples.
/// Those of `image` have none where arrays make its components.
fn check_samples(
    image: &GeneralEncodeImage<'_>,
    arrays: Option<&arrays::Plan<'_>>,
    grid: &TileGrid,
) -> Result<()> {
    if let Some(plan) = arrays {
        for (index, component) in numbered(&plan.image) {
            let rect = grid.image.sampled(component.separation());
            check_plane_samples(index, component, rect)?;
        }
    }
    for (index, component) in numbered(image) {
        let rect = grid.image.sampled(component.separation());
        if arrays.is_none() {
            check_plane_samples(index, component, rect)?;
        }
        if let Some(region) = component.region
            && !region.check_samples(rect)?
        {
            return Err(GeneralEncodeError::InvalidParameter {
                parameter: "region",
                component: Some(index),
                message: "the mask holds fewer rows than the component",
            });
        }
    }
    Ok(())
}

fn tile_component<'a>(
    tile: Rect,
    options: &Settings<'a>,
    index: u16,
    component: &GeneralEncodeComponent<'_>,
) -> TileComponent<'a> {
    let coding = component.coding(options);
    TileComponent {
        rect: tile.sampled(component.separation()),
        levels: coding.decomposition_levels,
        shape: options.shapes.of(index),
        code_block: coding.code_block_exponents,
        precincts: coding.precinct_exponents,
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
    /// Which of the tile's precincts it is, in the order of the code-blocks.
    number: u32,
    layer: u16,
    /// Which progression order volume places it.
    volume: u16,
}

impl Packet {
    /// The loop variables of B.12.1 (PDF pages 96 to 98), outermost first.
    /// Every precinct has one position, so sorting on these equals running
    /// the loops, and precincts of one resolution ascend with position.
    fn order(&self, progression: ProgressionOrder) -> [u64; 5] {
        let layer = u64::from(self.layer);
        let component = u64::from(self.component);
        let resolution = u64::from(self.resolution);
        let (x, y) = self.position;
        match progression {
            ProgressionOrder::Lrcp => [layer, resolution, component, y, x],
            ProgressionOrder::Rlcp => [resolution, layer, component, y, x],
            ProgressionOrder::Rpcl => [resolution, y, x, component, layer],
            ProgressionOrder::Pcrl => [y, x, component, resolution, layer],
            ProgressionOrder::Cprl => [component, y, x, resolution, layer],
        }
    }
}

/// Check that every tile's schedule places every packet, and its count of
/// tile-parts, after the checks of [`Demand::new`]. `part` is given the packets
/// of each tile-part, or none for one that has all of its tile's.
fn check_packets(
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
    layers: &Layers<'_>,
    schedules: &mut Schedules<'_>,
    grid: &TileGrid,
    mut part: impl FnMut(&[Packet]),
) -> Result<()> {
    let execution = schedules.execution();
    for (tile, index) in grid.tiles().zip(0_u16..) {
        execution.check()?;
        let schedule = schedules.tile(index)?;
        if options.tile_parts == GeneralEncodeTileParts::Single {
            if schedule.is_some() {
                count_packets(image, options, layers, schedule, tile, execution)?;
            }
            part(&[]);
        } else {
            let packets = plan_packets(image, options, layers, schedule, tile, execution)?;
            let count = tile_parts(options, &packets).inspect(|packets| part(packets));
            check_limit("tile-parts", count.count() as u64, MAX_TILE_PARTS)?;
        }
    }
    Ok(())
}

/// Count a tile's packets, checking that number, each sub-band's code-blocks
/// and that the schedule places every packet. An empty resolution level has no
/// packets (B.6, PDF page 86).
fn count_packets(
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
    layers: &Layers<'_>,
    schedule: Option<&Schedule<'_>>,
    tile: Rect,
    execution: &Execution<'_>,
) -> Result<u64> {
    // One precinct a sample can saturate the count, which is then over the
    // limit all the same.
    let mut count = 0_u64;
    for (index, component) in numbered(image) {
        let geometry = tile_component(tile, options, index, component);
        for resolution in 0..=geometry.levels {
            // Any number of volumes may place these.
            execution.check()?;
            let precincts = geometry.precincts(resolution);
            let placed = |schedule: &Schedule<'_>| {
                let last = schedule.placed(index, resolution).last();
                last.is_some_and(|last| last.layers.end == layers.count())
            };
            if !precincts.is_empty() && !schedule.is_none_or(placed) {
                // B.12.2 (PDF page 98).
                return Err(GeneralEncodeError::InvalidParameter {
                    parameter: "volumes",
                    component: Some(index),
                    message: "progression order volumes must cover every packet of a tile",
                });
            }
            count = precincts
                .width()
                .saturating_mul(precincts.height())
                .saturating_mul(layers.count().into())
                .saturating_add(count);
            for band in geometry.bands(resolution) {
                check_limit(
                    "code-blocks in a sub-band",
                    geometry.band_code_blocks(&band),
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
    options: &Settings<'_>,
    layers: &Layers<'_>,
    schedule: Option<&Schedule<'_>>,
    tile: Rect,
    execution: &Execution<'_>,
) -> Result<Vec<Packet>> {
    let count = count_packets(image, options, layers, schedule, tile, execution)?;
    let mut packets = Vec::new();
    reserve(&mut packets, to_usize(count)?)?;
    for_each_precinct(image, options, tile, |first| {
        execution.check()?;
        let mut place = |layers: Range<u16>, volume| {
            packets.extend(layers.map(|layer| Packet {
                layer,
                volume,
                ..first
            }));
        };
        match schedule {
            None => place(0..layers.count(), 0),
            Some(schedule) => schedule
                .placed(first.component, first.resolution)
                .for_each(|placed| place(placed.layers, placed.volume)),
        }
        Ok(())
    })?;
    let place = |packet: &Packet| {
        let progression = schedule.map_or(options.progression, |schedule| {
            schedule.progression(packet.volume)
        });
        (packet.volume, packet.order(progression))
    };
    sort_by_key(&mut packets, &place, execution)?;
    Ok(packets)
}

/// The most items to sort without a look at the stop flag.
const SORT_GRAIN: usize = if cfg!(test) { 1 << 4 } else { 1 << 16 };

/// Sort items whose keys all differ, by halves until they are few.
fn sort_by_key<T, K: Ord>(
    items: &mut [T],
    key: &impl Fn(&T) -> K,
    execution: &Execution<'_>,
) -> Result<()> {
    execution.check()?;
    if items.len() <= SORT_GRAIN {
        items.sort_unstable_by_key(key);
        return Ok(());
    }
    let (below, _, above) = items.select_nth_unstable_by_key(items.len() / 2, key);
    sort_by_key(below, key, execution)?;
    sort_by_key(above, key, execution)
}

/// Visit the first packet of each of a tile's precincts, in the order of
/// [`CodedTile`].
fn for_each_precinct(
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
    tile: Rect,
    mut visit: impl FnMut(Packet) -> Result<()>,
) -> Result<()> {
    let (mut first_block, mut number) = (0_usize, 0);
    for (index, component) in numbered(image) {
        let geometry = tile_component(tile, options, index, component);
        for resolution in 0..=geometry.levels {
            for precinct in raster(geometry.precincts(resolution)) {
                visit(Packet {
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
                    number,
                    layer: 0,
                    volume: 0,
                })?;
                // Fewer than the packets, whose number is limited.
                number += 1;
                for band in geometry.bands(resolution) {
                    let cells = geometry.code_blocks(precinct, &band).cells;
                    first_block = to_usize(cells.width() * cells.height())?
                        .checked_add(first_block)
                        .ok_or(GeneralEncodeError::SizeOverflow)?;
                }
            }
        }
    }
    Ok(())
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
    Derived(GeneralEncodeStep),
    Expounded(&'a [GeneralEncodeStep]),
}

impl<'a> Steps<'a> {
    fn new(
        index: u16,
        component: &GeneralEncodeComponent<'a>,
        options: &GeneralEncodeOptions,
        coded_bits: u8,
    ) -> Self {
        match component.quantization {
            GeneralEncodeQuantization::Reversible => {
                // G.2.1 (PDF page 154): the difference components gain a bit.
                let difference = options.component_transform && matches!(index, 1 | 2);
                Self::Reversible {
                    precision: coded_bits + u8::from(difference),
                }
            }
            GeneralEncodeQuantization::ScalarDerived(step) => Self::Derived(step),
            GeneralEncodeQuantization::ScalarExpounded(steps) => Self::Expounded(steps),
        }
    }

    /// Whether there is a step for each of the sub-bands, or why not.
    fn check(&self, bands: &SubBands<'_>) -> core::result::Result<(), &'static str> {
        let exponents = |step: &GeneralEncodeStep| {
            let step = i16::from(step.exponent);
            let mut exponents = bands.all().map(move |band| step + i16::from(band.relative));
            // An exponent has five bits.
            exponents.all(|exponent| (0..32).contains(&exponent))
        };
        match self {
            Self::Derived(step)
                if bands.shape.is_none() && step.exponent < bands.levels.saturating_sub(1) =>
            {
                Err("the derived exponent falls below zero at the finest level")
            }
            Self::Derived(step) if bands.shape.is_some() && !exponents(step) => {
                Err("the exponent derived for a sub-band is not one of 0 to 31")
            }
            Self::Expounded(steps) if steps.len() != bands.count() => {
                Err("expounded quantisation needs a step for every sub-band")
            }
            _ => Ok(()),
        }
    }

    /// The exponent and mantissa of a sub-band. They must have passed
    /// [`check`](Self::check).
    fn step(&self, band: &SubBand) -> GeneralEncodeStep {
        match self {
            // Equation E-10 (PDF page 131).
            Self::Reversible { precision } => GeneralEncodeStep {
                exponent: precision + band.log2_gain,
                mantissa: 0,
            },
            // Equation E-5 (PDF page 130).
            Self::Derived(step) => GeneralEncodeStep {
                exponent: step.exponent.wrapping_add_signed(band.relative),
                mantissa: step.mantissa,
            },
            Self::Expounded(steps) => steps[usize::from(band.number)],
        }
    }

    /// The steps of every sub-band, in codestream order (F.3.1, PDF page 133).
    fn every(&self, bands: &SubBands<'_>) -> impl Iterator<Item = GeneralEncodeStep> {
        bands.all().map(|band| self.step(&band))
    }

    /// The guard bits that give every sub-band 1 to `most` magnitude
    /// bit-planes; empty when none do.
    /// A sub-band without coefficients is declared all the same, so it counts.
    fn guard_bit_range(&self, bands: &SubBands<'_>, most_bitplanes: u8) -> RangeInclusive<u8> {
        let (least, most) = self
            .every(bands)
            .fold((0, MAX_GUARD_BITS), |(least, most), step| {
                match (most_bitplanes + 1).checked_sub(step.exponent) {
                    Some(allowed) => (
                        least.max(2_u8.saturating_sub(step.exponent)),
                        most.min(allowed),
                    ),
                    // More than any guard bits.
                    None => (u8::MAX, most),
                }
            });
        least..=most
    }
}

/// What one component's quantisation marker segment says (A.6.4).
#[derive(Clone, Copy)]
struct Quantization<'a> {
    bands: SubBands<'a>,
    guard_bits: u8,
    steps: Steps<'a>,
    deadzone: GeneralEncodeDeadzone<'a>,
    /// Whether the step sizes are those of a trellis.
    trellis: bool,
    /// The bit-planes that a region of interest is scaled up by, which its RGN
    /// marker segment gives, or zero without one.
    region_shift: u8,
}

impl<'a> Quantization<'a> {
    /// An admitted component's quantisation, with the guard bits the caller
    /// set or else those preferred, as near as the sub-bands allow.
    fn new(
        index: u16,
        component: &GeneralEncodeComponent<'a>,
        options: &Settings<'a>,
        coded: &Coded<'a>,
    ) -> Self {
        let steps = Steps::new(index, component, options, coded.depth.bits_per_sample);
        let coding = component.coding(options);
        let bands = SubBands {
            levels: coding.decomposition_levels,
            shape: options.shapes.of(index),
        };
        let allowed = steps.guard_bit_range(&bands, component.most_bitplanes());
        let preferred = match coding.block_coder {
            GeneralEncodeBlockCoder::Classic => PREFERRED_GUARD_BITS,
            _ => PREFERRED_HT_GUARD_BITS,
        }
        .max(
            bands
                .shape
                .map_or(0, |shape| shape.guard_bits(coded.depth.bits_per_sample)),
        )
        .saturating_add(coded.extra_guard_bits)
        .min(*allowed.end());
        let mut quantization = Self {
            bands,
            guard_bits: component
                .guard_bits
                .unwrap_or(preferred.max(*allowed.start())),
            steps,
            deadzone: coded.deadzone,
            trellis: coded.trellis,
            region_shift: 0,
        };
        if component.region.is_some() {
            // The least that clears the background whatever its coefficients
            // (equation H-6, PDF page 157).
            quantization.region_shift = quantization
                .bands
                .all()
                .map(|band| quantization.bitplanes(&band))
                .fold(0, u8::max);
        }
        quantization
    }

    /// The magnitude bit-planes that a sub-band codes, with those that a region
    /// of interest adds (equation H-3, PDF page 156).
    fn coded_bitplanes(&self, band: &SubBand) -> u8 {
        self.bitplanes(band) + self.region_shift
    }

    /// The magnitude bit-planes of a sub-band, equation E-2 (PDF page 129).
    fn bitplanes(&self, band: &SubBand) -> u8 {
        self.steps.step(band).exponent + self.guard_bits - 1
    }

    /// The least B of Part 15 8.7.3 (PDF page 32) that bounds what an HT
    /// cleanup pass can hold in these bit-planes. Under the 9-7 transform a
    /// sub-band's own bound is a power of two above B's by one less than its
    /// decomposition level, half of one counting for none.
    fn magnitude_bound(&self) -> u8 {
        let reversible = matches!(self.steps, Steps::Reversible { .. });
        let bound = |band: SubBand| {
            let bitplanes = self.coded_bitplanes(&band);
            if reversible {
                bitplanes
            } else {
                (bitplanes + 1).saturating_sub(band.halvings() / 2)
            }
        };
        self.bands.all().map(bound).fold(0, u8::max)
    }

    /// The bytes that [`put_quantization`] writes: Table A.28's style and
    /// guard bits, then one or two bytes a step (Tables A.29 and A.30), and two
    /// for each adjustment of a deadzone.
    fn marker_bytes(&self) -> u16 {
        let sub_bands = self.bands.count() as u16;
        1 + match self.steps {
            Steps::Reversible { .. } => sub_bands,
            Steps::Derived(_) => 2,
            Steps::Expounded(_) => 2 * sub_bands,
        } + match self.deadzone {
            GeneralEncodeDeadzone::Standard => 0,
            GeneralEncodeDeadzone::Derived(_) => 2,
            GeneralEncodeDeadzone::Expounded(_) => 2 * sub_bands,
        }
    }

    /// Whether the two marker segments say the same. A derived step alone says
    /// nothing of the sub-bands, and an exponent alone tells their gains.
    fn is_signalled_as(&self, other: &Self) -> bool {
        self.guard_bits == other.guard_bits
            && self.steps == other.steps
            && self.deadzone == other.deadzone
            && self.trellis == other.trellis
            && (matches!(self.steps, Steps::Derived(_)) || self.bands.gain_as(&other.bands))
    }

    /// Whether every sub-band of `plane` fits its bit-planes.
    fn holds(&self, geometry: &TileComponent<'_>, plane: &[i32], stride: usize) -> Result<bool> {
        for resolution in 0..=geometry.levels {
            for band in geometry.bands(resolution) {
                if band.rect.is_empty() {
                    continue;
                }
                let magnitudes = band_rows(&band, band.rect, plane, stride)?
                    .flatten()
                    .fold(0, |bits, coefficient| bits | coefficient.unsigned_abs());
                let needed = u32::BITS - magnitudes.leading_zeros();
                if needed > self.bitplanes(&band.own).into() {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// The coded data of a tile, in component, resolution, precinct, sub-band and
/// code-block order whatever the progression.
struct CodedTile<'e> {
    blocks: Store<'e, CodedBlock>,
    /// The codeword segments of the blocks, block by block.
    segments: Store<'e, Segment>,
    data: Store<'e, u8>,
    /// Where each of `segments` could end its block and what it is worth, for
    /// [`Detail::Cuts`] and [`Detail::CutsAndErrors`] alone.
    cuts: Store<'e, RatedPass>,
    /// The error left of each block with no pass, one and so on, in squared
    /// units of the component's samples, for [`Detail::CutsAndErrors`] alone.
    errors: Store<'e, f64>,
    /// The components, for the same.
    components: Store<'e, CodedComponent>,
    detail: Detail,
}

impl<'e> CodedTile<'e> {
    fn new(execution: &'e Execution<'e>, detail: Detail) -> Self {
        Self {
            blocks: Store::new(execution),
            segments: Store::new(execution),
            data: Store::new(execution),
            cuts: Store::new(execution),
            errors: Store::new(execution),
            components: Store::new(execution),
            detail,
        }
    }

    fn ends(&self) -> CodedEnds {
        CodedEnds {
            blocks: self.blocks.len(),
            segments: self.segments.len(),
            data: self.data.len(),
        }
    }

    fn clear(&mut self) {
        self.blocks.clear();
        self.segments.clear();
        self.data.clear();
        self.cuts.clear();
        self.errors.clear();
        self.components.clear();
    }

    /// Append what `other` holds from `start` to `end`.
    fn append(&mut self, other: &Self, start: CodedEnds, end: CodedEnds) -> Result<()> {
        let own = self.ends();
        self.blocks.room(end.blocks - start.blocks)?;
        let blocks = &other.blocks[start.blocks..end.blocks];
        self.blocks.extend(blocks.iter().map(|block| CodedBlock {
            offset: block.offset - start.data + own.data,
            first_segment: block.first_segment - start.segments + own.segments,
            ..*block
        }));
        self.segments
            .append(&other.segments[start.segments..end.segments])?;
        if self.detail.has_cuts() {
            self.cuts
                .append(&other.cuts[start.segments..end.segments])?;
        }
        if self.detail == Detail::CutsAndErrors {
            // One for each pass, and one for none of each block.
            let errors = start.segments + start.blocks..end.segments + end.blocks;
            self.errors.append(&other.errors[errors])?;
        }
        self.data.append(&other.data[start.data..end.data])
    }
}

/// What a target of quality needs to know of one component of a tile.
#[derive(Clone, Copy)]
struct CodedComponent {
    /// Where its code-blocks end among those of the tile.
    end: usize,
    /// The error that quantisation leaves with every pass.
    quantiser_error: f64,
}

/// How far a [`CodedTile`] is filled.
#[derive(Clone, Copy, Default)]
struct CodedEnds {
    blocks: usize,
    segments: usize,
    data: usize,
}

/// Storage used again from tile-component to tile-component.
#[derive(Default)]
struct Workspace {
    lines: Vec<i32>,
    real_lines: Vec<f64>,
    tier1: Tier1Workspace,
}

#[derive(Default)]
struct Tier1Workspace {
    scratch: CodeBlockEncodeScratch,
    segment_lengths: Vec<usize>,
    passes: Vec<CodeBlockEncodePass>,
    rated: rate::Workspace,
    /// The coefficients of one code-block without their last bit-planes.
    halved: Vec<i32>,
    sets: rate::Slopes<f64>,
    trellis: trellis::Block,
}

/// Codes tiles one after another in the same storage.
struct TileCoder<'e> {
    workspace: Workspace,
    coded: CodedTile<'e>,
    execution: &'e Execution<'e>,
    /// The most threads for the transforms or code-blocks of a tile-component.
    threads: usize,
}

impl<'e> TileCoder<'e> {
    fn new(execution: &'e Execution<'e>, threads: usize, detail: Detail) -> Self {
        Self {
            workspace: Workspace::default(),
            coded: CodedTile::new(execution, detail),
            execution,
            threads,
        }
    }

    /// Code a tile in place of the last one.
    fn code(
        &mut self,
        image: &GeneralEncodeImage<'_>,
        options: &Settings<'_>,
        part2: GeneralEncodePart2<'_>,
        arrays: Option<&arrays::Plan<'_>>,
        grid: &TileGrid,
        tile: Rect,
    ) -> Result<()> {
        self.coded.clear();
        let parts = || parts(image, options, part2, grid, tile);
        if let Some(plan) = arrays {
            let mut planes = arrays::Planes::new(plan, grid, tile, self.execution)?;
            for part in parts() {
                let part = Part {
                    range: Some(plan.range(part.index)),
                    ..part
                };
                let plane = planes.next(&part)?;
                self.code_irreversible(&part, plane)?;
            }
            return planes.finish();
        }
        // Components 0 to 2 share one wavelet under the component transform.
        let reversible = image.components[0].quantization.is_reversible();
        let transformed = if options.component_transform { 3 } else { 0 };
        if options.component_transform && reversible {
            let mut planes = [Vec::new(), Vec::new(), Vec::new()];
            for (plane, part) in planes.iter_mut().zip(parts()) {
                *plane = load_plane(&part, self.execution)?;
            }
            let [red, green, blue] = &mut planes;
            forward_reversible_color_transform(red, green, blue)?;
            for (part, plane) in parts().zip(planes) {
                self.code_reversible(&part, plane)?;
            }
        } else if options.component_transform {
            let mut planes = [Vec::new(), Vec::new(), Vec::new()];
            for (plane, part) in planes.iter_mut().zip(parts()) {
                *plane = widen(load_plane(&part, self.execution)?, &part.coded)?;
            }
            let [red, green, blue] = &mut planes;
            forward_irreversible_color_transform_f64(red, green, blue)?;
            for (part, plane) in parts().zip(planes) {
                self.code_irreversible(&part, plane)?;
            }
        }
        for part in parts().skip(transformed) {
            self.execution.check()?;
            let plane = load_plane(&part, self.execution)?;
            if part.component.quantization.is_reversible() {
                self.code_reversible(&part, plane)?;
            } else {
                self.code_irreversible(&part, widen(plane, &part.coded)?)?;
            }
        }
        Ok(())
    }

    fn code_reversible(&mut self, part: &Part<'_>, mut plane: Vec<i32>) -> Result<()> {
        let stride = to_usize(part.geometry.rect.width())?;
        if let Some(shape) = part.geometry.shape {
            let geometry = &part.geometry;
            wavelet::analyse(&mut plane, part.index, geometry, shape, self.execution)?;
        } else {
            let lines = &mut self.workspace.lines;
            forward_wavelet(
                &part.geometry,
                &mut plane,
                stride,
                lines,
                self.execution,
                self.threads,
            )?;
        }
        self.code_coefficients(part, &mut plane, stride, 0.0)
    }

    fn code_irreversible(&mut self, part: &Part<'_>, mut plane: Vec<f64>) -> Result<()> {
        let stride = to_usize(part.geometry.rect.width())?;
        if let Some(shape) = part.geometry.shape {
            let geometry = &part.geometry;
            wavelet::analyse(&mut plane, part.index, geometry, shape, self.execution)?;
        } else {
            let lines = &mut self.workspace.real_lines;
            let geometry = &part.geometry;
            forward_irreversible_wavelet(
                geometry,
                &mut plane,
                stride,
                lines,
                self.execution,
                self.threads,
            )?;
        }
        if part.quantization.trellis {
            // The coefficients take twice the storage of indices, and the marks
            // no more than those would beside them.
            let marks = region::marks(part, self.execution)?;
            let plane = Plane::Coefficients {
                values: &plane,
                marks: marks.as_deref(),
            };
            // The errors of its passes hold that of the quantiser.
            return self.code_blocks(part, plane, stride, 0.0);
        }
        let mut coefficients = quantize(part, &plane, stride)?;
        let error = match self.coded.detail {
            Detail::CutsAndErrors => quality::quantiser_error(part, &plane, &coefficients, stride)?,
            _ => 0.0,
        };
        drop(plane);
        self.code_coefficients(part, &mut coefficients, stride, error)
    }

    /// Code the code-blocks of one tile-component's indices, which quantisation
    /// left with an error of `quantiser_error`.
    fn code_coefficients(
        &mut self,
        part: &Part<'_>,
        plane: &mut [i32],
        stride: usize,
        quantiser_error: f64,
    ) -> Result<()> {
        if !part.quantization.holds(&part.geometry, plane, stride)? {
            return Err(GeneralEncodeError::MagnitudeOverflow {
                component: part.index,
            });
        }
        region::scale(part, plane, self.execution)?;
        self.code_blocks(part, Plane::Indices(plane), stride, quantiser_error)
    }

    /// Code the code-blocks of one tile-component.
    fn code_blocks(
        &mut self,
        part: &Part<'_>,
        plane: Plane<'_>,
        stride: usize,
        quantiser_error: f64,
    ) -> Result<()> {
        let part = &Part {
            weights: match self.coded.detail.has_cuts() {
                true => Some(rate::Weights::new(part)?),
                false => None,
            },
            ..*part
        };
        let blocks = part.block_count()?;
        if self.coded.detail == Detail::CutsAndErrors {
            self.coded.components.append(&[CodedComponent {
                end: self.coded.blocks.len() + blocks,
                quantiser_error,
            }])?;
        }
        let threads = self.threads.min(plane.len() / THREAD_GRAIN).min(blocks);
        let threads = match threads {
            2.. => self.execution.affordable(CODER_BYTES, threads),
            _ => 1,
        };
        if threads > 1 {
            return self.share_blocks(part, plane, stride, blocks, threads);
        }
        self.coded.blocks.room(blocks)?;
        for block in part.blocks() {
            self.execution.check()?;
            block.code_from(
                part,
                plane,
                stride,
                &mut self.workspace.tier1,
                &mut self.coded,
            )?;
        }
        Ok(())
    }

    /// Code the code-blocks on up to `threads` threads.
    fn share_blocks(
        &mut self,
        part: &Part<'_>,
        plane: Plane<'_>,
        stride: usize,
        blocks: usize,
        threads: usize,
    ) -> Result<()> {
        let execution = self.execution;
        let mut workers = Vec::new();
        reserve(&mut workers, threads)?;
        for _ in 0..threads {
            workers.push(BlockWorker {
                tier1: Tier1Workspace::default(),
                coded: CodedTile::new(execution, self.coded.detail),
                runs: Runs::default(),
                _held: execution.hold(CODER_BYTES)?,
            });
        }
        // Enough runs for the threads to end at about the same time, however
        // the coded data is spread.
        let run = blocks.div_ceil(threads * RUNS_PER_THREAD);
        let runs = blocks.div_ceil(run);
        share(&mut workers, runs, |worker, queue| {
            worker.code(part, plane, stride, run, queue, execution)
        })?;
        self.coded.blocks.room(blocks)?;
        for number in 0..runs {
            let (worker, start, end) = taken(&mut workers, number, |worker| &mut worker.runs)?;
            self.coded.append(&worker.coded, start, end)?;
        }
        Ok(())
    }
}

/// How many runs each thread's share of the work divides into.
const RUNS_PER_THREAD: usize = 8;

/// The runs of shared work that one thread did, ascending, and how far each
/// filled the thread's storage.
struct Runs<E> {
    done: Vec<(usize, E)>,
    /// How many of them have been joined.
    joined: usize,
}

impl<E> Default for Runs<E> {
    fn default() -> Self {
        Self {
            done: Vec::new(),
            joined: 0,
        }
    }
}

impl<E> Runs<E> {
    fn push(&mut self, number: usize, end: E) -> Result<()> {
        reserve(&mut self.done, 1)?;
        self.done.push((number, end));
        Ok(())
    }
}

/// The worker that did a run, and where its storage holds the run, taking
/// runs in order.
fn taken<W, E: Copy + Default>(
    workers: &mut [W],
    number: usize,
    runs: impl Fn(&mut W) -> &mut Runs<E>,
) -> Result<(&W, E, E)> {
    for worker in workers {
        let runs = runs(worker);
        if let Some(&(next, end)) = runs.done.get(runs.joined)
            && next == number
        {
            let last = runs.joined.checked_sub(1);
            let start = last.map_or_else(E::default, |last| runs.done[last].1);
            runs.joined += 1;
            return Ok((worker, start, end));
        }
    }
    Err(GeneralEncodeError::Internal {
        message: "a run of shared work was not done",
    })
}

/// One thread's storage for the code-blocks it codes.
struct BlockWorker<'e> {
    tier1: Tier1Workspace,
    coded: CodedTile<'e>,
    runs: Runs<CodedEnds>,
    _held: Charge<'e>,
}

impl BlockWorker<'_> {
    /// Code runs of `run` code-blocks as long as the queue has any.
    fn code(
        &mut self,
        part: &Part<'_>,
        plane: Plane<'_>,
        stride: usize,
        run: usize,
        queue: &Queue,
        execution: &Execution<'_>,
    ) -> Result<()> {
        let mut blocks = part.blocks();
        let mut next = 0;
        while let Some(number) = queue.take() {
            let start = number * run;
            self.coded.blocks.room(run)?;
            for block in blocks.by_ref().skip(start - next).take(run) {
                execution.check()?;
                block.code_from(part, plane, stride, &mut self.tier1, &mut self.coded)?;
            }
            next = start + run;
            self.runs.push(number, self.coded.ends())?;
        }
        Ok(())
    }
}

/// What the code-blocks of a tile-component are coded from.
#[derive(Clone, Copy)]
enum Plane<'a> {
    /// Indices, which fit their bit-planes.
    Indices(&'a [i32]),
    /// Coefficients, for each code-block to quantise with a trellis of its own,
    /// and the marks of those that a region of interest is made of.
    Coefficients {
        values: &'a [f64],
        marks: Option<&'a [u8]>,
    },
}

impl Plane<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Indices(indices) => indices.len(),
            Self::Coefficients { values, .. } => values.len(),
        }
    }
}

/// The indices of a code-block, from its first one on.
#[derive(Clone, Copy)]
struct Indices<'a> {
    values: &'a [i32],
    stride: usize,
    /// What they come from, if that is a trellis.
    trellis: Option<&'a trellis::Block>,
}

/// One component of a tile, with how it is coded.
struct Part<'a> {
    index: u16,
    component: &'a GeneralEncodeComponent<'a>,
    /// What Part 2 makes of it.
    coded: Coded<'a>,
    geometry: TileComponent<'a>,
    style: GeneralEncodeCodeBlockStyle,
    coder: GeneralEncodeBlockCoder,
    quantization: Quantization<'a>,
    /// Whether the component transform makes it.
    transformed: bool,
    /// The whole component, which the tile has a part of.
    whole: Rect,
    /// Whether any component of the image has a region of interest.
    has_regions: bool,
    /// The square of what its errors count in fractions of, or `None` for that
    /// of its own range.
    range: Option<f64>,
    /// What errors in each sub-band are worth, if that matters.
    weights: Option<rate::Weights<'a>>,
}

/// One component's samples in a tile, or in any part of the image.
struct Source<'a> {
    index: u16,
    component: &'a GeneralEncodeComponent<'a>,
    /// What Part 2 makes of it.
    coded: Coded<'a>,
    rect: Rect,
    /// The whole component, which `rect` is a part of.
    whole: Rect,
}

impl Part<'_> {
    /// The step size of a sub-band under the irreversible transform.
    fn step_size(&self, band: &SubBand) -> Result<f64> {
        // R_I of equation E-4 (PDF page 129) is the SIZ precision, whatever
        // the component transform.
        self.quantization
            .steps
            .step(band)
            .size(self.coded.depth.bits_per_sample, band.log2_gain)
    }

    /// The code-blocks in the order of [`CodedTile`].
    fn blocks(&self) -> impl Iterator<Item = BlockToCode> {
        let geometry = &self.geometry;
        (0..=geometry.levels).flat_map(move |resolution| {
            raster(geometry.precincts(resolution)).flat_map(move |precinct| {
                geometry.bands(resolution).flat_map(move |band| {
                    let quantization = &self.quantization;
                    let bitplanes = quantization.coded_bitplanes(&band.own);
                    let weight = self.weights.as_ref();
                    let weight = weight.map(|weights| weights.band(&band.own));
                    geometry
                        .code_blocks(precinct, &band)
                        .iter()
                        .map(move |rect| BlockToCode {
                            band,
                            rect,
                            bitplanes,
                            style: self.style,
                            bypass_from: self.coded.bypass_from,
                            weight,
                        })
                })
            })
        })
    }

    fn block_count(&self) -> Result<usize> {
        let geometry = &self.geometry;
        to_usize(
            (0..=geometry.levels)
                .flat_map(|resolution| {
                    geometry
                        .bands(resolution)
                        .map(move |band| geometry.band_code_blocks(&band))
                })
                .sum(),
        )
    }
}

fn parts<'a>(
    image: &GeneralEncodeImage<'a>,
    options: &Settings<'a>,
    part2: GeneralEncodePart2<'a>,
    grid: &TileGrid,
    tile: Rect,
) -> impl Iterator<Item = Part<'a>> {
    let has_regions = image.has_regions();
    numbered(image).map(move |(index, component)| {
        let coding = component.coding(options);
        let coded = part2.coded(index, image, options);
        Part {
            index,
            component,
            coded,
            geometry: tile_component(tile, options, index, component),
            style: coding.code_block_style,
            coder: coding.block_coder,
            quantization: Quantization::new(index, component, options, &coded),
            transformed: options.component_transform && index < 3,
            whole: grid.image.sampled(component.separation()),
            has_regions,
            range: None,
            weights: None,
        }
    })
}

/// Read a tile-component's samples; see [`load_samples`].
fn load_plane(part: &Part<'_>, execution: &Execution<'_>) -> Result<Vec<i32>> {
    let source = Source {
        index: part.index,
        component: part.component,
        coded: part.coded,
        rect: part.geometry.rect,
        whole: part.whole,
    };
    load_samples(&source, execution)
}

/// Read a component's samples, shifting unsigned ones to be symmetric about
/// zero (G.1, PDF page 153), or as its point transform and DC offset say.
fn load_samples(source: &Source<'_>, execution: &Execution<'_>) -> Result<Vec<i32>> {
    let component = source.component;
    let sample_bytes = component.sample_bytes();
    if !source.coded.has_plain_samples() {
        let count = to_usize(source.rect.width() * source.rect.height())?;
        let mut samples = part2::Samples::new(&source.coded, component, count, execution)?;
        return read_plane(source, |word| samples.get(word, sample_bytes));
    }
    let half = 1_i32 << (component.bits_per_sample - 1);
    let sign_shift = 32 - 8 * sample_bytes as u32;
    read_plane(source, |word| {
        let stored = word as i32;
        let shifted = if component.signed {
            (stored << sign_shift) >> sign_shift
        } else {
            stored.wrapping_sub(half)
        };
        Ok((-half..half).contains(&shifted).then_some(shifted))
    })
}

/// Read a component's samples, each through `convert`, which takes its
/// bytes as the least significant ones of a word and gives none for a sample
/// outside the component's precision.
fn read_plane(
    source: &Source<'_>,
    mut convert: impl FnMut(u32) -> Result<Option<i32>>,
) -> Result<Vec<i32>> {
    let component = source.component;
    let whole = source.whole;
    let rect = source.rect;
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
    let (sample_bytes, step) = (component.sample_bytes(), component.step());
    let row_bytes = component.row_bytes(rect.width())?;
    // Admission measured the whole plane, so nothing inside it overflows.
    let first_column = to_usize(rect.x0 - whole.x0)?;
    let first_row = to_usize(rect.y0 - whole.y0)?;
    for (y, row) in (first_row..).zip(
        component
            .samples
            .chunks(component.stride_bytes)
            .skip(first_row)
            .take(height),
    ) {
        let row = &row[first_column * step..][..row_bytes];
        for (x, bytes) in (first_column..).zip(row.chunks(step)) {
            let mut word = [0; 4];
            word[..sample_bytes].copy_from_slice(&bytes[..sample_bytes]);
            if component.big_endian {
                word[..sample_bytes].reverse();
            }
            let Some(value) = convert(u32::from_le_bytes(word))? else {
                // A plane has at most 2^32 - 1 columns and rows.
                return Err(GeneralEncodeError::SampleOutOfRange {
                    component: source.index,
                    x: x as u32,
                    y: y as u32,
                });
            };
            plane.push(value);
        }
    }
    Ok(plane)
}

/// The plane in `f64`, which holds every sample and its transforms' every
/// lifting step to far below the finest quantiser step. Any fraction of a DC
/// offset is still to be subtracted.
fn widen(plane: Vec<i32>, coded: &Coded<'_>) -> Result<Vec<f64>> {
    let mut real = Vec::new();
    reserve(&mut real, plane.len())?;
    let fraction = coded.fraction();
    if fraction == 0.0 {
        real.extend(plane.into_iter().map(f64::from));
    } else {
        real.extend(plane.into_iter().map(|value| f64::from(value) - fraction));
    }
    Ok(real)
}

/// Quantise every sub-band by its step size (equation E-9, PDF page 130) and
/// any adjustment of its deadzone.
fn quantize(part: &Part<'_>, plane: &[f64], stride: usize) -> Result<Vec<i32>> {
    let geometry = &part.geometry;
    let mut coefficients = Vec::new();
    reserve(&mut coefficients, plane.len())?;
    coefficients.resize(plane.len(), 0);
    for resolution in 0..=geometry.levels {
        for band in geometry.bands(resolution) {
            let step = part.step_size(&band.own)?;
            let deadzone = part.quantization.deadzone;
            let adjustment = deadzone.adjustment(&band.own);
            let start = band_offset(&band, band.rect, stride)?;
            let width = to_usize(band.rect.width())?;
            for row in 0..to_usize(band.rect.height())? {
                let start = start + row * stride;
                let pairs = coefficients[start..start + width]
                    .iter_mut()
                    .zip(&plane[start..start + width]);
                if adjustment != 0 {
                    for (index, value) in pairs {
                        *index = part2::quantiser_index(value / step, adjustment);
                    }
                    continue;
                }
                for (index, value) in pairs {
                    // The cast truncates towards zero, as E-9 does. It
                    // saturates at a magnitude no guard bits admit.
                    *index = (value / step) as i32;
                }
            }
        }
    }
    Ok(coefficients)
}

/// Apply the forward 5-3 transform in place, level by level (F.4, PDF pages
/// 143 to 149), leaving each sub-band at its [`Band::plane_origin`].
fn forward_wavelet(
    geometry: &TileComponent<'_>,
    plane: &mut [i32],
    stride: usize,
    lines: &mut Vec<i32>,
    execution: &Execution<'_>,
    _threads: usize,
) -> Result<()> {
    for area in level_areas(geometry) {
        execution.check()?;
        let area @ [x0, y0, width, height] = area?;
        #[cfg(feature = "std")]
        if _threads > 1
            && let Some(result) = lines::split(
                area,
                plane,
                stride,
                execution,
                _threads,
                2,
                crate::transform::forward_reversible_5_3_line,
            )
        {
            result?;
            continue;
        }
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
    geometry: &TileComponent<'_>,
    plane: &mut [f64],
    stride: usize,
    lines: &mut Vec<f64>,
    execution: &Execution<'_>,
    _threads: usize,
) -> Result<()> {
    for area in level_areas(geometry) {
        execution.check()?;
        let area @ [x0, y0, width, height] = area?;
        #[cfg(feature = "std")]
        if _threads > 1
            && let Some(result) = lines::split(
                area,
                plane,
                stride,
                execution,
                _threads,
                1,
                crate::transform::forward_irreversible_9_7_f64_line,
            )
        {
            result?;
            continue;
        }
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
fn level_areas(geometry: &TileComponent<'_>) -> impl Iterator<Item = Result<[usize; 4]>> {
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

/// Make scratch storage at least `length` elements long, whatever it held.
fn grow<T: Copy + Default>(scratch: &mut Vec<T>, length: usize) -> Result<()> {
    if scratch.len() < length {
        *scratch = Vec::new();
        reserve(scratch, length)?;
        scratch.resize(length, T::default());
    }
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

/// One code-block of a sub-band, with how it is coded.
struct BlockToCode {
    band: Band,
    rect: Rect,
    bitplanes: u8,
    style: GeneralEncodeCodeBlockStyle,
    /// The bit-plane, counted from one, in which a bypass starts.
    bypass_from: u8,
    weight: Option<rate::Weight>,
}

impl BlockToCode {
    /// Code the block of `plane` and append it to `coded`, whose `blocks` have
    /// room for it.
    fn code_from(
        &self,
        part: &Part<'_>,
        plane: Plane<'_>,
        stride: usize,
        workspace: &mut Tier1Workspace,
        coded: &mut CodedTile<'_>,
    ) -> Result<()> {
        let start = band_offset(&self.band, self.rect, stride)?;
        let (values, marks) = match plane {
            Plane::Indices(indices) => {
                let indices = Indices {
                    values: &indices[start..],
                    stride,
                    trellis: None,
                };
                return self.code_with(part.coder, indices, workspace, coded);
            }
            Plane::Coefficients { values, marks } => (&values[start..], marks),
        };
        let width = to_usize(self.rect.width())?;
        let region_shift = part.quantization.region_shift;
        let mut block = core::mem::take(&mut workspace.trellis);
        let fits = block.quantise(&trellis::Coefficients {
            values,
            marks: marks.map(|marks| &marks[start..]),
            stride,
            width,
            height: to_usize(self.rect.height())?,
            step: part.step_size(&self.band.own)?,
            bitplanes: self.bitplanes - region_shift,
            region_shift,
            measured: self.weight.is_some(),
        })?;
        if !fits {
            return Err(GeneralEncodeError::MagnitudeOverflow {
                component: part.index,
            });
        }
        let own = Self {
            weight: self.weight.map(rate::Weight::of_trellis),
            ..*self
        };
        let indices = Indices {
            values: block.indices(),
            stride: width,
            trellis: Some(&block),
        };
        own.code_with(part.coder, indices, workspace, coded)?;
        workspace.trellis = block;
        Ok(())
    }

    /// Code the block's `indices` and append it to `coded`.
    fn code_with(
        &self,
        coder: GeneralEncodeBlockCoder,
        indices: Indices<'_>,
        workspace: &mut Tier1Workspace,
        coded: &mut CodedTile<'_>,
    ) -> Result<()> {
        match coder {
            GeneralEncodeBlockCoder::Classic => self.code(indices, workspace, coded),
            GeneralEncodeBlockCoder::HighThroughput(passes) => match self.weight {
                Some(weight) => {
                    self.code_high_throughput_sets(passes, weight, indices, workspace, coded)
                }
                None => self.code_high_throughput(passes, indices, workspace, coded),
            },
            GeneralEncodeBlockCoder::Mixed(passes) => {
                self.code_smaller(passes, indices, workspace, coded)
            }
        }
    }

    /// Code the block with the classic coder of Part 1.
    fn code(
        &self,
        indices: Indices<'_>,
        workspace: &mut Tier1Workspace,
        coded: &mut CodedTile<'_>,
    ) -> Result<()> {
        let side =
            |length: u64| u16::try_from(length).map_err(|_| GeneralEncodeError::SizeOverflow);
        let dimensions =
            CodeBlockDimensions::new(side(self.rect.width())?, side(self.rect.height())?)?;
        // Room for more than a block of incompressible coefficients takes
        // and more than ends every pass, so that growth happens here, where
        // it can fail.
        const MOST_PASSES: usize = 3 * MAX_MAGNITUDE_BITPLANES as usize - 2;
        coded
            .data
            .room(dimensions.coefficient_count() * 8 + 64 + 8 * MOST_PASSES)?;
        coded.segments.room(MOST_PASSES)?;
        let offset = coded.data.len();
        let spec = CodeBlockEncodeSpec {
            dimensions,
            subband: match self.band.own.orientation {
                Orientation::Ll => Subband::LowLow,
                Orientation::Hl => Subband::HighLow,
                Orientation::Lh => Subband::LowHigh,
                Orientation::Hh => Subband::HighHigh,
            },
            available_bitplanes: self.bitplanes,
            code_block_style: self.style.0,
        };
        let lengths = &mut workspace.segment_lengths;
        let ends = &mut workspace.passes;
        lengths.clear();
        ends.clear();
        if let Some(weight) = self.weight.filter(|_| coded.detail.has_cuts()) {
            return rate::code(indices, spec, self.bypass_from, weight, workspace, coded);
        }
        let detail = if let Detail::Passes(most_passes) = coded.detail {
            reserve(ends, MOST_PASSES)?;
            CodeBlockEncodeDetail::Passes(ends, most_passes.into())
        } else {
            reserve(lengths, MOST_PASSES)?;
            CodeBlockEncodeDetail::Segments(lengths)
        };
        let block = encode_code_block_with_bypass_from(
            indices.values,
            indices.stride,
            spec,
            self.bypass_from,
            &mut coded.data,
            detail,
            &mut workspace.scratch,
        )?;
        let passes = if block.included {
            u8::try_from(block.pass_count).map_err(|_| GeneralEncodeError::SizeOverflow)?
        } else {
            0
        };
        let first_segment = coded.segments.len();
        let by_pass = matches!(coded.detail, Detail::Passes(_));
        if by_pass && ends.len() != usize::from(passes) {
            return Err(SEGMENTS_DISAGREE);
        }
        let mut start = 0;
        for end in ends {
            coded.segments.push(Segment {
                length: u32::try_from(end.byte_len - start)
                    .map_err(|_| GeneralEncodeError::SizeOverflow)?,
                passes: 1,
                terminated: end.terminated,
                layer: 0,
            });
            start = end.byte_len;
        }
        let mut lengths = lengths.iter();
        let mut segment_passes = 0;
        let whole = if by_pass { 0 } else { passes };
        for pass in 0..whole {
            segment_passes += 1;
            if pass + 1 == passes || self.style.terminates_after(pass, self.bypass_from) {
                let length = lengths.next().ok_or(SEGMENTS_DISAGREE)?;
                coded.segments.push(Segment {
                    length: u32::try_from(*length).map_err(|_| GeneralEncodeError::SizeOverflow)?,
                    passes: segment_passes,
                    terminated: true,
                    layer: 0,
                });
                segment_passes = 0;
            }
        }
        if lengths.next().is_some() {
            return Err(SEGMENTS_DISAGREE);
        }
        coded.blocks.push(CodedBlock {
            offset,
            length: u32::try_from(block.byte_len).map_err(|_| GeneralEncodeError::SizeOverflow)?,
            first_segment,
            segments: (coded.segments.len() - first_segment) as u8,
            passes,
            zero_planes: block.missing_bitplanes,
            told_apart: false,
        });
        Ok(())
    }

    /// Code the block as [`code`](Self::code) does, as one HT set (Part 15
    /// B.1, PDF page 40): a cleanup pass, and its refinement passes where
    /// `passes` asks for them and they lose nothing.
    fn code_high_throughput(
        &self,
        passes: GeneralEncodeHtPasses,
        indices: Indices<'_>,
        workspace: &mut Tier1Workspace,
        coded: &mut CodedTile<'_>,
    ) -> Result<()> {
        let side =
            |length: u64| u16::try_from(length).map_err(|_| GeneralEncodeError::SizeOverflow);
        let (width, height) = (side(self.rect.width())?, side(self.rect.height())?);
        let Indices {
            values: coefficients,
            stride,
            trellis,
        } = indices;
        // The zero bit-planes are those above the cleanup pass's last one,
        // whatever the coefficients (Part 15 B.3 and 7.6, PDF pages 41 and
        // 30). The block coder takes no fewer than two, which changes none of
        // its bytes.
        let cleanup = |coefficients: &[i32], stride, bitplanes: u8| {
            let block =
                try_encode_ht_cleanup_block(coefficients, width, height, stride, bitplanes.max(2))?;
            Ok::<_, GeneralEncodeError>(block.map(|block| block.segment))
        };

        let mut refined = None;
        // A decoder can only follow a trellis whose last bit-plane a cleanup
        // pass codes (ISO/IEC 15444-2:2021 D.4, PDF page 60).
        let may_refine = passes == GeneralEncodeHtPasses::Refinement && trellis.is_none();
        if may_refine && self.bitplanes > 1 {
            let refinement = encode_ht_refinement_segment(&HtRefinementEncodeRequest {
                coefficients,
                width,
                height,
                stride,
                magnitude_refinement: true,
                vertically_causal: self
                    .style
                    .contains(GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL),
            })?;
            if refinement.exact {
                let halved = &mut workspace.halved;
                halved.clear();
                reserve(halved, usize::from(width) * usize::from(height))?;
                for row in coefficients.chunks(stride).take(height.into()) {
                    halved.extend(row[..width.into()].iter().map(|value| value / 2));
                }
                // A block of zeros has no cleanup pass to refine.
                refined = cleanup(halved, width.into(), self.bitplanes - 1)?
                    .map(|cleanup| (cleanup, refinement));
            }
        }
        let (cleanup, refinement) = match refined {
            Some((cleanup, refinement)) => (Some(cleanup), Some(refinement)),
            None => (cleanup(coefficients, stride, self.bitplanes)?, None),
        };

        let offset = coded.data.len();
        let first_segment = coded.segments.len();
        coded.segments.room(3)?;
        let mut passes = 0;
        let mut put = |bytes: &[u8], own_passes, terminated| {
            coded.data.append(bytes)?;
            coded.segments.push(Segment {
                length: u32::try_from(bytes.len()).map_err(|_| GeneralEncodeError::SizeOverflow)?,
                passes: own_passes,
                terminated,
                layer: 0,
            });
            passes += own_passes;
            Ok::<_, GeneralEncodeError>(())
        };
        // At most so many passes are of use.
        let most = match coded.detail {
            Detail::Passes(most) => most,
            _ => u8::MAX,
        };
        if let Some(cleanup) = cleanup.as_ref().filter(|_| most > 0) {
            put(cleanup, 1, true)?;
        }
        // The refinement passes share a segment (Part 15 B.2, PDF page 40),
        // which a layer may end after the first of them.
        if let Some(refinement) = &refinement {
            let (propagation, magnitudes) = refinement.segment.split_at(refinement.sigprop_len);
            match (coded.detail, most) {
                (Detail::Passes(_), 0..2) => {}
                (Detail::Passes(_), 2) => put(propagation, 1, true)?,
                (Detail::Passes(_), _) => {
                    put(propagation, 1, false)?;
                    put(magnitudes, 1, true)?;
                }
                _ => put(&refinement.segment, 2, true)?,
            }
        }
        coded.blocks.push(CodedBlock {
            offset,
            length: u32::try_from(coded.data.len() - offset)
                .map_err(|_| GeneralEncodeError::SizeOverflow)?,
            first_segment,
            segments: (coded.segments.len() - first_segment) as u8,
            passes,
            zero_planes: self.bitplanes - if refinement.is_some() { 2 } else { 1 },
            told_apart: false,
        });
        Ok(())
    }

    /// Code every HT set of the block, for layers to choose from.
    fn code_high_throughput_sets(
        &self,
        passes: GeneralEncodeHtPasses,
        weight: rate::Weight,
        indices: Indices<'_>,
        workspace: &mut Tier1Workspace,
        coded: &mut CodedTile<'_>,
    ) -> Result<()> {
        let side =
            |length: u64| u16::try_from(length).map_err(|_| GeneralEncodeError::SizeOverflow);
        let block = sets::Coefficients {
            values: indices.values,
            stride: indices.stride,
            width: side(self.rect.width())?,
            height: side(self.rect.height())?,
            bitplanes: self.bitplanes,
            refined: passes == GeneralEncodeHtPasses::Refinement,
            vertically_causal: self
                .style
                .contains(GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL),
            trellis: indices.trellis,
        };
        let Tier1Workspace { halved, sets, .. } = workspace;
        sets::code(&block, weight, halved, sets, coded)
    }

    /// Code the block as [`code`](Self::code) and as
    /// [`code_high_throughput`](Self::code_high_throughput) do, and leave in
    /// `coded` the one of fewer bytes, or the second of two alike. For more
    /// than one layer that one is coded again as they need it, so that the
    /// kind of a block does not depend on the layers.
    fn code_smaller(
        &self,
        passes: GeneralEncodeHtPasses,
        indices: Indices<'_>,
        workspace: &mut Tier1Workspace,
        coded: &mut CodedTile<'_>,
    ) -> Result<()> {
        const NOT_CODED: GeneralEncodeError = GeneralEncodeError::Internal {
            message: "a coded code-block was not recorded",
        };
        let detail = core::mem::replace(&mut coded.detail, Detail::Segments);
        self.code(indices, workspace, coded)?;
        let classic = coded.blocks.pop().ok_or(NOT_CODED)?;
        let (data, segments) = (coded.data.len(), coded.segments.len());
        self.code_high_throughput(passes, indices, workspace, coded)?;
        let block = coded.blocks.last_mut().ok_or(NOT_CODED)?;
        if block.length <= classic.length {
            coded.data.drain(classic.offset..data);
            coded.segments.drain(classic.first_segment..segments);
            block.offset = classic.offset;
            block.first_segment = classic.first_segment;
            block.told_apart = true;
        } else {
            coded.data.truncate(data);
            coded.segments.truncate(segments);
            *block = classic;
        }
        coded.detail = detail;
        if detail == Detail::Segments {
            return Ok(());
        }
        let is_high_throughput = block.told_apart;
        coded.blocks.pop();
        coded.data.truncate(classic.offset);
        coded.segments.truncate(classic.first_segment);
        if !is_high_throughput {
            return self.code(indices, workspace, coded);
        }
        let coder = GeneralEncodeBlockCoder::HighThroughput(passes);
        self.code_with(coder, indices, workspace, coded)?;
        coded.blocks.last_mut().ok_or(NOT_CODED)?.told_apart = true;
        Ok(())
    }
}

const SEGMENTS_DISAGREE: GeneralEncodeError = GeneralEncodeError::Internal {
    message: "Tier-1 ended other coding passes than the style does",
};

const SOC: u16 = 0xff4f;
const CAP: u16 = 0xff50;
const SIZ: u16 = 0xff51;
const COD: u16 = 0xff52;
const COC: u16 = 0xff53;
const QCD: u16 = 0xff5c;
const QCC: u16 = 0xff5d;
const RGN: u16 = 0xff5e;
const SOT: u16 = 0xff90;
const SOP: u16 = 0xff91;
const EPH: u16 = 0xff92;
const SOD: u16 = 0xff93;
const EOC: u16 = 0xffd9;

/// An admitted image and how to encode it.
#[derive(Clone, Copy)]
struct Encoder<'e> {
    image: &'e GeneralEncodeImage<'e>,
    options: &'e Settings<'e>,
    markers: &'e GeneralEncodeMarkers<'e>,
    /// What makes the image's own components of those in `image`, if they are
    /// not the same.
    arrays: Option<&'e arrays::Plan<'e>>,
    layers: &'e Layers<'e>,
    grid: &'e TileGrid,
    execution: &'e Execution<'e>,
    /// The most threads to use.
    threads: usize,
    /// The tiles, where all are coded before the first is written.
    coded: Option<&'e [CodedTile<'e>]>,
}

impl<'e> Encoder<'e> {
    /// Make the checks that need all tiles' packets, and those of the quality
    /// layers' targets. Returns the main header and the sizes of layers that
    /// have target sizes. The header lacks what depends on the coded data, and
    /// the comments, which can be long.
    fn plan(self, demand: &Demand) -> Result<(Schedules<'e>, Store<'e, u8>, Option<Sizes>)> {
        let Self {
            image,
            options,
            markers,
            arrays,
            layers,
            grid,
            execution,
            ..
        } = self;
        let mut schedules = Schedules::new(markers, image, options, layers.count(), execution)?;
        let mut sizes = Sizes::new(self, demand)?;
        check_packets(image, options, layers, &mut schedules, grid, |packets| {
            if let Some(sizes) = &mut sizes {
                sizes.add_tile_part(packets);
            }
        })?;
        let mut header = Store::new(execution);
        let count = layers.count();
        write_main_header(&mut header, image, options, markers, arrays, count, grid)?;
        if let Some(sizes) = &mut sizes {
            let progressions = markers::tile_progression_bytes(markers, image.components.len());
            let styles = tile_style_bytes(image, options)
                .checked_mul(to_usize(grid.count())?)
                .ok_or(GeneralEncodeError::SizeOverflow)?;
            let comments = to_usize(markers::comment_bytes(markers.comments))?;
            let fixed = (header.len() + progressions + EOC.to_be_bytes().len())
                .checked_add(styles)
                .and_then(|fixed| fixed.checked_add(comments))
                .ok_or(GeneralEncodeError::SizeOverflow)?;
            let limit = options.profile.max_frame_bytes();
            sizes.set_targets(layers, demand.samples, fixed, limit)?;
        }
        Ok((schedules, header, sizes))
    }

    /// Write the codestream to `output`, holding the storage of `demand`
    /// already.
    fn write_codestream(self, demand: &Demand, output: &mut Store<'_, u8>) -> Result<()> {
        let (schedules, header, sizes) = self.plan(demand)?;
        if !self.layers.detail().has_cuts() {
            return self.write_planned(demand, schedules, &header, output);
        }
        let start = output.len();
        let mut tiles = rate::code_tiles(self, demand)?;
        if let Layers::Quality { targets, .. } = *self.layers {
            quality::choose_layers(self, targets, &mut tiles)?;
        }
        if let Some(sizes) = &sizes {
            rate::choose_layers(self, sizes, &mut tiles)?;
        }
        sets::close_up(self.execution, &mut tiles)?;
        let encoder = Encoder {
            coded: Some(&tiles),
            ..self
        };
        encoder.write_planned(demand, schedules, &header, output)?;
        sizes.map_or(Ok(()), |sizes| sizes.check_written(output.len() - start))
    }

    fn write_planned(
        self,
        demand: &Demand,
        schedules: Schedules<'e>,
        header: &[u8],
        output: &mut Store<'_, u8>,
    ) -> Result<()> {
        let Self {
            markers, execution, ..
        } = self;
        let start = output.len();
        output.append(header)?;
        put_comments(output, markers.comments)?;
        let main_header_end = output.len();
        let mut index = PacketIndex::new(execution);
        self.write_tiles(demand, schedules, &mut index, output)?;
        let mut pointers = Store::new(execution);
        if markers.tile_part_lengths {
            markers::put_tile_part_lengths(&mut pointers, &index.tile_parts)?;
        }
        index.main_headers.put_main_packet_headers(&mut pointers)?;
        insert(output, main_header_end, &pointers)?;
        output.append(&EOC.to_be_bytes())?;
        let bytes = output.len() - start;
        cinema::check_written(self.options.profile, bytes, &index.tile_parts)
    }

    /// Code and write every tile: several at once where there are as many as
    /// threads and the working bytes hold two or more, or else one after
    /// another with their code-blocks shared among the threads.
    fn write_tiles(
        self,
        demand: &Demand,
        schedules: Schedules<'e>,
        index: &mut PacketIndex<'_>,
        output: &mut Store<'_, u8>,
    ) -> Result<()> {
        let tiles = to_usize(self.grid.count())?;
        let (threads, run) = self.tile_threads(demand, tiles);
        if threads == 1 {
            return self
                .tile_writer(schedules, self.threads)
                .write(0..tiles, index, output);
        }
        // A wave of tiles at a time, so that few wait in working storage for
        // the ones before them.
        let own = self.tile_writer(schedules, 1);
        let mut workers = self.tile_workers(demand, own, threads)?;
        for start in (0..tiles).step_by(threads * WAVE_RUNS * run) {
            let wave = start..tiles.min(start + threads * WAVE_RUNS * run);
            share_wave(&mut workers, wave, run, index, output)?;
        }
        Ok(())
    }

    /// How many threads are to take tiles, one if they are to share the
    /// code-blocks of each instead, and how many tiles to take at a time.
    fn tile_threads(&self, demand: &Demand, tiles: usize) -> (usize, usize) {
        let samples = to_usize(demand.samples).unwrap_or(usize::MAX);
        let mut threads = self.threads.min(samples / THREAD_GRAIN);
        if threads <= 1 || tiles < threads {
            return (1, 1);
        }
        threads = 1 + self.execution.affordable(demand.working, threads - 1);
        let run = THREAD_GRAIN / (samples / tiles).max(1);
        (threads, run.clamp(1, tiles.div_ceil(threads)))
    }

    /// Storage to write tiles on one thread, with up to `threads` to code the
    /// code-blocks if they are still to be coded.
    fn tile_writer(self, schedules: Schedules<'e>, threads: usize) -> TileWriter<'e> {
        let source = match self.coded {
            Some(tiles) => TileSource::Coded(tiles),
            None => TileSource::Image(TileCoder::new(
                self.execution,
                threads,
                self.layers.detail(),
            )),
        };
        TileWriter {
            encoder: self,
            source,
            schedules,
        }
    }

    /// Storage for `threads` threads that code tiles, `own` among it.
    fn tile_workers(
        self,
        demand: &Demand,
        own: TileWriter<'e>,
        threads: usize,
    ) -> Result<Vec<TileWorker<'e>>> {
        let execution = self.execution;
        let mut workers = Vec::new();
        reserve(&mut workers, threads)?;
        // The encode itself holds what `own` needs.
        workers.push(TileWorker::new(own, execution.hold(0)?));
        for _ in 1..threads {
            let held = execution.hold(demand.working)?;
            let schedules = Schedules::new(
                self.markers,
                self.image,
                self.options,
                self.layers.count(),
                execution,
            )?;
            workers.push(TileWorker::new(self.tile_writer(schedules, 1), held));
        }
        Ok(workers)
    }
}

/// Code and write one wave of tiles, `run` at a time, and join them in order.
fn share_wave(
    workers: &mut [TileWorker<'_>],
    tiles: Range<usize>,
    run: usize,
    index: &mut PacketIndex<'_>,
    output: &mut Store<'_, u8>,
) -> Result<()> {
    let runs = tiles.len().div_ceil(run);
    share(workers, runs, |worker, queue| {
        worker.output.clear();
        worker.index.clear();
        worker.runs = Runs::default();
        while let Some(number) = queue.take() {
            let start = tiles.start + number * run;
            worker.writer.write(
                start..tiles.end.min(start + run),
                &mut worker.index,
                &mut worker.output,
            )?;
            let end = (worker.output.len(), worker.index.ends());
            worker.runs.push(number, end)?;
        }
        Ok(())
    })?;
    for number in 0..runs {
        let (worker, start, end) = taken(workers, number, |worker| &mut worker.runs)?;
        output.append(&worker.output[start.0..end.0])?;
        index.append(&worker.index, start.1, end.1)?;
    }
    Ok(())
}

/// How many runs of tiles each thread takes in one wave.
const WAVE_RUNS: usize = 4;

/// Codes and writes tiles one after another.
struct TileWriter<'e> {
    encoder: Encoder<'e>,
    source: TileSource<'e>,
    schedules: Schedules<'e>,
}

/// Where a [`TileWriter`] has its coded tiles from.
#[expect(
    clippy::large_enum_variant,
    reason = "there is one for each thread, and no more"
)]
enum TileSource<'e> {
    /// It codes each when it is to be written.
    Image(TileCoder<'e>),
    /// All are coded already.
    Coded(&'e [CodedTile<'e>]),
}

impl TileWriter<'_> {
    /// Append the tile-parts of `tiles` to `output`, and to `index` what the
    /// main header is to say of them.
    fn write(
        &mut self,
        tiles: Range<usize>,
        index: &mut PacketIndex<'_>,
        output: &mut Store<'_, u8>,
    ) -> Result<()> {
        let Encoder {
            image,
            options,
            markers,
            arrays,
            layers,
            grid,
            execution,
            ..
        } = self.encoder;
        let numbered = grid.tiles().zip(0_u16..);
        for (tile, number) in numbered.skip(tiles.start).take(tiles.len()) {
            execution.check()?;
            let coded = match &mut self.source {
                TileSource::Image(coder) => {
                    coder.code(image, options, markers.part2, arrays, grid, tile)?;
                    &coder.coded
                }
                TileSource::Coded(tiles) => &tiles[usize::from(number)],
            };
            let schedule = self.schedules.tile(number)?;
            let packets = plan_packets(image, options, layers, schedule, tile, execution)?;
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
            tile.write(&packets, index, output)?;
        }
        Ok(())
    }
}

/// One thread's storage for the tiles it codes.
struct TileWorker<'e> {
    writer: TileWriter<'e>,
    index: PacketIndex<'e>,
    output: Store<'e, u8>,
    runs: Runs<(usize, IndexEnds)>,
    _held: Charge<'e>,
}

impl<'e> TileWorker<'e> {
    fn new(writer: TileWriter<'e>, held: Charge<'e>) -> Self {
        let execution = writer.encoder.execution;
        Self {
            writer,
            index: PacketIndex::new(execution),
            output: Store::new(execution),
            runs: Runs::default(),
            _held: held,
        }
    }
}

/// Insert `bytes` at `place`, moving what follows within the same storage.
fn insert(output: &mut Store<'_, u8>, place: usize, bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let end = output.len();
    output.room(bytes.len())?;
    output.resize(end + bytes.len(), 0);
    output.copy_within(place..end, place + bytes.len());
    output[place..][..bytes.len()].copy_from_slice(bytes);
    Ok(())
}

/// What the tile-parts written so far leave for headers to hold.
struct PacketIndex<'e> {
    /// Tile and Psot of every tile-part, when TLM asks for them.
    tile_parts: Store<'e, (u16, u32)>,
    /// Packet headers for PPM.
    main_headers: Series<'e>,
    /// Packet headers, and lengths for PLT, of one tile-part.
    headers: Series<'e>,
    lengths: Series<'e>,
}

/// How far the parts of a [`PacketIndex`] that last are filled.
#[derive(Clone, Copy, Default)]
struct IndexEnds {
    tile_parts: usize,
    main_headers: (usize, usize),
}

impl<'e> PacketIndex<'e> {
    fn new(execution: &'e Execution<'e>) -> Self {
        Self {
            tile_parts: Store::new(execution),
            main_headers: Series::new(execution),
            headers: Series::new(execution),
            lengths: Series::new(execution),
        }
    }

    fn ends(&self) -> IndexEnds {
        IndexEnds {
            tile_parts: self.tile_parts.len(),
            main_headers: self.main_headers.filled(),
        }
    }

    fn clear(&mut self) {
        self.tile_parts.clear();
        self.main_headers.clear();
    }

    /// Append what `other` holds from `start` to `end`.
    fn append(&mut self, other: &PacketIndex<'_>, start: IndexEnds, end: IndexEnds) -> Result<()> {
        self.tile_parts
            .append(&other.tile_parts[start.tile_parts..end.tile_parts])?;
        self.main_headers
            .append(&other.main_headers, start.main_headers, end.main_headers)
    }
}

/// A coded tile, with what its tile-parts are written from.
struct Tile<'a> {
    image: &'a GeneralEncodeImage<'a>,
    options: &'a Settings<'a>,
    markers: &'a GeneralEncodeMarkers<'a>,
    layers: &'a Layers<'a>,
    tile: Rect,
    number: u16,
    coded: &'a CodedTile<'a>,
    execution: &'a Execution<'a>,
}

impl Tile<'_> {
    /// Write the tile-parts that divide `packets`.
    fn write(
        &self,
        packets: &[Packet],
        index: &mut PacketIndex<'_>,
        output: &mut Store<'_, u8>,
    ) -> Result<()> {
        let markers = self.markers;
        let count = u8::try_from(tile_parts(self.options, packets).count())
            .map_err(|_| GeneralEncodeError::SizeOverflow)?;
        // What the layers leave out is still in the coded data.
        let kept = self.coded.blocks.iter().map(|block| block.length as usize);
        output.room(kept.sum())?;
        let headers = self.layered_headers()?;
        let mut first_packet = 0_usize;
        for (packets, part) in tile_parts(self.options, packets).zip(0_u8..) {
            self.write_headers(packets, &headers, index)?;
            let start = output.len();
            output.room(12)?;
            put_u16(output, SOT);
            put_u16(output, 10);
            put_u16(output, self.number); // Isot
            let length_field = output.len();
            put_u32(output, 0); // Psot, below
            output.extend([part, count]); // TPsot and TNsot
            if part == 0 {
                put_tile_styles(output, self.image, self.options)?;
                let volumes = markers.tile_volumes(self.number).unwrap_or_default();
                let components = self.image.components.len();
                put_progression_changes(output, volumes, components, self.layers.count())?;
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
            output.append(&SOD.to_be_bytes())?;
            for (packet, number) in packets.iter().zip(0..) {
                self.execution.check()?;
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
                index.tile_parts.append(&[(self.number, length)])?;
            }
        }
        Ok(())
    }

    /// The packet headers of all of the tile where there are several layers,
    /// by precinct and then layer. The layers of a precinct build on one
    /// another, and most progressions put other packets between them.
    fn layered_headers(&self) -> Result<Series<'_>> {
        let mut headers = Series::new(self.execution);
        let layers = self.layers.count();
        if layers > 1 {
            for_each_precinct(self.image, self.options, self.tile, |packet| {
                let bands = self.bands(&packet)?;
                let mut precinct = PrecinctHeaders::new(&bands, &self.coded.segments, self.layers)?;
                for layer in 0..layers {
                    self.execution.check()?;
                    precinct.write(layer, &mut headers.bytes)?;
                    headers.end_item()?;
                }
                Ok(())
            })?;
        }
        Ok(headers)
    }

    /// Write the headers of a tile-part's packets, and the packet lengths if
    /// PLT asks for them, in place of whatever the index held of either. Those
    /// of several layers are in `layered`.
    fn write_headers(
        &self,
        packets: &[Packet],
        layered: &Series<'_>,
        index: &mut PacketIndex<'_>,
    ) -> Result<()> {
        index.headers.clear();
        index.lengths.clear();
        for packet in packets {
            self.execution.check()?;
            let bands = self.bands(packet)?;
            let headers = &mut index.headers.bytes;
            let start = headers.len();
            if self.layers.count() > 1 {
                let layers = usize::from(self.layers.count());
                let place = packet.number as usize * layers + usize::from(packet.layer);
                headers.append(layered.item(place))?;
            } else {
                PrecinctHeaders::new(&bands, &self.coded.segments, self.layers)?
                    .write(packet.layer, headers)?;
            }
            headers.room(2)?;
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
                for contribution in self.contributions(&bands, packet.layer) {
                    length += contribution?.length;
                }
                index.lengths.push_packet_length(length)?;
            }
        }
        Ok(())
    }

    /// Write what the bit stream holds of one packet: the SOP marker segment,
    /// the header and the code-blocks' bytes (A.8.1, B.9 and B.10).
    fn write_packet(
        &self,
        output: &mut Store<'_, u8>,
        packet: &Packet,
        number: u16,
        header: &[u8],
    ) -> Result<()> {
        let bands = self.bands(packet)?;
        if self.markers.start_of_packet {
            output.room(6)?;
            put_u16(output, SOP);
            put_u16(output, 4);
            put_u16(output, number);
        }
        if self.markers.packet_headers == GeneralEncodePacketHeaders::BitStream {
            output.append(header)?;
        }
        for contribution in self.contributions(&bands, packet.layer) {
            let Contribution { offset, length } = contribution?;
            output.append(&self.coded.data[offset..][..length])?;
        }
        Ok(())
    }

    /// What the packet of `layer` holds of each code-block of its precinct.
    fn contributions(
        &self,
        bands: &[PrecinctBand<'_>],
        layer: u16,
    ) -> impl Iterator<Item = Result<Contribution>> {
        let segments = &self.coded.segments;
        bands
            .iter()
            .flat_map(|band| band.blocks)
            .map(move |block| self.layers.contribution(block, segments, layer))
    }

    /// The code-blocks of a packet, by sub-band.
    fn bands(&self, packet: &Packet) -> Result<PacketBands<'_>> {
        let component = &self.image.components[usize::from(packet.component)];
        let geometry = tile_component(self.tile, self.options, packet.component, component);
        let mut next = packet.first_block;
        let mut bands = PacketBands::new(geometry.sub_bands().most())?;
        for (slot, band) in bands.iter_mut().zip(geometry.bands(packet.resolution)) {
            let cells = geometry.code_blocks(packet.precinct, &band).cells;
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

/// The code-blocks of a packet in each sub-band of its resolution level. Those
/// past the last one have none.
enum PacketBands<'a> {
    /// As many as Part 1 has.
    Few([PrecinctBand<'a>; 3]),
    Many(Vec<PrecinctBand<'a>>),
}

impl PacketBands<'_> {
    fn new(most: usize) -> Result<Self> {
        let none = || PrecinctBand {
            columns: 0,
            blocks: &[],
        };
        if most <= 3 {
            return Ok(Self::Few(core::array::from_fn(|_| none())));
        }
        let mut bands = Vec::new();
        reserve(&mut bands, most)?;
        bands.extend(core::iter::repeat_with(none).take(most));
        Ok(Self::Many(bands))
    }
}

impl<'a> core::ops::Deref for PacketBands<'a> {
    type Target = [PrecinctBand<'a>];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Few(bands) => bands,
            Self::Many(bands) => bands,
        }
    }
}

impl core::ops::DerefMut for PacketBands<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Few(bands) => bands,
            Self::Many(bands) => bands,
        }
    }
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

/// Write SOC, SIZ (A.5.1), COD (A.6.1) for component 0 and QCD (A.6.4) for the
/// first component with as many steps as that needs, COC (A.6.2) and QCC
/// (A.6.5) for each component that differs from them, RGN (A.6.3) for each that
/// has a region of interest, those of Part 2, and any POC. Any COM, TLM and PPM
/// follow.
fn write_main_header(
    output: &mut Store<'_, u8>,
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
    markers: &GeneralEncodeMarkers<'_>,
    arrays: Option<&arrays::Plan<'_>>,
    layers: u16,
    grid: &TileGrid,
) -> Result<()> {
    let components = image.components.len();
    let count = u16::try_from(components).map_err(|_| GeneralEncodeError::SizeOverflow)?;
    let codings = || {
        numbered(image).map(|(index, component)| {
            (
                index,
                CodingFields::new(index, component, options),
                Quantization::new(
                    index,
                    component,
                    options,
                    &markers.part2.coded(index, image, options),
                ),
            )
        })
    };
    // QCD has a step for each sub-band of the component with the most levels,
    // even if each such component has a QCC (A.6.4, PDF page 52), or one
    // derived step. Under Part 2 the most levels are not the most sub-bands,
    // which are what it is to have.
    let most_bands = codings()
        .map(|(_, _, quantization)| quantization.bands.count())
        .max();
    let default_quantization =
        codings()
            .map(|(_, _, quantization)| quantization)
            .find(|quantization| {
                matches!(quantization.steps, Steps::Derived(_))
                    || Some(quantization.bands.count()) == most_bands
            });
    let (Some((_, default_coding, _)), Some(default_quantization)) =
        (codings().next(), default_quantization)
    else {
        return Err(GeneralEncodeError::Internal {
            message: "an image without components was admitted",
        });
    };
    // For every component at most 6 bytes and its quantisation in QCC, 7
    // bytes and its coding in COC and 3 bytes in SIZ, and under 128 bytes
    // besides, 38 of them the coding in COD.
    let values: usize = codings()
        .map(|(_, coding, quantization)| {
            usize::from(coding.marker_bytes()) + usize::from(quantization.marker_bytes())
        })
        .sum();
    // RGN takes up to 8 bytes.
    let regions = image
        .components
        .iter()
        .filter(|component| component.region.is_some());
    let extensions = arrays.map_or_else(
        || markers.part2.segment_bytes(image),
        arrays::Plan::segment_bytes,
    ) + options.shapes.segment_bytes();
    output.room(128 + 16 * components + values + 8 * regions.count() + extensions)?;

    put_u16(output, SOC);

    put_u16(output, SIZ);
    put_u16(output, 38 + 3 * count);
    let capabilities = [
        markers.part2.extended_capability(),
        high_throughput_capability(image, options, markers)
            .map(|capability| (1 << (32 - 15), capability)),
    ];
    let mut capabilities = capabilities.iter().flatten().peekable();
    // Rsiz: no capability beyond Part 1, or that of a profile, or those that
    // CAP names, which no profile allows (Table A.10, PDF page 43), and those
    // of Part 2, which stand beside CAP but not beside a profile.
    let profile = options.profile.capability();
    put_u16(
        output,
        capabilities.peek().map_or(profile, |_| 0x4000)
            | arrays
                .map_or(markers.part2, |plan| plan.part2)
                .capabilities(),
    );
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
    for (index, component) in numbered(image) {
        let depth = markers.part2.coded(index, image, options).depth;
        output.extend([
            (depth.bits_per_sample - 1) | (u8::from(depth.signed) << 7),
            component.horizontal_separation,
            component.vertical_separation,
        ]);
    }

    if capabilities.peek().is_some() {
        // A.5.2 (PDF pages 44 and 45): a bit of Pcap for each part, the first
        // at the top, and then what each says in that order.
        put_u16(output, CAP);
        put_u16(output, 6 + 2 * capabilities.clone().count() as u16);
        put_u32(
            output,
            capabilities.clone().fold(0, |sum, (part, _)| sum | part),
        );
        capabilities.for_each(|(_, capability)| put_u16(output, *capability));
    }

    put_u16(output, COD);
    let extended = markers.part2.extended_coding_style();
    put_u16(
        output,
        7 + default_coding.marker_bytes() + extended.map_or(0, |_| 2),
    );
    output.push(
        default_coding.style_bits()
            // Table A.5 of Part 2 (PDF page 28).
            | u8::from(extended.is_some()) << 5
            | u8::from(markers.start_of_packet) << 1
            | u8::from(markers.end_of_packet_header) << 2,
    );
    output.push(progression_code(options.progression));
    put_u16(output, layers);
    // Table A.8 of Part 2 (PDF page 29) has 2 for arrays.
    output.push(match arrays {
        Some(_) => 2,
        None => options.component_transform.into(),
    });
    default_coding.put(output, false);
    if let Some(extended) = extended {
        put_u16(output, extended);
    }

    put_u16(output, QCD);
    put_u16(output, 2 + default_quantization.marker_bytes());
    put_quantization(output, &default_quantization);

    let wide_index = components >= 257;
    for (index, coding, quantization) in codings() {
        if !coding.is_signalled_as(&default_coding) {
            coding.put_own(output, index, wide_index, false);
        }
        if !quantization.is_signalled_as(&default_quantization) {
            put_u16(output, QCC);
            put_u16(
                output,
                3 + u16::from(wide_index) + quantization.marker_bytes(),
            );
            put_index(output, index, wide_index);
            put_quantization(output, &quantization);
        }
        if quantization.region_shift > 0 {
            put_u16(output, RGN);
            put_u16(output, 5 + u16::from(wide_index));
            put_index(output, index, wide_index);
            // Srgn: maximum shift (Table A.25, PDF page 52).
            output.push(0);
            output.push(quantization.region_shift);
        }
    }
    options.shapes.put_segments(output);
    match arrays {
        Some(plan) => plan.put_segments(output),
        None => markers.part2.put_segments(output, image),
    }
    put_progression_changes(output, markers.progression_volumes, components, layers)
}

/// Ccap15 of Part 15 A.3 (PDF pages 35 to 37) for a codestream that may have
/// HT code-blocks, or `None` where no component asks for any.
fn high_throughput_capability(
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
    markers: &GeneralEncodeMarkers<'_>,
) -> Option<u16> {
    let coder = |component: &GeneralEncodeComponent<'_>| component.coding(options).block_coder;
    let is_classic = |component: &GeneralEncodeComponent<'_>| {
        coder(component) == GeneralEncodeBlockCoder::Classic
    };
    let is_mixed = |component: &GeneralEncodeComponent<'_>| {
        matches!(coder(component), GeneralEncodeBlockCoder::Mixed(_))
    };
    if image.components.iter().all(is_classic) {
        return None;
    }
    let mut capability = 0;
    if image.components.iter().any(is_mixed) {
        // A tile-component may have both kinds, whether or not one does.
        capability |= 0b11 << 14;
    } else if image.components.iter().any(is_classic) {
        // Each tile-component is of one kind, but not all are HT.
        capability |= 1 << 15;
    }
    let layers = markers.quality_layers.checked();
    if layers.is_ok_and(|layers| layers.count() > 1 && layers.detail().has_cuts()) {
        // Each layer may have an HT set of its own of a code-block.
        capability |= 1 << 13;
    }
    if image.has_regions() {
        // There is an RGN marker segment.
        capability |= 1 << 12;
    }
    if !markers.tile_progressions.is_empty()
        || markers.packet_headers == GeneralEncodePacketHeaders::TilePartHeaders
        || options.shapes.has_tile_styles()
    {
        // Part 15 8.5 (PDF page 31): POC or COC in a tile-part header, or PPT.
        capability |= 1 << 11;
    }
    let mut bound = 0;
    for (index, component) in numbered(image).filter(|(_, component)| !is_classic(component)) {
        let coded = markers.part2.coded(index, image, options);
        let quantization = Quantization::new(index, component, options, &coded);
        if !component.quantization.is_reversible() {
            capability |= 1 << 5;
        }
        bound = bound.max(quantization.magnitude_bound());
    }
    Some(capability | magnitude_bound_code(bound))
}

/// The least P of Ccap15 whose B (Part 15 A.3.7, PDF page 37) is at least
/// `bound`, which is at most 31.
const fn magnitude_bound_code(bound: u8) -> u16 {
    match bound {
        0..=8 => 0,
        9..=27 => bound as u16 - 8,
        _ => 20,
    }
}

/// What COD and COC say of one component: SPcod's part from the decomposition
/// levels on, which Table A.15 (PDF page 48) shares with SPcoc.
struct CodingFields {
    coding: GeneralEncodeCoding,
    reversible: bool,
    /// The marker segments of Part 2 that it names.
    names: decomposition::Names,
}

impl CodingFields {
    fn new(index: u16, component: &GeneralEncodeComponent<'_>, options: &Settings<'_>) -> Self {
        Self {
            coding: component.coding(options),
            reversible: component.quantization.is_reversible(),
            names: options.shapes.names(index),
        }
    }

    /// The fields for the decomposition levels and the transform, in the main
    /// header or in that of a tile, which has its own for sub-levels alone.
    fn wavelet(&self, of_tile: bool) -> (u8, u8) {
        let levels = self.coding.decomposition_levels;
        // 9-7 or 5-3.
        let (main, transform) = self.names.main(levels, self.reversible.into());
        let tile = self.names.tile().filter(|_| of_tile);
        (tile.unwrap_or(main), transform)
    }

    /// Write COC (A.6.2) for component `index`.
    fn put_own(&self, output: &mut Vec<u8>, index: u16, wide_index: bool, of_tile: bool) {
        put_u16(output, COC);
        put_u16(output, 4 + u16::from(wide_index) + self.marker_bytes());
        put_index(output, index, wide_index);
        // Whether there are SOP and EPH markers is COD's to say.
        output.push(self.style_bits());
        self.put(output, of_tile);
    }

    /// Whether precinct sizes follow, as Scod and Scoc say it.
    fn style_bits(&self) -> u8 {
        u8::from(!self.coding.declared_precincts().is_empty())
    }

    /// The bytes that [`put`](Self::put) writes.
    fn marker_bytes(&self) -> u16 {
        5 + self.coding.declared_precincts().len() as u16
    }

    fn put(&self, output: &mut Vec<u8>, of_tile: bool) {
        let (levels, transform) = self.wavelet(of_tile);
        output.extend([
            levels,
            self.coding.code_block_exponents.0 - 2,
            self.coding.code_block_exponents.1 - 2,
            self.block_style(),
            transform,
        ]);
        // Table A.21 (PDF page 49).
        let precincts = self.coding.declared_precincts();
        output.extend(precincts.iter().map(|(x, y)| (y << 4) | x));
    }

    /// The code-block style: Table A.19 (PDF page 49) and, for HT
    /// code-blocks, Tables A.3 and A.4 of Part 15 (PDF page 37).
    fn block_style(&self) -> u8 {
        let style = self.coding.code_block_style.0;
        match self.coding.block_coder {
            GeneralEncodeBlockCoder::Classic => style,
            GeneralEncodeBlockCoder::HighThroughput(_) => style | 1 << 6,
            GeneralEncodeBlockCoder::Mixed(_) => style | 0b11 << 6,
        }
    }

    /// Whether the two write the same, whatever precincts neither uses.
    fn is_signalled_as(&self, other: &Self) -> bool {
        let (coding, other_coding) = (&self.coding, &other.coding);
        self.wavelet(false) == other.wavelet(false)
            && coding.code_block_exponents == other_coding.code_block_exponents
            && self.block_style() == other.block_style()
            && coding.precincts() == other_coding.precincts()
    }
}

/// Write which component a marker segment is for, in two bytes where the image
/// has 257 or more.
fn put_index(output: &mut Vec<u8>, index: u16, wide_index: bool) {
    if wide_index {
        put_u16(output, index);
    } else {
        output.push(index as u8);
    }
}

/// The components that a tile's own COC marker segments are for. Only a
/// tile-part header can name an ADS marker segment (A.3.4 of Part 2, PDF page
/// 37), so each tile says it again.
fn tile_styles(
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
) -> impl Iterator<Item = (u16, CodingFields)> {
    let has_any = options.shapes.has_tile_styles();
    numbered(image)
        .take(if has_any { usize::MAX } else { 0 })
        .map(|(index, component)| (index, CodingFields::new(index, component, options)))
        .filter(|(_, coding)| coding.names.tile().is_some())
}

/// The bytes that [`put_tile_styles`] writes for each tile.
fn tile_style_bytes(image: &GeneralEncodeImage<'_>, options: &Settings<'_>) -> usize {
    let index = if image.components.len() >= 257 { 2 } else { 1 };
    tile_styles(image, options)
        .map(|(_, coding)| 5 + index + usize::from(coding.marker_bytes()))
        .sum()
}

/// Write the COC marker segments of a tile's first tile-part header.
fn put_tile_styles(
    output: &mut Store<'_, u8>,
    image: &GeneralEncodeImage<'_>,
    options: &Settings<'_>,
) -> Result<()> {
    output.room(tile_style_bytes(image, options))?;
    for (index, coding) in tile_styles(image, options) {
        coding.put_own(output, index, image.components.len() >= 257, true);
    }
    Ok(())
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

/// Write Sqcd and SPqcd (Tables A.28 to A.30, PDF page 53), in the styles of
/// Part 2 where a deadzone is adjusted or a trellis quantises.
fn put_quantization(output: &mut Vec<u8>, quantization: &Quantization<'_>) {
    let Quantization {
        bands,
        guard_bits,
        steps,
        deadzone,
        trellis,
        ..
    } = quantization;
    output.push(guard_bits << 5 | part2::quantization_style(steps, deadzone, *trellis));
    // Under Part 2 an adjustment comes before the step it goes with, or before
    // all steps.
    if let GeneralEncodeDeadzone::Derived(adjustment) = deadzone {
        output.extend(adjustment.to_be_bytes());
    }
    let packed =
        |step: GeneralEncodeStep| ((u16::from(step.exponent) << 11) | step.mantissa).to_be_bytes();
    match (steps, deadzone) {
        (Steps::Reversible { .. }, _) => {
            output.extend(steps.every(bands).map(|step| step.exponent << 3));
        }
        (Steps::Derived(step), _) => output.extend(packed(*step)),
        (Steps::Expounded(_), GeneralEncodeDeadzone::Expounded(adjustments)) => {
            for (step, adjustment) in steps.every(bands).zip(*adjustments) {
                output.extend(adjustment.to_be_bytes());
                output.extend(packed(step));
            }
        }
        (Steps::Expounded(_), _) => output.extend(steps.every(bands).flat_map(packed)),
    }
}

#[cfg(test)]
#[path = "general_encode/tests.rs"]
mod tests;
