#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(test, allow(dead_code))]
//! Classic JPEG 2000 tier-1 block coding boundary.
//!
//! This crate owns arithmetic coding state and code-block pass handling for
//! Part 1 codestreams. It exposes narrow block-level APIs to codestream
//! orchestration; it does not own images, containers, or CLI behavior.

extern crate alloc;

use alloc::vec::Vec;
use core::fmt;

#[cfg(test)]
mod bypass_start_tests;
mod distortion;
#[cfg(test)]
mod encode_trace;
mod mq;
#[cfg(test)]
#[allow(dead_code)]
mod mq_reference;
mod packed_decode;
mod packed_encode;
#[cfg(test)]
mod packed_encode_tests;
mod pass_lengths;
#[cfg(test)]
mod pass_tests;

pub use distortion::{
    CodeBlockDistortionScratch, code_block_pass_squared_errors, code_block_pass_squared_errors_by,
    code_block_pass_squared_errors_with_region, coefficient_squared_error,
    coefficient_squared_error_with_region,
};
pub use pass_lengths::{CodeBlockEncodeCut, CodeBlockEncodePass, end_code_block_after_cut};
use pass_lengths::{Marks, PassLengths};

use mq::{
    Context as ArithmeticDecoderContext, Decoder as ArithmeticDecoder, RawDecoder,
    reset_contexts as reset_arithmetic_contexts,
};

#[cfg(test)]
use encode_trace::Encoder as ArithmeticEncoder;
#[cfg(not(test))]
use mq::Encoder as ArithmeticEncoder;

/// Result type returned by tier-1 block decode APIs.
pub type Result<T> = core::result::Result<T, Tier1Error>;

/// Tier-1 coding pass family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodingPass {
    /// Significance propagation pass.
    SignificancePropagation,
    /// Magnitude refinement pass.
    MagnitudeRefinement,
    /// Cleanup pass.
    Cleanup,
}

/// Errors reported by classic tier-1 block coding primitives.
///
/// Check [`Self::is_allocation_failure`] before interpreting a refusal as a
/// problem with the block or the caller's buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tier1Error {
    /// Code-block dimensions are invalid for the narrow baseline decoder.
    InvalidCodeBlock {
        /// Code-block width in coefficients.
        width: u16,
        /// Code-block height in coefficients.
        height: u16,
    },
    /// The caller-provided coefficient buffer cannot hold the code-block.
    CoefficientBufferTooSmall {
        /// Required coefficient count.
        required: usize,
        /// Provided coefficient count.
        actual: usize,
    },
    /// The code-block style uses modes outside the first accepted subset.
    UnsupportedCodingStyle {
        /// Raw JPEG 2000 code-block style byte.
        style: u8,
        /// Bits that are not accepted by this crate's baseline profile.
        unsupported_bits: u8,
    },
    /// The code-block bitstream is structurally malformed.
    MalformedBitstream {
        /// Static diagnostic suitable for mapping by higher layers.
        reason: &'static str,
    },
    /// A requested coding pass is outside the implemented fail-closed slice.
    UnsupportedCodingPass {
        /// Coding pass family that would have to be decoded next.
        pass: CodingPass,
        /// Static diagnostic suitable for mapping by higher layers.
        reason: &'static str,
    },
}

impl Tier1Error {
    // This exhaustive enum has no storage variant. A real coefficient
    // shortage always requires at least one coefficient.
    const fn allocation_failed(bytes: usize) -> Self {
        Self::CoefficientBufferTooSmall {
            required: 0,
            actual: bytes,
        }
    }

    /// Whether the system refused storage for a code-block.
    #[must_use]
    pub const fn is_allocation_failure(&self) -> bool {
        self.allocation_bytes().is_some()
    }

    /// The requested storage in bytes on allocation failure, or `None` for
    /// every other refusal, including a short caller buffer.
    #[must_use]
    pub const fn allocation_bytes(&self) -> Option<usize> {
        match *self {
            Self::CoefficientBufferTooSmall {
                required: 0,
                actual,
            } => Some(actual),
            _ => None,
        }
    }
}

// Scratch sizes follow the validated block dimensions and pass counts.
fn reserve<T>(buffer: &mut Vec<T>, len: usize) -> Result<()> {
    if buffer.capacity() < len {
        buffer
            .try_reserve(len - buffer.len())
            .map_err(|_| Tier1Error::allocation_failed(len * core::mem::size_of::<T>()))?;
    }
    Ok(())
}

fn resize<T: Clone>(buffer: &mut Vec<T>, len: usize, value: T) -> Result<()> {
    reserve(buffer, len)?;
    buffer.resize(len, value);
    Ok(())
}

impl fmt::Display for Tier1Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(bytes) = self.allocation_bytes() {
            return write!(
                f,
                "could not allocate {bytes} bytes for a classic code-block"
            );
        }
        match self {
            Self::InvalidCodeBlock { width, height } => {
                write!(
                    f,
                    "invalid classic tier-1 code-block dimensions {width}x{height}"
                )
            }
            Self::CoefficientBufferTooSmall { required, actual } => {
                write!(
                    f,
                    "coefficient buffer is too small for code-block: required {required}, got {actual}"
                )
            }
            Self::UnsupportedCodingStyle {
                style,
                unsupported_bits,
            } => write!(
                f,
                "unsupported classic tier-1 code-block style 0x{style:02x} (unsupported bits 0x{unsupported_bits:02x})"
            ),
            Self::MalformedBitstream { reason } => {
                write!(f, "malformed classic tier-1 bitstream: {reason}")
            }
            Self::UnsupportedCodingPass { pass, reason } => {
                write!(f, "unsupported classic tier-1 {pass:?} pass: {reason}")
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for Tier1Error {}

/// Code-block dimensions accepted by the narrow baseline tier-1 decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockDimensions {
    width: u16,
    height: u16,
}

impl CodeBlockDimensions {
    /// JPEG 2000 Part 1 code-blocks are limited to 4096 samples.
    pub const MAX_COEFFICIENTS: usize = 4096;

    /// Create validated code-block dimensions.
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let dimensions = Self { width, height };
        let samples = dimensions
            .coefficient_count_checked()
            .ok_or(Tier1Error::InvalidCodeBlock { width, height })?;
        if samples == 0 || samples > Self::MAX_COEFFICIENTS {
            return Err(Tier1Error::InvalidCodeBlock { width, height });
        }
        Ok(dimensions)
    }

    /// Width in coefficients.
    pub fn width(self) -> u16 {
        self.width
    }

    /// Height in coefficients.
    pub fn height(self) -> u16 {
        self.height
    }

    /// Total coefficient count.
    pub fn coefficient_count(self) -> usize {
        usize::from(self.width) * usize::from(self.height)
    }

    fn coefficient_count_checked(self) -> Option<usize> {
        usize::from(self.width).checked_mul(usize::from(self.height))
    }
}

/// Raw classic Part 1 code-block style byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockStyle {
    bits: u8,
    /// The first coding pass that selective arithmetic bypass codes raw: the
    /// significance propagation pass of the fifth bit-plane in Part 1.
    first_raw_pass: u8,
}

impl CodeBlockStyle {
    /// No selective arithmetic bypass, resets, terminations, vertical causal
    /// mode, predictable termination, or segmentation symbols.
    pub const NONE: Self = Self {
        bits: 0,
        first_raw_pass: Self::PART1_FIRST_RAW_PASS,
    };

    const PART1_FIRST_RAW_PASS: u8 = 10;

    /// Selective arithmetic coding bypass.
    pub const SELECTIVE_ARITHMETIC_BYPASS: u8 = 0x01;
    /// Reset context probabilities on coding pass boundaries.
    pub const RESET_CONTEXTS: u8 = 0x02;
    /// Terminate every coding pass.
    pub const TERMINATE_EACH_PASS: u8 = 0x04;
    /// Vertically stripe-causal context formation.
    pub const VERTICALLY_CAUSAL: u8 = 0x08;
    /// Predictable MQ termination.
    pub const PREDICTABLE_TERMINATION: u8 = 0x10;
    /// Segmentation symbols in cleanup passes.
    pub const SEGMENTATION_SYMBOLS: u8 = 0x20;

    /// Create a style wrapper from the COD/COC style byte.
    pub fn from_bits(bits: u8) -> Self {
        Self { bits, ..Self::NONE }
    }

    /// The same style with selective arithmetic bypass starting at the
    /// `bitplane`-th coded bit-plane of the code-block, from 2 to 5, or
    /// `None` outside that range. Part 1 starts it at the fifth, and
    /// ISO/IEC 15444-2 Annex P at an earlier one.
    pub const fn with_bypass_from_bitplane(self, bitplane: u8) -> Option<Self> {
        if bitplane < 2 || bitplane > 5 {
            return None;
        }
        Some(Self {
            bits: self.bits,
            // One pass codes the first bit-plane and three each later one.
            first_raw_pass: 3 * bitplane - 5,
        })
    }

    /// Raw style bits.
    pub fn bits(self) -> u8 {
        self.bits
    }

    /// Validate this style against the repo-owned classic Tier-1 subset.
    pub fn validate_baseline(self) -> Result<()> {
        let supported_bits = Self::SELECTIVE_ARITHMETIC_BYPASS
            | Self::RESET_CONTEXTS
            | Self::TERMINATE_EACH_PASS
            | Self::VERTICALLY_CAUSAL
            | Self::PREDICTABLE_TERMINATION
            | Self::SEGMENTATION_SYMBOLS;
        let unsupported_bits = self.bits & !supported_bits;
        if unsupported_bits == 0 {
            return Ok(());
        }
        Err(Tier1Error::UnsupportedCodingStyle {
            style: self.bits,
            unsupported_bits,
        })
    }

    fn has_segmentation_symbols(self) -> bool {
        self.bits & Self::SEGMENTATION_SYMBOLS != 0
    }

    fn resets_contexts(self) -> bool {
        self.bits & Self::RESET_CONTEXTS != 0
    }

    fn is_vertically_causal(self) -> bool {
        self.bits & Self::VERTICALLY_CAUSAL != 0
    }

    fn has_predictable_termination(self) -> bool {
        self.bits & Self::PREDICTABLE_TERMINATION != 0
    }

    fn uses_selective_arithmetic_bypass(self) -> bool {
        self.bits & Self::SELECTIVE_ARITHMETIC_BYPASS != 0
    }

    fn terminates_each_pass(self) -> bool {
        self.bits & Self::TERMINATE_EACH_PASS != 0
    }
}

/// JPEG 2000 subband kind used for tier-1 zero-coding context formation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subband {
    LowLow,
    LowHigh,
    HighLow,
    HighHigh,
}

/// Immutable description for decoding one classic tier-1 code-block segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockDecodeSpec {
    /// Code-block dimensions in coefficients.
    pub dimensions: CodeBlockDimensions,
    /// Number of magnitude bitplanes available to the code-block decoder.
    /// Zero requires an empty block with no coding passes or missing planes.
    ///
    /// The narrow no-decomposition unsigned profile rows pass component
    /// precision plus one for the JPEG 2000 DC level-shifted coefficient range.
    pub available_bitplanes: u8,
    /// Number of most-significant bit-planes skipped by packet headers.
    pub missing_most_significant_bitplanes: u8,
    /// Number of coding passes contributed by the packet/layer state.
    pub coding_passes: u16,
    /// Code-block style from COD/COC.
    pub style: CodeBlockStyle,
    /// Subband context for zero-coding labels.
    pub subband: Subband,
}

/// One independently terminated arithmetic-coding segment within a code-block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockSegment {
    /// Number of bytes occupied by this segment in the contiguous input.
    pub byte_len: usize,
    /// Number of coding passes carried by this segment.
    pub coding_passes: u16,
}

impl CodeBlockDecodeSpec {
    /// Validate dimensions, style, and basic packet-derived fields.
    pub fn validate(self) -> Result<()> {
        self.style.validate_baseline()?;
        if self.coding_passes > 0xff {
            return Err(Tier1Error::UnsupportedCodingPass {
                pass: coding_pass_for_index(0),
                reason: "more than 255 coding passes are outside the baseline block slice",
            });
        }
        if self.available_bitplanes == 0
            && (self.coding_passes != 0 || self.missing_most_significant_bitplanes != 0)
        {
            return Err(Tier1Error::MalformedBitstream {
                reason: "a code-block with no available bit-planes cannot have coding passes or missing planes",
            });
        }
        Ok(())
    }
}

/// Immutable description for encoding one classic tier-1 code-block segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockEncodeSpec {
    /// Code-block dimensions in coefficients.
    pub dimensions: CodeBlockDimensions,
    /// Subband context for zero-coding labels.
    pub subband: Subband,
    /// Number of magnitude bitplanes available to the code-block encoder.
    pub available_bitplanes: u8,
    /// Raw JPEG 2000 code-block style byte.
    pub code_block_style: u8,
}

impl CodeBlockEncodeSpec {
    /// Validate dimensions, style, and basic encoder fields.
    pub fn validate(self) -> Result<()> {
        CodeBlockStyle::from_bits(self.code_block_style).validate_baseline()?;
        if self.available_bitplanes == 0 {
            return Err(Tier1Error::MalformedBitstream {
                reason: "code-block encode requires at least one available bit-plane",
            });
        }
        Ok(())
    }
}

/// Summary returned after a code-block encode attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockEncode {
    /// Number of coding passes emitted for this segment.
    pub pass_count: u16,
    /// Whether this code-block is included in the packet.
    pub included: bool,
    /// Number of most-significant bitplanes skipped by packet headers.
    pub missing_bitplanes: u8,
    /// Number of bytes appended to the output buffer.
    pub byte_len: usize,
}

/// Summary returned after a code-block decode attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockDecode {
    /// Number of coded bytes consumed from the code-block segment.
    pub bytes_consumed: usize,
    /// Number of coding passes reconstructed into the output buffer.
    pub passes_decoded: u16,
    /// Number of coefficients covered by the block.
    pub coefficients: usize,
}

/// Classic Tier-1 state backend that actually executed a code-block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier1DecodeBackend {
    /// Checked padded row-major state and coefficient planes.
    Checked,
    /// Dense-oriented 4x16 packed candidate state with row-major contexts.
    PackedDense,
    /// Sparse-oriented packed state without a row-major context plane.
    PackedSparse,
}

impl Tier1DecodeBackend {
    /// Stable diagnostic name used by benchmark and qualification output.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::PackedDense => "packed-dense",
            Self::PackedSparse => "packed-sparse",
        }
    }
}

/// Decode summary plus authoritative executed-backend and byte attribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockDecodeOutcome {
    /// Existing decode summary.
    pub decoded: CodeBlockDecode,
    /// Backend that actually reconstructed the block.
    pub backend: Tier1DecodeBackend,
    /// Bytes decoded through arithmetic MQ segments.
    pub mq_bytes: usize,
    /// Bytes decoded through selective arithmetic-bypass raw segments.
    pub raw_bypass_bytes: usize,
}

/// Reusable scratch buffers for classic tier-1 code-block decode.
///
/// The buffers are opaque so callers can reuse allocation capacity without
/// depending on coefficient-state internals.
#[derive(Default)]
pub struct CodeBlockDecodeScratch {
    coefficient_states: Vec<CoefficientState>,
    coefficients: Vec<Coefficient>,
    packed: packed_decode::PackedDecodeScratch,
    sparse: packed_decode::PackedDecodeScratch,
}

impl CodeBlockDecodeScratch {
    /// Create an empty scratch object. Capacity grows to the largest decoded
    /// code-block and is reused by later calls.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop current scratch lengths while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.coefficient_states.clear();
        self.coefficients.clear();
        self.packed.clear();
        self.sparse.clear();
    }

    /// Capacity-based heap bytes retained for reuse.
    ///
    /// Allocator metadata is excluded. The result counts each vector's
    /// retained element capacity, including the alternate packed backend.
    pub fn retained_heap_bytes(&self) -> u64 {
        let capacity_bytes = |capacity: usize, element_bytes: usize| {
            u64::try_from(capacity)
                .unwrap_or(u64::MAX)
                .saturating_mul(u64::try_from(element_bytes).unwrap_or(u64::MAX))
        };
        capacity_bytes(
            self.coefficient_states.capacity(),
            core::mem::size_of::<CoefficientState>(),
        )
        .saturating_add(capacity_bytes(
            self.coefficients.capacity(),
            core::mem::size_of::<Coefficient>(),
        ))
        .saturating_add(self.packed.retained_heap_bytes())
        .saturating_add(self.sparse.retained_heap_bytes())
    }

    fn prepare(
        &mut self,
        width: usize,
        height: usize,
        subband: Subband,
    ) -> Result<BitPlaneDecodeContext<'_>> {
        let padded_width = width + COEFFICIENTS_PADDING * 2;
        let padded_height = height + COEFFICIENTS_PADDING * 2;
        let len = padded_width * padded_height;
        resize(
            &mut self.coefficient_states,
            len,
            CoefficientState::default(),
        )?;
        resize(&mut self.coefficients, len, Coefficient::default())?;
        self.coefficient_states[..len].fill(CoefficientState::default());
        self.coefficients[..len].fill(Coefficient::default());

        let mut ctx = BitPlaneDecodeContext {
            coefficient_states: &mut self.coefficient_states[..len],
            coefficients: &mut self.coefficients[..len],
            width,
            padded_width,
            height,
            subband,
            contexts: [ArithmeticDecoderContext::default(); CONTEXT_COUNT],
            current_bit_position: 0,
        };
        ctx.reset_contexts();
        Ok(ctx)
    }
}

/// Fine-grained opt-in timing counters for classic tier-1 decode.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodeBlockDecodeTimings {
    pub scratch_prepare_ns: u128,
    pub cleanup_pass_ns: u128,
    pub bitplane_reset_ns: u128,
    pub significance_propagation_pass_ns: u128,
    pub magnitude_refinement_pass_ns: u128,
    pub coefficient_copy_out_ns: u128,
}

#[cfg(feature = "std")]
impl CodeBlockDecodeTimings {
    pub fn add_assign(&mut self, other: &Self) {
        self.scratch_prepare_ns += other.scratch_prepare_ns;
        self.cleanup_pass_ns += other.cleanup_pass_ns;
        self.bitplane_reset_ns += other.bitplane_reset_ns;
        self.significance_propagation_pass_ns += other.significance_propagation_pass_ns;
        self.magnitude_refinement_pass_ns += other.magnitude_refinement_pass_ns;
        self.coefficient_copy_out_ns += other.coefficient_copy_out_ns;
    }
}

/// Opt-in work counters for classic tier-1 decode profiling.
///
/// These counters are profiling provenance for benchmark runs. They are not
/// updated by the normal decode path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodeBlockDecodeWorkCounters {
    pub cleanup_positions_visited: u64,
    pub cleanup_mq_reads: u64,
    pub cleanup_new_significant: u64,
    pub significance_positions_visited: u64,
    pub significance_candidates: u64,
    pub significance_mq_reads: u64,
    pub significance_new_significant: u64,
    pub magnitude_positions_visited: u64,
    pub magnitude_candidates: u64,
    pub magnitude_mq_reads: u64,
    pub magnitude_refinements: u64,
    pub magnitude_first_refinements: u64,
    pub magnitude_repeat_refinements: u64,
    pub sign_mq_reads: u64,
    pub run_mode_mq_reads: u64,
    pub context_reads_by_label: [u64; CONTEXT_COUNT],
}

impl CodeBlockDecodeWorkCounters {
    pub fn add_assign(&mut self, other: &Self) {
        self.cleanup_positions_visited += other.cleanup_positions_visited;
        self.cleanup_mq_reads += other.cleanup_mq_reads;
        self.cleanup_new_significant += other.cleanup_new_significant;
        self.significance_positions_visited += other.significance_positions_visited;
        self.significance_candidates += other.significance_candidates;
        self.significance_mq_reads += other.significance_mq_reads;
        self.significance_new_significant += other.significance_new_significant;
        self.magnitude_positions_visited += other.magnitude_positions_visited;
        self.magnitude_candidates += other.magnitude_candidates;
        self.magnitude_mq_reads += other.magnitude_mq_reads;
        self.magnitude_refinements += other.magnitude_refinements;
        self.magnitude_first_refinements += other.magnitude_first_refinements;
        self.magnitude_repeat_refinements += other.magnitude_repeat_refinements;
        self.sign_mq_reads += other.sign_mq_reads;
        self.run_mode_mq_reads += other.run_mode_mq_reads;
        for (dst, src) in self
            .context_reads_by_label
            .iter_mut()
            .zip(other.context_reads_by_label)
        {
            *dst += src;
        }
    }
}

/// Decode one classic Part 1 code-block for the accepted baseline subset.
///
/// A zero-pass block is fully decoded as all-zero coefficients. Nonzero blocks
/// execute the complete cleanup, significance-propagation, sign, and
/// magnitude-refinement pass sequence for the admitted classic coding styles.
pub fn decode_baseline_code_block(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
) -> Result<CodeBlockDecode> {
    let mut scratch = CodeBlockDecodeScratch::new();
    decode_baseline_code_block_with_scratch(segment, spec, coefficients, &mut scratch)
}

/// Measure conservative pass-prefix lengths for project-authored style-zero
/// fixtures. A length beyond the codeword means that pass used synthetic input;
/// such an endpoint must not be selected for a non-final contribution.
#[cfg(any(test, feature = "test-fixtures"))]
#[doc(hidden)]
pub fn baseline_pass_prefix_lengths_test_fixture(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
) -> Result<Vec<usize>> {
    spec.validate()?;
    if spec.style != CodeBlockStyle::NONE {
        return Err(Tier1Error::MalformedBitstream {
            reason: "continued MQ fixture requires code-block style zero",
        });
    }
    let bitplanes = validate_bitplane_pass_count(spec)?;
    let mut scratch = CodeBlockDecodeScratch::new();
    let mut ctx = scratch.prepare(
        usize::from(spec.dimensions.width()),
        usize::from(spec.dimensions.height()),
        spec.subband,
    )?;
    let mut decoder = ArithmeticDecoder::new(segment);
    let mut lengths = Vec::new();
    reserve(&mut lengths, usize::from(spec.coding_passes))?;
    for pass in 0..spec.coding_passes {
        set_decode_bit_position(&mut ctx, bitplanes, pass)?;
        match coding_pass_for_index(pass) {
            CodingPass::Cleanup => {
                cleanup_pass::<false>(&mut ctx, &mut decoder)?;
                ctx.reset_for_next_bitplane();
            }
            CodingPass::SignificancePropagation => {
                significance_propagation_pass::<false>(&mut ctx, &mut decoder)?;
            }
            CodingPass::MagnitudeRefinement => {
                magnitude_refinement_pass::<false>(&mut ctx, &mut decoder)?;
            }
        }
        let mut length = decoder.consumed_prefix_len();
        // Packet contributions must not end with 0xff. Include its following
        // stuffed byte without changing the continuous MQ codeword.
        if length != 0 && segment.get(length - 1) == Some(&0xff) {
            length = length.saturating_add(1);
        }
        lengths.push(length);
    }
    Ok(lengths)
}

/// Decode one classic Part 1 code-block using caller-provided reusable scratch.
pub fn decode_baseline_code_block_with_scratch(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    let coding_segments = [CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: spec.coding_passes,
    }];
    decode_baseline_code_block_segments_with_scratch(
        segment,
        &coding_segments,
        spec,
        coefficients,
        scratch,
    )
}

/// Decode one irreversible classic Part 1 code-block while retaining Tier-1's
/// doubled one-plus-half reconstruction state.
///
/// A returned positive quantization index `q` is represented as `2*q + 1`, a
/// negative index as `2*q - 1`, and zero remains zero. Multiply by
/// `0.5 * Delta_b` during dequantization. This deliberately separate API keeps
/// the established reversible integer output contract unchanged.
pub fn decode_irreversible_code_block_with_scratch(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    let coding_segments = [CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: spec.coding_passes,
    }];
    decode_irreversible_code_block_segments_with_scratch(
        segment,
        &coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
    )
}

/// Decode one classic Part 1 code-block with explicit terminated segments.
///
/// TERMALL code-blocks require one descriptor per coding pass. The input bytes
/// remain contiguous and descriptors identify the MQ restart boundaries.
pub fn decode_baseline_code_block_segments(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
) -> Result<CodeBlockDecode> {
    let mut scratch = CodeBlockDecodeScratch::new();
    decode_baseline_code_block_segments_with_scratch(
        segment,
        coding_segments,
        spec,
        coefficients,
        &mut scratch,
    )
}

/// Decode explicitly terminated classic Part 1 segments with reusable scratch.
pub fn decode_baseline_code_block_segments_with_scratch(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    spec.validate()?;
    validate_code_block_segments(segment, coding_segments, spec)?;

    let coefficient_count = spec.dimensions.coefficient_count();
    if coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: coefficients.len(),
        });
    }

    if spec.coding_passes == 0 {
        coefficients[..coefficient_count].fill(0);
        return Ok(CodeBlockDecode {
            bytes_consumed: 0,
            passes_decoded: 0,
            coefficients: coefficient_count,
        });
    }

    decode_normal_bitplanes_with_scratch_segments(
        segment,
        coding_segments,
        spec,
        &mut coefficients[..coefficient_count],
        scratch,
        CoefficientReconstruction::ReversibleInteger,
    )?;

    Ok(CodeBlockDecode {
        bytes_consumed: segment.len(),
        passes_decoded: spec.coding_passes,
        coefficients: coefficient_count,
    })
}

/// Decode explicitly terminated irreversible code-block segments while
/// retaining doubled one-plus-half coefficients for dequantization.
pub fn decode_irreversible_code_block_segments_with_scratch(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    spec.validate()?;
    validate_code_block_segments(segment, coding_segments, spec)?;

    let coefficient_count = spec.dimensions.coefficient_count();
    if doubled_half_step_coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: doubled_half_step_coefficients.len(),
        });
    }
    if spec.coding_passes == 0 {
        doubled_half_step_coefficients[..coefficient_count].fill(0);
        return Ok(CodeBlockDecode {
            bytes_consumed: 0,
            passes_decoded: 0,
            coefficients: coefficient_count,
        });
    }

    decode_normal_bitplanes_with_scratch_segments(
        segment,
        coding_segments,
        spec,
        &mut doubled_half_step_coefficients[..coefficient_count],
        scratch,
        CoefficientReconstruction::IrreversibleDoubledHalfStep,
    )?;
    Ok(CodeBlockDecode {
        bytes_consumed: segment.len(),
        passes_decoded: spec.coding_passes,
        coefficients: coefficient_count,
    })
}

/// Decode through the packed-row state backend.
#[doc(hidden)]
pub fn decode_baseline_code_block_with_packed_scratch(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    let coding_segments = [CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: spec.coding_passes,
    }];
    decode_baseline_code_block_segments_with_packed_scratch(
        segment,
        &coding_segments,
        spec,
        coefficients,
        scratch,
    )
}

/// Decode explicitly terminated segments through the packed-row backend.
#[doc(hidden)]
pub fn decode_baseline_code_block_segments_with_packed_scratch(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    decode_baseline_code_block_segments_with_packed_scratch_outcome(
        segment,
        coding_segments,
        spec,
        coefficients,
        scratch,
    )
    .map(|outcome| outcome.decoded)
}

/// Decode reversible segments through the forced packed route and report the
/// backend that actually executed. Widths above the packed limit fall back to
/// checked execution and report that fact.
#[doc(hidden)]
pub fn decode_baseline_code_block_segments_with_packed_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    decode_code_block_segments_with_packed_scratch_outcome(
        segment,
        coding_segments,
        spec,
        coefficients,
        scratch,
        CoefficientReconstruction::ReversibleInteger,
        Tier1DecodeBackend::PackedDense,
    )
}

/// Decode reversible terminated segments through the forced sparse packed
/// route and report the backend that actually executed.
#[doc(hidden)]
pub fn decode_baseline_code_block_segments_with_sparse_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    decode_code_block_segments_with_packed_scratch_outcome(
        segment,
        coding_segments,
        spec,
        coefficients,
        scratch,
        CoefficientReconstruction::ReversibleInteger,
        Tier1DecodeBackend::PackedSparse,
    )
}

/// Decode one irreversible block through the forced packed route while
/// retaining doubled one-plus-half reconstruction coefficients.
#[doc(hidden)]
pub fn decode_irreversible_code_block_with_packed_scratch(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    let coding_segments = [CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: spec.coding_passes,
    }];
    decode_irreversible_code_block_segments_with_packed_scratch_outcome(
        segment,
        &coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
    )
    .map(|outcome| outcome.decoded)
}

/// Decode irreversible terminated segments through the forced packed route.
#[doc(hidden)]
pub fn decode_irreversible_code_block_segments_with_packed_scratch(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    decode_irreversible_code_block_segments_with_packed_scratch_outcome(
        segment,
        coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
    )
    .map(|outcome| outcome.decoded)
}

/// Decode irreversible terminated segments through the forced packed route and
/// report the backend that actually executed.
#[doc(hidden)]
pub fn decode_irreversible_code_block_segments_with_packed_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    decode_code_block_segments_with_packed_scratch_outcome(
        segment,
        coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
        CoefficientReconstruction::IrreversibleDoubledHalfStep,
        Tier1DecodeBackend::PackedDense,
    )
}

/// Decode irreversible terminated segments through the forced sparse packed
/// route and report the backend that actually executed.
#[doc(hidden)]
pub fn decode_irreversible_code_block_segments_with_sparse_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    decode_code_block_segments_with_packed_scratch_outcome(
        segment,
        coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
        CoefficientReconstruction::IrreversibleDoubledHalfStep,
        Tier1DecodeBackend::PackedSparse,
    )
}

fn decode_code_block_segments_with_packed_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
    reconstruction: CoefficientReconstruction,
    requested_backend: Tier1DecodeBackend,
) -> Result<CodeBlockDecodeOutcome> {
    spec.validate()?;
    validate_code_block_segments(segment, coding_segments, spec)?;
    let coefficient_count = spec.dimensions.coefficient_count();
    if coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: coefficients.len(),
        });
    }
    if spec.coding_passes == 0 {
        coefficients[..coefficient_count].fill(0);
        let decoded = CodeBlockDecode {
            bytes_consumed: 0,
            passes_decoded: 0,
            coefficients: coefficient_count,
        };
        return decode_outcome(decoded, Tier1DecodeBackend::Checked, coding_segments, spec);
    }
    if spec.dimensions.width() > 64 {
        let decoded = match reconstruction {
            CoefficientReconstruction::ReversibleInteger => {
                decode_baseline_code_block_segments_with_scratch(
                    segment,
                    coding_segments,
                    spec,
                    coefficients,
                    scratch,
                )
            }
            CoefficientReconstruction::IrreversibleDoubledHalfStep => {
                decode_irreversible_code_block_segments_with_scratch(
                    segment,
                    coding_segments,
                    spec,
                    coefficients,
                    scratch,
                )
            }
        }?;
        return decode_outcome(decoded, Tier1DecodeBackend::Checked, coding_segments, spec);
    }
    match requested_backend {
        Tier1DecodeBackend::PackedDense => packed_decode::decode(
            segment,
            coding_segments,
            spec,
            &mut coefficients[..coefficient_count],
            &mut scratch.packed,
            reconstruction,
        )?,
        Tier1DecodeBackend::PackedSparse => packed_decode::decode_sparse(
            segment,
            coding_segments,
            spec,
            &mut coefficients[..coefficient_count],
            &mut scratch.sparse,
            reconstruction,
        )?,
        Tier1DecodeBackend::Checked => unreachable!("forced packed decode requested checked"),
    }
    let decoded = CodeBlockDecode {
        bytes_consumed: segment.len(),
        passes_decoded: spec.coding_passes,
        coefficients: coefficient_count,
    };
    decode_outcome(decoded, requested_backend, coding_segments, spec)
}

/// Report whether the packed backend is recommended for this code-block.
///
/// The packed state currently wins on operational reversible blocks up to the
/// common 64-column shape at up to 32 coefficients per coded byte. Sparser
/// blocks retain the checked backend, whose direct context plane is cheaper
/// than preparing the packed candidate masks for that workload.
#[doc(hidden)]
pub fn packed_decode_is_recommended(segment_len: usize, spec: CodeBlockDecodeSpec) -> bool {
    recommended_decode_backend(segment_len, spec) == Tier1DecodeBackend::PackedDense
}

/// Return the measured production backend recommendation for one block.
#[doc(hidden)]
pub fn recommended_decode_backend(
    segment_len: usize,
    spec: CodeBlockDecodeSpec,
) -> Tier1DecodeBackend {
    if usize::from(spec.dimensions.width()) <= 64
        && spec.dimensions.coefficient_count() <= segment_len.saturating_mul(32)
    {
        Tier1DecodeBackend::PackedDense
    } else {
        Tier1DecodeBackend::Checked
    }
}

/// Return the irreversible production backend recommendation.
///
/// 9/7 blocks take the dense packed state up to 32 coefficients per coded
/// byte, the same threshold as reversible ones. This is contributor-reported
/// tuning that replaced an earlier threshold of 2.5, which sent most 9/7
/// blocks to the checked backend. Both backends decode identically; only the
/// choice of backend, and so the speed, depends on this threshold.
#[doc(hidden)]
pub fn recommended_irreversible_decode_backend(
    segment_len: usize,
    spec: CodeBlockDecodeSpec,
) -> Tier1DecodeBackend {
    if usize::from(spec.dimensions.width()) <= 64
        && spec.dimensions.coefficient_count() <= segment_len.saturating_mul(32)
    {
        Tier1DecodeBackend::PackedDense
    } else {
        Tier1DecodeBackend::Checked
    }
}

/// Decode one code-block through the measured packed/checked backend policy.
#[doc(hidden)]
pub fn decode_baseline_code_block_with_adaptive_scratch(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    decode_baseline_code_block_with_adaptive_scratch_outcome(segment, spec, coefficients, scratch)
        .map(|outcome| outcome.decoded)
}

/// Decode one reversible block through adaptive dispatch and report the exact
/// backend that executed.
#[doc(hidden)]
pub fn decode_baseline_code_block_with_adaptive_scratch_outcome(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    let coding_segments = [CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: spec.coding_passes,
    }];
    decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
        segment,
        &coding_segments,
        spec,
        coefficients,
        scratch,
    )
}

/// Decode explicitly terminated segments through the measured backend policy.
#[doc(hidden)]
pub fn decode_baseline_code_block_segments_with_adaptive_scratch(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
        segment,
        coding_segments,
        spec,
        coefficients,
        scratch,
    )
    .map(|outcome| outcome.decoded)
}

/// Decode reversible terminated segments through adaptive dispatch and report
/// the exact backend that executed.
#[doc(hidden)]
pub fn decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    if recommended_decode_backend(segment.len(), spec) == Tier1DecodeBackend::PackedDense {
        decode_baseline_code_block_segments_with_packed_scratch_outcome(
            segment,
            coding_segments,
            spec,
            coefficients,
            scratch,
        )
    } else {
        let decoded = decode_baseline_code_block_segments_with_scratch(
            segment,
            coding_segments,
            spec,
            coefficients,
            scratch,
        )?;
        decode_outcome(decoded, Tier1DecodeBackend::Checked, coding_segments, spec)
    }
}

/// Decode one irreversible block through adaptive dispatch while retaining
/// doubled one-plus-half coefficients.
#[doc(hidden)]
pub fn decode_irreversible_code_block_with_adaptive_scratch(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    decode_irreversible_code_block_with_adaptive_scratch_outcome(
        segment,
        spec,
        doubled_half_step_coefficients,
        scratch,
    )
    .map(|outcome| outcome.decoded)
}

/// Decode one irreversible block through adaptive dispatch and report the
/// exact backend that executed.
#[doc(hidden)]
pub fn decode_irreversible_code_block_with_adaptive_scratch_outcome(
    segment: &[u8],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    let coding_segments = [CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: spec.coding_passes,
    }];
    decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
        segment,
        &coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
    )
}

/// Decode irreversible terminated segments through adaptive dispatch.
#[doc(hidden)]
pub fn decode_irreversible_code_block_segments_with_adaptive_scratch(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecode> {
    decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
        segment,
        coding_segments,
        spec,
        doubled_half_step_coefficients,
        scratch,
    )
    .map(|outcome| outcome.decoded)
}

/// Decode irreversible terminated segments through adaptive dispatch and
/// report the exact backend that executed.
#[doc(hidden)]
pub fn decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    doubled_half_step_coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
) -> Result<CodeBlockDecodeOutcome> {
    if recommended_irreversible_decode_backend(segment.len(), spec)
        == Tier1DecodeBackend::PackedDense
    {
        decode_irreversible_code_block_segments_with_packed_scratch_outcome(
            segment,
            coding_segments,
            spec,
            doubled_half_step_coefficients,
            scratch,
        )
    } else {
        let decoded = decode_irreversible_code_block_segments_with_scratch(
            segment,
            coding_segments,
            spec,
            doubled_half_step_coefficients,
            scratch,
        )?;
        decode_outcome(decoded, Tier1DecodeBackend::Checked, coding_segments, spec)
    }
}

/// Decode one classic code-block whose included coding passes may carry no
/// bytes at all, through the adaptive dispatch of the other entry points.
///
/// A packet may include coding passes whose bytes all arrive in later
/// packets of the code-block (ISO/IEC 15444-1:2024 B.10.7, PDF page 93), so
/// a decode limited to the earlier layers holds passes without bytes. The
/// arithmetic decoder reads past the end of its data as it does at a marker
/// (C.3.4, Figure C.19, PDF page 117), so such passes decode as if their
/// segment were filled with 1-bits, and raw bypass passes read 1-bits too.
/// A segment that carries bytes decodes exactly as through
/// [`decode_baseline_code_block_segments_with_adaptive_scratch_outcome`] or
/// [`decode_irreversible_code_block_segments_with_adaptive_scratch_outcome`];
/// the other entry points keep refusing a code-block whose coding passes
/// carry no byte at all as damage.
#[doc(hidden)]
pub fn decode_code_block_segments_with_end_of_data_fill_outcome(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    coefficients: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
    irreversible: bool,
) -> Result<CodeBlockDecodeOutcome> {
    if !segment.is_empty() || spec.coding_passes == 0 {
        return if irreversible {
            decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
                segment,
                coding_segments,
                spec,
                coefficients,
                scratch,
            )
        } else {
            decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                segment,
                coding_segments,
                spec,
                coefficients,
                scratch,
            )
        };
    }
    spec.validate()?;
    validate_code_block_segments_with(segment, coding_segments, spec, true)?;
    let coefficient_count = spec.dimensions.coefficient_count();
    if coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: coefficients.len(),
        });
    }
    decode_normal_bitplanes_with_scratch_segments(
        segment,
        coding_segments,
        spec,
        &mut coefficients[..coefficient_count],
        scratch,
        if irreversible {
            CoefficientReconstruction::IrreversibleDoubledHalfStep
        } else {
            CoefficientReconstruction::ReversibleInteger
        },
    )?;
    decode_outcome(
        CodeBlockDecode {
            bytes_consumed: 0,
            passes_decoded: spec.coding_passes,
            coefficients: coefficient_count,
        },
        Tier1DecodeBackend::Checked,
        coding_segments,
        spec,
    )
}

/// Return the JPEG 2000 coding-pass family for a zero-based pass index.
pub fn coding_pass_for_index(index: u16) -> CodingPass {
    match index % 3 {
        0 => CodingPass::Cleanup,
        1 => CodingPass::SignificancePropagation,
        _ => CodingPass::MagnitudeRefinement,
    }
}

/// Encode one classic Part 1 code-block for the accepted baseline subset.
pub fn encode_baseline_code_block(
    coefficients: &[i32],
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
) -> Result<CodeBlockEncode> {
    let mut scratch = CodeBlockEncodeScratch::new();
    encode_baseline_code_block_with_scratch(coefficients, spec, output, &mut scratch)
}

/// Encode one classic Part 1 code-block using caller-provided reusable scratch.
pub fn encode_baseline_code_block_with_scratch(
    coefficients: &[i32],
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    #[cfg(test)]
    scratch.begin_trace();
    spec.validate()?;

    let coefficient_count = spec.dimensions.coefficient_count();
    if coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: coefficients.len(),
        });
    }

    let coefficients = &coefficients[..coefficient_count];
    let max_magnitude = coefficients
        .iter()
        .map(|coefficient| coefficient.unsigned_abs())
        .max()
        .unwrap_or(0);
    if max_magnitude == 0 {
        return Ok(CodeBlockEncode {
            pass_count: 0,
            included: false,
            missing_bitplanes: spec.available_bitplanes,
            byte_len: 0,
        });
    }

    let width = usize::from(spec.dimensions.width());
    let height = usize::from(spec.dimensions.height());
    if scratch.use_packed(spec) {
        return packed_encode::encode(
            coefficients,
            width,
            Some(max_magnitude),
            spec,
            CodeBlockStyle::from_bits(spec.code_block_style),
            output,
            PassLengths::None,
            &mut scratch.packed,
        );
    }
    let mut ctx = scratch.prepare(width, height, spec.subband, coefficients)?;
    let style = CodeBlockStyle::from_bits(spec.code_block_style);
    encode_prepared_baseline_code_block(
        &mut ctx,
        max_magnitude,
        spec,
        style,
        output,
        PassLengths::None,
    )
}

/// Encode one code-block and return each independently terminated byte length.
///
/// Style-zero output reports one segment. BYPASS output reports each MQ/raw
/// coding group, and TERMALL output reports one segment for every coding pass.
pub fn encode_baseline_code_block_segments_with_scratch(
    coefficients: &[i32],
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
    segment_byte_lengths: &mut Vec<usize>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    #[cfg(test)]
    scratch.begin_trace();
    segment_byte_lengths.clear();
    spec.validate()?;

    let coefficient_count = spec.dimensions.coefficient_count();
    if coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: coefficients.len(),
        });
    }

    let coefficients = &coefficients[..coefficient_count];
    let max_magnitude = coefficients
        .iter()
        .map(|coefficient| coefficient.unsigned_abs())
        .max()
        .unwrap_or(0);
    if max_magnitude == 0 {
        return Ok(CodeBlockEncode {
            pass_count: 0,
            included: false,
            missing_bitplanes: spec.available_bitplanes,
            byte_len: 0,
        });
    }

    let width = usize::from(spec.dimensions.width());
    let height = usize::from(spec.dimensions.height());
    if scratch.use_packed(spec) {
        return packed_encode::encode(
            coefficients,
            width,
            Some(max_magnitude),
            spec,
            CodeBlockStyle::from_bits(spec.code_block_style),
            output,
            PassLengths::Segments(segment_byte_lengths),
            &mut scratch.packed,
        );
    }
    let mut ctx = scratch.prepare(width, height, spec.subband, coefficients)?;
    let style = CodeBlockStyle::from_bits(spec.code_block_style);
    encode_prepared_baseline_code_block(
        &mut ctx,
        max_magnitude,
        spec,
        style,
        output,
        PassLengths::Segments(segment_byte_lengths),
    )
}

/// What [`encode_code_block_with_bypass_from`] tells of the coding passes,
/// each as the function of the ordinary bypass does.
#[doc(hidden)]
#[derive(Debug)]
pub enum CodeBlockEncodeDetail<'a> {
    /// [`encode_baseline_code_block_segments_with_strided_scratch`].
    Segments(&'a mut Vec<usize>),
    /// [`encode_baseline_code_block_passes_with_strided_scratch`], and the most
    /// passes to code.
    Passes(&'a mut Vec<CodeBlockEncodePass>, u16),
    /// [`encode_baseline_code_block_cuts_with_strided_scratch`].
    Cuts(&'a mut Vec<CodeBlockEncodeCut>),
}

/// Encode a strided block with the arithmetic coding bypass of a style that
/// selects it starting in the `bitplane`th significant bit-plane (ISO/IEC
/// 15444-2:2021 Annex P), which is the fifth in Part 1. See
/// [`CodeBlockStyle::with_bypass_from_bitplane`].
#[doc(hidden)]
pub fn encode_code_block_with_bypass_from(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    bitplane: u8,
    output: &mut Vec<u8>,
    detail: CodeBlockEncodeDetail<'_>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    let style = CodeBlockStyle::from_bits(spec.code_block_style)
        .with_bypass_from_bitplane(bitplane)
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "the bypass starts in the second to the fifth significant bit-plane",
        })?;
    let mut marks = Marks::default();
    let lengths = match detail {
        CodeBlockEncodeDetail::Segments(lengths) => {
            lengths.clear();
            PassLengths::Segments(lengths)
        }
        CodeBlockEncodeDetail::Passes(passes, most_passes) => {
            PassLengths::passes(passes, &mut marks, most_passes)
        }
        CodeBlockEncodeDetail::Cuts(cuts) => {
            PassLengths::cuts(cuts, output.len(), style.has_predictable_termination())
        }
    };
    encode_strided(
        coefficients,
        row_stride,
        spec,
        style,
        output,
        lengths,
        scratch,
    )
}

/// Encode one classic Part 1 code-block using a caller-provided maximum
/// coefficient magnitude.
///
/// This is intended for callers that already scanned or gathered the
/// code-block coefficients. The supplied maximum must match the coefficient
/// view; use [`encode_baseline_code_block_with_scratch`] when that is not
/// already known.
pub fn encode_baseline_code_block_with_known_max_scratch(
    coefficients: &[i32],
    max_magnitude: u32,
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    #[cfg(test)]
    scratch.begin_trace();
    spec.validate()?;

    let coefficient_count = spec.dimensions.coefficient_count();
    if coefficients.len() < coefficient_count {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: coefficient_count,
            actual: coefficients.len(),
        });
    }

    if max_magnitude == 0 {
        return Ok(CodeBlockEncode {
            pass_count: 0,
            included: false,
            missing_bitplanes: spec.available_bitplanes,
            byte_len: 0,
        });
    }

    let width = usize::from(spec.dimensions.width());
    let height = usize::from(spec.dimensions.height());
    let coefficients = &coefficients[..coefficient_count];
    debug_assert_eq!(
        max_magnitude,
        coefficients
            .iter()
            .map(|coefficient| coefficient.unsigned_abs())
            .max()
            .unwrap_or(0)
    );
    if scratch.use_packed(spec) {
        return packed_encode::encode(
            coefficients,
            width,
            Some(max_magnitude),
            spec,
            CodeBlockStyle::from_bits(spec.code_block_style),
            output,
            PassLengths::None,
            &mut scratch.packed,
        );
    }
    let mut ctx = scratch.prepare(width, height, spec.subband, coefficients)?;
    let style = CodeBlockStyle::from_bits(spec.code_block_style);
    encode_prepared_baseline_code_block(
        &mut ctx,
        max_magnitude,
        spec,
        style,
        output,
        PassLengths::None,
    )
}

/// Encode one classic Part 1 code-block from a row-strided coefficient view.
pub fn encode_baseline_code_block_with_strided_scratch(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    #[cfg(test)]
    scratch.begin_trace();
    spec.validate()?;

    let width = usize::from(spec.dimensions.width());
    let height = usize::from(spec.dimensions.height());
    if row_stride < width {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: width,
            actual: row_stride,
        });
    }
    let required_len = (height - 1)
        .checked_mul(row_stride)
        .and_then(|offset| offset.checked_add(width))
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "code-block coefficient view size overflows usize",
        })?;
    if coefficients.len() < required_len {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: required_len,
            actual: coefficients.len(),
        });
    }

    if scratch.use_packed(spec) {
        return packed_encode::encode(
            coefficients,
            row_stride,
            None,
            spec,
            CodeBlockStyle::from_bits(spec.code_block_style),
            output,
            PassLengths::None,
            &mut scratch.packed,
        );
    }
    let (mut ctx, max_magnitude) =
        scratch.prepare_strided_with_max(width, height, spec.subband, coefficients, row_stride)?;
    if max_magnitude == 0 {
        return Ok(CodeBlockEncode {
            pass_count: 0,
            included: false,
            missing_bitplanes: spec.available_bitplanes,
            byte_len: 0,
        });
    }

    let style = CodeBlockStyle::from_bits(spec.code_block_style);
    encode_prepared_baseline_code_block(
        &mut ctx,
        max_magnitude,
        spec,
        style,
        output,
        PassLengths::None,
    )
}

/// Encode a strided block and return its actual terminated segment lengths.
/// The reusable collector is cleared before validation and populated in coding
/// order. Lengths describe bytes appended by this call, excluding any existing
/// output prefix; their sum equals the returned `byte_len`. An all-zero block
/// appends no bytes and leaves the collector empty. On error, callers must
/// discard the invocation's output and collector contents. Output and scratch
/// otherwise follow the ordinary strided encoder contract.
pub fn encode_baseline_code_block_segments_with_strided_scratch(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
    segment_byte_lengths: &mut Vec<usize>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    segment_byte_lengths.clear();
    encode_strided(
        coefficients,
        row_stride,
        spec,
        CodeBlockStyle::from_bits(spec.code_block_style),
        output,
        PassLengths::Segments(segment_byte_lengths),
        scratch,
    )
}

/// Encode the first `most_passes` coding passes of a strided block and return
/// each as a possible cut of its code, with a length that decodes all passes
/// up to it.
///
/// The last pass coded ends its codeword segment as the code-block style says.
/// If the block has no more than `most_passes`, the bytes are those of the
/// ordinary strided encoder. The reusable collector is cleared before
/// validation. An all-zero block, and any block if `most_passes` is zero,
/// leaves it empty and is not included. On error, callers must discard the
/// invocation's output and collector contents.
pub fn encode_baseline_code_block_passes_with_strided_scratch(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    most_passes: u16,
    output: &mut Vec<u8>,
    passes: &mut Vec<CodeBlockEncodePass>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    let mut marks = Marks::default();
    let lengths = PassLengths::passes(passes, &mut marks, most_passes);
    let style = CodeBlockStyle::from_bits(spec.code_block_style);
    encode_strided(
        coefficients,
        row_stride,
        spec,
        style,
        output,
        lengths,
        scratch,
    )
}

/// Encode every coding pass of a strided block and collect in `cuts` what
/// ending it after each one takes, for [`end_code_block_after_cut`].
///
/// The bytes are those of the ordinary strided encoder. The reusable collector
/// is cleared before validation, and an all-zero block leaves it empty. On
/// error, callers must discard the invocation's output and collector contents.
pub fn encode_baseline_code_block_cuts_with_strided_scratch(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    output: &mut Vec<u8>,
    cuts: &mut Vec<CodeBlockEncodeCut>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    let style = CodeBlockStyle::from_bits(spec.code_block_style);
    let lengths = PassLengths::cuts(cuts, output.len(), style.has_predictable_termination());
    encode_strided(
        coefficients,
        row_stride,
        spec,
        style,
        output,
        lengths,
        scratch,
    )
}

fn encode_strided(
    coefficients: &[i32],
    row_stride: usize,
    spec: CodeBlockEncodeSpec,
    style: CodeBlockStyle,
    output: &mut Vec<u8>,
    lengths: PassLengths<'_>,
    scratch: &mut CodeBlockEncodeScratch,
) -> Result<CodeBlockEncode> {
    #[cfg(test)]
    scratch.begin_trace();
    spec.validate()?;

    let width = usize::from(spec.dimensions.width());
    let height = usize::from(spec.dimensions.height());
    if row_stride < width {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: width,
            actual: row_stride,
        });
    }
    let required_len = (height - 1)
        .checked_mul(row_stride)
        .and_then(|offset| offset.checked_add(width))
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "code-block coefficient view size overflows usize",
        })?;
    if coefficients.len() < required_len {
        return Err(Tier1Error::CoefficientBufferTooSmall {
            required: required_len,
            actual: coefficients.len(),
        });
    }

    if scratch.use_packed(spec) {
        return packed_encode::encode(
            coefficients,
            row_stride,
            None,
            spec,
            style,
            output,
            lengths,
            &mut scratch.packed,
        );
    }
    let (mut ctx, max_magnitude) =
        scratch.prepare_strided_with_max(width, height, spec.subband, coefficients, row_stride)?;
    if max_magnitude == 0 {
        return Ok(CodeBlockEncode {
            pass_count: 0,
            included: false,
            missing_bitplanes: spec.available_bitplanes,
            byte_len: 0,
        });
    }

    encode_prepared_baseline_code_block(&mut ctx, max_magnitude, spec, style, output, lengths)
}

fn encode_prepared_baseline_code_block(
    ctx: &mut BitPlaneEncodeContext<'_>,
    max_magnitude: u32,
    spec: CodeBlockEncodeSpec,
    style: CodeBlockStyle,
    output: &mut Vec<u8>,
    mut lengths: PassLengths<'_>,
) -> Result<CodeBlockEncode> {
    let significant_bitplanes = u8::try_from(32 - max_magnitude.leading_zeros()).map_err(|_| {
        Tier1Error::MalformedBitstream {
            reason: "coefficient magnitude bit-plane count does not fit u8",
        }
    })?;
    if significant_bitplanes > spec.available_bitplanes {
        return Err(Tier1Error::MalformedBitstream {
            reason: "coefficient magnitude exceeds available bit-planes",
        });
    }
    let coded_bitplanes = significant_bitplanes;
    let missing_bitplanes = spec.available_bitplanes - significant_bitplanes;
    let pass_count = lengths.passes_to_code(1 + 3 * u16::from(coded_bitplanes - 1));
    if pass_count == 0 {
        return Ok(CodeBlockEncode {
            pass_count,
            included: false,
            missing_bitplanes,
            byte_len: 0,
        });
    }

    lengths.prepare(pass_count, style)?;
    let start_len = output.len();
    let byte_len = {
        let mut encoder = ArithmeticEncoder::new(output);
        #[cfg(test)]
        encoder.enable_trace(ctx.trace.enabled);
        match (style.resets_contexts(), style.is_vertically_causal()) {
            (false, false) => encode_coding_passes::<false, false>(
                ctx,
                &mut encoder,
                style,
                coded_bitplanes,
                pass_count,
                &mut lengths,
            )?,
            (true, false) => encode_coding_passes::<true, false>(
                ctx,
                &mut encoder,
                style,
                coded_bitplanes,
                pass_count,
                &mut lengths,
            )?,
            (false, true) => encode_coding_passes::<false, true>(
                ctx,
                &mut encoder,
                style,
                coded_bitplanes,
                pass_count,
                &mut lengths,
            )?,
            (true, true) => encode_coding_passes::<true, true>(
                ctx,
                &mut encoder,
                style,
                coded_bitplanes,
                pass_count,
                &mut lengths,
            )?,
        }
        #[cfg(test)]
        encoder.take_trace(ctx.trace);
        encoder.len() - start_len
    };

    Ok(CodeBlockEncode {
        pass_count,
        included: true,
        missing_bitplanes,
        byte_len,
    })
}

fn encode_coding_passes<const RESET_CONTEXTS: bool, const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder<'_>,
    style: CodeBlockStyle,
    coded_bitplanes: u8,
    pass_count: u16,
    lengths: &mut PassLengths<'_>,
) -> Result<()> {
    for coding_pass in 0..pass_count {
        let current_bitplane = coding_pass.div_ceil(3);
        ctx.current_bit_position = coded_bitplanes
            .checked_sub(1)
            .and_then(|value| value.checked_sub(current_bitplane as u8))
            .ok_or(Tier1Error::MalformedBitstream {
                reason: "coding pass exceeds available bit-planes",
            })?;

        #[cfg(test)]
        encoder.pass(coding_pass, ctx.current_bit_position);
        let raw_pass = is_raw_coding_pass(style, coding_pass);
        match (raw_pass, coding_pass_for_index(coding_pass)) {
            (true, CodingPass::SignificancePropagation) => {
                significance_propagation_pass_encode_raw::<VERTICAL_CAUSAL>(ctx, encoder);
            }
            (true, CodingPass::MagnitudeRefinement) => {
                magnitude_refinement_pass_encode_raw(ctx, encoder);
            }
            (true, CodingPass::Cleanup) => {
                return Err(Tier1Error::MalformedBitstream {
                    reason: "BYPASS raw segment contains a cleanup pass",
                });
            }
            (false, CodingPass::Cleanup) => {
                cleanup_pass_encode::<VERTICAL_CAUSAL>(ctx, encoder)?;
                if style.has_segmentation_symbols() {
                    encode_segmentation_symbol(encoder);
                }
                ctx.reset_for_next_bitplane();
            }
            (false, CodingPass::SignificancePropagation) => {
                significance_propagation_pass_encode::<VERTICAL_CAUSAL>(ctx, encoder);
            }
            (false, CodingPass::MagnitudeRefinement) => {
                magnitude_refinement_pass_encode::<VERTICAL_CAUSAL>(ctx, encoder);
            }
        }
        if RESET_CONTEXTS {
            encoder.reset_contexts();
        }
        encoder.check_output()?;
        lengths.pass_ends(encoder, raw_pass);
        if coding_segment_ends_after(style, coding_pass, pass_count) {
            if raw_pass {
                encoder.finish_raw(style.has_predictable_termination());
            } else {
                terminate_arithmetic_segment(encoder, style);
            }
            encoder.check_output()?;
            lengths.segment_ends(encoder);
            if coding_pass + 1 < pass_count {
                if is_raw_coding_pass(style, coding_pass + 1) {
                    encoder.restart_raw_segment();
                } else {
                    encoder.restart_segment();
                }
            }
        }
    }
    Ok(())
}

fn coding_segment_ends_after(style: CodeBlockStyle, coding_pass: u16, pass_count: u16) -> bool {
    if coding_pass + 1 == pass_count || style.terminates_each_pass() {
        return true;
    }
    let first_raw_pass = u16::from(style.first_raw_pass);
    style.uses_selective_arithmetic_bypass()
        && (coding_pass + 1 == first_raw_pass
            || (coding_pass >= first_raw_pass
                && matches!(
                    coding_pass_for_index(coding_pass),
                    CodingPass::Cleanup | CodingPass::MagnitudeRefinement
                )))
}

fn terminate_arithmetic_segment(encoder: &mut ArithmeticEncoder<'_>, style: CodeBlockStyle) {
    if style.has_predictable_termination() {
        encoder.finish_predictable();
    } else {
        encoder.finish();
    }
}

/// Minimal MQ byte input helper with JPEG 2000 byte-stuffing checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MqByteInput<'a> {
    bytes: &'a [u8],
    offset: usize,
    previous_was_ff: bool,
}

const CONTEXT_COUNT: usize = 19;
const COEFFICIENTS_PADDING: usize = 1;
const SEGMENTATION_SYMBOL: u32 = 0x0a;
const MAX_RECONSTRUCTED_MAGNITUDE_BITPLANES: u8 = 30;

fn maximum_coding_passes(bitplanes: u8) -> u16 {
    if bitplanes == 0 {
        0
    } else {
        1 + 3 * u16::from(bitplanes - 1)
    }
}

fn validate_bitplane_pass_count(spec: CodeBlockDecodeSpec) -> Result<u8> {
    let available_bitplanes = spec.available_bitplanes;
    let bitplanes = available_bitplanes
        .checked_sub(spec.missing_most_significant_bitplanes)
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "missing most-significant bit-planes exceed the available magnitude planes",
        })?;
    let max_passes = maximum_coding_passes(bitplanes);
    if spec.coding_passes > max_passes {
        return Err(Tier1Error::UnsupportedCodingPass {
            pass: coding_pass_for_index(max_passes),
            reason: "packet requests more coding passes than the baseline bit-plane count permits",
        });
    }
    if spec.coding_passes != 0 && bitplanes > MAX_RECONSTRUCTED_MAGNITUDE_BITPLANES {
        return Err(Tier1Error::UnsupportedCodingPass {
            pass: coding_pass_for_index(0),
            reason: "classic coefficient storage supports at most 30 reconstructed magnitude bit-planes",
        });
    }
    Ok(bitplanes)
}

fn validate_code_block_segments(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
) -> Result<()> {
    validate_code_block_segments_with(segment, coding_segments, spec, false)
}

/// [`validate_code_block_segments`], admitting included coding passes that
/// carry no bytes when `empty_passes` is set.
fn validate_code_block_segments_with(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    empty_passes: bool,
) -> Result<()> {
    if spec.coding_passes == 0 {
        if !segment.is_empty()
            || coding_segments
                .iter()
                .any(|entry| entry.byte_len != 0 || entry.coding_passes != 0)
        {
            return Err(Tier1Error::MalformedBitstream {
                reason: "zero-pass code-block has nonempty coding segments",
            });
        }
        return Ok(());
    }
    if coding_segments.is_empty() {
        return Err(Tier1Error::MalformedBitstream {
            reason: "nonzero coding-pass count has no code-block segments",
        });
    }
    if segment.is_empty() && !empty_passes {
        return Err(Tier1Error::MalformedBitstream {
            reason: "nonzero coding-pass count has an empty code-block segment",
        });
    }

    let mut total_bytes = 0usize;
    let mut total_passes = 0u16;
    for entry in coding_segments {
        if entry.coding_passes == 0 {
            return Err(Tier1Error::MalformedBitstream {
                reason: "code-block segment has zero coding passes",
            });
        }
        total_bytes =
            total_bytes
                .checked_add(entry.byte_len)
                .ok_or(Tier1Error::MalformedBitstream {
                    reason: "code-block segment byte count overflows usize",
                })?;
        total_passes = total_passes.checked_add(entry.coding_passes).ok_or(
            Tier1Error::MalformedBitstream {
                reason: "code-block segment pass count overflows u16",
            },
        )?;
    }
    if total_bytes != segment.len() {
        return Err(Tier1Error::MalformedBitstream {
            reason: "code-block segment lengths do not consume the input bytes",
        });
    }
    if total_passes != spec.coding_passes {
        return Err(Tier1Error::MalformedBitstream {
            reason: "code-block segment pass counts do not match the decode specification",
        });
    }
    if spec.style.terminates_each_pass() {
        if coding_segments.iter().any(|entry| entry.coding_passes != 1) {
            return Err(Tier1Error::MalformedBitstream {
                reason: "TERMALL requires one arithmetic segment per coding pass",
            });
        }
    } else if spec.style.uses_selective_arithmetic_bypass() {
        let mut coding_pass = 0u16;
        for (index, entry) in coding_segments.iter().enumerate() {
            let capacity = bypass_segment_pass_capacity(spec.style, coding_pass);
            if entry.coding_passes > capacity
                || (entry.coding_passes < capacity && index + 1 != coding_segments.len())
            {
                return Err(Tier1Error::MalformedBitstream {
                    reason: "BYPASS coding segment crosses a coder restart boundary",
                });
            }
            coding_pass = coding_pass.checked_add(entry.coding_passes).ok_or(
                Tier1Error::MalformedBitstream {
                    reason: "BYPASS coding segment pass count overflows u16",
                },
            )?;
        }
    } else if coding_segments.len() != 1 {
        return Err(Tier1Error::MalformedBitstream {
            reason: "multiple arithmetic segments require a terminating code-block style",
        });
    }
    let mut byte_offset = 0_usize;
    let mut coding_pass = 0_u16;
    for entry in coding_segments {
        let end =
            byte_offset
                .checked_add(entry.byte_len)
                .ok_or(Tier1Error::MalformedBitstream {
                    reason: "code-block segment byte count overflows usize",
                })?;
        if !is_raw_coding_pass(spec.style, coding_pass)
            && segment[byte_offset..end]
                .windows(2)
                .any(|pair| pair[0] == 0xff && pair[1] > 0x8f)
        {
            return Err(Tier1Error::MalformedBitstream {
                reason: "marker prefix found inside MQ-coded code-block segment",
            });
        }
        byte_offset = end;
        coding_pass =
            coding_pass
                .checked_add(entry.coding_passes)
                .ok_or(Tier1Error::MalformedBitstream {
                    reason: "code-block segment pass count overflows u16",
                })?;
    }
    Ok(())
}

fn bypass_segment_pass_capacity(style: CodeBlockStyle, coding_pass: u16) -> u16 {
    let first_raw_pass = u16::from(style.first_raw_pass);
    if coding_pass < first_raw_pass {
        return first_raw_pass - coding_pass;
    }
    match (coding_pass - first_raw_pass) % 3 {
        0 => 2,
        1 | 2 => 1,
        _ => unreachable!(),
    }
}

fn is_raw_coding_pass(style: CodeBlockStyle, coding_pass: u16) -> bool {
    style.uses_selective_arithmetic_bypass()
        && coding_pass >= u16::from(style.first_raw_pass)
        && !coding_pass.is_multiple_of(3)
}

/// Whether an arithmetic-coded segment that ends before pass index
/// `next_coding_pass` ends at an encoder termination, so that the predictable
/// termination check applies to it. `maximum_coding_passes` is the pass count
/// of a code-block coded down to its least significant bit-plane.
///
/// Part 1 D.4.2 defines the predictable procedure as a termination procedure,
/// and D.4.3 lets an encoder include an unterminated pass with any length
/// sufficient for decoding. Every segment boundary is a termination required by
/// the code-block style, so every segment but the last ends at one. The last
/// segment ends at one when the style terminates its final pass: every pass
/// under termination on each coding pass, and every cleanup pass from the
/// fourth bit-plane under selective arithmetic coding bypass (D.6, Table D.9).
/// It also ends at one when it completes the code-block, since every style
/// terminates the code-block's final cleanup pass (Table D.8). Otherwise its
/// final pass may be a truncation point that the encoder chose for a layer,
/// which carries no termination to validate.
fn mq_segment_requires_predictable_termination(
    style: CodeBlockStyle,
    next_coding_pass: u16,
    final_segment: bool,
    maximum_coding_passes: u16,
) -> bool {
    style.has_predictable_termination()
        && (!final_segment
            || next_coding_pass == maximum_coding_passes
            || style.terminates_each_pass()
            || (style.uses_selective_arithmetic_bypass()
                && next_coding_pass >= u16::from(style.first_raw_pass)))
}

/// Attribute validated terminated-segment bytes to MQ or raw BYPASS coding.
#[doc(hidden)]
pub fn code_block_segment_byte_classes(
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
) -> Result<(usize, usize)> {
    let mut coding_pass = 0_u16;
    let mut mq_bytes = 0_usize;
    let mut raw_bypass_bytes = 0_usize;
    for coding_segment in coding_segments {
        let destination = if is_raw_coding_pass(spec.style, coding_pass) {
            &mut raw_bypass_bytes
        } else {
            &mut mq_bytes
        };
        *destination = destination.checked_add(coding_segment.byte_len).ok_or(
            Tier1Error::MalformedBitstream {
                reason: "code-block segment byte attribution overflowed",
            },
        )?;
        coding_pass = coding_pass
            .checked_add(coding_segment.coding_passes)
            .ok_or(Tier1Error::MalformedBitstream {
                reason: "code-block segment pass attribution overflowed",
            })?;
    }
    if coding_pass != spec.coding_passes {
        return Err(Tier1Error::MalformedBitstream {
            reason: "code-block segment pass attribution did not cover declared passes",
        });
    }
    Ok((mq_bytes, raw_bypass_bytes))
}

fn decode_outcome(
    decoded: CodeBlockDecode,
    backend: Tier1DecodeBackend,
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
) -> Result<CodeBlockDecodeOutcome> {
    let (mq_bytes, raw_bypass_bytes) = code_block_segment_byte_classes(coding_segments, spec)?;
    Ok(CodeBlockDecodeOutcome {
        decoded,
        backend,
        mq_bytes,
        raw_bypass_bytes,
    })
}

/// Attach authoritative checked-backend attribution to a decode performed by
/// one of the explicitly checked/profiled entry points.
#[doc(hidden)]
pub fn checked_decode_outcome(
    decoded: CodeBlockDecode,
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
) -> Result<CodeBlockDecodeOutcome> {
    decode_outcome(decoded, Tier1DecodeBackend::Checked, coding_segments, spec)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoefficientReconstruction {
    ReversibleInteger,
    IrreversibleDoubledHalfStep,
}

fn decode_normal_bitplanes_with_scratch_segments(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    spec: CodeBlockDecodeSpec,
    output: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
    reconstruction: CoefficientReconstruction,
) -> Result<()> {
    let bitplanes = validate_bitplane_pass_count(spec)?;
    match (
        spec.style.resets_contexts(),
        spec.style.is_vertically_causal(),
    ) {
        (false, false) => decode_normal_bitplanes_with_scratch_policy::<false, false>(
            segment,
            coding_segments,
            bitplanes,
            spec,
            output,
            scratch,
            reconstruction,
        ),
        (true, false) => decode_normal_bitplanes_with_scratch_policy::<true, false>(
            segment,
            coding_segments,
            bitplanes,
            spec,
            output,
            scratch,
            reconstruction,
        ),
        (false, true) => decode_normal_bitplanes_with_scratch_policy::<false, true>(
            segment,
            coding_segments,
            bitplanes,
            spec,
            output,
            scratch,
            reconstruction,
        ),
        (true, true) => decode_normal_bitplanes_with_scratch_policy::<true, true>(
            segment,
            coding_segments,
            bitplanes,
            spec,
            output,
            scratch,
            reconstruction,
        ),
    }
}

fn decode_normal_bitplanes_with_scratch_policy<
    const RESET_CONTEXTS: bool,
    const VERTICAL_CAUSAL: bool,
>(
    segment: &[u8],
    coding_segments: &[CodeBlockSegment],
    bitplanes: u8,
    spec: CodeBlockDecodeSpec,
    output: &mut [i32],
    scratch: &mut CodeBlockDecodeScratch,
    reconstruction: CoefficientReconstruction,
) -> Result<()> {
    let mut ctx = scratch.prepare(
        usize::from(spec.dimensions.width()),
        usize::from(spec.dimensions.height()),
        spec.subband,
    )?;
    let mut byte_offset = 0usize;
    let mut coding_pass = 0u16;
    let final_segment_index = coding_segments.len().saturating_sub(1);
    for (segment_index, coding_segment) in coding_segments.iter().enumerate() {
        let segment_end = byte_offset + coding_segment.byte_len;
        if is_raw_coding_pass(spec.style, coding_pass) {
            let mut decoder = RawDecoder::new(&segment[byte_offset..segment_end]);
            for _ in 0..coding_segment.coding_passes {
                set_decode_bit_position(&mut ctx, bitplanes, coding_pass)?;
                match coding_pass_for_index(coding_pass) {
                    CodingPass::SignificancePropagation => {
                        significance_propagation_pass_raw::<VERTICAL_CAUSAL>(
                            &mut ctx,
                            &mut decoder,
                        )?;
                    }
                    CodingPass::MagnitudeRefinement => {
                        magnitude_refinement_pass_raw(&mut ctx, &mut decoder)?;
                    }
                    CodingPass::Cleanup => {
                        return Err(Tier1Error::MalformedBitstream {
                            reason: "BYPASS raw segment contains a cleanup pass",
                        });
                    }
                }
                if RESET_CONTEXTS {
                    ctx.reset_contexts();
                }
                coding_pass += 1;
            }
        } else {
            let mut decoder = ArithmeticDecoder::new(&segment[byte_offset..segment_end]);
            for _ in 0..coding_segment.coding_passes {
                set_decode_bit_position(&mut ctx, bitplanes, coding_pass)?;
                match coding_pass_for_index(coding_pass) {
                    CodingPass::Cleanup => {
                        cleanup_pass::<VERTICAL_CAUSAL>(&mut ctx, &mut decoder)?;
                        if spec.style.has_segmentation_symbols() {
                            decode_segmentation_symbol(
                                &mut decoder,
                                ctx.arithmetic_decoder_context(18),
                            )?;
                        }
                        ctx.reset_for_next_bitplane();
                    }
                    CodingPass::SignificancePropagation => {
                        significance_propagation_pass::<VERTICAL_CAUSAL>(&mut ctx, &mut decoder)?;
                    }
                    CodingPass::MagnitudeRefinement => {
                        magnitude_refinement_pass::<VERTICAL_CAUSAL>(&mut ctx, &mut decoder)?;
                    }
                }
                if RESET_CONTEXTS {
                    ctx.reset_contexts();
                }
                coding_pass += 1;
            }
            if mq_segment_requires_predictable_termination(
                spec.style,
                coding_pass,
                segment_index == final_segment_index,
                maximum_coding_passes(bitplanes),
            ) {
                decoder.validate_predictable_termination()?;
            }
        }
        byte_offset = segment_end;
    }

    ctx.copy_coefficients_to(output, reconstruction);

    Ok(())
}

fn set_decode_bit_position(
    ctx: &mut BitPlaneDecodeContext<'_>,
    bitplanes: u8,
    coding_pass: u16,
) -> Result<()> {
    let current_bitplane = coding_pass.div_ceil(3);
    ctx.current_bit_position = bitplanes
        .checked_sub(1)
        .and_then(|value| value.checked_sub(current_bitplane as u8))
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "coding pass exceeds available bit-planes",
        })?;
    Ok(())
}

#[derive(Default, Copy, Clone)]
struct CoefficientState {
    significant: bool,
    coded_in_significance_pass: bool,
    magnitude_refined: bool,
}

impl CoefficientState {
    fn set_significant(&mut self) {
        self.significant = true;
    }

    fn mark_coded_in_significance_pass(&mut self) {
        self.coded_in_significance_pass = true;
    }

    fn clear_significance_pass_visit(&mut self) {
        self.coded_in_significance_pass = false;
    }

    fn set_magnitude_refined(&mut self) {
        self.magnitude_refined = true;
    }

    fn is_significant(self) -> bool {
        self.significant
    }

    fn was_magnitude_refined(self) -> bool {
        self.magnitude_refined
    }

    fn was_coded_in_significance_pass(self) -> bool {
        self.coded_in_significance_pass
    }
}

/// Significance of the eight neighbours named in Figure D.2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Neighborhood {
    top_left: bool,
    top: bool,
    top_right: bool,
    left: bool,
    right: bool,
    bottom_left: bool,
    bottom: bool,
    bottom_right: bool,
}

impl Neighborhood {
    pub(crate) fn from_mask(mask: u8) -> Self {
        Self {
            top_left: mask & (1 << 7) != 0,
            top: mask & (1 << 6) != 0,
            top_right: mask & (1 << 5) != 0,
            left: mask & (1 << 4) != 0,
            bottom_left: mask & (1 << 3) != 0,
            right: mask & (1 << 2) != 0,
            bottom_right: mask & (1 << 1) != 0,
            bottom: mask & 1 != 0,
        }
    }
    pub(crate) fn any(self) -> bool {
        self.horizontal_count() + self.vertical_count() + self.diagonal_count() != 0
    }

    fn horizontal_count(self) -> u8 {
        u8::from(self.left) + u8::from(self.right)
    }

    fn vertical_count(self) -> u8 {
        u8::from(self.top) + u8::from(self.bottom)
    }

    fn diagonal_count(self) -> u8 {
        u8::from(self.top_left)
            + u8::from(self.top_right)
            + u8::from(self.bottom_left)
            + u8::from(self.bottom_right)
    }
}

fn neighborhood_at<const VERTICAL_CAUSAL: bool>(
    states: &[CoefficientState],
    index: usize,
    padded_width: usize,
) -> Neighborhood {
    let row = index / padded_width - COEFFICIENTS_PADDING;
    let ignore_next_stripe = VERTICAL_CAUSAL && row % 4 == 3;
    Neighborhood {
        top_left: states[index - padded_width - 1].is_significant(),
        top: states[index - padded_width].is_significant(),
        top_right: states[index - padded_width + 1].is_significant(),
        left: states[index - 1].is_significant(),
        right: states[index + 1].is_significant(),
        bottom_left: !ignore_next_stripe && states[index + padded_width - 1].is_significant(),
        bottom: !ignore_next_stripe && states[index + padded_width].is_significant(),
        bottom_right: !ignore_next_stripe && states[index + padded_width + 1].is_significant(),
    }
}

#[derive(Copy, Clone, Debug, Default)]
struct Coefficient(i32);

impl Coefficient {
    fn get(self) -> i32 {
        self.0 / 2
    }

    fn doubled_half_step(self) -> i32 {
        self.0
    }

    fn sign(self) -> u32 {
        u32::from(self.0 < 0)
    }

    fn sign_bit(self) -> u8 {
        u8::from(self.0 < 0)
    }

    fn set_new_significant(&mut self, sign: u8, position: u8) {
        let one = 1_i32 << (u32::from(position) + 1);
        let half = one >> 1;
        let value = one | half;
        self.0 = if sign == 1 { -value } else { value };
    }

    fn refine(&mut self, bit: u32, position: u8) {
        let pos_half = 1_i32 << u32::from(position);
        if (bit ^ self.sign()) == 1 {
            self.0 += pos_half;
        } else {
            self.0 -= pos_half;
        }
    }
}

struct BitPlaneDecodeContext<'a> {
    coefficient_states: &'a mut [CoefficientState],
    coefficients: &'a mut [Coefficient],
    width: usize,
    padded_width: usize,
    height: usize,
    subband: Subband,
    contexts: [ArithmeticDecoderContext; CONTEXT_COUNT],
    current_bit_position: u8,
}

/// Reusable scratch buffers for classic tier-1 code-block encode.
///
/// The buffers are opaque so callers can reuse allocation capacity without
/// depending on coefficient-state internals.
#[derive(Default)]
pub struct CodeBlockEncodeScratch {
    packed: packed_encode::Scratch,
    #[cfg(test)]
    backend_override: Option<bool>,
    #[cfg(test)]
    trace: encode_trace::Trace,
    coefficient_states: Vec<CoefficientState>,
    signs: Vec<u8>,
    magnitudes: Vec<u32>,
}

impl CodeBlockEncodeScratch {
    /// Retained requested heap capacity and actual prepared packed-state presence.
    /// Available only to the separate execution diagnostic build.
    #[cfg(feature = "classic-execution-diagnostics")]
    pub fn diagnostic_storage(&self) -> (usize, bool) {
        let packed = self.packed.capacity_bytes();
        (
            packed
                + self.coefficient_states.capacity() * core::mem::size_of::<CoefficientState>()
                + self.signs.capacity()
                + self.magnitudes.capacity() * core::mem::size_of::<u32>(),
            packed != 0,
        )
    }

    #[cfg(test)]
    fn begin_trace(&mut self) {
        self.trace.events.clear();
        self.packed.trace.events.clear();
    }

    fn use_packed(&self, spec: CodeBlockEncodeSpec) -> bool {
        #[cfg(test)]
        let selected = self.backend_override.unwrap_or(packed_encode::SELECTED);
        #[cfg(not(test))]
        let selected = packed_encode::SELECTED;
        selected && packed_encode::eligible(spec)
    }

    /// Create an empty scratch object. Capacity grows to the largest encoded
    /// code-block and is reused by later calls.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop current scratch lengths while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.packed.clear();
        self.coefficient_states.clear();
        self.signs.clear();
        self.magnitudes.clear();
    }

    fn prepare<'a>(
        &'a mut self,
        width: usize,
        height: usize,
        subband: Subband,
        coefficients: &[i32],
    ) -> Result<BitPlaneEncodeContext<'a>> {
        let padded_width = width + COEFFICIENTS_PADDING * 2;
        let padded_height = height + COEFFICIENTS_PADDING * 2;
        let len = padded_width * padded_height;
        resize(
            &mut self.coefficient_states,
            len,
            CoefficientState::default(),
        )?;
        resize(&mut self.signs, len, 0)?;
        resize(&mut self.magnitudes, len, 0)?;
        self.coefficient_states[..len].fill(CoefficientState::default());

        for y in 0..height {
            let src_start = y * width;
            let src = &coefficients[src_start..src_start + width];
            let dst_start = (y + COEFFICIENTS_PADDING) * padded_width + COEFFICIENTS_PADDING;
            let signs = &mut self.signs[dst_start..dst_start + width];
            let magnitudes = &mut self.magnitudes[dst_start..dst_start + width];
            for ((sign, magnitude), coefficient) in signs.iter_mut().zip(magnitudes).zip(src) {
                *sign = u8::from(*coefficient < 0);
                *magnitude = coefficient.unsigned_abs();
            }
        }

        Ok(BitPlaneEncodeContext {
            #[cfg(test)]
            trace: &mut self.trace,
            coefficient_states: &mut self.coefficient_states[..len],
            signs: &mut self.signs[..len],
            magnitudes: &mut self.magnitudes[..len],
            width,
            padded_width,
            height,
            subband,
            current_bit_position: 0,
        })
    }

    fn prepare_strided_with_max<'a>(
        &'a mut self,
        width: usize,
        height: usize,
        subband: Subband,
        coefficients: &[i32],
        row_stride: usize,
    ) -> Result<(BitPlaneEncodeContext<'a>, u32)> {
        let padded_width = width + COEFFICIENTS_PADDING * 2;
        let padded_height = height + COEFFICIENTS_PADDING * 2;
        let len = padded_width * padded_height;
        resize(
            &mut self.coefficient_states,
            len,
            CoefficientState::default(),
        )?;
        resize(&mut self.signs, len, 0)?;
        resize(&mut self.magnitudes, len, 0)?;
        self.coefficient_states[..len].fill(CoefficientState::default());

        let mut max_magnitude = 0_u32;
        for y in 0..height {
            let src_start = y * row_stride;
            let src = &coefficients[src_start..src_start + width];
            let dst_start = (y + COEFFICIENTS_PADDING) * padded_width + COEFFICIENTS_PADDING;
            let signs = &mut self.signs[dst_start..dst_start + width];
            let magnitudes = &mut self.magnitudes[dst_start..dst_start + width];
            for ((sign, dst_magnitude), coefficient) in signs.iter_mut().zip(magnitudes).zip(src) {
                let magnitude = coefficient.unsigned_abs();
                *sign = u8::from(*coefficient < 0);
                *dst_magnitude = magnitude;
                max_magnitude = max_magnitude.max(magnitude);
            }
        }

        Ok((
            BitPlaneEncodeContext {
                #[cfg(test)]
                trace: &mut self.trace,
                coefficient_states: &mut self.coefficient_states[..len],
                signs: &mut self.signs[..len],
                magnitudes: &mut self.magnitudes[..len],
                width,
                padded_width,
                height,
                subband,
                current_bit_position: 0,
            },
            max_magnitude,
        ))
    }
}

struct BitPlaneEncodeContext<'a> {
    #[cfg(test)]
    trace: &'a mut encode_trace::Trace,
    coefficient_states: &'a mut [CoefficientState],
    signs: &'a mut [u8],
    magnitudes: &'a mut [u32],
    width: usize,
    padded_width: usize,
    height: usize,
    subband: Subband,
    current_bit_position: u8,
}

impl BitPlaneDecodeContext<'_> {
    fn copy_coefficients_to(&self, output: &mut [i32], reconstruction: CoefficientReconstruction) {
        for y in 0..self.height {
            let src_start = (y + COEFFICIENTS_PADDING) * self.padded_width + COEFFICIENTS_PADDING;
            let src = &self.coefficients[src_start..src_start + self.width];
            let dst_start = y * self.width;
            let dst = &mut output[dst_start..dst_start + self.width];
            for (dst, coeff) in dst.iter_mut().zip(src) {
                *dst = match reconstruction {
                    CoefficientReconstruction::ReversibleInteger => coeff.get(),
                    CoefficientReconstruction::IrreversibleDoubledHalfStep => {
                        coeff.doubled_half_step()
                    }
                };
            }
        }
    }

    fn reset_contexts(&mut self) {
        reset_arithmetic_contexts(&mut self.contexts);
    }

    fn reset_for_next_bitplane(&mut self) {
        for y in 0..self.height {
            let row_start = (y + COEFFICIENTS_PADDING) * self.padded_width + COEFFICIENTS_PADDING;
            for context in &mut self.coefficient_states[row_start..row_start + self.width] {
                context.clear_significance_pass_visit();
            }
        }
    }

    fn arithmetic_decoder_context(&mut self, ctx_label: u8) -> &mut ArithmeticDecoderContext {
        &mut self.contexts[usize::from(ctx_label)]
    }

    fn coefficient_index(&self, x: usize, y: usize) -> usize {
        (y + COEFFICIENTS_PADDING) * self.padded_width + x + COEFFICIENTS_PADDING
    }

    fn set_significant_at<const VERTICAL_CAUSAL: bool>(&mut self, index: usize) {
        debug_assert!(!self.coefficient_states[index].is_significant());
        self.coefficient_states[index].set_significant();
        let _ = VERTICAL_CAUSAL;
    }

    fn set_zero_coded_at(&mut self, index: usize) {
        self.coefficient_states[index].mark_coded_in_significance_pass();
    }

    fn set_new_significant_coefficient_at(&mut self, index: usize, sign: u8) {
        self.coefficients[index].set_new_significant(sign, self.current_bit_position);
    }
}

impl BitPlaneEncodeContext<'_> {
    fn reset_for_next_bitplane(&mut self) {
        for y in 0..self.height {
            let row_start = (y + COEFFICIENTS_PADDING) * self.padded_width + COEFFICIENTS_PADDING;
            for state in &mut self.coefficient_states[row_start..row_start + self.width] {
                state.clear_significance_pass_visit();
            }
        }
    }

    fn coefficient_index(&self, x: usize, y: usize) -> usize {
        (y + COEFFICIENTS_PADDING) * self.padded_width + x + COEFFICIENTS_PADDING
    }

    fn is_significant_at(&self, index: usize) -> bool {
        self.coefficient_states[index].is_significant()
    }

    fn set_significant_at<const VERTICAL_CAUSAL: bool>(&mut self, index: usize) {
        debug_assert!(!self.coefficient_states[index].is_significant());
        self.coefficient_states[index].set_significant();
        let _ = VERTICAL_CAUSAL;
    }

    fn set_zero_coded_at(&mut self, index: usize) {
        self.coefficient_states[index].mark_coded_in_significance_pass();
    }

    fn set_magnitude_refined_at(&mut self, index: usize) {
        self.coefficient_states[index].set_magnitude_refined();
    }

    fn magnitude_refinement_at(&self, index: usize) -> bool {
        self.coefficient_states[index].was_magnitude_refined()
    }

    fn is_zero_coded_at(&self, index: usize) -> bool {
        self.coefficient_states[index].was_coded_in_significance_pass()
    }

    fn sign_at(&self, index: usize) -> u8 {
        self.signs[index]
    }

    fn magnitude_bit_at(&self, index: usize) -> u32 {
        (self.magnitudes[index] >> self.current_bit_position) & 1
    }
}

fn cleanup_pass_encode<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder,
) -> Result<()> {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let stripe_start = ctx.coefficient_index(x, base_row);
            #[cfg(test)]
            encoder.position(stripe_start);
            if stripe_height == 4
                && cleanup_run_mode_applies_encode_at::<VERTICAL_CAUSAL>(ctx, stripe_start)
            {
                let mut run_length = None;
                let mut index = stripe_start;
                for offset in 0..4 {
                    if ctx.magnitude_bit_at(index) == 1 {
                        run_length = Some(offset);
                        break;
                    }
                    index += ctx.padded_width;
                }
                if let Some(run_length) = run_length {
                    encoder.write_bit(17, 1);
                    encoder.write_bit(18, ((run_length >> 1) & 1) as u32);
                    encoder.write_bit(18, (run_length & 1) as u32);
                    let significant = stripe_start + run_length * ctx.padded_width;
                    encode_sign_bit_at::<VERTICAL_CAUSAL>(significant, ctx, encoder);
                    ctx.set_significant_at::<VERTICAL_CAUSAL>(significant);

                    let mut index = significant + ctx.padded_width;
                    for _ in (run_length + 1)..stripe_height {
                        cleanup_encode_position_at::<VERTICAL_CAUSAL>(index, ctx, encoder);
                        index += ctx.padded_width;
                    }
                } else {
                    encoder.write_bit(17, 0);
                }
            } else {
                let mut index = stripe_start;
                for _ in 0..stripe_height {
                    #[cfg(test)]
                    encoder.position(index);
                    cleanup_encode_position_at::<VERTICAL_CAUSAL>(index, ctx, encoder);
                    index += ctx.padded_width;
                }
            }
        }
    }
    Ok(())
}

fn cleanup_run_mode_applies_encode_at<const VERTICAL_CAUSAL: bool>(
    ctx: &BitPlaneEncodeContext<'_>,
    stripe_start: usize,
) -> bool {
    let mut index = stripe_start;
    (0..4).all(|offset| {
        let applies = !ctx.is_significant_at(index)
            && !ctx.is_zero_coded_at(index)
            && !neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width)
                .any();
        if offset != 3 {
            index += ctx.padded_width;
        }
        applies
    })
}

fn cleanup_encode_position_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder,
) {
    #[cfg(test)]
    encoder.position(index);
    if !ctx.is_significant_at(index) && !ctx.is_zero_coded_at(index) {
        let bit = ctx.magnitude_bit_at(index);
        encoder.write_bit(
            context_label_zero_coding_encode_at::<VERTICAL_CAUSAL>(index, ctx),
            bit,
        );
        if bit == 1 {
            encode_sign_bit_at::<VERTICAL_CAUSAL>(index, ctx, encoder);
            ctx.set_significant_at::<VERTICAL_CAUSAL>(index);
        }
    }
}

fn significance_propagation_pass_encode<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder,
) {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                #[cfg(test)]
                encoder.position(index);
                if ctx.is_significant_at(index)
                    || !neighborhood_at::<VERTICAL_CAUSAL>(
                        ctx.coefficient_states,
                        index,
                        ctx.padded_width,
                    )
                    .any()
                {
                    index += ctx.padded_width;
                    continue;
                }
                let bit = ctx.magnitude_bit_at(index);
                encoder.write_bit(
                    context_label_zero_coding_encode_at::<VERTICAL_CAUSAL>(index, ctx),
                    bit,
                );
                ctx.set_zero_coded_at(index);
                if bit == 1 {
                    encode_sign_bit_at::<VERTICAL_CAUSAL>(index, ctx, encoder);
                    ctx.set_significant_at::<VERTICAL_CAUSAL>(index);
                }
                index += ctx.padded_width;
            }
        }
    }
}

fn significance_propagation_pass_encode_raw<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder<'_>,
) {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                #[cfg(test)]
                encoder.position(index);
                if ctx.is_significant_at(index)
                    || !neighborhood_at::<VERTICAL_CAUSAL>(
                        ctx.coefficient_states,
                        index,
                        ctx.padded_width,
                    )
                    .any()
                {
                    index += ctx.padded_width;
                    continue;
                }
                let bit = ctx.magnitude_bit_at(index);
                encoder.write_raw_bit(bit);
                ctx.set_zero_coded_at(index);
                if bit == 1 {
                    encoder.write_raw_bit(u32::from(ctx.sign_at(index)));
                    ctx.set_significant_at::<VERTICAL_CAUSAL>(index);
                }
                index += ctx.padded_width;
            }
        }
    }
}

fn magnitude_refinement_pass_encode<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder,
) {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                #[cfg(test)]
                encoder.position(index);
                if ctx.is_significant_at(index) && !ctx.is_zero_coded_at(index) {
                    let ctx_label = context_label_magnitude_refinement_coding_encode_at::<
                        VERTICAL_CAUSAL,
                    >(index, ctx);
                    encoder.write_bit(ctx_label, ctx.magnitude_bit_at(index));
                    ctx.set_magnitude_refined_at(index);
                }
                index += ctx.padded_width;
            }
        }
    }
}

fn magnitude_refinement_pass_encode_raw(
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder<'_>,
) {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                #[cfg(test)]
                encoder.position(index);
                if ctx.is_significant_at(index) && !ctx.is_zero_coded_at(index) {
                    encoder.write_raw_bit(ctx.magnitude_bit_at(index));
                    ctx.set_magnitude_refined_at(index);
                }
                index += ctx.padded_width;
            }
        }
    }
}

fn encode_sign_bit_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &mut BitPlaneEncodeContext<'_>,
    encoder: &mut ArithmeticEncoder,
) {
    #[cfg(test)]
    encoder.position(index);
    let (ctx_label, xor_bit) = context_label_sign_coding_encode_at::<VERTICAL_CAUSAL>(index, ctx);
    encoder.write_bit(ctx_label, u32::from(ctx.sign_at(index) ^ xor_bit));
}

fn cleanup_pass<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut ArithmeticDecoder<'_>,
) -> Result<()> {
    let mut aggregation_context = ctx.contexts[17];
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        let row_start = (base_row + COEFFICIENTS_PADDING) * ctx.padded_width + COEFFICIENTS_PADDING;
        for x in 0..ctx.width {
            let stripe_start = row_start + x;
            if stripe_height == 4
                && cleanup_run_mode_applies_at::<VERTICAL_CAUSAL>(ctx, stripe_start)
            {
                let (aggregation, next_context) = decoder.read_bit_value(aggregation_context);
                aggregation_context = next_context;
                if aggregation == 0 {
                    continue;
                }

                let run_length = usize::try_from(
                    (decoder.read_bit(ctx.arithmetic_decoder_context(18)) << 1)
                        | decoder.read_bit(ctx.arithmetic_decoder_context(18)),
                )
                .map_err(|_| Tier1Error::MalformedBitstream {
                    reason: "cleanup run length does not fit usize",
                })?;
                let significant = stripe_start + run_length * ctx.padded_width;
                let sign = decode_sign_bit_at::<VERTICAL_CAUSAL>(significant, ctx, decoder);
                ctx.set_new_significant_coefficient_at(significant, sign);
                ctx.set_significant_at::<VERTICAL_CAUSAL>(significant);

                let mut index = significant + ctx.padded_width;
                for _ in (run_length + 1)..stripe_height {
                    cleanup_decode_position_at::<VERTICAL_CAUSAL>(index, ctx, decoder);
                    index += ctx.padded_width;
                }
            } else {
                let mut index = stripe_start;
                for _ in 0..stripe_height {
                    cleanup_decode_position_at::<VERTICAL_CAUSAL>(index, ctx, decoder);
                    index += ctx.padded_width;
                }
            }
        }
    }
    ctx.contexts[17] = aggregation_context;
    Ok(())
}

fn cleanup_run_mode_applies_at<const VERTICAL_CAUSAL: bool>(
    ctx: &BitPlaneDecodeContext<'_>,
    stripe_start: usize,
) -> bool {
    (0..4).all(|offset| {
        let index = stripe_start + offset * ctx.padded_width;
        let state = ctx.coefficient_states[index];
        !state.is_significant()
            && !state.was_coded_in_significance_pass()
            && !neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width)
                .any()
    })
}

fn cleanup_decode_position_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut ArithmeticDecoder<'_>,
) {
    let state = ctx.coefficient_states[index];
    if !state.is_significant() && !state.was_coded_in_significance_pass() {
        let ctx_label = context_label_zero_coding_at::<VERTICAL_CAUSAL>(index, ctx);
        let bit = decoder.read_bit(ctx.arithmetic_decoder_context(ctx_label));
        if bit == 1 {
            let sign = decode_sign_bit_at::<VERTICAL_CAUSAL>(index, ctx, decoder);
            ctx.set_new_significant_coefficient_at(index, sign);
            ctx.set_significant_at::<VERTICAL_CAUSAL>(index);
        }
    }
}

fn significance_propagation_pass<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut ArithmeticDecoder<'_>,
) -> Result<()> {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                let state = ctx.coefficient_states[index];
                if state.is_significant()
                    || !neighborhood_at::<VERTICAL_CAUSAL>(
                        ctx.coefficient_states,
                        index,
                        ctx.padded_width,
                    )
                    .any()
                {
                    index += ctx.padded_width;
                    continue;
                }
                let ctx_label = context_label_zero_coding_at::<VERTICAL_CAUSAL>(index, ctx);
                let bit = decoder.read_bit(ctx.arithmetic_decoder_context(ctx_label));
                ctx.set_zero_coded_at(index);
                if bit == 1 {
                    let sign = decode_sign_bit_at::<VERTICAL_CAUSAL>(index, ctx, decoder);
                    ctx.set_new_significant_coefficient_at(index, sign);
                    ctx.set_significant_at::<VERTICAL_CAUSAL>(index);
                }
                index += ctx.padded_width;
            }
        }
    }
    Ok(())
}

fn significance_propagation_pass_raw<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut RawDecoder<'_>,
) -> Result<()> {
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                let state = ctx.coefficient_states[index];
                if state.is_significant()
                    || !neighborhood_at::<VERTICAL_CAUSAL>(
                        ctx.coefficient_states,
                        index,
                        ctx.padded_width,
                    )
                    .any()
                {
                    index += ctx.padded_width;
                    continue;
                }
                let bit = decoder.read_bit();
                ctx.set_zero_coded_at(index);
                if bit == 1 {
                    let sign = decoder.read_bit() as u8;
                    ctx.set_new_significant_coefficient_at(index, sign);
                    ctx.set_significant_at::<VERTICAL_CAUSAL>(index);
                }
                index += ctx.padded_width;
            }
        }
    }
    Ok(())
}

fn magnitude_refinement_pass<const VERTICAL_CAUSAL: bool>(
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut ArithmeticDecoder<'_>,
) -> Result<()> {
    let bit_position = ctx.current_bit_position;
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                let state = ctx.coefficient_states[index];
                if state.is_significant() && !state.was_coded_in_significance_pass() {
                    let context_label =
                        context_label_magnitude_refinement_at::<VERTICAL_CAUSAL>(index, ctx);
                    let bit = decoder.read_bit(ctx.arithmetic_decoder_context(context_label));
                    ctx.coefficients[index].refine(bit, bit_position);
                    ctx.coefficient_states[index].set_magnitude_refined();
                }
                index += ctx.padded_width;
            }
        }
    }
    Ok(())
}

fn magnitude_refinement_pass_raw(
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut RawDecoder<'_>,
) -> Result<()> {
    let bit_position = ctx.current_bit_position;
    for base_row in (0..ctx.height).step_by(4) {
        let stripe_height = (ctx.height - base_row).min(4);
        for x in 0..ctx.width {
            let mut index = ctx.coefficient_index(x, base_row);
            for _ in 0..stripe_height {
                let state = ctx.coefficient_states[index];
                if state.is_significant() && !state.was_coded_in_significance_pass() {
                    let bit = decoder.read_bit();
                    ctx.coefficients[index].refine(bit, bit_position);
                    ctx.coefficient_states[index].set_magnitude_refined();
                }
                index += ctx.padded_width;
            }
        }
    }
    Ok(())
}

fn decode_sign_bit_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &mut BitPlaneDecodeContext<'_>,
    decoder: &mut ArithmeticDecoder<'_>,
) -> u8 {
    let (ctx_label, xor_bit) = context_label_sign_coding_at::<VERTICAL_CAUSAL>(index, ctx);
    let sign_bit = decoder.read_bit(ctx.arithmetic_decoder_context(ctx_label)) ^ u32::from(xor_bit);
    sign_bit as u8
}

fn decode_segmentation_symbol(
    decoder: &mut ArithmeticDecoder<'_>,
    context: &mut ArithmeticDecoderContext,
) -> Result<()> {
    let mut symbol = 0_u32;
    for _ in 0..4 {
        symbol = (symbol << 1) | decoder.read_bit(context);
    }
    if symbol != SEGMENTATION_SYMBOL {
        return Err(Tier1Error::MalformedBitstream {
            reason: "cleanup segmentation symbol is not 0xa",
        });
    }
    Ok(())
}

fn encode_segmentation_symbol(encoder: &mut ArithmeticEncoder<'_>) {
    for shift in (0..4).rev() {
        encoder.write_bit(18, (SEGMENTATION_SYMBOL >> shift) & 1);
    }
}

fn context_label_sign_coding_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &BitPlaneDecodeContext<'_>,
) -> (u8, u8) {
    let neighbors =
        neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width);
    sign_context(
        sign_contribution(
            neighbors.left,
            ctx.coefficients[index - 1].sign_bit(),
            neighbors.right,
            ctx.coefficients[index + 1].sign_bit(),
        ),
        sign_contribution(
            neighbors.top,
            ctx.coefficients[index - ctx.padded_width].sign_bit(),
            neighbors.bottom,
            ctx.coefficients[index + ctx.padded_width].sign_bit(),
        ),
    )
}

fn context_label_sign_coding_encode_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &BitPlaneEncodeContext<'_>,
) -> (u8, u8) {
    let neighbors =
        neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width);
    sign_context(
        sign_contribution(
            neighbors.left,
            ctx.sign_at(index - 1),
            neighbors.right,
            ctx.sign_at(index + 1),
        ),
        sign_contribution(
            neighbors.top,
            ctx.sign_at(index - ctx.padded_width),
            neighbors.bottom,
            ctx.sign_at(index + ctx.padded_width),
        ),
    )
}

fn context_label_zero_coding_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &BitPlaneDecodeContext<'_>,
) -> u8 {
    zero_coding_context_formula(
        ctx.subband,
        neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width),
    )
}

fn context_label_zero_coding_encode_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &BitPlaneEncodeContext<'_>,
) -> u8 {
    zero_coding_context(
        ctx.subband,
        neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width),
    )
}

fn context_label_magnitude_refinement_coding_encode_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &BitPlaneEncodeContext<'_>,
) -> u8 {
    if ctx.magnitude_refinement_at(index) {
        16
    } else {
        14 + u8::from(
            neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width)
                .any(),
        )
    }
}

fn context_label_magnitude_refinement_at<const VERTICAL_CAUSAL: bool>(
    index: usize,
    ctx: &BitPlaneDecodeContext<'_>,
) -> u8 {
    if ctx.coefficient_states[index].was_magnitude_refined() {
        16
    } else {
        14 + u8::from(
            neighborhood_at::<VERTICAL_CAUSAL>(ctx.coefficient_states, index, ctx.padded_width)
                .any(),
        )
    }
}

pub(crate) fn sign_contribution(
    first_significant: bool,
    first_sign: u8,
    second_significant: bool,
    second_sign: u8,
) -> i8 {
    let first = if first_significant {
        1 - 2 * (first_sign as i8)
    } else {
        0
    };
    let second = if second_significant {
        1 - 2 * (second_sign as i8)
    } else {
        0
    };
    (first + second).signum()
}

pub(crate) const fn sign_context(horizontal: i8, vertical: i8) -> (u8, u8) {
    match (horizontal, vertical) {
        (1, 1) => (13, 0),
        (1, 0) => (12, 0),
        (1, -1) => (11, 0),
        (0, 1) => (10, 0),
        (0, 0) => (9, 0),
        (0, -1) => (10, 1),
        (-1, 1) => (11, 1),
        (-1, 0) => (12, 1),
        (-1, -1) => (13, 1),
        _ => panic!("sign contributions must be clamped to -1, 0, or 1"),
    }
}

// Generated only from this module's project-authored count formula. The three
// counts occupy independent base-three/base-five digits, so all 45 entries in
// each subband row are reachable and no neighbourhoods with different counts
// share an entry. No external implementation or transcribed table is an input.
const ZERO_CODING_CONTEXTS: [[u8; 45]; 4] = make_zero_coding_contexts();

const fn zero_context_count_index(horizontal: u8, vertical: u8, diagonal: u8) -> usize {
    horizontal as usize + 3 * vertical as usize + 9 * diagonal as usize
}

const fn make_zero_coding_contexts() -> [[u8; 45]; 4] {
    let subbands = [
        Subband::LowLow,
        Subband::LowHigh,
        Subband::HighLow,
        Subband::HighHigh,
    ];
    let mut table = [[0; 45]; 4];
    let mut band = 0;
    while band < subbands.len() {
        let mut diagonal = 0;
        while diagonal <= 4 {
            let mut vertical = 0;
            while vertical <= 2 {
                let mut horizontal = 0;
                while horizontal <= 2 {
                    table[band][zero_context_count_index(horizontal, vertical, diagonal)] =
                        zero_coding_context_from_counts(
                            subbands[band],
                            horizontal,
                            vertical,
                            diagonal,
                        );
                    horizontal += 1;
                }
                vertical += 1;
            }
            diagonal += 1;
        }
        band += 1;
    }
    table
}

#[inline]
pub(crate) fn zero_coding_context(subband: Subband, neighbors: Neighborhood) -> u8 {
    ZERO_CODING_CONTEXTS[subband as usize][zero_context_count_index(
        neighbors.horizontal_count(),
        neighbors.vertical_count(),
        neighbors.diagonal_count(),
    )]
}

// The checked decoder retains the formula as a runtime reference backend.
fn zero_coding_context_formula(subband: Subband, neighbors: Neighborhood) -> u8 {
    zero_coding_context_from_counts(
        subband,
        neighbors.horizontal_count(),
        neighbors.vertical_count(),
        neighbors.diagonal_count(),
    )
}

// Retain the original branch-based model as the generator and exhaustive oracle.
const fn zero_coding_context_from_counts(
    subband: Subband,
    horizontal: u8,
    vertical: u8,
    diagonal: u8,
) -> u8 {
    match subband {
        Subband::LowLow | Subband::LowHigh => {
            zero_coding_context_hv(horizontal, vertical, diagonal)
        }
        Subband::HighLow => zero_coding_context_hv(vertical, horizontal, diagonal),
        Subband::HighHigh => {
            let cardinal = horizontal + vertical;
            let bounded_cardinal = if cardinal < 2 { cardinal } else { 2 };
            match diagonal {
                0 => bounded_cardinal,
                1 => 3 + bounded_cardinal,
                2 if cardinal == 0 => 6,
                2 => 7,
                _ => 8,
            }
        }
    }
}

const fn zero_coding_context_hv(primary: u8, secondary: u8, diagonal: u8) -> u8 {
    match (primary, secondary, diagonal) {
        (2, _, _) => 8,
        (1, 1..=2, _) => 7,
        (1, 0, 1..=4) => 6,
        (1, 0, 0) => 5,
        (0, 2, _) => 4,
        (0, 1, _) => 3,
        (0, 0, 2..=4) => 2,
        (0, 0, 1) => 1,
        (0, 0, 0) => 0,
        _ => panic!("neighbour counts are bounded by Annex D"),
    }
}

impl<'a> MqByteInput<'a> {
    /// Create a new byte input over one code-block segment.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            offset: 0,
            previous_was_ff: false,
        }
    }

    /// Number of segment bytes consumed so far.
    pub fn bytes_consumed(self) -> usize {
        self.offset
    }

    /// Read the next MQ-coded byte, validating stuffed marker-prefix syntax.
    pub fn read_byte(&mut self) -> Result<u8> {
        let byte = *self
            .bytes
            .get(self.offset)
            .ok_or(Tier1Error::MalformedBitstream {
                reason: "MQ byte input reached the end of the code-block segment",
            })?;
        self.offset += 1;

        if self.previous_was_ff && byte > 0x8f {
            return Err(Tier1Error::MalformedBitstream {
                reason: "marker prefix found inside MQ-coded code-block segment",
            });
        }

        self.previous_was_ff = byte == 0xff;
        Ok(byte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn segment_descriptors(
        style: CodeBlockStyle,
        byte_lengths: &[usize],
        pass_count: u16,
    ) -> Vec<CodeBlockSegment> {
        let mut coding_pass = 0_u16;
        byte_lengths
            .iter()
            .enumerate()
            .map(|(index, &byte_len)| {
                let coding_passes = if style.terminates_each_pass() {
                    1
                } else if style.uses_selective_arithmetic_bypass() {
                    let remaining = pass_count - coding_pass;
                    bypass_segment_pass_capacity(style, coding_pass).min(remaining)
                } else {
                    assert_eq!(index, 0);
                    pass_count
                };
                coding_pass += coding_passes;
                CodeBlockSegment {
                    byte_len,
                    coding_passes,
                }
            })
            .collect::<Vec<_>>()
    }

    fn qualification_coefficients(width: usize, height: usize) -> Vec<i32> {
        let mut coefficients = (0..width * height)
            .map(|index| {
                let x = index % width;
                let y = index / width;
                let magnitude = ((x * 37 + y * 53 + x * y * 3) % 253) as i32;
                if (x + 2 * y).is_multiple_of(3) {
                    -magnitude
                } else {
                    magnitude
                }
            })
            .collect::<Vec<_>>();
        coefficients[0] = 255;
        coefficients[width * height - 1] = -254;
        coefficients
    }

    #[test]
    fn included_coding_passes_without_bytes_decode_through_the_end_of_data_fill() {
        let dimensions = CodeBlockDimensions::new(16, 8).unwrap();
        for (style_bits, passes) in [
            (0, 1_u16),
            (0, 4),
            (CodeBlockStyle::TERMINATE_EACH_PASS, 3),
            (CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS, 4),
            (
                CodeBlockStyle::RESET_CONTEXTS | CodeBlockStyle::VERTICALLY_CAUSAL,
                2,
            ),
        ] {
            let style = CodeBlockStyle::from_bits(style_bits);
            for irreversible in [false, true] {
                let spec = CodeBlockDecodeSpec {
                    dimensions,
                    available_bitplanes: 9,
                    missing_most_significant_bitplanes: 2,
                    coding_passes: passes,
                    style,
                    subband: Subband::HighLow,
                };
                let empty = if style.terminates_each_pass() {
                    segment_descriptors(style, &vec![0; usize::from(passes)], passes)
                } else {
                    segment_descriptors(style, &[0], passes)
                };
                let mut scratch = CodeBlockDecodeScratch::new();
                let mut refused = vec![0_i32; dimensions.coefficient_count()];
                let established = if irreversible {
                    decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
                        &[],
                        &empty,
                        spec,
                        &mut refused,
                        &mut scratch,
                    )
                } else {
                    decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                        &[],
                        &empty,
                        spec,
                        &mut refused,
                        &mut scratch,
                    )
                };
                assert!(matches!(
                    established,
                    Err(Tier1Error::MalformedBitstream { .. })
                ));

                let mut filled = vec![7_i32; dimensions.coefficient_count()];
                let outcome = decode_code_block_segments_with_end_of_data_fill_outcome(
                    &[],
                    &empty,
                    spec,
                    &mut filled,
                    &mut scratch,
                    irreversible,
                )
                .unwrap();
                assert_eq!(outcome.decoded.bytes_consumed, 0);
                assert_eq!(outcome.decoded.passes_decoded, passes);
                assert_eq!(outcome.backend, Tier1DecodeBackend::Checked);
                assert_eq!(outcome.mq_bytes + outcome.raw_bypass_bytes, 0);

                // A lone 0xFF is followed by the end of the data, which the
                // decoder reads as it reads the end of an empty segment, so
                // the established checked decode of that byte is the oracle.
                let mut lone = empty.clone();
                lone[0].byte_len = 1;
                let mut oracle = vec![0_i32; dimensions.coefficient_count()];
                if irreversible {
                    decode_irreversible_code_block_segments_with_scratch(
                        &[0xff],
                        &lone,
                        spec,
                        &mut oracle,
                        &mut scratch,
                    )
                } else {
                    decode_baseline_code_block_segments_with_scratch(
                        &[0xff],
                        &lone,
                        spec,
                        &mut oracle,
                        &mut scratch,
                    )
                }
                .unwrap();
                assert_eq!(filled, oracle, "{style_bits:#x} {passes} {irreversible}");

                // A segment that carries bytes decodes as before.
                let mut through_new = vec![0_i32; dimensions.coefficient_count()];
                let mut through_old = vec![0_i32; dimensions.coefficient_count()];
                let new = decode_code_block_segments_with_end_of_data_fill_outcome(
                    &[0xff],
                    &lone,
                    spec,
                    &mut through_new,
                    &mut scratch,
                    irreversible,
                );
                let old = if irreversible {
                    decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
                        &[0xff],
                        &lone,
                        spec,
                        &mut through_old,
                        &mut scratch,
                    )
                } else {
                    decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                        &[0xff],
                        &lone,
                        spec,
                        &mut through_old,
                        &mut scratch,
                    )
                };
                assert_eq!(new, old);
                assert_eq!(through_new, through_old);
            }
        }
    }

    /// Checked decode of segments that each hold a lone 0xFF byte, which is
    /// followed by the end of the data as an empty segment's end is.
    fn decode_lone_ff_segments(
        empty: &[CodeBlockSegment],
        spec: CodeBlockDecodeSpec,
        irreversible: bool,
    ) -> Result<Vec<i32>> {
        let lone = empty
            .iter()
            .map(|segment| CodeBlockSegment {
                byte_len: 1,
                ..*segment
            })
            .collect::<Vec<_>>();
        let data = vec![0xff; lone.len()];
        let mut scratch = CodeBlockDecodeScratch::new();
        let mut oracle = vec![0_i32; spec.dimensions.coefficient_count()];
        if irreversible {
            decode_irreversible_code_block_segments_with_scratch(
                &data,
                &lone,
                spec,
                &mut oracle,
                &mut scratch,
            )
        } else {
            decode_baseline_code_block_segments_with_scratch(
                &data,
                &lone,
                spec,
                &mut oracle,
                &mut scratch,
            )
        }
        .map(|_| oracle)
    }

    /// Empty segments beyond the cleanup-only cases: raw bypass passes
    /// (ISO/IEC 15444-1:2024 D.6, Table D.9), whose raw segments read
    /// 1-bits past the end of their data, and predictable termination
    /// (D.4.2), decode through the end-of-data fill exactly as segments of
    /// one 0xFF byte decode. Under segmentation symbols (D.5), a byteless
    /// cleanup pass is refused as damage only when the fill does not decode
    /// the 0xA symbol, as the decode of a lone 0xFF byte is; in the cases
    /// here the fill decodes another symbol.
    #[test]
    fn empty_bypass_termination_and_segmentation_segments_follow_the_fill() {
        const BYPASS: u8 = CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS;
        const TERMINATE: u8 = CodeBlockStyle::TERMINATE_EACH_PASS;
        const PREDICTABLE: u8 = CodeBlockStyle::PREDICTABLE_TERMINATION;
        const SEGMENTATION: u8 = CodeBlockStyle::SEGMENTATION_SYMBOLS;
        let dimensions = CodeBlockDimensions::new(16, 8).unwrap();
        // Style, coding passes, segments, and whether the decode succeeds.
        // Bypass holds the first ten passes in one arithmetic segment, then
        // alternates raw segments of two passes with arithmetic cleanup
        // segments of one pass.
        for (style_bits, passes, segments, decodes) in [
            (BYPASS, 11_u16, 2_usize, true),
            (BYPASS, 13, 3, true),
            (BYPASS | TERMINATE, 13, 13, true),
            (PREDICTABLE, 3, 1, true),
            (PREDICTABLE | TERMINATE, 3, 3, true),
            (PREDICTABLE | BYPASS, 13, 3, true),
            (SEGMENTATION, 1, 1, false),
            (SEGMENTATION, 4, 1, false),
            (SEGMENTATION | TERMINATE, 4, 4, false),
        ] {
            let style = CodeBlockStyle::from_bits(style_bits);
            let empty = segment_descriptors(style, &vec![0; segments], passes);
            assert_eq!(
                empty
                    .iter()
                    .map(|segment| segment.coding_passes)
                    .sum::<u16>(),
                passes
            );
            for irreversible in [false, true] {
                let context = alloc::format!("{style_bits:#x} {passes} {irreversible}");
                let spec = CodeBlockDecodeSpec {
                    dimensions,
                    available_bitplanes: 9,
                    missing_most_significant_bitplanes: 2,
                    coding_passes: passes,
                    style,
                    subband: Subband::HighLow,
                };
                let mut scratch = CodeBlockDecodeScratch::new();
                let mut filled = vec![7_i32; dimensions.coefficient_count()];
                let outcome = decode_code_block_segments_with_end_of_data_fill_outcome(
                    &[],
                    &empty,
                    spec,
                    &mut filled,
                    &mut scratch,
                    irreversible,
                );
                let oracle = decode_lone_ff_segments(&empty, spec, irreversible);
                if decodes {
                    let outcome = outcome.unwrap();
                    assert_eq!(outcome.decoded.bytes_consumed, 0, "{context}");
                    assert_eq!(outcome.decoded.passes_decoded, passes, "{context}");
                    assert_eq!(outcome.mq_bytes + outcome.raw_bypass_bytes, 0, "{context}");
                    assert_eq!(filled, oracle.unwrap(), "{context}");
                } else {
                    assert!(
                        matches!(outcome, Err(Tier1Error::MalformedBitstream { .. })),
                        "{context}: {outcome:?}"
                    );
                    assert!(
                        matches!(oracle, Err(Tier1Error::MalformedBitstream { .. })),
                        "{context}: {oracle:?}"
                    );
                }
            }
        }
    }

    /// An empty segment under predictable termination is a legitimate
    /// coding pass, not damage. The termination procedure of ISO/IEC
    /// 15444-1:2024 D.4.2 (PDF pages 124-125) does not emit a final 0xFF
    /// byte, and the first byte the coder would emit for a segment is the
    /// discarded one of the initialisation in C.2.8 (PDF page 110), so a
    /// pass that codes few or no symbols can end with no byte at all; the
    /// decoder then reads past the end of the data as it does at a marker
    /// (C.3.4, Figure C.19, PDF page 117). The encoder here terminates that
    /// way, and the general decode's end-of-data fill reproduces its
    /// coefficients exactly. The established decoders reproduce them too
    /// while some segment of the code-block carries bytes, and refuse a
    /// code-block with none, which only the fill decodes.
    #[test]
    fn empty_predictable_termination_segments_are_legitimate_passes() {
        const PREDICTABLE: u8 = CodeBlockStyle::PREDICTABLE_TERMINATION;
        const TERMINATE: u8 = CodeBlockStyle::TERMINATE_EACH_PASS;
        let mut empty_segments = 0;
        for (width, height) in [(1_usize, 1_usize), (2, 2), (4, 1)] {
            let dimensions = CodeBlockDimensions::new(width as u16, height as u16).unwrap();
            for magnitude in 1_i32..=7 {
                for sign in [1, -1] {
                    let mut coefficients = vec![0_i32; width * height];
                    coefficients[0] = sign * magnitude;
                    for style_bits in [PREDICTABLE, PREDICTABLE | TERMINATE] {
                        let context =
                            alloc::format!("{width}x{height} {} {style_bits:#x}", sign * magnitude);
                        let encode_spec = CodeBlockEncodeSpec {
                            dimensions,
                            subband: Subband::HighLow,
                            available_bitplanes: 9,
                            code_block_style: style_bits,
                        };
                        let mut bytes = Vec::new();
                        let mut lengths = Vec::new();
                        let encoded = encode_baseline_code_block_segments_with_scratch(
                            &coefficients,
                            encode_spec,
                            &mut bytes,
                            &mut lengths,
                            &mut CodeBlockEncodeScratch::new(),
                        )
                        .unwrap();
                        if !lengths.contains(&0) {
                            continue;
                        }
                        empty_segments += lengths.iter().filter(|length| **length == 0).count();
                        let style = CodeBlockStyle::from_bits(style_bits);
                        let segments = segment_descriptors(style, &lengths, encoded.pass_count);
                        let spec = CodeBlockDecodeSpec {
                            dimensions,
                            available_bitplanes: 9,
                            missing_most_significant_bitplanes: encoded.missing_bitplanes,
                            coding_passes: encoded.pass_count,
                            style,
                            subband: Subband::HighLow,
                        };
                        let mut scratch = CodeBlockDecodeScratch::new();
                        let mut filled = vec![0_i32; coefficients.len()];
                        let outcome = decode_code_block_segments_with_end_of_data_fill_outcome(
                            &bytes,
                            &segments,
                            spec,
                            &mut filled,
                            &mut scratch,
                            false,
                        )
                        .unwrap();
                        assert_eq!(
                            outcome.decoded.passes_decoded, encoded.pass_count,
                            "{context}"
                        );
                        assert_eq!(filled, coefficients, "{context}");
                        let mut established = vec![0_i32; coefficients.len()];
                        let established = decode_baseline_code_block_segments_with_scratch(
                            &bytes,
                            &segments,
                            spec,
                            &mut established,
                            &mut scratch,
                        )
                        .map(|_| established);
                        if bytes.is_empty() {
                            assert!(
                                matches!(established, Err(Tier1Error::MalformedBitstream { .. })),
                                "{context}: {established:?}"
                            );
                        } else {
                            assert_eq!(established.unwrap(), coefficients, "{context}");
                        }
                    }
                }
            }
        }
        assert!(empty_segments > 0);
    }

    #[test]
    fn annex_d_zero_coding_context_boundaries() {
        let none = Neighborhood::default();
        assert_eq!(zero_coding_context(Subband::LowLow, none), 0);
        assert_eq!(zero_coding_context(Subband::HighHigh, none), 0);

        let horizontal_pair = Neighborhood {
            left: true,
            right: true,
            ..Neighborhood::default()
        };
        assert_eq!(zero_coding_context(Subband::LowHigh, horizontal_pair), 8);
        assert_eq!(zero_coding_context(Subband::HighLow, horizontal_pair), 4);
        assert_eq!(zero_coding_context(Subband::HighHigh, horizontal_pair), 2);

        let diagonal_pair = Neighborhood {
            top_left: true,
            bottom_right: true,
            ..Neighborhood::default()
        };
        assert_eq!(zero_coding_context(Subband::LowLow, diagonal_pair), 2);
        assert_eq!(zero_coding_context(Subband::HighHigh, diagonal_pair), 6);

        for mask in 0_u8..=u8::MAX {
            let neighbors = Neighborhood::from_mask(mask);
            for subband in [
                Subband::LowLow,
                Subband::LowHigh,
                Subband::HighLow,
                Subband::HighHigh,
            ] {
                assert!(zero_coding_context(subband, neighbors) <= 8);
            }
        }
    }

    #[test]
    fn generated_zero_contexts_match_every_neighbourhood_and_count_index() {
        let mut indices = [false; 45];
        for horizontal in 0..=2 {
            for vertical in 0..=2 {
                for diagonal in 0..=4 {
                    let index = zero_context_count_index(horizontal, vertical, diagonal);
                    assert!(!indices[index], "count-index collision");
                    indices[index] = true;
                }
            }
        }
        assert!(indices.into_iter().all(|seen| seen));

        for mask in 0_u8..=u8::MAX {
            let neighbours = Neighborhood::from_mask(mask);
            // Check the existing direction-to-mask mapping independently of
            // the count methods used by the lookup and its generator.
            let horizontal = (mask & 0b0001_0100).count_ones() as u8;
            let vertical = (mask & 0b0100_0001).count_ones() as u8;
            let diagonal = (mask & 0b1010_1010).count_ones() as u8;
            assert_eq!(neighbours.horizontal_count(), horizontal);
            assert_eq!(neighbours.vertical_count(), vertical);
            assert_eq!(neighbours.diagonal_count(), diagonal);
            for subband in [
                Subband::LowLow,
                Subband::LowHigh,
                Subband::HighLow,
                Subband::HighHigh,
            ] {
                assert_eq!(
                    zero_coding_context(subband, neighbours),
                    zero_coding_context_formula(subband, neighbours),
                    "{subband:?} neighbourhood {mask:#04x}",
                );
            }
        }
    }

    #[test]
    fn annex_d_sign_contexts_cover_all_contributions() {
        let expected = [
            ((1, 1), (13, 0)),
            ((1, 0), (12, 0)),
            ((1, -1), (11, 0)),
            ((0, 1), (10, 0)),
            ((0, 0), (9, 0)),
            ((0, -1), (10, 1)),
            ((-1, 1), (11, 1)),
            ((-1, 0), (12, 1)),
            ((-1, -1), (13, 1)),
        ];
        for ((horizontal, vertical), context) in expected {
            assert_eq!(sign_context(horizontal, vertical), context);
        }
    }

    #[test]
    fn all_classic_styles_round_trip_through_each_decoder_backend() {
        let width = 17;
        let height = 11;
        let dimensions = CodeBlockDimensions::new(width, height).unwrap();
        let coefficients = qualification_coefficients(width as usize, height as usize);
        let styles = [
            CodeBlockStyle::NONE.bits(),
            CodeBlockStyle::RESET_CONTEXTS,
            CodeBlockStyle::TERMINATE_EACH_PASS,
            CodeBlockStyle::VERTICALLY_CAUSAL,
            CodeBlockStyle::PREDICTABLE_TERMINATION,
            CodeBlockStyle::SEGMENTATION_SYMBOLS,
            CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS,
            CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS | CodeBlockStyle::PREDICTABLE_TERMINATION,
            CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS
                | CodeBlockStyle::RESET_CONTEXTS
                | CodeBlockStyle::VERTICALLY_CAUSAL
                | CodeBlockStyle::SEGMENTATION_SYMBOLS,
            CodeBlockStyle::TERMINATE_EACH_PASS
                | CodeBlockStyle::RESET_CONTEXTS
                | CodeBlockStyle::VERTICALLY_CAUSAL
                | CodeBlockStyle::PREDICTABLE_TERMINATION
                | CodeBlockStyle::SEGMENTATION_SYMBOLS,
        ];

        for subband in [
            Subband::LowLow,
            Subband::LowHigh,
            Subband::HighLow,
            Subband::HighHigh,
        ] {
            for style_bits in styles {
                let encode_spec = CodeBlockEncodeSpec {
                    dimensions,
                    subband,
                    available_bitplanes: 9,
                    code_block_style: style_bits,
                };
                let mut encoded_bytes = Vec::new();
                let mut segment_lengths = Vec::new();
                let mut encode_scratch = CodeBlockEncodeScratch::new();
                let encoded = encode_baseline_code_block_segments_with_scratch(
                    &coefficients,
                    encode_spec,
                    &mut encoded_bytes,
                    &mut segment_lengths,
                    &mut encode_scratch,
                )
                .unwrap();
                assert!(encoded.included);
                assert_eq!(encoded.byte_len, encoded_bytes.len());
                assert_eq!(segment_lengths.iter().sum::<usize>(), encoded.byte_len);

                let style = CodeBlockStyle::from_bits(style_bits);
                let segments = segment_descriptors(style, &segment_lengths, encoded.pass_count);
                assert_eq!(
                    segments
                        .iter()
                        .map(|segment| segment.coding_passes)
                        .sum::<u16>(),
                    encoded.pass_count
                );
                let decode_spec = CodeBlockDecodeSpec {
                    dimensions,
                    available_bitplanes: encode_spec.available_bitplanes,
                    missing_most_significant_bitplanes: encoded.missing_bitplanes,
                    coding_passes: encoded.pass_count,
                    style,
                    subband,
                };

                let mut checked = vec![0; coefficients.len()];
                let mut checked_scratch = CodeBlockDecodeScratch::new();
                decode_baseline_code_block_segments_with_scratch(
                    &encoded_bytes,
                    &segments,
                    decode_spec,
                    &mut checked,
                    &mut checked_scratch,
                )
                .unwrap();
                assert_eq!(
                    checked, coefficients,
                    "checked {subband:?} style {style_bits:#04x}"
                );

                let mut packed = vec![0; coefficients.len()];
                let mut packed_scratch = CodeBlockDecodeScratch::new();
                decode_baseline_code_block_segments_with_packed_scratch(
                    &encoded_bytes,
                    &segments,
                    decode_spec,
                    &mut packed,
                    &mut packed_scratch,
                )
                .unwrap();
                assert_eq!(
                    packed, coefficients,
                    "packed {subband:?} style {style_bits:#04x}"
                );

                let mut sparse = vec![0; coefficients.len()];
                let mut sparse_scratch = CodeBlockDecodeScratch::new();
                decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                    &encoded_bytes,
                    &segments,
                    decode_spec,
                    &mut sparse,
                    &mut sparse_scratch,
                )
                .unwrap();
                assert_eq!(
                    sparse, coefficients,
                    "sparse {subband:?} style {style_bits:#04x}"
                );
            }
        }
    }

    #[test]
    fn decoder_scratch_recovers_after_entropy_errors_without_capacity_growth() {
        for backend in 0..4 {
            for bypass in [0, CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS] {
                let style =
                    CodeBlockStyle::from_bits(bypass | CodeBlockStyle::SEGMENTATION_SYMBOLS);
                let mut scratch = CodeBlockDecodeScratch::new();
                let mut retained = None;
                for (width, height) in [(64, 64), (17, 11), (64, 64), (1, 1)] {
                    let dimensions = CodeBlockDimensions::new(width, height).unwrap();
                    let source = qualification_coefficients(width as usize, height as usize);
                    let mut bytes = Vec::new();
                    let mut lengths = Vec::new();
                    let encoded = encode_baseline_code_block_segments_with_scratch(
                        &source,
                        CodeBlockEncodeSpec {
                            dimensions,
                            subband: Subband::HighLow,
                            available_bitplanes: 9,
                            code_block_style: style.bits(),
                        },
                        &mut bytes,
                        &mut lengths,
                        &mut CodeBlockEncodeScratch::new(),
                    )
                    .unwrap();
                    let segments = segment_descriptors(style, &lengths, encoded.pass_count);
                    let spec = CodeBlockDecodeSpec {
                        dimensions,
                        available_bitplanes: 9,
                        missing_most_significant_bitplanes: encoded.missing_bitplanes,
                        coding_passes: encoded.pass_count,
                        style,
                        subband: Subband::HighLow,
                    };
                    let mut output = vec![0; source.len()];
                    let mut decode = |input: &[u8]| match backend {
                        0 => decode_baseline_code_block_segments_with_scratch(
                            input,
                            &segments,
                            spec,
                            &mut output,
                            &mut scratch,
                        )
                        .map(|_| ()),
                        1 => decode_baseline_code_block_segments_with_packed_scratch(
                            input,
                            &segments,
                            spec,
                            &mut output,
                            &mut scratch,
                        )
                        .map(|_| ()),
                        2 => decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                            input,
                            &segments,
                            spec,
                            &mut output,
                            &mut scratch,
                        )
                        .map(|_| ()),
                        _ => decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                            input,
                            &segments,
                            spec,
                            &mut output,
                            &mut scratch,
                        )
                        .map(|_| ()),
                    };
                    // Valid descriptors and stuffing admit the replacement bytes;
                    // failure must occur inside entropy decoding after scratch setup.
                    let corrupt = vec![0; bytes.len()];
                    assert!(matches!(
                        decode(&corrupt),
                        Err(Tier1Error::MalformedBitstream {
                            reason: "cleanup segmentation symbol is not 0xa",
                        })
                    ));
                    decode(&bytes).unwrap();
                    assert_eq!(output, source, "backend {backend}, style {:?}", style);
                    let capacity = scratch.retained_heap_bytes();
                    let ceiling = *retained.get_or_insert(capacity);
                    assert!(capacity > 0 && capacity <= ceiling);
                }
            }
        }
    }

    fn decode_with_backend(
        backend: usize,
        input: &[u8],
        segments: &[CodeBlockSegment],
        spec: CodeBlockDecodeSpec,
    ) -> Result<Vec<i32>> {
        let mut output = vec![0; spec.dimensions.coefficient_count()];
        let mut scratch = CodeBlockDecodeScratch::new();
        match backend {
            0 => decode_baseline_code_block_segments_with_scratch(
                input,
                segments,
                spec,
                &mut output,
                &mut scratch,
            )
            .map(|_| ()),
            1 => decode_baseline_code_block_segments_with_packed_scratch(
                input,
                segments,
                spec,
                &mut output,
                &mut scratch,
            )
            .map(|_| ()),
            2 => decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                input,
                segments,
                spec,
                &mut output,
                &mut scratch,
            )
            .map(|_| ()),
            _ => decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                input,
                segments,
                spec,
                &mut output,
                &mut scratch,
            )
            .map(|_| ()),
        }
        .map(|()| output)
    }

    #[test]
    fn predictable_termination_scope_follows_style_terminations() {
        let predictable = CodeBlockStyle::PREDICTABLE_TERMINATION;
        let bypass = CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS;
        let each_pass = CodeBlockStyle::TERMINATE_EACH_PASS;
        let style = CodeBlockStyle::from_bits;
        // Nine bit-planes give 25 passes to the least significant cleanup pass.
        let maximum = maximum_coding_passes(9);
        assert_eq!(maximum, 25);
        let requires = |bits, next_coding_pass, final_segment| {
            mq_segment_requires_predictable_termination(
                style(bits),
                next_coding_pass,
                final_segment,
                maximum,
            )
        };
        // Without the flag nothing is checked, even a complete code-block.
        assert!(!requires(each_pass, 1, true));
        assert!(!requires(0, maximum, true));
        // A segment followed by another always ends at a style termination.
        assert!(requires(predictable, 2, false));
        // A final segment is checked where the style terminates its last pass.
        assert!(!requires(predictable, 2, true));
        assert!(requires(predictable | each_pass, 2, true));
        assert!(!requires(predictable | bypass, 9, true));
        assert!(requires(predictable | bypass, 10, true));
        // Every style terminates the code-block's final cleanup pass (Table
        // D.8), so a final segment that completes the code-block is checked
        // under predictable termination alone, but one pass short is not.
        assert!(requires(predictable, maximum, true));
        assert!(!requires(predictable, maximum - 1, true));
    }

    #[test]
    fn predictable_termination_admits_an_unterminated_final_pass() {
        // Part 1 D.4.3: an encoder may include passes up to an unterminated
        // truncation point with any sufficient length, so the final pass of
        // a layer-truncated code-block carries no termination to validate.
        let (width, height) = (32, 32);
        let dimensions = CodeBlockDimensions::new(width, height).unwrap();
        let source = qualification_coefficients(width as usize, height as usize);
        for base in [0, CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS] {
            let style = CodeBlockStyle::from_bits(base | CodeBlockStyle::PREDICTABLE_TERMINATION);
            let mut bytes = Vec::new();
            let mut lengths = Vec::new();
            let encoded = encode_baseline_code_block_segments_with_scratch(
                &source,
                CodeBlockEncodeSpec {
                    dimensions,
                    subband: Subband::HighHigh,
                    available_bitplanes: 9,
                    code_block_style: style.bits(),
                },
                &mut bytes,
                &mut lengths,
                &mut CodeBlockEncodeScratch::new(),
            )
            .unwrap();
            // The first segment's bytes run to the encoder's first termination
            // (pass index 9 with bypass, the last pass without), far beyond the
            // two passes declared below.
            assert!(encoded.pass_count > 10 && lengths[0] > 64);
            for passes in [1_u16, 2, 4] {
                let truncated = [CodeBlockSegment {
                    byte_len: lengths[0],
                    coding_passes: passes,
                }];
                let spec = CodeBlockDecodeSpec {
                    dimensions,
                    available_bitplanes: 9,
                    missing_most_significant_bitplanes: encoded.missing_bitplanes,
                    coding_passes: passes,
                    style,
                    subband: Subband::HighHigh,
                };
                let unchecked = CodeBlockDecodeSpec {
                    style: CodeBlockStyle::from_bits(base),
                    ..spec
                };
                for backend in 0..4 {
                    let expected =
                        decode_with_backend(backend, &bytes[..lengths[0]], &truncated, unchecked)
                            .unwrap();
                    let decoded =
                        decode_with_backend(backend, &bytes[..lengths[0]], &truncated, spec)
                            .unwrap_or_else(|error| {
                                panic!(
                                    "backend {backend}, style {style:?}, passes {passes}: {error:?}"
                                )
                            });
                    assert_eq!(decoded, expected, "backend {backend}, style {style:?}");
                }
            }
        }
    }

    #[test]
    fn predictable_termination_refuses_trailing_bytes_at_style_terminations() {
        const UNREAD: Tier1Error = Tier1Error::MalformedBitstream {
            reason: "predictable MQ termination left more than two unread code-block bytes",
        };
        let (width, height) = (32, 32);
        let dimensions = CodeBlockDimensions::new(width, height).unwrap();
        let source = qualification_coefficients(width as usize, height as usize);
        // (style, whether the first segment rather than the last receives
        // trailing bytes); every final segment here ends at a termination,
        // because its style terminates its last pass or it completes the
        // code-block.
        let bypass =
            CodeBlockStyle::SELECTIVE_ARITHMETIC_BYPASS | CodeBlockStyle::PREDICTABLE_TERMINATION;
        let each_pass =
            CodeBlockStyle::TERMINATE_EACH_PASS | CodeBlockStyle::PREDICTABLE_TERMINATION;
        // Predictable termination alone has one segment, which a complete
        // encode ends at the code-block's final cleanup pass (Table D.8).
        let complete = CodeBlockStyle::PREDICTABLE_TERMINATION;
        for (style_bits, damaged_first) in [
            (bypass, true),
            (bypass, false),
            (each_pass, false),
            (complete, false),
        ] {
            let style = CodeBlockStyle::from_bits(style_bits);
            let mut bytes = Vec::new();
            let mut lengths = Vec::new();
            let encoded = encode_baseline_code_block_segments_with_scratch(
                &source,
                CodeBlockEncodeSpec {
                    dimensions,
                    subband: Subband::HighHigh,
                    available_bitplanes: 9,
                    code_block_style: style.bits(),
                },
                &mut bytes,
                &mut lengths,
                &mut CodeBlockEncodeScratch::new(),
            )
            .unwrap();
            let spec = CodeBlockDecodeSpec {
                dimensions,
                available_bitplanes: 9,
                missing_most_significant_bitplanes: encoded.missing_bitplanes,
                coding_passes: encoded.pass_count,
                style,
                subband: Subband::HighHigh,
            };
            let segments = segment_descriptors(style, &lengths, encoded.pass_count);
            let damaged_index = if damaged_first { 0 } else { segments.len() - 1 };
            assert_eq!(segments.len() > 1, style_bits != complete);
            assert_eq!(
                encoded.pass_count,
                maximum_coding_passes(9 - encoded.missing_bitplanes)
            );
            // Every full encode ends with a cleanup pass, so the final
            // segment is arithmetic-coded in each case.
            assert!((encoded.pass_count - 1).is_multiple_of(3));
            let insert_at = lengths[..=damaged_index].iter().sum::<usize>();
            let mut damaged = bytes.clone();
            damaged.splice(insert_at..insert_at, [0x5a; 8]);
            let mut damaged_segments = segments.clone();
            damaged_segments[damaged_index].byte_len += 8;
            for backend in 0..4 {
                assert_eq!(
                    decode_with_backend(backend, &bytes, &segments, spec).unwrap(),
                    source,
                    "backend {backend}, style {style:?}"
                );
                assert_eq!(
                    decode_with_backend(backend, &damaged, &damaged_segments, spec),
                    Err(UNREAD),
                    "backend {backend}, style {style:?}, segment {damaged_index}"
                );
            }
        }
    }

    #[test]
    fn continuous_mq_pass_prefixes_reproduce_declared_passes() {
        let mut checked_prefixes = 0;
        let mut stuffed_codewords = 0;
        let mut packed_scratch = CodeBlockDecodeScratch::new();
        for (width, height) in [(3, 5), (8, 8), (16, 8), (17, 11), (32, 19)] {
            for subband in [
                Subband::LowLow,
                Subband::LowHigh,
                Subband::HighLow,
                Subband::HighHigh,
            ] {
                let dimensions = CodeBlockDimensions::new(width, height).unwrap();
                let coefficients = (0..dimensions.coefficient_count())
                    .map(|index| ((index * 73 + index / 7 + 19) % 2047) as i32 - 1023)
                    .collect::<Vec<_>>();
                let mut bytes = Vec::new();
                let encoded = encode_baseline_code_block(
                    &coefficients,
                    CodeBlockEncodeSpec {
                        dimensions,
                        subband,
                        available_bitplanes: 10,
                        code_block_style: 0,
                    },
                    &mut bytes,
                )
                .unwrap();
                stuffed_codewords += usize::from(bytes.contains(&0xff));
                let spec = CodeBlockDecodeSpec {
                    dimensions,
                    subband,
                    available_bitplanes: 10,
                    missing_most_significant_bitplanes: encoded.missing_bitplanes,
                    coding_passes: encoded.pass_count,
                    style: CodeBlockStyle::NONE,
                };
                let lengths = baseline_pass_prefix_lengths_test_fixture(&bytes, spec).unwrap();
                assert_eq!(lengths.len(), usize::from(encoded.pass_count));
                assert!(lengths.windows(2).all(|pair| pair[0] <= pair[1]));
                let mut packed = alloc::vec![i32::MIN; coefficients.len()];
                for (index, length) in lengths.into_iter().enumerate() {
                    if length >= bytes.len() {
                        continue;
                    }
                    assert!(length > 0);
                    assert_ne!(bytes[length - 1], 0xff);
                    let prefix_spec = CodeBlockDecodeSpec {
                        coding_passes: (index + 1) as u16,
                        ..spec
                    };
                    let mut full = alloc::vec![0; coefficients.len()];
                    let mut prefix = full.clone();
                    decode_baseline_code_block(&bytes, prefix_spec, &mut full).unwrap();
                    decode_baseline_code_block(&bytes[..length], prefix_spec, &mut prefix).unwrap();
                    assert_eq!(prefix, full);
                    decode_baseline_code_block_with_packed_scratch(
                        &bytes[..length],
                        prefix_spec,
                        &mut packed,
                        &mut packed_scratch,
                    )
                    .unwrap();
                    assert_eq!(packed, full);
                    checked_prefixes += 1;
                }
                let mut full = alloc::vec![0; coefficients.len()];
                decode_baseline_code_block(&bytes, spec, &mut full).unwrap();
                assert_eq!(full, coefficients);
                assert!(
                    baseline_pass_prefix_lengths_test_fixture(
                        &bytes,
                        CodeBlockDecodeSpec {
                            style: CodeBlockStyle::from_bits(CodeBlockStyle::TERMINATE_EACH_PASS),
                            ..spec
                        }
                    )
                    .is_err()
                );
            }
        }
        assert!(checked_prefixes > 100);
        assert!(stuffed_codewords > 0);
    }

    #[cfg(feature = "test-fixtures")]
    fn independently_encode_termall_prefix(
        coefficients: &[i32],
        dimensions: CodeBlockDimensions,
        subband: Subband,
        available_bitplanes: u8,
        coding_passes: u16,
    ) -> (Vec<u8>, Vec<usize>) {
        let width = usize::from(dimensions.width());
        let height = usize::from(dimensions.height());
        let max_magnitude = coefficients
            .iter()
            .map(|coefficient| coefficient.unsigned_abs())
            .max()
            .unwrap();
        let coded_bitplanes = u8::try_from(32 - max_magnitude.leading_zeros()).unwrap();
        assert!(coded_bitplanes <= available_bitplanes);
        let mut scratch = CodeBlockEncodeScratch::new();
        let mut ctx = scratch
            .prepare(width, height, subband, coefficients)
            .unwrap();
        let mut bytes = Vec::new();
        let mut segment_lengths = Vec::new();
        {
            let mut encoder = ArithmeticEncoder::new(&mut bytes);
            encode_coding_passes::<false, false>(
                &mut ctx,
                &mut encoder,
                CodeBlockStyle::from_bits(CodeBlockStyle::TERMINATE_EACH_PASS),
                coded_bitplanes,
                coding_passes,
                &mut PassLengths::Segments(&mut segment_lengths),
            )
            .unwrap();
        }
        (bytes, segment_lengths)
    }

    #[cfg(feature = "test-fixtures")]
    #[test]
    fn termall_pass_prefixes_are_independently_decode_complete() {
        let shapes = [(3_u16, 5_u16), (8, 8), (17, 11), (32, 19)];
        let subbands = [
            Subband::LowLow,
            Subband::LowHigh,
            Subband::HighLow,
            Subband::HighHigh,
        ];
        let mut proved_prefixes = 0_usize;
        for seed in 0..64_u32 {
            let (width, height) = shapes[seed as usize % shapes.len()];
            let subband = subbands[(seed as usize / shapes.len()) % subbands.len()];
            let dimensions = CodeBlockDimensions::new(width, height).unwrap();
            let coefficient_count = dimensions.coefficient_count();
            let mut coefficients = (0..coefficient_count)
                .map(|index| {
                    let mixed = (index as u32)
                        .wrapping_mul(1_103_515_245)
                        .wrapping_add(seed.wrapping_mul(12_345))
                        .rotate_left((seed & 15) + 1);
                    let magnitude = (mixed & 0x3ff) as i32;
                    if mixed & 0x400 == 0 {
                        magnitude
                    } else {
                        -magnitude
                    }
                })
                .collect::<Vec<_>>();
            coefficients[0] = 1023;
            let encode_spec = CodeBlockEncodeSpec {
                dimensions,
                subband,
                available_bitplanes: 10,
                code_block_style: CodeBlockStyle::TERMINATE_EACH_PASS,
            };
            let mut complete_codeword = Vec::new();
            let mut complete_segment_lengths = Vec::new();
            let encoded = encode_baseline_code_block_segments_with_strided_scratch(
                &coefficients,
                usize::from(width),
                encode_spec,
                &mut complete_codeword,
                &mut complete_segment_lengths,
                &mut CodeBlockEncodeScratch::new(),
            )
            .unwrap();
            assert_eq!(
                complete_segment_lengths.len(),
                usize::from(encoded.pass_count)
            );

            for retained_passes in 1..encoded.pass_count {
                let retained = usize::from(retained_passes);
                let prefix_len = complete_segment_lengths[..retained].iter().sum::<usize>();
                let complete_prefix = &complete_codeword[..prefix_len];
                let (independent_prefix, independent_lengths) = independently_encode_termall_prefix(
                    &coefficients,
                    dimensions,
                    subband,
                    encode_spec.available_bitplanes,
                    retained_passes,
                );
                assert_eq!(complete_prefix, independent_prefix);
                assert_eq!(
                    &complete_segment_lengths[..retained],
                    independent_lengths.as_slice()
                );

                let coding_segments = complete_segment_lengths[..retained]
                    .iter()
                    .map(|byte_len| CodeBlockSegment {
                        byte_len: *byte_len,
                        coding_passes: 1,
                    })
                    .collect::<Vec<_>>();
                let decode_spec = CodeBlockDecodeSpec {
                    dimensions,
                    available_bitplanes: encode_spec.available_bitplanes,
                    missing_most_significant_bitplanes: encoded.missing_bitplanes,
                    coding_passes: retained_passes,
                    style: CodeBlockStyle::from_bits(encode_spec.code_block_style),
                    subband,
                };
                let mut from_complete = vec![0; coefficient_count];
                decode_baseline_code_block_segments(
                    complete_prefix,
                    &coding_segments,
                    decode_spec,
                    &mut from_complete,
                )
                .unwrap();
                let mut from_independent = vec![0; coefficient_count];
                decode_baseline_code_block_segments(
                    &independent_prefix,
                    &coding_segments,
                    decode_spec,
                    &mut from_independent,
                )
                .unwrap();
                assert_eq!(from_complete, from_independent);
                proved_prefixes += 1;
            }
        }
        assert_eq!(proved_prefixes, 64 * 27);
    }

    #[test]
    fn default_mq_stuffing_is_rejected_by_every_decode_dispatch_family() {
        fn assert_marker_error<T>(result: Result<T>) {
            assert!(matches!(
                result,
                Err(Tier1Error::MalformedBitstream {
                    reason: "marker prefix found inside MQ-coded code-block segment"
                })
            ));
        }

        let segment = [0xff, 0x90];
        let dimensions = CodeBlockDimensions::new(1, 1).unwrap();
        let spec = CodeBlockDecodeSpec {
            dimensions,
            available_bitplanes: 1,
            missing_most_significant_bitplanes: 0,
            coding_passes: 1,
            style: CodeBlockStyle::NONE,
            subband: Subband::LowLow,
        };
        let coding_segments = [CodeBlockSegment {
            byte_len: segment.len(),
            coding_passes: 1,
        }];

        let mut coefficients = [0];
        assert_marker_error(decode_baseline_code_block_segments_with_scratch(
            &segment,
            &coding_segments,
            spec,
            &mut coefficients,
            &mut CodeBlockDecodeScratch::new(),
        ));
        assert_marker_error(decode_irreversible_code_block_segments_with_scratch(
            &segment,
            &coding_segments,
            spec,
            &mut coefficients,
            &mut CodeBlockDecodeScratch::new(),
        ));
        assert_marker_error(
            decode_baseline_code_block_segments_with_packed_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut coefficients,
                &mut CodeBlockDecodeScratch::new(),
            ),
        );
        assert_marker_error(
            decode_irreversible_code_block_segments_with_packed_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut coefficients,
                &mut CodeBlockDecodeScratch::new(),
            ),
        );
        assert_marker_error(
            decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut coefficients,
                &mut CodeBlockDecodeScratch::new(),
            ),
        );
        assert_marker_error(
            decode_irreversible_code_block_segments_with_sparse_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut coefficients,
                &mut CodeBlockDecodeScratch::new(),
            ),
        );
        assert_marker_error(
            decode_baseline_code_block_segments_with_adaptive_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut coefficients,
                &mut CodeBlockDecodeScratch::new(),
            ),
        );
        assert_marker_error(
            decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut coefficients,
                &mut CodeBlockDecodeScratch::new(),
            ),
        );
    }

    #[test]
    fn zero_code_block_emits_no_segment_and_decodes_without_input() {
        let dimensions = CodeBlockDimensions::new(5, 3).unwrap();
        let encode_spec = CodeBlockEncodeSpec {
            dimensions,
            subband: Subband::LowLow,
            available_bitplanes: 8,
            code_block_style: CodeBlockStyle::NONE.bits(),
        };
        let mut output = Vec::new();
        let encoded = encode_baseline_code_block(&[0; 15], encode_spec, &mut output).unwrap();
        assert_eq!(encoded.pass_count, 0);
        assert!(!encoded.included);
        assert!(output.is_empty());

        let decode_spec = CodeBlockDecodeSpec {
            dimensions,
            available_bitplanes: 8,
            missing_most_significant_bitplanes: 8,
            coding_passes: 0,
            style: CodeBlockStyle::NONE,
            subband: Subband::LowLow,
        };
        let mut coefficients = [1; 15];
        decode_baseline_code_block_segments(&[], &[], decode_spec, &mut coefficients).unwrap();
        assert_eq!(coefficients, [0; 15]);
    }

    #[test]
    fn guard_bit_magnitude_planes_bound_missing_planes_and_coding_passes() {
        let dimensions = CodeBlockDimensions::new(1, 1).unwrap();
        let spec = |available_bitplanes, missing_bitplanes, coding_passes| CodeBlockDecodeSpec {
            dimensions,
            available_bitplanes,
            missing_most_significant_bitplanes: missing_bitplanes,
            coding_passes,
            style: CodeBlockStyle::NONE,
            subband: Subband::LowLow,
        };

        assert_eq!(maximum_coding_passes(37), 109);
        assert!(matches!(
            validate_bitplane_pass_count(spec(37, 0, 110)),
            Err(Tier1Error::UnsupportedCodingPass { .. })
        ));
        assert!(matches!(
            validate_bitplane_pass_count(spec(37, 0, 109)),
            Err(Tier1Error::UnsupportedCodingPass { .. })
        ));
        assert_eq!(validate_bitplane_pass_count(spec(9, 8, 1)).unwrap(), 1);
        assert!(matches!(
            validate_bitplane_pass_count(spec(9, 8, 2)),
            Err(Tier1Error::UnsupportedCodingPass { .. })
        ));
        assert_eq!(validate_bitplane_pass_count(spec(9, 9, 0)).unwrap(), 0);
        assert!(matches!(
            validate_bitplane_pass_count(spec(9, 10, 0)),
            Err(Tier1Error::MalformedBitstream { .. })
        ));
        let mut coefficients = [123];
        decode_baseline_code_block(&[], spec(0, 0, 0), &mut coefficients).unwrap();
        assert_eq!(coefficients, [0]);
        assert!(matches!(
            decode_baseline_code_block(&[1], spec(0, 0, 0), &mut coefficients),
            Err(Tier1Error::MalformedBitstream { .. })
        ));
        assert!(matches!(
            spec(0, 0, 1).validate(),
            Err(Tier1Error::MalformedBitstream { .. })
        ));
        assert!(matches!(
            spec(0, 1, 0).validate(),
            Err(Tier1Error::MalformedBitstream { .. })
        ));
    }

    #[test]
    fn every_classic_backend_rejects_unrepresentable_magnitude_width() {
        let spec = CodeBlockDecodeSpec {
            dimensions: CodeBlockDimensions::new(1, 1).unwrap(),
            available_bitplanes: MAX_RECONSTRUCTED_MAGNITUDE_BITPLANES + 1,
            missing_most_significant_bitplanes: 0,
            coding_passes: 1,
            style: CodeBlockStyle::NONE,
            subband: Subband::LowLow,
        };
        let segment = [0_u8];
        let coding_segments = [CodeBlockSegment {
            byte_len: segment.len(),
            coding_passes: spec.coding_passes,
        }];

        let assert_rejected = |result: Result<_>| {
            assert!(matches!(
                result,
                Err(Tier1Error::UnsupportedCodingPass { .. })
            ));
        };

        let mut checked = [0_i32];
        let mut checked_scratch = CodeBlockDecodeScratch::new();
        assert_rejected(
            decode_baseline_code_block_segments_with_scratch(
                &segment,
                &coding_segments,
                spec,
                &mut checked,
                &mut checked_scratch,
            )
            .map(|_| ()),
        );

        let mut dense = [0_i32];
        let mut dense_scratch = CodeBlockDecodeScratch::new();
        assert_rejected(
            decode_baseline_code_block_segments_with_packed_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut dense,
                &mut dense_scratch,
            )
            .map(|_| ()),
        );

        let mut sparse = [0_i32];
        let mut sparse_scratch = CodeBlockDecodeScratch::new();
        assert_rejected(
            decode_baseline_code_block_segments_with_sparse_scratch_outcome(
                &segment,
                &coding_segments,
                spec,
                &mut sparse,
                &mut sparse_scratch,
            )
            .map(|_| ()),
        );
    }
}

/// Boundary marker retained for callers that only need to name the crate layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tier1Boundary;
