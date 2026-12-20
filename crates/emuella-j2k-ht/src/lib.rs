#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(test, allow(dead_code))]
#![allow(
    clippy::bool_assert_comparison,
    clippy::drop_non_drop,
    clippy::large_enum_variant,
    clippy::needless_lifetimes,
    clippy::needless_range_loop,
    clippy::question_mark,
    clippy::too_many_arguments
)]
//! HTJ2K block coding boundary.
//!
//! This crate owns HT block decoding for the milestone Part 15 subset and
//! explicit unsupported-case reporting for unimplemented HT modes. HTJ2K encode
//! APIs are out of scope for the first milestone.

extern crate alloc;

use core::{fmt, ops::Range};

mod block_encoder;
mod code_block;
#[cfg(feature = "std")]
#[path = "openjph_fast_cleanup.rs"]
mod fast_cleanup;
mod ht_vlc_tables;
#[cfg(feature = "std")]
mod openjph_decoder;

#[cfg(feature = "std")]
use openjph_decoder::cleanup_bitplane_from_missing_msbs;

pub use block_encoder::{HtCleanupEncodeError, HtCleanupEncodedBlock, encode_ht_cleanup_block};
pub use code_block::{
    HT_SET_MAX_MAGNITUDE_BITPLANES, HtSetDecodeError, HtSetDecodeErrorKind, HtSetDecodeRequest,
    HtSetForm, HtSetScratch, decode_ht_set, decode_ht_set_as, validate_ht_refinement_segment,
};
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use code_block::{HtCleanupAudit, audit_ht_cleanup};

pub use ht_vlc_tables::{
    HtVlcStandardTableKind, ht_vlc_initial_lookup_table, ht_vlc_noninitial_lookup_table,
    ht_vlc_standard_lookup_table,
};

/// Marker-level HTJ2K support class reported by the HT boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtSupportClass {
    /// Input appears to be in the marker-level milestone subset and requires
    /// code-block decode to determine whether it is implemented.
    Candidate,
    /// Input is known to be outside the implemented subset.
    Unsupported,
    /// Input cannot be classified from available marker state.
    Unknown,
}

/// Narrow marker summary needed by the HT block-coder boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtMarkerState {
    pub has_cap_marker: bool,
    pub components: u16,
    pub sample_precision_bits: u8,
    pub all_components_same_sample_format: bool,
    pub all_components_unit_sampled: bool,
    /// Whether the caller observed exactly one tile. Tile-grid validation and
    /// stitching remain the codestream layer's responsibility.
    pub single_tile: bool,
    pub has_tile_part: bool,
    pub packet_progression_supported: bool,
    pub reversible_transform: bool,
    /// Whether COD permits SOP markers. The codestream layer remains
    /// responsible for validating each marker at a packet boundary.
    pub sop_markers: bool,
    /// Whether COD requires EPH markers. The codestream layer remains
    /// responsible for validating each marker at a packet-header boundary.
    pub eph_markers: bool,
    pub precincts_declared: bool,
    pub code_block_width: Option<u16>,
    pub code_block_height: Option<u16>,
}

/// HT classification detail that can be surfaced as a structured unsupported
/// reason by the codestream layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtClassification {
    pub class: HtSupportClass,
    pub reason: HtUnsupportedReason,
}

/// Marker-derived HT decode candidate state after subset classification and
/// block-geometry validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtDecodeCandidate {
    components: u16,
    sample_precision_bits: u8,
    block: HtBlockLayout,
}

impl HtDecodeCandidate {
    /// Number of image components admitted by the milestone HT decode subset.
    pub fn components(self) -> u16 {
        self.components
    }

    /// Validated HT block layout carried forward from marker state.
    pub fn block(self) -> HtBlockLayout {
        self.block
    }
}

/// Stable reason codes for HTJ2K modes that are outside the first milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtUnsupportedReason {
    /// No CAP marker was available, so the input cannot be classified as HTJ2K.
    MissingCapabilityMarker,
    /// The component count is outside the implemented grayscale/RGB subset.
    ComponentCount,
    /// Component sample precision or format agreement is outside the subset.
    SamplePrecision,
    /// Component subsampling is not implemented by the current HT path.
    ComponentSampling,
    /// The caller does not support the codestream's tile grid.
    MultipleTiles,
    /// A tile-part payload is required before decode can be enabled.
    MissingTilePart,
    /// The packet progression is outside the profile admitted by the caller.
    ProgressionOrder,
    /// Only reversible 5/3 is in the first candidate set.
    WaveletTransform,
    /// Legacy packet-marker gate retained for stable reason-code compatibility.
    /// Current candidates validate SOP/EPH in the codestream packet walker.
    PacketMarkers,
    /// Custom precinct partitioning is not in the first candidate set.
    Precincts,
    /// The COD marker did not provide valid HT code-block dimensions.
    CodeBlockDimensions,
    /// The markers match the candidate set, but its block decode path is not
    /// implemented.
    BlockDecodeNotImplemented,
}

impl HtUnsupportedReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::MissingCapabilityMarker => {
                "CAP marker is required before HTJ2K decode support can be classified"
            }
            Self::ComponentCount => {
                "only grayscale and RGB HTJ2K candidates are tracked for the first decode subset"
            }
            Self::SamplePrecision => {
                "HTJ2K decode requires matching signedness and precision from 8 through 16 bits for every component"
            }
            Self::ComponentSampling => {
                "subsampled HTJ2K component grids are not implemented by the current decode path"
            }
            Self::MultipleTiles => "the HTJ2K tile grid is outside the caller's decode profile",
            Self::MissingTilePart => {
                "at least one HTJ2K tile-part payload is required before decode support can be enabled"
            }
            Self::ProgressionOrder => "HTJ2K packet progression is outside the decode subset",
            Self::WaveletTransform => "irreversible HTJ2K decode is not implemented",
            Self::PacketMarkers => {
                "HTJ2K SOP/EPH markers require codestream packet-walker validation"
            }
            Self::Precincts => "HTJ2K precinct partitioning is not implemented",
            Self::CodeBlockDimensions => {
                "HTJ2K code-block dimensions must be available and fit the block-layout bound before decode support is enabled"
            }
            Self::BlockDecodeNotImplemented => {
                "HTJ2K markers match the initial candidate subset, but its HT block decode path is not implemented"
            }
        }
    }
}

fn classify_decode_subset_with_component_grid(
    state: HtMarkerState,
    caller_owns_component_grid: bool,
) -> HtClassification {
    let unsupported = |reason| HtClassification {
        class: HtSupportClass::Unsupported,
        reason,
    };

    if !state.has_cap_marker {
        return HtClassification {
            class: HtSupportClass::Unknown,
            reason: HtUnsupportedReason::MissingCapabilityMarker,
        };
    }
    if !matches!(state.components, 1 | 3) {
        return unsupported(HtUnsupportedReason::ComponentCount);
    }
    if !(8..=16).contains(&state.sample_precision_bits) || !state.all_components_same_sample_format
    {
        return unsupported(HtUnsupportedReason::SamplePrecision);
    }
    if !state.all_components_unit_sampled && !caller_owns_component_grid {
        return unsupported(HtUnsupportedReason::ComponentSampling);
    }
    if !state.has_tile_part {
        return unsupported(HtUnsupportedReason::MissingTilePart);
    }
    if !state.packet_progression_supported {
        return unsupported(HtUnsupportedReason::ProgressionOrder);
    }
    if !state.reversible_transform {
        return unsupported(HtUnsupportedReason::WaveletTransform);
    }
    // SOP and EPH are packet syntax rather than block-coder properties. The
    // codestream layer admits them only through its strict shared inline
    // packet walker, which checks signalling, placement and packet bounds.
    if state.precincts_declared {
        return unsupported(HtUnsupportedReason::Precincts);
    }
    let Some(width) = state.code_block_width else {
        return unsupported(HtUnsupportedReason::CodeBlockDimensions);
    };
    let Some(height) = state.code_block_height else {
        return unsupported(HtUnsupportedReason::CodeBlockDimensions);
    };
    if HtCodeBlockDimensions::new(width, height).is_err() {
        return unsupported(HtUnsupportedReason::CodeBlockDimensions);
    }

    HtClassification {
        class: HtSupportClass::Candidate,
        reason: HtUnsupportedReason::BlockDecodeNotImplemented,
    }
}

/// Plan the marker-level HTJ2K decode candidate after classification.
///
/// This is still not a general HT block decoder. It narrows accepted marker
/// state into the typed component count and block layout that future HT block
/// decode plumbing can consume, while returning the same structured
/// classification for unsupported states.
pub fn plan_decode_candidate(state: HtMarkerState) -> Result<HtDecodeCandidate, HtClassification> {
    plan_decode_candidate_with_component_grid(state, false)
}

/// Plan a block-local candidate after the caller has independently admitted
/// and taken ownership of non-unit native component-grid geometry.
///
/// The HT block coder neither interprets nor resamples image component grids;
/// all other marker-level candidate checks remain unchanged. Callers must not
/// use this entry point as a general sampling-permission bypass.
pub fn plan_decode_candidate_for_native_component_grid(
    state: HtMarkerState,
) -> Result<HtDecodeCandidate, HtClassification> {
    plan_decode_candidate_with_component_grid(state, true)
}

fn plan_decode_candidate_with_component_grid(
    state: HtMarkerState,
    caller_owns_component_grid: bool,
) -> Result<HtDecodeCandidate, HtClassification> {
    let classification =
        classify_decode_subset_with_component_grid(state, caller_owns_component_grid);
    if classification.class != HtSupportClass::Candidate {
        return Err(classification);
    }

    let Some(width) = state.code_block_width else {
        return Err(classification);
    };
    let Some(height) = state.code_block_height else {
        return Err(classification);
    };
    let dimensions = HtCodeBlockDimensions::new(width, height).map_err(|_| classification)?;

    Ok(HtDecodeCandidate {
        components: state.components,
        sample_precision_bits: state.sample_precision_bits,
        block: HtBlockLayout::new(dimensions),
    })
}

/// Parsed code-block decode request passed into the HT block boundary.
///
/// The fields here are deliberately packet-level, not codestream-level: marker
/// classification has already produced a validated HT candidate, and the
/// codestream layer has already isolated one code-block segment plus the packet
/// metadata needed to decode it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCodeBlockDecodeRequest<'a> {
    candidate: HtDecodeCandidate,
    active_dimensions: HtCodeBlockDimensions,
    missing_most_significant_bitplanes: u8,
    coding_passes: u16,
    cleanup_pass_segment_layout: Option<HtCleanupPassSegmentLayout>,
    cleanup_pass_byte_len: Option<usize>,
    code_block_segment: &'a [u8],
}

impl<'a> HtCodeBlockDecodeRequest<'a> {
    /// Bundle one parsed HT code-block segment handoff with the active decoded
    /// area for this block and a caller-validated cleanup-pass segment layout.
    pub fn new_with_active_dimensions_and_cleanup_pass_segment_layout(
        candidate: HtDecodeCandidate,
        active_dimensions: HtCodeBlockDimensions,
        missing_most_significant_bitplanes: u8,
        coding_passes: u16,
        cleanup_pass_segment_layout: HtCleanupPassSegmentLayout,
        code_block_segment: &'a [u8],
    ) -> Self {
        Self {
            candidate,
            active_dimensions,
            missing_most_significant_bitplanes,
            coding_passes,
            cleanup_pass_segment_layout: Some(cleanup_pass_segment_layout),
            cleanup_pass_byte_len: None,
            code_block_segment,
        }
    }

    /// Active block layout for this code-block.
    pub fn active_block_layout(self) -> HtBlockLayout {
        HtBlockLayout::new(self.active_dimensions)
    }

    /// Number of all-zero most-significant bitplanes declared by the packet.
    pub fn missing_most_significant_bitplanes(self) -> u8 {
        self.missing_most_significant_bitplanes
    }

    /// Number of coding passes declared by the packet.
    pub fn coding_passes(self) -> u16 {
        self.coding_passes
    }

    /// Packet-isolated cleanup pass bytes.
    pub fn cleanup_pass_segment(self) -> Result<&'a [u8], HtLayoutError> {
        let len = self
            .cleanup_pass_byte_len
            .unwrap_or(self.code_block_segment.len());
        self.code_block_segment
            .get(..len)
            .ok_or(HtLayoutError::InvalidRefinementPassSegment {
                reason: "cleanup pass length exceeds the code-block segment",
            })
    }

    /// Parse the cleanup-pass segment layout declared by this packet-isolated
    /// code-block segment.
    pub fn cleanup_pass_segment_layout(self) -> Result<HtCleanupPassSegmentLayout, HtLayoutError> {
        self.cleanup_pass_segment_layout.map_or_else(
            || HtCleanupPassSegmentLayout::from_cleanup_pass_bytes(self.cleanup_pass_segment()?),
            Ok,
        )
    }

    /// Split this packet-isolated code-block segment into HT cleanup-pass
    /// magnitude/sign and combined MEL/VLC byte views.
    pub fn cleanup_pass_segment_views(
        self,
    ) -> Result<HtCleanupPassSegmentViews<'a>, HtLayoutError> {
        self.cleanup_pass_segment_layout()?
            .split_segment(self.cleanup_pass_segment()?)
    }

    /// Build forward magnitude/sign, forward MEL, and reverse VLC cursors over
    /// this packet-isolated cleanup-pass segment.
    pub fn cleanup_pass_segment_bit_cursors(
        self,
    ) -> Result<HtCleanupPassSegmentBitCursors<'a>, HtLayoutError> {
        self.cleanup_pass_segment_views()?.bit_cursors()
    }
}

#[cfg(feature = "std")]
fn preflight_code_block_cleanup_direct_decode_request(
    request: HtCodeBlockDecodeRequest<'_>,
) -> Result<(HtBlockScratchLayout, usize), HtLayoutError> {
    if request.coding_passes() != 1 {
        return Err(HtLayoutError::UnsupportedCodingPassCount {
            coding_passes: request.coding_passes(),
        });
    }
    let scratch_layout = HtBlockScratchLayout::new(request.active_block_layout())?;
    let block = scratch_layout.block();
    let required = block.dimensions().coefficient_count();
    let _ = cleanup_bitplane_from_missing_msbs(request.missing_most_significant_bitplanes())?;
    let _ = request.cleanup_pass_segment_bit_cursors()?;

    Ok((scratch_layout, required))
}

/// Errors reported by HT block-layout planning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtLayoutError {
    /// HT code-block dimensions must be non-empty and fit the JPEG 2000
    /// code-block coefficient bound.
    InvalidCodeBlock { width: u16, height: u16 },
    /// A validated raw composed decode plan was built for different block
    /// geometry than the materialization boundary being used.
    BlockLayoutMismatch {
        expected_width: u16,
        expected_height: u16,
        actual_width: u16,
        actual_height: u16,
    },
    /// HT stream or scratch layout length arithmetic overflowed `usize`.
    SizeOverflow,
    /// `EMUELLA_J2K_HT_BACKEND` named an unknown HT cleanup backend.
    UnknownCleanupBackendOverride,
    /// The forced HT cleanup backend is unavailable on this CPU or build.
    UnavailableCleanupBackendOverride,
    /// A cleanup pass segment has an invalid `Scup` trailer declaration.
    InvalidCleanupPassSegment { lcup: usize, scup: usize },
    /// Packet pass lengths or refinement stream contents are malformed.
    InvalidRefinementPassSegment { reason: &'static str },
    /// A cleanup coefficient reconstruction request used an unsupported
    /// cleanup bitplane declaration.
    InvalidCleanupBitplane {
        missing_most_significant_bitplanes: u8,
    },
    /// A cleanup-only decode boundary received a request with extra HT coding
    /// passes that require refinement handling.
    UnsupportedCodingPassCount { coding_passes: u16 },
    /// A caller-provided scratch or stream buffer is too small for the layout.
    BufferTooSmall { required: usize, actual: usize },
    /// A caller-provided cleanup symbol slice does not match block geometry.
    SymbolCountMismatch { required: usize, actual: usize },
    /// A caller-provided refinement value slice does not match block geometry.
    RefinementValueCountMismatch { required: usize, actual: usize },
    /// A caller-provided magnitude/sign value slice does not match block
    /// geometry.
    MagnitudeSignValueCountMismatch { required: usize, actual: usize },
    /// A caller-provided VLC cleanup output slice does not match block
    /// geometry.
    VlcCleanupOutputCountMismatch { required: usize, actual: usize },
    /// A caller-provided VLC cleanup output is internally inconsistent.
    InvalidVlcCleanupOutput { reason: &'static str },
    /// A cleanup stream cursor consumed more bytes than its partition allows.
    StreamOverrun {
        stream: HtCleanupStreamKind,
        consumed: usize,
        available: usize,
    },
    /// A cleanup stream bit cursor consumed more bits than its partition allows.
    StreamBitOverrun {
        stream: HtCleanupStreamKind,
        consumed_bits: usize,
        available_bits: usize,
    },
    /// A required cleanup stream bit read could not be satisfied.
    StreamBitReadUnavailable {
        stream: HtCleanupStreamKind,
        requested_bits: usize,
        remaining_bits: usize,
    },
    /// A required byte read was attempted while a cleanup stream bit cursor
    /// was not aligned to a byte boundary.
    StreamUnalignedByteRead {
        stream: HtCleanupStreamKind,
        consumed_bits: usize,
    },
    /// A parser-output helper expected a cleanup stream bit cursor positioned
    /// at the start of its partition.
    StreamCursorNotAtStart {
        stream: HtCleanupStreamKind,
        consumed_bits: usize,
    },
    /// A cleanup stream bit cursor did not consume every declared bit.
    StreamBitUnderconsumed {
        stream: HtCleanupStreamKind,
        consumed_bits: usize,
        expected_bits: usize,
    },
    /// A finalized VLC cleanup traversal left caller-provided side-input items
    /// unread.
    SideInputUnderconsumed {
        remaining_quad_side_bits: usize,
        remaining_odd_tail_u_values: usize,
    },
    /// A preflighted Part 15 side-input request was paired with a different
    /// checked parser outcome.
    SideInputMismatch,
    /// A caller-provided VLC cleanup side-bit entry targets a cropped
    /// coefficient outside the active code-block dimensions.
    SideInputTargetsCroppedCoefficient { quad_side_bit_index: usize },
    /// A byte following a MEL `0xff` byte violated the HT MEL bit-stuffing
    /// constraint.
    StreamStuffedByteInvalid {
        stream: HtCleanupStreamKind,
        byte: u8,
        consumed_bits: usize,
    },
}

/// Named HT cleanup stream partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtCleanupStreamKind {
    CleanupForward,
    CleanupReverse,
    Mel,
    Vlc,
}

impl fmt::Display for HtLayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCodeBlock { width, height } => {
                write!(f, "invalid HTJ2K code-block dimensions {width}x{height}")
            }
            Self::BlockLayoutMismatch {
                expected_width,
                expected_height,
                actual_width,
                actual_height,
            } => write!(
                f,
                "HTJ2K raw composed decode plan block mismatch: expected {expected_width}x{expected_height}, got {actual_width}x{actual_height}"
            ),
            Self::SizeOverflow => f.write_str("HTJ2K block layout size overflowed usize"),
            Self::UnknownCleanupBackendOverride => {
                f.write_str("unknown EMUELLA_J2K_HT_BACKEND override")
            }
            Self::UnavailableCleanupBackendOverride => f.write_str(
                "requested HT cleanup backend is unavailable on this CPU or build target",
            ),
            Self::InvalidCleanupPassSegment { lcup, scup } => write!(
                f,
                "invalid HTJ2K cleanup pass segment lengths: Lcup={lcup}, Scup={scup}"
            ),
            Self::InvalidRefinementPassSegment { reason } => {
                write!(f, "invalid HTJ2K refinement pass segment: {reason}")
            }
            Self::InvalidCleanupBitplane {
                missing_most_significant_bitplanes,
            } => write!(
                f,
                "invalid HTJ2K cleanup bitplane from {missing_most_significant_bitplanes} missing most-significant bitplanes"
            ),
            Self::UnsupportedCodingPassCount { coding_passes } => write!(
                f,
                "HTJ2K cleanup-only decode does not support {coding_passes} coding passes"
            ),
            Self::BufferTooSmall { required, actual } => write!(
                f,
                "HTJ2K block buffer is too small: required {required}, got {actual}"
            ),
            Self::SymbolCountMismatch { required, actual } => write!(
                f,
                "HTJ2K cleanup symbol count mismatch: required {required}, got {actual}"
            ),
            Self::RefinementValueCountMismatch { required, actual } => write!(
                f,
                "HTJ2K refinement value count mismatch: required {required}, got {actual}"
            ),
            Self::MagnitudeSignValueCountMismatch { required, actual } => write!(
                f,
                "HTJ2K magnitude/sign value count mismatch: required {required}, got {actual}"
            ),
            Self::VlcCleanupOutputCountMismatch { required, actual } => write!(
                f,
                "HTJ2K VLC cleanup output count mismatch: required {required}, got {actual}"
            ),
            Self::InvalidVlcCleanupOutput { reason } => {
                write!(f, "invalid HTJ2K VLC cleanup output: {reason}")
            }
            Self::StreamOverrun {
                stream,
                consumed,
                available,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} consumed {consumed} bytes, but only {available} bytes are available"
            ),
            Self::StreamBitOverrun {
                stream,
                consumed_bits,
                available_bits,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} consumed {consumed_bits} bits, but only {available_bits} bits are available"
            ),
            Self::StreamBitReadUnavailable {
                stream,
                requested_bits,
                remaining_bits,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} could not read {requested_bits} required bits with {remaining_bits} bits remaining"
            ),
            Self::StreamUnalignedByteRead {
                stream,
                consumed_bits,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} required an aligned byte read after {consumed_bits} consumed bits"
            ),
            Self::StreamCursorNotAtStart {
                stream,
                consumed_bits,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} cursor was already advanced by {consumed_bits} bits"
            ),
            Self::StreamBitUnderconsumed {
                stream,
                consumed_bits,
                expected_bits,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} consumed {consumed_bits} bits, but {expected_bits} bits were declared"
            ),
            Self::SideInputUnderconsumed {
                remaining_quad_side_bits,
                remaining_odd_tail_u_values,
            } => write!(
                f,
                "HTJ2K VLC cleanup side inputs left {remaining_quad_side_bits} quad side-bit entries and {remaining_odd_tail_u_values} odd-tail u values unread"
            ),
            Self::SideInputMismatch => {
                f.write_str("HTJ2K VLC cleanup side-input request did not match parser outcome")
            }
            Self::SideInputTargetsCroppedCoefficient {
                quad_side_bit_index,
            } => write!(
                f,
                "HTJ2K VLC cleanup side-input entry {quad_side_bit_index} targets a cropped coefficient"
            ),
            Self::StreamStuffedByteInvalid {
                stream,
                byte,
                consumed_bits,
            } => write!(
                f,
                "HTJ2K cleanup stream {stream:?} found invalid stuffed byte 0x{byte:02x} after {consumed_bits} consumed bits"
            ),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for HtLayoutError {}

/// HT code-block dimensions accepted by the future block decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCodeBlockDimensions {
    width: u16,
    height: u16,
}

impl HtCodeBlockDimensions {
    /// JPEG 2000 code-blocks are limited to 4096 coefficients.
    pub const MAX_COEFFICIENTS: usize = 4096;

    /// Create validated HT code-block dimensions.
    pub fn new(width: u16, height: u16) -> Result<Self, HtLayoutError> {
        let dimensions = Self { width, height };
        let coefficients = dimensions.coefficient_count();
        if coefficients == 0 || coefficients > Self::MAX_COEFFICIENTS {
            return Err(HtLayoutError::InvalidCodeBlock { width, height });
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
}

/// HT cleanup/refinement geometry derived from a code-block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtBlockLayout {
    dimensions: HtCodeBlockDimensions,
    line_pairs: usize,
    quad_columns: usize,
    octet_columns: usize,
}

impl HtBlockLayout {
    /// Build the SIMD-ready HT line-pair, quad, and octet layout.
    pub fn new(dimensions: HtCodeBlockDimensions) -> Self {
        let height = usize::from(dimensions.height);
        let width = usize::from(dimensions.width);
        Self {
            dimensions,
            line_pairs: height.div_ceil(2),
            quad_columns: width.div_ceil(2),
            octet_columns: width.div_ceil(4),
        }
    }

    /// Source code-block dimensions.
    pub fn dimensions(self) -> HtCodeBlockDimensions {
        self.dimensions
    }

    /// Number of two-row HT line-pairs.
    pub fn line_pair_count(self) -> usize {
        self.line_pairs
    }

    /// Number of 2x2 quads per line-pair.
    pub fn quad_columns(self) -> usize {
        self.quad_columns
    }

    /// Total HT quads in the code-block.
    pub fn quad_count(self) -> usize {
        self.line_pairs * self.quad_columns
    }

    /// Total HT octets in the code-block.
    pub fn octet_count(self) -> usize {
        self.line_pairs * self.octet_columns
    }

    /// Row-major coefficient slot used by per-coefficient refinement storage.
    pub fn coefficient_index(self, x: usize, y: usize) -> Option<usize> {
        if x >= usize::from(self.dimensions.width) || y >= usize::from(self.dimensions.height) {
            return None;
        }
        Some(y * usize::from(self.dimensions.width) + x)
    }

    /// Packed quad index for one line-pair and quad column.
    pub fn quad_index(self, line_pair: usize, quad_column: usize) -> Option<usize> {
        if line_pair >= self.line_pairs || quad_column >= self.quad_columns {
            return None;
        }
        Some(line_pair * self.quad_columns + quad_column)
    }

    /// Packed octet index for one line-pair and octet column.
    pub fn octet_index(self, line_pair: usize, octet_column: usize) -> Option<usize> {
        if line_pair >= self.line_pairs || octet_column >= self.octet_columns {
            return None;
        }
        Some(line_pair * self.octet_columns + octet_column)
    }

    /// Locate the packed HT layout indices for one coefficient coordinate.
    pub fn coefficient_position(self, x: usize, y: usize) -> Option<HtCoefficientPosition> {
        let refinement_slot = self.coefficient_index(x, y)?;
        let line_pair = y / 2;
        let quad_column = x / 2;
        let octet_column = x / 4;
        Some(HtCoefficientPosition {
            x,
            y,
            refinement_slot,
            line_pair,
            quad_column,
            quad_index: self.quad_index(line_pair, quad_column)?,
            octet_column,
            octet_index: self.octet_index(line_pair, octet_column)?,
        })
    }

    /// Length of packed per-quad cleanup context storage.
    pub fn cleanup_context_words(self) -> usize {
        self.quad_count()
    }

    /// Length of packed per-quad greater-than-one side storage.
    pub fn gt1_words(self) -> usize {
        self.quad_count()
    }

    /// Number of coefficient refinement slots covered by the block.
    pub fn refinement_slots(self) -> usize {
        self.dimensions.coefficient_count()
    }

    /// Number of raw magnitude/sign side-buffer slots covered by the block.
    pub fn magnitude_sign_slots(self) -> usize {
        self.dimensions.coefficient_count()
    }

    /// Length of packed per-octet refinement bit storage.
    pub fn refinement_bit_words(self) -> usize {
        self.octet_count()
    }

    /// Return the coefficient bounds for one two-row line-pair.
    pub fn line_pair(self, index: usize) -> Option<HtLinePair> {
        if index >= self.line_pairs {
            return None;
        }
        let y = index * 2;
        Some(HtLinePair {
            y,
            height: (usize::from(self.dimensions.height) - y).min(2),
        })
    }

    /// Return the packed line-pair group for one two-row unit.
    pub fn line_pair_group(self, index: usize) -> Option<HtLinePairGroup> {
        if index >= self.line_pairs {
            return None;
        }
        let bounds = self.line_pair(index)?;
        let width = usize::from(self.dimensions.width);
        Some(HtLinePairGroup {
            line_pair: index,
            bounds,
            first_quad_index: index * self.quad_columns,
            quad_count: self.quad_columns,
            first_octet_index: index * self.octet_columns,
            octet_count: self.octet_columns,
            first_refinement_slot: bounds.y * width,
            refinement_count: bounds.height * width,
        })
    }

    /// Return the coefficient bounds for one 2x2 quad.
    pub fn quad(self, line_pair: usize, quad_column: usize) -> Option<HtQuad> {
        let line_pair = self.line_pair(line_pair)?;
        if quad_column >= self.quad_columns {
            return None;
        }
        let x = quad_column * 2;
        Some(HtQuad {
            x,
            y: line_pair.y,
            width: (usize::from(self.dimensions.width) - x).min(2),
            height: line_pair.height,
        })
    }

    /// Return the coefficient bounds for one four-column HT octet.
    pub fn octet(self, line_pair: usize, octet_column: usize) -> Option<HtOctet> {
        let line_pair = self.line_pair(line_pair)?;
        if octet_column >= self.octet_columns {
            return None;
        }
        let x = octet_column * 4;
        Some(HtOctet {
            x,
            y: line_pair.y,
            width: (usize::from(self.dimensions.width) - x).min(4),
            height: line_pair.height,
        })
    }

    /// Return packed coefficient positions for one 2x2 quad.
    pub fn quad_positions(self, line_pair: usize, quad_column: usize) -> Option<HtQuadPositions> {
        let quad = self.quad(line_pair, quad_column)?;
        Some(HtQuadPositions {
            coefficients: [
                self.coefficient_position(quad.x, quad.y),
                self.coefficient_position(quad.x, quad.y + 1),
                self.coefficient_position(quad.x + 1, quad.y),
                self.coefficient_position(quad.x + 1, quad.y + 1),
            ],
        })
    }

    /// Return packed coefficient positions for one two-row, four-column octet.
    pub fn octet_positions(
        self,
        line_pair: usize,
        octet_column: usize,
    ) -> Option<HtOctetPositions> {
        let octet = self.octet(line_pair, octet_column)?;
        Some(HtOctetPositions {
            coefficients: [
                self.coefficient_position(octet.x, octet.y),
                self.coefficient_position(octet.x + 1, octet.y),
                self.coefficient_position(octet.x + 2, octet.y),
                self.coefficient_position(octet.x + 3, octet.y),
                self.coefficient_position(octet.x, octet.y + 1),
                self.coefficient_position(octet.x + 1, octet.y + 1),
                self.coefficient_position(octet.x + 2, octet.y + 1),
                self.coefficient_position(octet.x + 3, octet.y + 1),
            ],
        })
    }

    /// Iterate packed 2x2 quad groups in HT layout order.
    pub fn quad_groups(self) -> HtQuadGroupIter {
        HtQuadGroupIter {
            layout: self,
            next: 0,
            end: self.quad_count(),
        }
    }

    /// Iterate packed 2x2 quad groups for one line-pair only.
    pub fn quad_groups_in_line_pair(self, line_pair: usize) -> Option<HtQuadGroupIter> {
        if line_pair >= self.line_pairs {
            return None;
        }
        let start = line_pair * self.quad_columns;
        Some(HtQuadGroupIter {
            layout: self,
            next: start,
            end: start + self.quad_columns,
        })
    }

    /// Iterate packed two-row, four-column octet groups in HT layout order.
    pub fn octet_groups(self) -> HtOctetGroupIter {
        HtOctetGroupIter {
            layout: self,
            next: 0,
            end: self.octet_count(),
        }
    }

    /// Iterate packed two-row, four-column octet groups for one line-pair only.
    pub fn octet_groups_in_line_pair(self, line_pair: usize) -> Option<HtOctetGroupIter> {
        if line_pair >= self.line_pairs {
            return None;
        }
        let start = line_pair * self.octet_columns;
        Some(HtOctetGroupIter {
            layout: self,
            next: start,
            end: start + self.octet_columns,
        })
    }
}

/// One HT line-pair, normally two coefficient rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtLinePair {
    pub y: usize,
    pub height: usize,
}

/// One packed two-row line-pair group in HT traversal order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtLinePairGroup {
    pub line_pair: usize,
    pub bounds: HtLinePair,
    pub first_quad_index: usize,
    pub quad_count: usize,
    pub first_octet_index: usize,
    pub octet_count: usize,
    pub first_refinement_slot: usize,
    pub refinement_count: usize,
}

impl HtLinePairGroup {
    /// Packed quad-word range covered by this line-pair.
    pub fn quad_range(self) -> Option<Range<usize>> {
        let end = self.first_quad_index.checked_add(self.quad_count)?;
        Some(self.first_quad_index..end)
    }

    /// Packed octet-word range covered by this line-pair.
    pub fn octet_range(self) -> Option<Range<usize>> {
        let end = self.first_octet_index.checked_add(self.octet_count)?;
        Some(self.first_octet_index..end)
    }

    /// Row-major per-coefficient refinement-slot range covered by this
    /// line-pair.
    pub fn refinement_range(self) -> Option<Range<usize>> {
        let end = self
            .first_refinement_slot
            .checked_add(self.refinement_count)?;
        Some(self.first_refinement_slot..end)
    }

    /// Packed quad index local to this line-pair for one coefficient.
    pub fn coefficient_quad_local_index(self, position: HtCoefficientPosition) -> Option<usize> {
        if position.line_pair != self.line_pair {
            return None;
        }
        let index = position.quad_index.checked_sub(self.first_quad_index)?;
        (index < self.quad_count).then_some(index)
    }

    /// Packed octet index local to this line-pair for one coefficient.
    pub fn coefficient_octet_local_index(self, position: HtCoefficientPosition) -> Option<usize> {
        if position.line_pair != self.line_pair {
            return None;
        }
        let index = position.octet_index.checked_sub(self.first_octet_index)?;
        (index < self.octet_count).then_some(index)
    }

    /// Row-major refinement slot local to this line-pair for one coefficient.
    pub fn coefficient_refinement_local_index(
        self,
        position: HtCoefficientPosition,
    ) -> Option<usize> {
        if position.line_pair != self.line_pair {
            return None;
        }
        let index = position
            .refinement_slot
            .checked_sub(self.first_refinement_slot)?;
        (index < self.refinement_count).then_some(index)
    }
}

/// One HT 2x2 quad, cropped on right/bottom code-block edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtQuad {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// One HT octet, consisting of up to two adjacent quads in one line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtOctet {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// One packed 2x2 quad group in HT traversal order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtQuadGroup {
    pub line_pair: usize,
    pub quad_column: usize,
    pub quad_index: usize,
    pub positions: HtQuadPositions,
}

impl HtQuadGroup {
    /// Index of this quad inside its containing line-pair.
    pub fn line_pair_local_index(self, line_pair: HtLinePairGroup) -> Option<usize> {
        if self.line_pair != line_pair.line_pair {
            return None;
        }
        let index = self.quad_index.checked_sub(line_pair.first_quad_index)?;
        (index < line_pair.quad_count).then_some(index)
    }

    /// Number of real coefficients in this possibly cropped quad.
    pub fn present_count(self) -> usize {
        self.positions.present_count()
    }

    /// Packed quad-word mask for real coefficients in this possibly cropped
    /// quad.
    pub fn present_mask(self) -> u16 {
        self.positions.present_mask()
    }

    /// Iterate only real coefficient positions in packed quad-slot order.
    pub fn present_positions(self) -> HtQuadPresentPositionIter {
        self.positions.present_positions()
    }
}

/// Iterator over packed HT 2x2 quad groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtQuadGroupIter {
    layout: HtBlockLayout,
    next: usize,
    end: usize,
}

impl Iterator for HtQuadGroupIter {
    type Item = HtQuadGroup;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next >= self.end {
            return None;
        }
        let index = self.next;
        self.next += 1;
        let line_pair = index / self.layout.quad_columns;
        let quad_column = index % self.layout.quad_columns;
        Some(HtQuadGroup {
            line_pair,
            quad_column,
            quad_index: index,
            positions: self.layout.quad_positions(line_pair, quad_column)?,
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.end - self.next;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for HtQuadGroupIter {}

/// One adjacent VLC cleanup quad pair in line-pair traversal order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadPairGroup {
    pub first: HtQuadGroup,
    pub second: Option<HtQuadGroup>,
}

/// Iterator over adjacent VLC cleanup quad pairs for one HT line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadPairGroupIter {
    groups: HtQuadGroupIter,
}

impl Iterator for HtVlcQuadPairGroupIter {
    type Item = HtVlcQuadPairGroup;

    fn next(&mut self) -> Option<Self::Item> {
        let first = self.groups.next()?;
        let second = self.groups.next();
        Some(HtVlcQuadPairGroup { first, second })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.groups.len().div_ceil(2);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for HtVlcQuadPairGroupIter {}

/// One packed two-row, four-column octet group in HT traversal order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtOctetGroup {
    pub line_pair: usize,
    pub octet_column: usize,
    pub octet_index: usize,
    pub positions: HtOctetPositions,
}

impl HtOctetGroup {
    /// Packed octet-word mask for real coefficients in this possibly cropped
    /// octet.
    pub fn present_mask(self) -> u16 {
        self.positions.present_mask()
    }
}

/// Iterator over packed HT two-row, four-column octet groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtOctetGroupIter {
    layout: HtBlockLayout,
    next: usize,
    end: usize,
}

impl Iterator for HtOctetGroupIter {
    type Item = HtOctetGroup;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next >= self.end {
            return None;
        }
        let index = self.next;
        self.next += 1;
        let line_pair = index / self.layout.octet_columns;
        let octet_column = index % self.layout.octet_columns;
        Some(HtOctetGroup {
            line_pair,
            octet_column,
            octet_index: index,
            positions: self.layout.octet_positions(line_pair, octet_column)?,
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.end - self.next;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for HtOctetGroupIter {}

/// Coefficient positions in one 2x2 HT quad, in packed quad-slot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtQuadPositions {
    pub coefficients: [Option<HtCoefficientPosition>; 4],
}

impl HtQuadPositions {
    /// Number of real coefficients in this possibly cropped quad.
    pub fn present_count(self) -> usize {
        self.coefficients
            .iter()
            .filter(|position| position.is_some())
            .count()
    }

    /// Packed quad-word mask for real coefficients in this possibly cropped
    /// quad.
    pub fn present_mask(self) -> u16 {
        self.coefficients
            .iter()
            .flatten()
            .fold(0_u16, |mask, position| mask | position.quad_mask())
    }

    /// Iterate only real coefficient positions in packed quad-slot order.
    pub fn present_positions(self) -> HtQuadPresentPositionIter {
        HtQuadPresentPositionIter {
            coefficients: self.coefficients,
            next: 0,
            remaining: self.present_count(),
        }
    }
}

/// Coefficient positions in one two-row, four-column HT octet, in packed order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtOctetPositions {
    pub coefficients: [Option<HtCoefficientPosition>; 8],
}

impl HtOctetPositions {
    /// Packed octet-word mask for real coefficients in this possibly cropped
    /// octet.
    pub fn present_mask(self) -> u16 {
        self.coefficients
            .iter()
            .flatten()
            .fold(0_u16, |mask, position| mask | position.octet_mask())
    }
}

/// Iterator over real positions in one packed HT 2x2 quad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtQuadPresentPositionIter {
    coefficients: [Option<HtCoefficientPosition>; 4],
    next: usize,
    remaining: usize,
}

impl Iterator for HtQuadPresentPositionIter {
    type Item = HtCoefficientPosition;

    fn next(&mut self) -> Option<Self::Item> {
        while self.next < self.coefficients.len() {
            let position = self.coefficients[self.next];
            self.next += 1;
            if let Some(position) = position {
                self.remaining -= 1;
                return Some(position);
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for HtQuadPresentPositionIter {}

/// Packed layout position for one coefficient inside an HT code-block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCoefficientPosition {
    pub x: usize,
    pub y: usize,
    pub refinement_slot: usize,
    pub line_pair: usize,
    pub quad_column: usize,
    pub quad_index: usize,
    pub octet_column: usize,
    pub octet_index: usize,
}

impl HtCoefficientPosition {
    /// Bit slot inside the coefficient's packed 2x2 quad word.
    pub fn quad_slot(self) -> u8 {
        ((self.x & 1) * 2 + (self.y & 1)) as u8
    }

    /// Bit mask for this coefficient inside a packed 2x2 quad word.
    pub fn quad_mask(self) -> u16 {
        1_u16 << self.quad_slot()
    }

    /// Bit slot inside the coefficient's packed two-row, four-column octet.
    pub fn octet_slot(self) -> u8 {
        ((self.y & 1) * 4 + (self.x & 3)) as u8
    }

    /// Bit mask for this coefficient inside a packed two-row, four-column octet.
    pub fn octet_mask(self) -> u16 {
        1_u16 << self.octet_slot()
    }
}

/// One contiguous word range in a reusable HT block scratch allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtScratchRange {
    pub offset: usize,
    pub len: usize,
}

/// Packed side-buffer layout for a future HT block decode scratch allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtBlockScratchLayout {
    block: HtBlockLayout,
    cleanup_contexts: HtScratchRange,
    gt1: HtScratchRange,
    refinement_bits: HtScratchRange,
    refinement: HtScratchRange,
    magnitude_sign: HtScratchRange,
    total_words: usize,
}

impl HtBlockScratchLayout {
    /// Build packed scratch ranges for the block's cleanup context,
    /// greater-than-one, packed refinement bits, per-coefficient refinement
    /// side data, and per-coefficient raw magnitude/sign side data.
    pub fn new(block: HtBlockLayout) -> Result<Self, HtLayoutError> {
        let cleanup_contexts = HtScratchRange {
            offset: 0,
            len: block.cleanup_context_words(),
        };
        let gt1_offset = checked_add(cleanup_contexts.offset, cleanup_contexts.len)?;
        let gt1 = HtScratchRange {
            offset: gt1_offset,
            len: block.gt1_words(),
        };
        let refinement_bits_offset = checked_add(gt1.offset, gt1.len)?;
        let refinement_bits = HtScratchRange {
            offset: refinement_bits_offset,
            len: block.refinement_bit_words(),
        };
        let refinement_offset = checked_add(refinement_bits.offset, refinement_bits.len)?;
        let refinement = HtScratchRange {
            offset: refinement_offset,
            len: block.refinement_slots(),
        };
        let magnitude_sign_offset = checked_add(refinement.offset, refinement.len)?;
        let magnitude_sign = HtScratchRange {
            offset: magnitude_sign_offset,
            len: block.magnitude_sign_slots(),
        };
        let total_words = checked_add(magnitude_sign.offset, magnitude_sign.len)?;
        Ok(Self {
            block,
            cleanup_contexts,
            gt1,
            refinement_bits,
            refinement,
            magnitude_sign,
            total_words,
        })
    }

    /// Block geometry this scratch layout covers.
    pub fn block(self) -> HtBlockLayout {
        self.block
    }

    /// Total scratch words needed by the packed side-buffer layout.
    pub fn total_words(self) -> usize {
        self.total_words
    }

    /// Split caller-provided scratch words into the packed side-buffer views.
    pub fn split_scratch<'a>(
        self,
        scratch: &'a mut [u16],
    ) -> Result<HtBlockScratchViews<'a>, HtLayoutError> {
        if scratch.len() < self.total_words {
            return Err(HtLayoutError::BufferTooSmall {
                required: self.total_words,
                actual: scratch.len(),
            });
        }
        let (cleanup_prefix, rest) = scratch.split_at_mut(self.gt1.offset);
        let cleanup_contexts = &mut cleanup_prefix[self.cleanup_contexts.offset..];
        let (gt1_prefix, refinement_bits_and_tail) = rest.split_at_mut(self.gt1.len);
        let gt1 = gt1_prefix;
        let refinement_bits_len = self.refinement_bits.len;
        let (refinement_bits, refinement_and_tail) =
            refinement_bits_and_tail.split_at_mut(refinement_bits_len);
        let refinement_len = self.refinement.len;
        let (refinement, magnitude_sign_and_tail) =
            refinement_and_tail.split_at_mut(refinement_len);
        let magnitude_sign = &mut magnitude_sign_and_tail[..self.magnitude_sign.len];
        Ok(HtBlockScratchViews {
            cleanup_contexts,
            gt1,
            refinement_bits,
            refinement,
            magnitude_sign,
        })
    }

    /// Clear the packed side-buffer scratch words covered by this layout.
    ///
    /// This leaves any caller-owned tail capacity untouched so one reusable
    /// allocation can be sized for the largest block while smaller blocks reset
    /// only their active HT scratch range.
    pub fn clear_scratch(self, scratch: &mut [u16]) -> Result<(), HtLayoutError> {
        if scratch.len() < self.total_words {
            return Err(HtLayoutError::BufferTooSmall {
                required: self.total_words,
                actual: scratch.len(),
            });
        }
        scratch[..self.total_words].fill(0);
        Ok(())
    }

    /// Clear the active scratch words and split them into typed side-buffer
    /// views in one operation.
    pub fn prepare_scratch<'a>(
        self,
        scratch: &'a mut [u16],
    ) -> Result<HtBlockScratchViews<'a>, HtLayoutError> {
        self.clear_scratch(scratch)?;
        self.split_scratch(scratch)
    }

    /// Prepare cleared side-buffer scratch and bit cursors for one cleanup
    /// decode operation.
    pub fn prepare_cleanup_decode<'a>(
        self,
        scratch: &'a mut [u16],
        stream_layout: HtCleanupStreamLayout,
        stream_bytes: &'a [u8],
    ) -> Result<HtCleanupDecodeViews<'a>, HtLayoutError> {
        Ok(HtCleanupDecodeViews {
            scratch: self.prepare_scratch(scratch)?,
            streams: stream_layout.split_streams(stream_bytes)?.bit_cursors(),
        })
    }
}

#[cfg(feature = "std")]
fn validate_vlc_cleanup_coefficient_output_plane<M: HtCleanupMagnitude>(
    layout: HtBlockLayout,
    outputs: &[HtVlcCleanupCoefficientOutputWithMagnitude<M>],
) -> Result<Option<()>, HtLayoutError> {
    let required = layout.dimensions().coefficient_count();
    if outputs.len() != required {
        return Err(HtLayoutError::VlcCleanupOutputCountMismatch {
            required,
            actual: outputs.len(),
        });
    }

    let mut offset = 0;
    for group in layout.quad_groups() {
        for position in group.present_positions() {
            if outputs[offset].position != position {
                return Ok(None);
            }
            offset += 1;
        }
    }
    Ok(Some(()))
}

/// Owned reusable scratch words for HT block decoding.
///
/// This is available only with `std`; no-default builds keep using
/// caller-provided scratch slices through `HtBlockScratchLayout`.
#[cfg(feature = "std")]
#[derive(Debug, Clone)]
pub struct HtBlockScratchBuffer {
    words: std::vec::Vec<u16>,
    vlc_cleanup_outputs: std::vec::Vec<HtVlcCleanupCoefficientOutput>,
    vlc_context_states: std::vec::Vec<HtVlcContextProgression>,
    vlc_mel_state: HtMelEventState,
}

/// Fully preflighted reusable real cleanup-output code-block request.
///
/// This is the allocation-free packet gate for filling reusable
/// `HtVlcCleanupCoefficientOutput` prefixes without immediately materializing
/// coefficients. It validates cleanup-only request shape, cleanup-pass segment
/// layout, and cleanup bitplane support before reusable output storage grows.
/// Materializing callers can use the planned-output-capacity constructor to
/// bind coefficient output capacity at the same gate.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtReusableCodeBlockCleanupOutputDecodeRequest<'request> {
    request: HtCodeBlockDecodeRequest<'request>,
    scratch_layout: HtBlockScratchLayout,
    required: usize,
}

#[cfg(feature = "std")]
impl<'request> HtReusableCodeBlockCleanupOutputDecodeRequest<'request> {
    /// Validate and bundle one reusable real cleanup-output request.
    pub fn new(request: HtCodeBlockDecodeRequest<'request>) -> Result<Self, HtLayoutError> {
        let (scratch_layout, required) = Self::preflight(request)?;
        Ok(Self {
            request,
            scratch_layout,
            required,
        })
    }

    /// Validate request shape before reusable cleanup-output storage can grow.
    pub fn preflight(
        request: HtCodeBlockDecodeRequest<'request>,
    ) -> Result<(HtBlockScratchLayout, usize), HtLayoutError> {
        preflight_code_block_cleanup_direct_decode_request(request)
    }

    /// Parsed code-block request covered by this cleanup-output handoff.
    pub fn request(self) -> HtCodeBlockDecodeRequest<'request> {
        self.request
    }

    /// Active scratch layout covered by this cleanup-output handoff.
    pub fn scratch_layout(self) -> HtBlockScratchLayout {
        self.scratch_layout
    }

    /// Active coefficient count covered by this cleanup-output handoff.
    pub fn required(self) -> usize {
        self.required
    }
}

#[cfg(feature = "std")]
impl HtBlockScratchBuffer {
    /// Create an empty reusable scratch allocation.
    pub fn new() -> Self {
        Self {
            words: std::vec::Vec::new(),
            vlc_cleanup_outputs: std::vec::Vec::new(),
            vlc_context_states: std::vec::Vec::new(),
            vlc_mel_state: HtMelEventState::new(),
        }
    }

    /// Ensure the backing allocation covers this layout's scratch words.
    ///
    /// The buffer grows only when the requested layout needs more words than a
    /// prior block. Existing capacity is retained for smaller follow-up blocks.
    pub fn ensure_layout(&mut self, layout: HtBlockScratchLayout) {
        if self.words.len() < layout.total_words() {
            self.words.resize(layout.total_words(), 0);
        }
    }

    /// Ensure the reusable direct VLC cleanup-output storage covers this
    /// block's coefficient count.
    ///
    /// The buffer grows only when a larger block requires more decoded
    /// coefficient-local VLC/MagSgn output records. Existing allocation is
    /// retained for smaller follow-up blocks, and decode methods pass only the
    /// active prefix into the no-allocation layout boundary.
    pub fn ensure_vlc_cleanup_output_layout(&mut self, layout: HtBlockScratchLayout) {
        let required = layout.block().dimensions().coefficient_count();
        if self.vlc_cleanup_outputs.len() < required {
            self.vlc_cleanup_outputs
                .resize(required, empty_vlc_cleanup_output(layout.block()));
        }
    }

    /// Borrow the active reusable real VLC cleanup-output prefix for this
    /// layout.
    pub fn vlc_cleanup_output_prefixes(
        &self,
        layout: HtBlockScratchLayout,
    ) -> Result<&[HtVlcCleanupCoefficientOutput], HtLayoutError> {
        let block = layout.block();
        let required = block.dimensions().coefficient_count();
        if self.vlc_cleanup_outputs.len() < required {
            return Err(HtLayoutError::BufferTooSmall {
                required,
                actual: self.vlc_cleanup_outputs.len(),
            });
        }
        Ok(&self.vlc_cleanup_outputs[..required])
    }

    /// Decode a cleanup-only code-block's real VLC cleanup outputs into this
    /// buffer's reusable traversal-order prefix without materializing
    /// coefficients.
    ///
    /// This exposes the real Part 15 cleanup first-stage output plane for
    /// packet dispatch and benchmark probes. The packet-shaped request gate
    /// validates cleanup-only shape, cleanup-pass segment layout, and cleanup
    /// bitplane support before reusable scratch, context state, or output
    /// storage grows.
    pub fn decode_code_block_cleanup_vlc_outputs_with_reusable_buffers(
        &mut self,
        request: HtCodeBlockDecodeRequest<'_>,
    ) -> Result<Option<HtVlcCleanupOutputDecodeOutcome<'_>>, HtLayoutError> {
        let reusable_request = HtReusableCodeBlockCleanupOutputDecodeRequest::new(request)?;
        self.decode_preflighted_code_block_cleanup_vlc_outputs_with_reusable_buffers(
            reusable_request,
        )
    }

    /// Decode a preflighted cleanup-only code-block's real VLC cleanup outputs
    /// into this buffer's reusable traversal-order prefix without materializing
    /// coefficients.
    pub fn decode_preflighted_code_block_cleanup_vlc_outputs_with_reusable_buffers(
        &mut self,
        reusable_request: HtReusableCodeBlockCleanupOutputDecodeRequest<'_>,
    ) -> Result<Option<HtVlcCleanupOutputDecodeOutcome<'_>>, HtLayoutError> {
        let request = reusable_request.request();
        let scratch_layout = reusable_request.scratch_layout();
        let block = scratch_layout.block();
        let required = reusable_request.required();
        let mut segment_cursors = request.cleanup_pass_segment_bit_cursors()?;

        self.ensure_layout(scratch_layout);
        self.ensure_vlc_cleanup_output_layout(scratch_layout);
        let required_context_states = reset_reusable_vlc_cleanup_progression_state(
            &mut self.vlc_context_states,
            &mut self.vlc_mel_state,
            scratch_layout,
        );

        let empty_stream_layout = HtCleanupStreamLayout::from_lengths(0, 0, 0, 0)?;
        let progress = {
            let mut views =
                scratch_layout.prepare_cleanup_decode(&mut self.words, empty_stream_layout, &[])?;
            let Some(progress) = views
                .try_decode_vlc_cleanup_outputs_with_standard_tables_segment_groups_progress_with_magnitude(
                    block,
                    &mut segment_cursors,
                    &mut self.vlc_context_states[..required_context_states],
                    &mut self.vlc_mel_state,
                    &mut self.vlc_cleanup_outputs[..required],
                )?
            else {
                return Ok(None);
            };
            progress
        };

        let outputs = self.vlc_cleanup_output_prefixes(scratch_layout)?;
        if validate_vlc_cleanup_coefficient_output_plane(block, outputs)?.is_none() {
            return Ok(None);
        }
        Ok(Some(HtVlcCleanupOutputDecodeOutcome::new(
            scratch_layout,
            progress,
            outputs,
        )?))
    }
}

#[cfg(feature = "std")]
impl Default for HtBlockScratchBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "std")]
fn empty_vlc_cleanup_output(block: HtBlockLayout) -> HtVlcCleanupCoefficientOutput {
    HtVlcCleanupCoefficientOutput {
        position: block
            .coefficient_position(0, 0)
            .expect("validated HT block layouts are non-empty"),
        significant: false,
        magnitude_sign_bits: 0,
        magnitude_sign_value: 0,
        embedded_magnitude_bit: false,
        magnitude_exponent_reduction: false,
    }
}

#[cfg(feature = "std")]
fn reset_reusable_vlc_cleanup_progression_state(
    context_states: &mut std::vec::Vec<HtVlcContextProgression>,
    mel_state: &mut HtMelEventState,
    layout: HtBlockScratchLayout,
) -> usize {
    let required = layout.block().line_pair_count();
    if context_states.len() < required {
        context_states.resize(required, HtVlcContextProgression::initial());
    }
    if required != 0 {
        context_states[0] = HtVlcContextProgression::initial();
        for context_state in &mut context_states[1..required] {
            *context_state = HtVlcContextProgression::non_initial(HtVlcContext(0));
        }
    }
    *mel_state = HtMelEventState::new();
    required
}

/// Prepared scratch and stream cursors for one HT cleanup decode operation.
#[derive(Debug)]
pub struct HtCleanupDecodeViews<'a> {
    pub scratch: HtBlockScratchViews<'a>,
    pub streams: HtCleanupStreamBitCursors<'a>,
}

impl<'stream> HtCleanupDecodeViews<'stream> {
    /// Mutable scratch, geometry traversal, and stream cursors for one cleanup
    /// line-pair.
    pub fn line_pair_cleanup_decode_view_mut<'view>(
        &'view mut self,
        layout: HtBlockLayout,
        line_pair: usize,
    ) -> Option<HtLinePairCleanupDecodeViewMut<'view, 'stream>> {
        let line_pair = self.scratch.line_pair_decode_view_mut(layout, line_pair)?;
        Some(HtLinePairCleanupDecodeViewMut {
            line_pair,
            streams: &mut self.streams,
        })
    }

    /// Decode a block's cleanup VLC outputs with the standard tables from its
    /// segment groups, into outputs of the selected magnitude storage:
    /// `u16` preserves the 16-bit bound; `u32` admits up to 18 explicit bits.
    pub fn try_decode_vlc_cleanup_outputs_with_standard_tables_segment_groups_progress_with_magnitude<
        M: HtCleanupMagnitude,
    >(
        &mut self,
        layout: HtBlockLayout,
        segment_cursors: &mut HtCleanupPassSegmentBitCursors<'_>,
        context_states: &mut [HtVlcContextProgression],
        mel_state: &mut HtMelEventState,
        outputs: &mut [HtVlcCleanupCoefficientOutputWithMagnitude<M>],
    ) -> Result<Option<HtVlcBlockCleanupSegmentProgress>, HtLayoutError> {
        let required_context_states = layout.line_pair_count();
        if context_states.len() < required_context_states {
            return Err(HtLayoutError::BufferTooSmall {
                required: required_context_states,
                actual: context_states.len(),
            });
        }
        let required_outputs = layout.dimensions().coefficient_count();
        if outputs.len() < required_outputs {
            return Err(HtLayoutError::BufferTooSmall {
                required: required_outputs,
                actual: outputs.len(),
            });
        }

        let mut summary = HtVlcBlockCleanupDecode {
            line_pair_count: 0,
            step_count: 0,
            symbol_count: 0,
        };
        let mut output_offset = 0;
        let mut south_predictors = [0_u32; 514];

        for line_pair_index in 0..layout.line_pair_count() {
            let Some(mut line_pair) =
                self.line_pair_cleanup_decode_view_mut(layout, line_pair_index)
            else {
                return Ok(None);
            };
            let Some(decode) = line_pair
                .try_decode_vlc_line_pair_cleanup_outputs_with_standard_tables_from_segment_groups_with_magnitude(
                    segment_cursors,
                    &mut context_states[line_pair_index],
                    mel_state,
                    (line_pair_index != 0).then_some(&south_predictors),
                    &mut outputs[output_offset..required_outputs],
                )?
            else {
                return Ok(None);
            };
            let line_output_end = output_offset
                .checked_add(decode.symbol_count)
                .ok_or(HtLayoutError::SizeOverflow)?;
            rebuild_ht_cleanup_south_predictors(
                &mut south_predictors,
                &outputs[output_offset..line_output_end],
            )?;
            output_offset += decode.symbol_count;
            summary.line_pair_count += 1;
            summary.step_count += decode.step_count;
            summary.symbol_count += decode.symbol_count;
        }

        let side_input_counts = HtVlcLinePairCleanupSideInputCounts {
            quad_side_bits: 0,
            odd_tail_u_values: 0,
        };
        Ok(Some(HtVlcBlockCleanupSegmentProgress {
            decode: summary,
            consumed_bits: segment_cursors.consumed_bits(),
            remaining_bits: segment_cursors.remaining_bits(),
            consumed_bytes: segment_cursors.consumed_bytes(),
            remaining_bytes: segment_cursors.remaining_bytes(),
            byte_alignment: segment_cursors.byte_alignment(),
            side_input_consumed: side_input_counts,
            side_input_remaining: side_input_counts,
        }))
    }
}

/// Mutable cleanup parser state scoped to one HT line-pair.
#[derive(Debug)]
pub struct HtLinePairCleanupDecodeViewMut<'view, 'stream> {
    pub line_pair: HtLinePairDecodeViewMut<'view>,
    pub streams: &'view mut HtCleanupStreamBitCursors<'stream>,
}

impl HtLinePairCleanupDecodeViewMut<'_, '_> {
    /// Packed line-pair group covered by this scoped parser handle.
    pub fn line_pair_group(&self) -> HtLinePairGroup {
        self.line_pair.group
    }

    /// Iterate packed quad groups covered by this line-pair.
    pub fn quad_groups(&self) -> HtQuadGroupIter {
        self.line_pair.quad_groups
    }

    /// Iterate packed quad groups as adjacent VLC cleanup pairs, including an
    /// odd final single-quad step when the line-pair has an odd number of
    /// quads.
    pub fn vlc_quad_pair_groups(&self) -> HtVlcQuadPairGroupIter {
        HtVlcQuadPairGroupIter {
            groups: self.quad_groups(),
        }
    }

    /// Current packed side-buffer bits and refinement value for one
    /// coefficient in this line-pair.
    pub fn coefficient_side_buffer_state(
        &self,
        position: HtCoefficientPosition,
    ) -> Option<HtCoefficientSideBufferState> {
        self.line_pair.coefficient_side_buffer_state(position)
    }

    fn decode_vlc_quad_outputs_from_segment_predecoded<M: HtCleanupMagnitude>(
        &self,
        cursors: &mut HtCleanupPassSegmentBitCursors<'_>,
        codeword: HtVlcQuadCodeword,
        group: HtQuadGroup,
        u_value: u16,
        output: &mut [HtVlcCleanupCoefficientOutputWithMagnitude<M>],
    ) -> Result<Option<usize>, HtLayoutError> {
        if group
            .line_pair_local_index(self.line_pair_group())
            .is_none()
        {
            return Ok(None);
        }
        let required = group.present_count();
        if output.len() < required {
            return Err(HtLayoutError::BufferTooSmall {
                required,
                actual: output.len(),
            });
        }
        let Some(seed_position) = group.present_positions().next() else {
            return Ok(Some(0));
        };

        let seed_output = HtVlcCleanupCoefficientOutputWithMagnitude {
            position: seed_position,
            significant: false,
            magnitude_sign_bits: 0,
            magnitude_sign_value: M::default(),
            embedded_magnitude_bit: false,
            magnitude_exponent_reduction: false,
        };
        let mut decoded = [seed_output; 4];
        let Some(count) = decode_required_vlc_quad_cleanup_outputs_from_segment_codeword(
            &mut cursors.magnitude_sign,
            codeword,
            group,
            u_value,
            &mut decoded,
        )?
        else {
            return Ok(None);
        };
        for decoded in &decoded[..count] {
            if self
                .coefficient_side_buffer_state(decoded.position)
                .is_none()
            {
                return Ok(None);
            }
        }
        output[..count].copy_from_slice(&decoded[..count]);
        Ok(Some(count))
    }

    fn decode_vlc_quad_pair_outputs_from_segment_predecoded<M: HtCleanupMagnitude>(
        &self,
        cursors: &mut HtCleanupPassSegmentBitCursors<'_>,
        first_codeword: HtVlcQuadCodeword,
        second_codeword: HtVlcQuadCodeword,
        uvlc_pair: HtVlcUvlcPair,
        first_group: HtQuadGroup,
        second_group: HtQuadGroup,
        output: &mut [HtVlcCleanupCoefficientOutputWithMagnitude<M>],
    ) -> Result<Option<HtVlcQuadPairCleanupDecode>, HtLayoutError> {
        let Some(first_index) = first_group.line_pair_local_index(self.line_pair_group()) else {
            return Ok(None);
        };
        let Some(second_index) = second_group.line_pair_local_index(self.line_pair_group()) else {
            return Ok(None);
        };
        if second_index != first_index + 1 {
            return Ok(None);
        }
        let required = first_group.present_count() + second_group.present_count();
        if output.len() < required {
            return Err(HtLayoutError::BufferTooSmall {
                required,
                actual: output.len(),
            });
        }
        let Some(first_seed) = first_group.present_positions().next() else {
            return Ok(None);
        };
        let Some(second_seed) = second_group.present_positions().next() else {
            return Ok(None);
        };

        let first_seed_output = HtVlcCleanupCoefficientOutputWithMagnitude {
            position: first_seed,
            significant: false,
            magnitude_sign_bits: 0,
            magnitude_sign_value: M::default(),
            embedded_magnitude_bit: false,
            magnitude_exponent_reduction: false,
        };
        let second_seed_output = HtVlcCleanupCoefficientOutputWithMagnitude {
            position: second_seed,
            significant: false,
            magnitude_sign_bits: 0,
            magnitude_sign_value: M::default(),
            embedded_magnitude_bit: false,
            magnitude_exponent_reduction: false,
        };
        let mut first_outputs = [first_seed_output; 4];
        let mut second_outputs = [second_seed_output; 4];

        let Some(first_count) = decode_required_vlc_quad_cleanup_outputs_from_segment_codeword(
            &mut cursors.magnitude_sign,
            first_codeword,
            first_group,
            uvlc_pair.first,
            &mut first_outputs,
        )?
        else {
            return Ok(None);
        };
        let Some(second_count) = decode_required_vlc_quad_cleanup_outputs_from_segment_codeword(
            &mut cursors.magnitude_sign,
            second_codeword,
            second_group,
            uvlc_pair.second,
            &mut second_outputs,
        )?
        else {
            return Ok(None);
        };

        for decoded in first_outputs[..first_count]
            .iter()
            .chain(second_outputs[..second_count].iter())
        {
            if self
                .coefficient_side_buffer_state(decoded.position)
                .is_none()
            {
                return Ok(None);
            }
        }

        output[..first_count].copy_from_slice(&first_outputs[..first_count]);
        output[first_count..first_count + second_count]
            .copy_from_slice(&second_outputs[..second_count]);
        Ok(Some(HtVlcQuadPairCleanupDecode {
            first_codeword,
            second_codeword,
            uvlc_pair,
            first_symbol_count: first_count,
            second_symbol_count: second_count,
        }))
    }

    /// Decode one line pair's cleanup VLC outputs with the standard tables
    /// from its segment groups, into outputs of the selected magnitude
    /// storage: `u16` preserves the 16-bit bound; `u32` admits up to 18 explicit bits.
    pub fn try_decode_vlc_line_pair_cleanup_outputs_with_standard_tables_from_segment_groups_with_magnitude<
        M: HtCleanupMagnitude,
    >(
        &mut self,
        segment_cursors: &mut HtCleanupPassSegmentBitCursors<'_>,
        context_state: &mut HtVlcContextProgression,
        mel_state: &mut HtMelEventState,
        south_predictors: Option<&[u32]>,
        output: &mut [HtVlcCleanupCoefficientOutputWithMagnitude<M>],
    ) -> Result<Option<HtVlcLinePairCleanupDecode>, HtLayoutError> {
        let required = self
            .quad_groups()
            .map(HtQuadGroup::present_count)
            .sum::<usize>();
        if output.len() < required {
            return Err(HtLayoutError::BufferTooSmall {
                required,
                actual: output.len(),
            });
        }

        let mut summary = HtVlcLinePairCleanupDecode {
            step_count: 0,
            symbol_count: 0,
        };
        let mut output_offset = 0;

        for group in self.vlc_quad_pair_groups() {
            let mut next_segment_cursors = segment_cursors.clone();
            let mut next_context_state = *context_state;
            let mut next_mel_state = *mel_state;
            let table = next_context_state.standard_lookup_table();
            let step_required = group.first.present_count()
                + group.second.map(HtQuadGroup::present_count).unwrap_or(0);

            let step = if let Some(second_group) = group.second {
                let first_context = ht_cleanup_quad_context(
                    next_context_state,
                    group.first.quad_column,
                    south_predictors,
                )?;
                let first_mel_event = next_mel_state.decode_zero_context_event_for_segment(
                    &mut next_segment_cursors,
                    first_context,
                )?;
                let first_codeword = next_segment_cursors.vlc.decode_required_vlc_quad_codeword(
                    table,
                    first_context,
                    first_mel_event,
                )?;
                next_context_state.advance_with_codeword(first_codeword);
                let first_kappa = ht_cleanup_quad_kappa(
                    first_codeword,
                    group.first.quad_column,
                    south_predictors,
                )?;

                let second_context = ht_cleanup_quad_context(
                    next_context_state,
                    second_group.quad_column,
                    south_predictors,
                )?;
                let second_mel_event = next_mel_state.decode_zero_context_event_for_segment(
                    &mut next_segment_cursors,
                    second_context,
                )?;
                let second_codeword = next_segment_cursors.vlc.decode_required_vlc_quad_codeword(
                    table,
                    second_context,
                    second_mel_event,
                )?;
                next_context_state.advance_with_codeword(second_codeword);
                let second_kappa = ht_cleanup_quad_kappa(
                    second_codeword,
                    second_group.quad_column,
                    south_predictors,
                )?;

                let uvlc_mode = next_context_state.uvlc_mode_for_segment_pair(
                    &mut next_segment_cursors,
                    &mut next_mel_state,
                    first_codeword,
                    second_codeword,
                )?;
                let mut uvlc_pair = uvlc_mode.decode_from_segment_cursor(
                    &mut next_segment_cursors.vlc,
                    first_codeword,
                    second_codeword,
                )?;
                uvlc_pair.first = uvlc_pair
                    .first
                    .checked_add(u16::from(first_kappa - 1))
                    .ok_or(HtLayoutError::SizeOverflow)?;
                uvlc_pair.second = uvlc_pair
                    .second
                    .checked_add(u16::from(second_kappa - 1))
                    .ok_or(HtLayoutError::SizeOverflow)?;

                let Some(decode) = self.decode_vlc_quad_pair_outputs_from_segment_predecoded(
                    &mut next_segment_cursors,
                    first_codeword,
                    second_codeword,
                    uvlc_pair,
                    group.first,
                    second_group,
                    &mut output[output_offset..output_offset + step_required],
                )?
                else {
                    return Ok(None);
                };
                HtVlcLinePairCleanupStepDecode::Pair(decode)
            } else {
                let context = ht_cleanup_quad_context(
                    next_context_state,
                    group.first.quad_column,
                    south_predictors,
                )?;
                let mel_event = next_mel_state
                    .decode_zero_context_event_for_segment(&mut next_segment_cursors, context)?;
                let codeword = next_segment_cursors
                    .vlc
                    .decode_required_vlc_quad_codeword(table, context, mel_event)?;
                next_context_state.advance_with_codeword(codeword);
                let kappa =
                    ht_cleanup_quad_kappa(codeword, group.first.quad_column, south_predictors)?;
                let u_value = next_segment_cursors
                    .vlc
                    .decode_required_single_uvlc_value(codeword)?
                    .checked_add(u16::from(kappa - 1))
                    .ok_or(HtLayoutError::SizeOverflow)?;
                let Some(symbol_count) = self.decode_vlc_quad_outputs_from_segment_predecoded(
                    &mut next_segment_cursors,
                    codeword,
                    group.first,
                    u_value,
                    &mut output[output_offset..output_offset + step_required],
                )?
                else {
                    return Ok(None);
                };
                HtVlcLinePairCleanupStepDecode::Single { symbol_count }
            };

            let symbol_count = step.symbol_count();
            *segment_cursors = next_segment_cursors;
            *context_state = next_context_state;
            *mel_state = next_mel_state;
            output_offset += symbol_count;
            summary.step_count += 1;
            summary.symbol_count += symbol_count;
        }

        Ok(Some(summary))
    }
}

/// Mutable side-buffer slices for one HT block decode operation.
#[derive(Debug)]
pub struct HtBlockScratchViews<'a> {
    pub cleanup_contexts: &'a mut [u16],
    pub gt1: &'a mut [u16],
    pub refinement_bits: &'a mut [u16],
    pub refinement: &'a mut [u16],
    pub magnitude_sign: &'a mut [u16],
}

impl HtBlockScratchViews<'_> {
    /// Mutable packed side-buffer slices covered by one line-pair group.
    pub fn line_pair_scratch_mut(
        &mut self,
        group: HtLinePairGroup,
    ) -> Option<HtLinePairScratchMut<'_>> {
        let quad_range = group.quad_range()?;
        let octet_range = group.octet_range()?;
        let refinement_range = group.refinement_range()?;
        Some(HtLinePairScratchMut {
            cleanup_contexts: self.cleanup_contexts.get_mut(quad_range.clone())?,
            gt1: self.gt1.get_mut(quad_range)?,
            refinement_bits: self.refinement_bits.get_mut(octet_range)?,
            refinement: self.refinement.get_mut(refinement_range.clone())?,
            magnitude_sign: self.magnitude_sign.get_mut(refinement_range)?,
        })
    }

    /// Mutable scratch plus scoped geometry traversal for one line-pair.
    pub fn line_pair_decode_view_mut(
        &mut self,
        layout: HtBlockLayout,
        line_pair: usize,
    ) -> Option<HtLinePairDecodeViewMut<'_>> {
        let group = layout.line_pair_group(line_pair)?;
        Some(HtLinePairDecodeViewMut {
            group,
            scratch: self.line_pair_scratch_mut(group)?,
            quad_groups: layout.quad_groups_in_line_pair(line_pair)?,
            octet_groups: layout.octet_groups_in_line_pair(line_pair)?,
        })
    }
}

/// Borrowed HT scratch words for one two-row line-pair group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtLinePairScratch<'a> {
    pub cleanup_contexts: &'a [u16],
    pub gt1: &'a [u16],
    pub refinement_bits: &'a [u16],
    pub refinement: &'a [u16],
    pub magnitude_sign: &'a [u16],
}

impl HtLinePairScratch<'_> {
    /// Current packed side-buffer bits for one coefficient inside this
    /// line-pair.
    pub fn coefficient_scratch_bits(
        &self,
        line_pair: HtLinePairGroup,
        position: HtCoefficientPosition,
    ) -> Option<HtCoefficientScratchBits> {
        let quad_index = line_pair.coefficient_quad_local_index(position)?;
        let octet_index = line_pair.coefficient_octet_local_index(position)?;
        let quad_mask = position.quad_mask();
        let octet_mask = position.octet_mask();
        Some(HtCoefficientScratchBits {
            position,
            cleanup_context_bit: self.cleanup_contexts.get(quad_index)? & quad_mask != 0,
            gt1_bit: self.gt1.get(quad_index)? & quad_mask != 0,
            refinement_bit: self.refinement_bits.get(octet_index)? & octet_mask != 0,
        })
    }

    /// Current packed side-buffer bits and refinement value for one
    /// coefficient inside this line-pair.
    pub fn coefficient_side_buffer_state(
        &self,
        line_pair: HtLinePairGroup,
        position: HtCoefficientPosition,
    ) -> Option<HtCoefficientSideBufferState> {
        let bits = self.coefficient_scratch_bits(line_pair, position)?;
        Some(HtCoefficientSideBufferState {
            position,
            cleanup_context_bit: bits.cleanup_context_bit,
            gt1_bit: bits.gt1_bit,
            refinement_bit: bits.refinement_bit,
            refinement_value: self.refinement_value(line_pair, position)?,
            magnitude_sign_value: self.magnitude_sign_value(line_pair, position)?,
        })
    }

    /// Current per-coefficient refinement side-buffer word inside this
    /// line-pair.
    pub fn refinement_value(
        &self,
        line_pair: HtLinePairGroup,
        position: HtCoefficientPosition,
    ) -> Option<u16> {
        let index = line_pair.coefficient_refinement_local_index(position)?;
        self.refinement.get(index).copied()
    }

    /// Current per-coefficient raw magnitude/sign side-buffer word inside this
    /// line-pair.
    pub fn magnitude_sign_value(
        &self,
        line_pair: HtLinePairGroup,
        position: HtCoefficientPosition,
    ) -> Option<u16> {
        let index = line_pair.coefficient_refinement_local_index(position)?;
        self.magnitude_sign.get(index).copied()
    }
}

/// Packed side-buffer bits for one real coefficient inside an HT line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCoefficientScratchBits {
    pub position: HtCoefficientPosition,
    pub cleanup_context_bit: bool,
    pub gt1_bit: bool,
    pub refinement_bit: bool,
}

/// Full coefficient-local HT side-buffer state inside one line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCoefficientSideBufferState {
    pub position: HtCoefficientPosition,
    pub cleanup_context_bit: bool,
    pub gt1_bit: bool,
    pub refinement_bit: bool,
    pub refinement_value: u16,
    pub magnitude_sign_value: u16,
}

/// Cleanup-symbol output for one coefficient before it is packed into HT
/// side-buffer scratch.
///
/// Future MEL/VLC cleanup parsing should produce this coefficient-local shape,
/// then use the same application path as the temporary raw-plane decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupCoefficientSymbol {
    pub position: HtCoefficientPosition,
    pub cleanup_context_bit: bool,
    pub gt1_bit: bool,
    pub refinement_bit: bool,
    pub magnitude_sign_value: u16,
}

/// Per-coefficient refinement side-buffer value inside an HT line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCoefficientRefinementValue {
    pub position: HtCoefficientPosition,
    pub value: u16,
}

/// Per-coefficient raw magnitude/sign side-buffer value inside an HT
/// line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCoefficientMagnitudeSignValue {
    pub position: HtCoefficientPosition,
    pub value: u16,
}

/// Mutable HT scratch words for one two-row line-pair group.
#[derive(Debug)]
pub struct HtLinePairScratchMut<'a> {
    pub cleanup_contexts: &'a mut [u16],
    pub gt1: &'a mut [u16],
    pub refinement_bits: &'a mut [u16],
    pub refinement: &'a mut [u16],
    pub magnitude_sign: &'a mut [u16],
}

impl HtLinePairScratchMut<'_> {
    /// Borrow this mutable line-pair scratch as read-only grouped scratch.
    pub fn as_read(&self) -> HtLinePairScratch<'_> {
        HtLinePairScratch {
            cleanup_contexts: &self.cleanup_contexts[..],
            gt1: &self.gt1[..],
            refinement_bits: &self.refinement_bits[..],
            refinement: &self.refinement[..],
            magnitude_sign: &self.magnitude_sign[..],
        }
    }
}

/// Immutable cleanup scratch and packed geometry for one HT line-pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtLinePairDecodeView<'a> {
    pub group: HtLinePairGroup,
    pub scratch: HtLinePairScratch<'a>,
    pub quad_groups: HtQuadGroupIter,
    pub octet_groups: HtOctetGroupIter,
}

impl<'a> HtLinePairDecodeView<'a> {
    /// Current packed side-buffer bits and refinement value for one
    /// coefficient in this line-pair.
    pub fn coefficient_side_buffer_state(
        &self,
        position: HtCoefficientPosition,
    ) -> Option<HtCoefficientSideBufferState> {
        self.scratch
            .coefficient_side_buffer_state(self.group, position)
    }
}

/// Mutable cleanup scratch and packed geometry for one HT line-pair.
#[derive(Debug)]
pub struct HtLinePairDecodeViewMut<'a> {
    pub group: HtLinePairGroup,
    pub scratch: HtLinePairScratchMut<'a>,
    pub quad_groups: HtQuadGroupIter,
    pub octet_groups: HtOctetGroupIter,
}

impl HtLinePairDecodeViewMut<'_> {
    /// Borrow this mutable line-pair decode view as an immutable grouped view.
    pub fn as_read(&self) -> HtLinePairDecodeView<'_> {
        HtLinePairDecodeView {
            group: self.group,
            scratch: self.scratch.as_read(),
            quad_groups: self.quad_groups,
            octet_groups: self.octet_groups,
        }
    }

    /// Current packed side-buffer bits and refinement value for one
    /// coefficient in this line-pair.
    pub fn coefficient_side_buffer_state(
        &self,
        position: HtCoefficientPosition,
    ) -> Option<HtCoefficientSideBufferState> {
        self.as_read().coefficient_side_buffer_state(position)
    }
}

/// One byte range in an HT code-block's separate entropy streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtByteRange {
    pub offset: usize,
    pub len: usize,
}

/// Checked byte ranges for one HT cleanup pass segment.
///
/// A real HT cleanup pass stores forward-growing magnitude/sign bytes followed
/// by the combined MEL/VLC trailer region. The final 12 trailer bits encode
/// `Scup`, the byte length of that combined MEL/VLC region. This type validates
/// the trailer and exposes only the segment-level ranges; splitting MEL and VLC
/// still belongs to the later bidirectional cleanup-stream readers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupPassSegmentLayout {
    lcup: usize,
    scup: usize,
    magnitude_sign: HtByteRange,
    mel_vlc: HtByteRange,
}

impl HtCleanupPassSegmentLayout {
    pub const SCUP_MAX: usize = 4079;

    /// Parse and validate the `Scup` trailer from a cleanup pass byte segment.
    pub fn from_cleanup_pass_bytes(bytes: &[u8]) -> Result<Self, HtLayoutError> {
        let lcup = bytes.len();
        if lcup < 2 {
            return Err(HtLayoutError::BufferTooSmall {
                required: 2,
                actual: lcup,
            });
        }
        let scup = (usize::from(bytes[lcup - 1]) << 4) | usize::from(bytes[lcup - 2] & 0x0f);
        Self::from_lengths(lcup, scup)
    }

    /// Build a checked segment layout from explicit cleanup-pass and `Scup`
    /// lengths.
    pub fn from_lengths(lcup: usize, scup: usize) -> Result<Self, HtLayoutError> {
        if !(2..=Self::SCUP_MAX).contains(&scup) || scup > lcup {
            return Err(HtLayoutError::InvalidCleanupPassSegment { lcup, scup });
        }
        let magnitude_sign_len = lcup - scup;
        Ok(Self {
            lcup,
            scup,
            magnitude_sign: HtByteRange {
                offset: 0,
                len: magnitude_sign_len,
            },
            mel_vlc: HtByteRange {
                offset: magnitude_sign_len,
                len: scup,
            },
        })
    }

    /// Forward magnitude/sign byte range before the MEL/VLC trailer.
    pub fn magnitude_sign(self) -> HtByteRange {
        self.magnitude_sign
    }

    /// Combined MEL/VLC trailer byte range.
    pub fn mel_vlc(self) -> HtByteRange {
        self.mel_vlc
    }

    /// Borrow the forward magnitude/sign byte segment.
    pub fn magnitude_sign_bytes<'a>(self, bytes: &'a [u8]) -> Result<&'a [u8], HtLayoutError> {
        range_slice(bytes, self.magnitude_sign)
    }

    /// Borrow the combined MEL/VLC trailer byte segment.
    pub fn mel_vlc_bytes<'a>(self, bytes: &'a [u8]) -> Result<&'a [u8], HtLayoutError> {
        range_slice(bytes, self.mel_vlc)
    }

    /// Split cleanup-pass bytes into segment-level magnitude/sign and
    /// combined MEL/VLC views.
    pub fn split_segment<'a>(
        self,
        bytes: &'a [u8],
    ) -> Result<HtCleanupPassSegmentViews<'a>, HtLayoutError> {
        Ok(HtCleanupPassSegmentViews {
            magnitude_sign: self.magnitude_sign_bytes(bytes)?,
            mel_vlc: self.mel_vlc_bytes(bytes)?,
        })
    }
}

/// Borrowed byte views for one checked HT cleanup pass segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupPassSegmentViews<'a> {
    pub magnitude_sign: &'a [u8],
    pub mel_vlc: &'a [u8],
}

impl<'a> HtCleanupPassSegmentViews<'a> {
    /// Build the forward magnitude/sign, forward MEL, and reverse VLC cursor
    /// bundle for this cleanup pass segment.
    ///
    /// MEL decoding through the bundle follows ISO/IEC 15444-15:2019 |
    /// ITU-T T.814, 7.1.3: byte `Lcup-2` is read with its low nibble set, and
    /// reads beyond it see `0xFF` fill. The MEL cursor's bit counts cover only
    /// the stored bytes from `Pcup` to `Lcup-2`; fill bits are never counted.
    pub fn bit_cursors(self) -> Result<HtCleanupPassSegmentBitCursors<'a>, HtLayoutError> {
        if self.mel_vlc.len() < 2 {
            return Err(HtLayoutError::InvalidCleanupPassSegment {
                lcup: self.magnitude_sign.len() + self.mel_vlc.len(),
                scup: self.mel_vlc.len(),
            });
        }
        Ok(HtCleanupPassSegmentBitCursors {
            magnitude_sign: HtForwardBitCursor::new(self.magnitude_sign),
            mel: HtForwardBitCursor::new_cleanup_segment_mel(
                &self.mel_vlc[..self.mel_vlc.len() - 1],
            ),
            vlc: HtCleanupPassVlcReverseBitCursor::new(self.mel_vlc)?,
        })
    }
}

/// Bit cursors over one checked HT cleanup pass segment.
#[derive(Debug, Clone)]
pub struct HtCleanupPassSegmentBitCursors<'a> {
    pub magnitude_sign: HtForwardBitCursor<'a>,
    pub mel: HtForwardBitCursor<'a>,
    pub vlc: HtCleanupPassVlcReverseBitCursor<'a>,
}

impl HtCleanupPassSegmentBitCursors<'_> {
    /// Bit progress for the three physical cleanup-pass segment cursors.
    pub fn consumed_bits(&self) -> HtCleanupPassSegmentBitCounts {
        HtCleanupPassSegmentBitCounts {
            magnitude_sign: self.magnitude_sign.consumed_bits(),
            mel: self.mel.consumed_bits(),
            vlc: self.vlc.consumed_bits(),
        }
    }

    /// Remaining raw bits for the three physical cleanup-pass segment cursors.
    pub fn remaining_bits(&self) -> HtCleanupPassSegmentBitCounts {
        HtCleanupPassSegmentBitCounts {
            magnitude_sign: self.magnitude_sign.remaining_bits(),
            mel: self.mel.remaining_bits(),
            vlc: self.vlc.remaining_bits(),
        }
    }

    /// Byte-rounded progress for the three physical cleanup-pass segment
    /// cursors.
    pub fn consumed_bytes(&self) -> HtCleanupPassSegmentByteCounts {
        HtCleanupPassSegmentByteCounts {
            magnitude_sign: self.magnitude_sign.consumed_bytes(),
            mel: self.mel.consumed_bytes(),
            vlc: self.vlc.consumed_bytes(),
        }
    }

    /// Fully unread byte counts for the three physical cleanup-pass segment
    /// cursors.
    pub fn remaining_bytes(&self) -> HtCleanupPassSegmentByteCounts {
        HtCleanupPassSegmentByteCounts {
            magnitude_sign: self.magnitude_sign.remaining_bytes(),
            mel: self.mel.remaining_bytes(),
            vlc: self.vlc.remaining_bits() / 8,
        }
    }

    /// Byte-alignment state for the three physical cleanup-pass segment
    /// cursors.
    pub fn byte_alignment(&self) -> HtCleanupPassSegmentByteAlignment {
        HtCleanupPassSegmentByteAlignment {
            magnitude_sign: self.magnitude_sign.is_byte_aligned(),
            mel: self.mel.is_byte_aligned(),
            vlc: self.vlc.is_byte_aligned(),
        }
    }
}

/// Stable result envelope for focused checked/fast VLC reader benchmarks.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupReaderBenchResult {
    pub checksum: u64,
    pub read_count: usize,
    pub consumed_bits: usize,
}

/// Reusable word storage for focused pre-de-stuffed HT reader benchmarks.
#[doc(hidden)]
#[cfg(feature = "std")]
#[derive(Debug, Default)]
pub struct HtCleanupPredestuffBenchScratch {
    pub(crate) vlc_words: Vec<u64>,
    pub(crate) magnitude_sign_words: Vec<u64>,
}

#[doc(hidden)]
#[cfg(feature = "std")]
pub fn fast_vlc_reader_workload_for_bench(
    mel_vlc: &[u8],
    widths: &[u8],
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    fast_cleanup::benchmark_reads(mel_vlc, widths)
}

#[doc(hidden)]
#[cfg(feature = "std")]
pub fn predestuffed_vlc_reader_workload_for_bench(
    scratch: &mut HtCleanupPredestuffBenchScratch,
    mel_vlc: &[u8],
    widths: &[u8],
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    fast_cleanup::benchmark_predestuffed_vlc_reads(scratch, mel_vlc, widths)
}

#[doc(hidden)]
pub fn checked_vlc_reader_workload_for_bench(
    mel_vlc: &[u8],
    widths: &[u8],
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    let mut reader = HtCleanupPassVlcReverseBitCursor::new(mel_vlc)?;
    let mut checksum = 0_u64;
    for (index, &width) in widths.iter().enumerate() {
        let value = reader.read_required_vlc_lsb_bits(width)?;
        checksum = checksum.rotate_left(7) ^ u64::from(value) ^ index as u64;
    }
    Ok(HtCleanupReaderBenchResult {
        checksum,
        read_count: widths.len(),
        consumed_bits: reader.consumed_bits(),
    })
}

#[doc(hidden)]
#[cfg(feature = "std")]
pub fn fast_magsgn_reader_workload_for_bench(
    bytes: &[u8],
    widths: &[u8],
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    fast_cleanup::benchmark_magsgn_reads(bytes, widths)
}

#[doc(hidden)]
#[cfg(feature = "std")]
pub fn predestuffed_magsgn_reader_workload_for_bench(
    scratch: &mut HtCleanupPredestuffBenchScratch,
    bytes: &[u8],
    widths: &[u8],
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    fast_cleanup::benchmark_predestuffed_magsgn_reads(scratch, bytes, widths)
}

#[doc(hidden)]
pub fn checked_magsgn_reader_workload_for_bench(
    bytes: &[u8],
    widths: &[u8],
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    let mut reader = HtForwardBitCursor::new(bytes);
    let mut checksum = 0_u64;
    for (index, &width) in widths.iter().enumerate() {
        let value = reader.read_magnitude_sign_lsb_bits(width).ok_or(
            HtLayoutError::StreamBitReadUnavailable {
                stream: HtCleanupStreamKind::CleanupForward,
                requested_bits: usize::from(width),
                remaining_bits: reader.remaining_bits(),
            },
        )?;
        checksum = checksum.rotate_left(7) ^ u64::from(value) ^ index as u64;
    }
    Ok(HtCleanupReaderBenchResult {
        checksum,
        read_count: widths.len(),
        consumed_bits: reader.consumed_bits(),
    })
}

#[doc(hidden)]
#[cfg(feature = "std")]
pub fn fast_mel_reader_workload_for_bench(
    bytes: &[u8],
    event_count: usize,
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    fast_cleanup::benchmark_mel_events(bytes, event_count)
}

#[doc(hidden)]
pub fn checked_mel_reader_workload_for_bench(
    bytes: &[u8],
    event_count: usize,
) -> Result<HtCleanupReaderBenchResult, HtLayoutError> {
    let mut reader = HtForwardBitCursor::new(bytes);
    let mut state = HtMelEventState::new();
    let mut checksum = 0_u64;
    for index in 0..event_count {
        let event = state.decode_event_from_segment_mel(&mut reader)?;
        checksum = checksum.rotate_left(3) ^ u64::from(event == HtMelEvent::One) ^ index as u64;
    }
    Ok(HtCleanupReaderBenchResult {
        checksum,
        read_count: event_count,
        consumed_bits: reader.consumed_bits(),
    })
}

/// Reverse VLC bit cursor over the combined MEL/VLC cleanup-pass trailer.
///
/// The final cleanup-pass byte and the low nibble of the previous byte encode
/// `Scup`. VLC bits therefore start in the high nibble of the second-last
/// cleanup-pass byte and then continue backward through the combined MEL/VLC
/// region. This cursor enforces that bound; VLC bit unstuffing remains a later
/// reader layer.
#[derive(Debug, Clone)]
pub struct HtCleanupPassVlcReverseBitCursor<'a> {
    cursor: HtReverseBitCursor<'a>,
    bit_limit: usize,
    consumed_bits: usize,
    discarded_trailer_low_nibble: bool,
    vlc_order_previous_byte: Option<u8>,
    vlc_order_current_bits: u8,
    vlc_order_bits_remaining: u8,
}

impl<'a> HtCleanupPassVlcReverseBitCursor<'a> {
    /// Start reading bounded VLC bits from a combined MEL/VLC trailer.
    pub fn new(mel_vlc: &'a [u8]) -> Result<Self, HtLayoutError> {
        let scup = mel_vlc.len();
        if scup < 2 {
            return Err(HtLayoutError::InvalidCleanupPassSegment { lcup: scup, scup });
        }
        let byte_bits = checked_mul(scup - 2, 8)?;
        let bit_limit = checked_add(byte_bits, 4)?;
        Ok(Self {
            cursor: HtReverseBitCursor::new(&mel_vlc[..scup - 1]),
            bit_limit,
            consumed_bits: 0,
            discarded_trailer_low_nibble: false,
            vlc_order_previous_byte: None,
            vlc_order_current_bits: 0,
            vlc_order_bits_remaining: 0,
        })
    }

    /// Number of bounded VLC bits already consumed.
    pub fn consumed_bits(&self) -> usize {
        self.consumed_bits
    }

    /// Number of bounded VLC bits still available.
    pub fn remaining_bits(&self) -> usize {
        self.bit_limit.saturating_sub(self.consumed_bits())
    }

    /// Number of stream bytes touched by the bounded VLC cursor.
    pub fn consumed_bytes(&self) -> usize {
        self.cursor.consumed_bytes()
    }

    /// True when the next bounded VLC read starts at a byte boundary.
    pub fn is_byte_aligned(&self) -> bool {
        if self.consumed_bits == 4 && !self.discarded_trailer_low_nibble {
            true
        } else {
            self.cursor.is_byte_aligned()
        }
    }

    /// Return up to 32 required unstuffed VLC bits in VLC codeword order.
    ///
    /// The first returned bit occupies bit 0 of the result, matching the
    /// LSB-first VLC lookup order used by the prepared stream helpers.
    pub fn read_required_vlc_lsb_bits(&mut self, count: u8) -> Result<u32, HtLayoutError> {
        if count > 32 {
            return Err(HtLayoutError::StreamBitReadUnavailable {
                stream: HtCleanupStreamKind::Vlc,
                requested_bits: usize::from(count),
                remaining_bits: self.remaining_bits(),
            });
        }

        let mut next = self.clone();
        let value = next.read_vlc_lsb_bits_in_place(count)?;
        *self = next;
        Ok(value)
    }

    fn read_vlc_lsb_bits_in_place(&mut self, count: u8) -> Result<u32, HtLayoutError> {
        if count > 32 {
            return Err(HtLayoutError::StreamBitReadUnavailable {
                stream: HtCleanupStreamKind::Vlc,
                requested_bits: usize::from(count),
                remaining_bits: self.remaining_bits(),
            });
        }

        let mut value = 0_u32;
        let mut remaining = count;
        let mut shift = 0_u8;
        while remaining != 0 {
            if self.vlc_order_bits_remaining == 0 {
                let (bits, bit_count) = self.read_vlc_order_chunk()?;
                self.vlc_order_current_bits = bits;
                self.vlc_order_bits_remaining = bit_count;
            }
            let take = remaining.min(self.vlc_order_bits_remaining);
            let mask = low_bits_mask(take);
            value |= u32::from(self.vlc_order_current_bits & mask) << shift;
            self.vlc_order_current_bits = if take == 8 {
                0
            } else {
                self.vlc_order_current_bits >> take
            };
            self.vlc_order_bits_remaining -= take;
            remaining -= take;
            shift += take;
        }
        Ok(value)
    }

    /// Decode the HT cleanup UVLC value for an odd final single-quad group.
    ///
    /// The returned value follows the same convention as the paired UVLC
    /// helpers: a codeword without `u_off` contributes `u = 1`; otherwise the
    /// decoded UVLC suffix is offset by one before magnitude/sign decoding.
    pub fn decode_required_single_uvlc_value(
        &mut self,
        codeword: HtVlcQuadCodeword,
    ) -> Result<u16, HtLayoutError> {
        if !codeword.u_offset() {
            return Ok(1);
        }
        let mut next = self.clone();
        let mut consumed_bits = 0;
        let value = read_required_segment_vlc_uvlc_value(&mut next, &mut consumed_bits)? + 1;
        *self = next;
        Ok(value)
    }

    /// Decode and consume one HT cleanup VLC table word from this segment's
    /// reverse VLC stream.
    pub fn decode_required_vlc_quad_codeword(
        &mut self,
        table: HtVlcLookupTable<'_>,
        context: HtVlcContext,
        zero_context_mel_event: Option<bool>,
    ) -> Result<HtVlcQuadCodeword, HtLayoutError> {
        // A suppressed zero-context quad consumes no VLC bits. Do not require
        // lookahead bytes for syntax which the MEL event has already removed.
        if context.get() == 0 && zero_context_mel_event == Some(false) {
            return Ok(HtVlcQuadCodeword::ZERO);
        }
        let mut peek = self.clone();
        let mut codeword = match peek.read_vlc_lsb_bits_in_place(7) {
            Ok(prefix) => table.lookup(context, prefix as u8),
            Err(error @ HtLayoutError::StreamBitReadUnavailable { .. }) => {
                // A short final codeword need not have seven physical lookup
                // bits. Admit it only when every completion of the available
                // prefix selects the identical word and its actual syntax fits.
                // Consumption below still requires every real codeword bit.
                let mut short = self.clone();
                let mut prefix = 0_u8;
                let mut resolved = None;
                for bits in 1..=7 {
                    let Ok(bit) = short.read_vlc_lsb_bits_in_place(1) else {
                        break;
                    };
                    prefix |= (bit as u8) << (bits - 1);
                    let word = table.lookup(context, prefix);
                    if word.consumed_bits() <= bits
                        && (0..(1_u16 << (7 - bits))).all(|suffix| {
                            table.lookup(context, prefix | ((suffix as u8) << bits)) == word
                        })
                    {
                        resolved = Some(word);
                        break;
                    }
                }
                resolved.ok_or(error)?
            }
            Err(error) => return Err(error),
        };
        if context.get() == 0
            && let Some(mel_event) = zero_context_mel_event
        {
            codeword = codeword.gated_by_zero_context_mel_event(mel_event);
        }
        self.read_vlc_lsb_bits_in_place(codeword.consumed_bits())?;
        Ok(codeword)
    }

    fn read_one_bit(&mut self) -> Option<u8> {
        if self.remaining_bits() == 0 {
            return None;
        }
        if self.consumed_bits == 4 && !self.discarded_trailer_low_nibble {
            self.cursor.align_to_byte();
            self.discarded_trailer_low_nibble = true;
        }
        let bit = self.cursor.read_bit()?;
        self.consumed_bits += 1;
        Some(bit)
    }

    fn read_vlc_order_chunk(&mut self) -> Result<(u8, u8), HtLayoutError> {
        let consumed_before = self.consumed_bits();
        let needs_stuffed_bit = self.vlc_order_previous_byte.is_some_and(|byte| byte > 0x8f);
        let initial_trailer_nibble = self.consumed_bits == 0 && !self.discarded_trailer_low_nibble;
        let required_raw_bits = if initial_trailer_nibble { 4 } else { 8 };
        if self.remaining_bits() < required_raw_bits {
            return Err(HtLayoutError::StreamBitReadUnavailable {
                stream: HtCleanupStreamKind::Vlc,
                requested_bits: 8,
                remaining_bits: self.remaining_bits(),
            });
        }

        if initial_trailer_nibble {
            let mut nibble = 0_u8;
            for _ in 0..4 {
                let bit =
                    self.read_one_bit()
                        .ok_or_else(|| HtLayoutError::StreamBitReadUnavailable {
                            stream: HtCleanupStreamKind::Vlc,
                            requested_bits: 4,
                            remaining_bits: self.remaining_bits(),
                        })?;
                nibble = (nibble << 1) | bit;
            }
            self.vlc_order_previous_byte = Some(self.cursor.current | 0x0f);
            let bit_count = 4 - u8::from((nibble & 0x7) == 0x7);
            return Ok((nibble, bit_count));
        }

        let mut byte = 0_u8;
        for _ in 0..8 {
            let bit =
                self.read_one_bit()
                    .ok_or_else(|| HtLayoutError::StreamBitReadUnavailable {
                        stream: HtCleanupStreamKind::Vlc,
                        requested_bits: 8,
                        remaining_bits: self.remaining_bits(),
                    })?;
            byte = (byte << 1) | bit;
        }
        let bit_count = 8 - u8::from(needs_stuffed_bit && (byte & 0x7f) == 0x7f);
        if bit_count == 7 && (byte & 0x80) != 0 {
            return Err(HtLayoutError::StreamStuffedByteInvalid {
                stream: HtCleanupStreamKind::Vlc,
                byte,
                consumed_bits: consumed_before,
            });
        }
        self.vlc_order_previous_byte = Some(byte);
        Ok((byte, bit_count))
    }
}

/// Byte-stream partition used by the future HT cleanup decoder.
///
/// The HT block coder is not a classic Tier-1 MQ stream. Cleanup data is
/// organized as separate forward and reverse cleanup bytes plus MEL and VLC
/// side streams. This layout records those ranges without interpreting them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupStreamLayout {
    cleanup_forward: HtByteRange,
    cleanup_reverse: HtByteRange,
    mel: HtByteRange,
    vlc: HtByteRange,
    total_bytes: usize,
}

impl HtCleanupStreamLayout {
    /// Build a packed byte-stream layout from individual stream lengths.
    pub fn from_lengths(
        cleanup_forward_len: usize,
        cleanup_reverse_len: usize,
        mel_len: usize,
        vlc_len: usize,
    ) -> Result<Self, HtLayoutError> {
        let cleanup_forward = HtByteRange {
            offset: 0,
            len: cleanup_forward_len,
        };
        let cleanup_reverse_offset = checked_add(cleanup_forward.offset, cleanup_forward.len)?;
        let cleanup_reverse = HtByteRange {
            offset: cleanup_reverse_offset,
            len: cleanup_reverse_len,
        };
        let mel_offset = checked_add(cleanup_reverse.offset, cleanup_reverse.len)?;
        let mel = HtByteRange {
            offset: mel_offset,
            len: mel_len,
        };
        let vlc_offset = checked_add(mel.offset, mel.len)?;
        let vlc = HtByteRange {
            offset: vlc_offset,
            len: vlc_len,
        };
        let total_bytes = checked_add(vlc.offset, vlc.len)?;
        Ok(Self {
            cleanup_forward,
            cleanup_reverse,
            mel,
            vlc,
            total_bytes,
        })
    }

    /// Split caller-provided bytes into the separate HT cleanup streams.
    pub fn split_streams<'a>(
        self,
        bytes: &'a [u8],
    ) -> Result<HtCleanupStreamViews<'a>, HtLayoutError> {
        if bytes.len() < self.total_bytes {
            return Err(HtLayoutError::BufferTooSmall {
                required: self.total_bytes,
                actual: bytes.len(),
            });
        }
        Ok(HtCleanupStreamViews {
            cleanup_forward: range_slice(bytes, self.cleanup_forward)?,
            cleanup_reverse: range_slice(bytes, self.cleanup_reverse)?,
            mel: range_slice(bytes, self.mel)?,
            vlc: range_slice(bytes, self.vlc)?,
        })
    }
}

/// Immutable byte slices for one HT cleanup stream partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupStreamViews<'a> {
    pub cleanup_forward: &'a [u8],
    pub cleanup_reverse: &'a [u8],
    pub mel: &'a [u8],
    pub vlc: &'a [u8],
}

impl<'a> HtCleanupStreamViews<'a> {
    /// Build MSB-first bit cursors over the separate HT cleanup streams.
    ///
    /// This is still stream scaffolding, not MEL or VLC symbol decoding. The
    /// cursor directions mirror the byte-stream partition: forward cleanup,
    /// MEL, and VLC bits advance from the front, while reverse cleanup bits
    /// advance from the last stream byte toward the first.
    pub fn bit_cursors(self) -> HtCleanupStreamBitCursors<'a> {
        HtCleanupStreamBitCursors {
            cleanup_forward: HtForwardBitCursor::new(self.cleanup_forward),
            cleanup_reverse: HtReverseBitCursor::new(self.cleanup_reverse),
            mel: HtForwardBitCursor::new(self.mel),
            vlc: HtForwardBitCursor::new(self.vlc),
        }
    }
}

/// MSB-first bit cursors over one partitioned HT cleanup stream buffer.
#[derive(Debug, Clone)]
pub struct HtCleanupStreamBitCursors<'a> {
    pub cleanup_forward: HtForwardBitCursor<'a>,
    pub cleanup_reverse: HtReverseBitCursor<'a>,
    pub mel: HtForwardBitCursor<'a>,
    pub vlc: HtForwardBitCursor<'a>,
}

const HT_MEL_EXPONENTS: [u8; 13] = [0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5];
const HT_VLC_LOOKUP_CONTEXT_COUNT: usize = 8;
const HT_VLC_LOOKUP_PREFIX_COUNT: usize = 128;
const HT_VLC_LOOKUP_ENTRY_COUNT: usize = HT_VLC_LOOKUP_CONTEXT_COUNT * HT_VLC_LOOKUP_PREFIX_COUNT;

/// One decoded HTJ2K MEL run event.
///
/// `zero_events` is the number of consecutive zero events represented by the
/// codeword. When `terminates_with_one` is true, those zeros are followed by a
/// one event. When it is false, the run consumes the whole current threshold
/// without a terminating one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtMelRun {
    pub zero_events: u8,
    pub terminates_with_one: bool,
}

/// Boolean MEL event decoded from the HT cleanup MEL run stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtMelEvent {
    Zero,
    One,
}

/// Reusable MEL event-expansion state independent of a temporary cursor borrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtMelEventState {
    run_state: u8,
    pending_zero_events: u8,
    pending_one_event: bool,
}

impl HtMelEventState {
    /// Initial adaptive MEL event state.
    pub const fn new() -> Self {
        Self {
            run_state: 0,
            pending_zero_events: 0,
            pending_one_event: false,
        }
    }

    /// Decode the next boolean MEL event from a segment-level forward MEL
    /// cursor.
    pub fn decode_event_from_segment_mel(
        &mut self,
        mel: &mut HtForwardBitCursor<'_>,
    ) -> Result<HtMelEvent, HtLayoutError> {
        if self.pending_zero_events != 0 {
            self.pending_zero_events -= 1;
            return Ok(HtMelEvent::Zero);
        }
        if self.pending_one_event {
            self.pending_one_event = false;
            return Ok(HtMelEvent::One);
        }

        let run = decode_required_mel_run_from_segment_cursor(mel, &mut self.run_state)?;
        self.pending_zero_events = run.zero_events;
        self.pending_one_event = run.terminates_with_one;
        self.decode_event_from_segment_mel(mel)
    }

    fn decode_zero_context_event_for_segment(
        &mut self,
        cursors: &mut HtCleanupPassSegmentBitCursors<'_>,
        context: HtVlcContext,
    ) -> Result<Option<bool>, HtLayoutError> {
        if context.get() == 0 {
            Ok(Some(
                self.decode_event_from_segment_mel(&mut cursors.mel)? == HtMelEvent::One,
            ))
        } else {
            Ok(None)
        }
    }
}

impl Default for HtMelEventState {
    fn default() -> Self {
        Self::new()
    }
}

/// Initial-line HT cleanup UVLC mode for one adjacent quad pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtVlcInitialUvlcMode {
    /// Neither quad has `u_off` set; no UVLC bits are consumed.
    BothZero,
    /// The first quad has `u_off` set.
    FirstUsesUvlc,
    /// The second quad has `u_off` set.
    SecondUsesUvlc,
    /// Both quads have `u_off` set; the MEL event selects mode 3 or 4.
    BothUseUvlc { mel_event: bool },
}

impl HtVlcInitialUvlcMode {
    /// Build the initial-line mode from the two VLC table `u_off` bits and
    /// the MEL event consumed when both offsets are set.
    pub const fn from_u_offsets(first: bool, second: bool, mel_event: bool) -> Self {
        match (first, second) {
            (false, false) => Self::BothZero,
            (true, false) => Self::FirstUsesUvlc,
            (false, true) => Self::SecondUsesUvlc,
            (true, true) => Self::BothUseUvlc { mel_event },
        }
    }
}

/// Non-initial-line HT cleanup UVLC mode for one adjacent quad pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtVlcNonInitialUvlcMode {
    /// Neither quad has `u_off` set; no UVLC bits are consumed.
    BothZero,
    /// The first quad has `u_off` set.
    FirstUsesUvlc,
    /// The second quad has `u_off` set.
    SecondUsesUvlc,
    /// Both quads have `u_off` set.
    BothUseUvlc,
}

impl HtVlcNonInitialUvlcMode {
    /// Build the non-initial-line mode from the two VLC table `u_off` bits.
    pub const fn from_u_offsets(first: bool, second: bool) -> Self {
        match (first, second) {
            (false, false) => Self::BothZero,
            (true, false) => Self::FirstUsesUvlc,
            (false, true) => Self::SecondUsesUvlc,
            (true, true) => Self::BothUseUvlc,
        }
    }
}

/// Decoded HT cleanup UVLC pair for two adjacent quads.
///
/// The returned values match the HT cleanup decoder convention: they already
/// include the line-dependent kappa contribution used before magnitude/sign
/// decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcUvlcPair {
    pub first: u16,
    pub second: u16,
    pub consumed_bits: u8,
}

/// Line-dependent UVLC mode selector for one adjacent VLC quad pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtVlcQuadPairUvlcMode {
    /// Initial cleanup line. When both quads set `u_off`, the supplied MEL
    /// event selects the initial-line mode.
    Initial { both_offsets_mel_event: bool },
    /// Non-initial cleanup line.
    NonInitial,
}

impl HtVlcQuadPairUvlcMode {
    fn decode_from_segment_cursor(
        self,
        cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
        first_codeword: HtVlcQuadCodeword,
        second_codeword: HtVlcQuadCodeword,
    ) -> Result<HtVlcUvlcPair, HtLayoutError> {
        match self {
            Self::Initial {
                both_offsets_mel_event,
            } => decode_required_initial_uvlc_pair_from_segment_cursor(
                cursor,
                HtVlcInitialUvlcMode::from_u_offsets(
                    first_codeword.u_offset(),
                    second_codeword.u_offset(),
                    both_offsets_mel_event,
                ),
            ),
            Self::NonInitial => decode_required_noninitial_uvlc_pair_from_segment_cursor(
                cursor,
                HtVlcNonInitialUvlcMode::from_u_offsets(
                    first_codeword.u_offset(),
                    second_codeword.u_offset(),
                ),
            ),
        }
    }
}

/// HT cleanup VLC context index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcContext(u8);

impl HtVlcContext {
    pub const MAX: u8 = 7;

    /// Build a VLC context index in the HT table domain.
    pub const fn new(context: u8) -> Option<Self> {
        if context <= Self::MAX {
            Some(Self(context))
        } else {
            None
        }
    }

    /// Raw context index.
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// Line kind used by HT cleanup VLC context progression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtVlcContextProgressionMode {
    Initial,
    NonInitial,
}

/// Reusable context-progression state for HT cleanup VLC table lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcContextProgression {
    mode: HtVlcContextProgressionMode,
    next_context: HtVlcContext,
}

impl HtVlcContextProgression {
    /// Initial-line context progression starts at zero context.
    pub const fn initial() -> Self {
        Self {
            mode: HtVlcContextProgressionMode::Initial,
            next_context: HtVlcContext(0),
        }
    }

    /// Non-initial-line context progression starts from caller-supplied
    /// west/south-west context.
    pub const fn non_initial(next_context: HtVlcContext) -> Self {
        Self {
            mode: HtVlcContextProgressionMode::NonInitial,
            next_context,
        }
    }

    /// Current progression mode.
    pub const fn mode(self) -> HtVlcContextProgressionMode {
        self.mode
    }

    /// Built-in standard VLC table kind for this progression mode.
    pub const fn standard_table_kind(self) -> HtVlcStandardTableKind {
        match self.mode {
            HtVlcContextProgressionMode::Initial => HtVlcStandardTableKind::Initial,
            HtVlcContextProgressionMode::NonInitial => HtVlcStandardTableKind::NonInitial,
        }
    }

    /// Built-in standard VLC lookup table for this progression mode.
    pub const fn standard_lookup_table(self) -> HtVlcLookupTable<'static> {
        ht_vlc_standard_lookup_table(self.standard_table_kind())
    }

    /// Context to use for the next VLC table lookup.
    pub const fn next_context(self) -> HtVlcContext {
        self.next_context
    }

    fn advance_with_codeword(&mut self, codeword: HtVlcQuadCodeword) {
        self.next_context = match self.mode {
            HtVlcContextProgressionMode::Initial => HtVlcContext(codeword.next_initial_context()),
            HtVlcContextProgressionMode::NonInitial => {
                HtVlcContext(codeword.next_noninitial_west_context())
            }
        };
    }

    fn uvlc_mode_for_segment_pair(
        self,
        cursors: &mut HtCleanupPassSegmentBitCursors<'_>,
        mel_state: &mut HtMelEventState,
        first_codeword: HtVlcQuadCodeword,
        second_codeword: HtVlcQuadCodeword,
    ) -> Result<HtVlcQuadPairUvlcMode, HtLayoutError> {
        match self.mode {
            HtVlcContextProgressionMode::Initial => {
                let both_offsets_mel_event = if first_codeword.u_offset()
                    && second_codeword.u_offset()
                {
                    mel_state.decode_event_from_segment_mel(&mut cursors.mel)? == HtMelEvent::One
                } else {
                    false
                };
                Ok(HtVlcQuadPairUvlcMode::Initial {
                    both_offsets_mel_event,
                })
            }
            HtVlcContextProgressionMode::NonInitial => Ok(HtVlcQuadPairUvlcMode::NonInitial),
        }
    }
}

/// Borrowed HT cleanup VLC lookup table.
#[derive(Debug, Clone, Copy)]
pub struct HtVlcLookupTable<'a> {
    words: &'a [u16; HT_VLC_LOOKUP_ENTRY_COUNT],
}

impl<'a> HtVlcLookupTable<'a> {
    pub const PREFIX_COUNT: usize = HT_VLC_LOOKUP_PREFIX_COUNT;

    /// Borrow a complete HT cleanup VLC lookup table.
    pub const fn new(words: &'a [u16; HT_VLC_LOOKUP_ENTRY_COUNT]) -> Self {
        Self { words }
    }

    /// Return the decoded table word for a checked context and seven-bit VLC
    /// prefix.
    pub fn lookup(self, context: HtVlcContext, prefix_bits: u8) -> HtVlcQuadCodeword {
        let index = Self::index(context, prefix_bits);
        HtVlcQuadCodeword::from_table_word(self.words[index])
    }

    /// Table index for a checked context and seven-bit VLC prefix.
    pub fn index(context: HtVlcContext, prefix_bits: u8) -> usize {
        usize::from(context.get() & HtVlcContext::MAX) * Self::PREFIX_COUNT
            + usize::from(prefix_bits & 0x7f)
    }
}

/// One coefficient's quad-local flags decoded from an HT cleanup VLC table
/// word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadCoefficientFlags {
    pub significant: bool,
    pub embedded_magnitude_bit: bool,
    pub magnitude_exponent_reduction: bool,
}

/// Per-coefficient work item derived from one decoded HT cleanup VLC table
/// word before magnitude/sign bits are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadCoefficientDecodePlan {
    pub position: HtCoefficientPosition,
    pub significant: bool,
    pub magnitude_sign_bits: u16,
    pub embedded_magnitude_bit: bool,
    pub magnitude_exponent_reduction: bool,
}

/// Validated decoded HT cleanup syntax for one quad before MagSgn bits are
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadCleanupSyntax {
    group: HtQuadGroup,
    codeword: HtVlcQuadCodeword,
    u_value: u16,
}

impl HtVlcQuadCleanupSyntax {
    /// Bundle one decoded VLC codeword, its UVLC-derived `u` value, and the
    /// quad geometry it applies to.
    ///
    /// Returns `None` if the codeword marks a cropped/padding coefficient
    /// significant. Per-coefficient exponent checks are deferred to
    /// [`Self::decode_plans_into`], where `u` is combined with each
    /// coefficient's exponent-reduction flag.
    pub fn new(group: HtQuadGroup, codeword: HtVlcQuadCodeword, u_value: u16) -> Option<Self> {
        if (u16::from(codeword.significance_bits()) & !group.present_mask()) != 0 {
            return None;
        }
        Some(Self {
            group,
            codeword,
            u_value,
        })
    }

    /// Fill caller-owned MagSgn read plans for this decoded quad.
    ///
    /// Returns `Ok(None)` when `u` is too small for a coefficient's
    /// exponent-reduction flag.
    pub fn decode_plans_into(
        self,
        output: &mut [HtVlcQuadCoefficientDecodePlan],
    ) -> Result<Option<usize>, HtLayoutError> {
        self.codeword
            .decode_plans_for_quad(self.group, self.u_value, output)
    }
}

/// Coefficient-local cleanup output with the original checked `u16` storage.
pub type HtVlcCleanupCoefficientOutput = HtVlcCleanupCoefficientOutputWithMagnitude<u16>;

/// Coefficient-local output read from a VLC cleanup decode plan and the
/// magnitude/sign stream.
/// Explicitly select `u32` for up to 18 magnitude/sign bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcCleanupCoefficientOutputWithMagnitude<M> {
    pub position: HtCoefficientPosition,
    pub significant: bool,
    pub magnitude_sign_bits: u16,
    pub magnitude_sign_value: M,
    pub embedded_magnitude_bit: bool,
    pub magnitude_exponent_reduction: bool,
}

/// Caller-supplied per-quad side bits needed to adapt VLC cleanup output into
/// the shared cleanup-symbol handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadCleanupSideBits {
    pub gt1_bits: u16,
    pub refinement_bits: u16,
}

/// Summary returned after a staged HT cleanup VLC quad pair is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadPairCleanupDecode {
    pub first_codeword: HtVlcQuadCodeword,
    pub second_codeword: HtVlcQuadCodeword,
    pub uvlc_pair: HtVlcUvlcPair,
    pub first_symbol_count: usize,
    pub second_symbol_count: usize,
}

/// Consumed or remaining side-input item counts for stateful HT cleanup VLC
/// traversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcLinePairCleanupSideInputCounts {
    pub quad_side_bits: usize,
    pub odd_tail_u_values: usize,
}

/// Decoded real VLC cleanup-output prefixes plus segment traversal progress.
///
/// This is the reusable-storage handoff for the real Part 15 cleanup first
/// stage: standard-table VLC, MEL, UVLC, and MagSgn parsing fill a
/// traversal-order `HtVlcCleanupCoefficientOutput` prefix, but coefficient
/// materialization remains a separate checked step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcCleanupOutputDecodeOutcome<'a> {
    scratch_layout: HtBlockScratchLayout,
    progress: HtVlcBlockCleanupSegmentProgress,
    outputs: &'a [HtVlcCleanupCoefficientOutput],
}

impl<'a> HtVlcCleanupOutputDecodeOutcome<'a> {
    #[cfg(feature = "std")]
    fn new(
        scratch_layout: HtBlockScratchLayout,
        progress: HtVlcBlockCleanupSegmentProgress,
        outputs: &'a [HtVlcCleanupCoefficientOutput],
    ) -> Result<Self, HtLayoutError> {
        progress.check_complete_for_block(scratch_layout.block())?;
        progress.check_output_count(outputs)?;
        Ok(Self {
            scratch_layout,
            progress,
            outputs,
        })
    }

    /// Active block layout covered by these decoded cleanup outputs.
    pub fn block(self) -> HtBlockLayout {
        self.scratch_layout.block()
    }

    /// Active traversal-order VLC cleanup-output prefix.
    pub fn outputs(self) -> &'a [HtVlcCleanupCoefficientOutput] {
        self.outputs
    }
}

/// Summary for one line-pair VLC traversal step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtVlcLinePairCleanupStepDecode {
    Pair(HtVlcQuadPairCleanupDecode),
    Single { symbol_count: usize },
}

impl HtVlcLinePairCleanupStepDecode {
    /// Number of cleanup-symbol outputs applied by this traversal step.
    pub const fn symbol_count(self) -> usize {
        match self {
            Self::Pair(decode) => decode.first_symbol_count + decode.second_symbol_count,
            Self::Single { symbol_count } => symbol_count,
        }
    }
}

/// Summary returned after a scoped line-pair VLC traversal applies all steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcLinePairCleanupDecode {
    pub step_count: usize,
    pub symbol_count: usize,
}

/// Summary returned after a block-level VLC cleanup traversal applies all
/// line-pairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcBlockCleanupDecode {
    pub line_pair_count: usize,
    pub step_count: usize,
    pub symbol_count: usize,
}

/// Per-cursor bit accounting for one physical HT cleanup-pass segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupPassSegmentBitCounts {
    pub magnitude_sign: usize,
    pub mel: usize,
    pub vlc: usize,
}

/// Per-cursor byte accounting for one physical HT cleanup-pass segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupPassSegmentByteCounts {
    pub magnitude_sign: usize,
    pub mel: usize,
    pub vlc: usize,
}

/// Per-cursor byte-alignment state for one physical HT cleanup-pass segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupPassSegmentByteAlignment {
    pub magnitude_sign: bool,
    pub mel: bool,
    pub vlc: bool,
}

/// Progress snapshot returned after a block-level VLC cleanup traversal over
/// real cleanup-pass segment cursors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcBlockCleanupSegmentProgress {
    pub decode: HtVlcBlockCleanupDecode,
    pub consumed_bits: HtCleanupPassSegmentBitCounts,
    pub remaining_bits: HtCleanupPassSegmentBitCounts,
    pub consumed_bytes: HtCleanupPassSegmentByteCounts,
    pub remaining_bytes: HtCleanupPassSegmentByteCounts,
    pub byte_alignment: HtCleanupPassSegmentByteAlignment,
    pub side_input_consumed: HtVlcLinePairCleanupSideInputCounts,
    pub side_input_remaining: HtVlcLinePairCleanupSideInputCounts,
}

impl HtVlcBlockCleanupSegmentProgress {
    /// Validate that a direct VLC cleanup-output prefix contains exactly the
    /// number of coefficient outputs produced by this segment traversal.
    pub fn check_output_count(
        self,
        outputs: &[HtVlcCleanupCoefficientOutput],
    ) -> Result<(), HtLayoutError> {
        let required = self.decode.symbol_count;
        let actual = outputs.len();
        if actual != required {
            return Err(HtLayoutError::VlcCleanupOutputCountMismatch { required, actual });
        }
        Ok(())
    }

    /// Validate that segment traversal produced one cleanup output per real
    /// coefficient in the active block.
    pub fn check_complete_for_block(self, block: HtBlockLayout) -> Result<(), HtLayoutError> {
        let required = block.dimensions().coefficient_count();
        let actual = self.decode.symbol_count;
        if actual != required {
            return Err(HtLayoutError::VlcCleanupOutputCountMismatch { required, actual });
        }
        Ok(())
    }
}

/// Completed row-major materialization summary for decoded VLC cleanup outputs.
///
/// The output count is the traversal-order VLC cleanup-output prefix consumed
/// by the materializer. The coefficient count is the target row-major
/// coefficient plane length for the active block. A successful materialization
/// has already validated that both counts match and that the cleanup bitplane
/// is supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcCleanupOutputMaterializationProgress {
    /// Active HT block layout that was materialized.
    pub block: HtBlockLayout,
    /// Traversal-order cleanup-output items consumed.
    pub output_count: usize,
    /// Row-major coefficient slots covered by this block.
    pub coefficient_count: usize,
    /// Packet missing-MSBS value used to derive the cleanup bitplane.
    pub missing_most_significant_bitplanes: u8,
    /// Derived HT cleanup bitplane used for coefficient reconstruction.
    pub cleanup_bitplane: u8,
}

fn ht_cleanup_quad_context(
    progression: HtVlcContextProgression,
    quad_column: usize,
    south_predictors: Option<&[u32]>,
) -> Result<HtVlcContext, HtLayoutError> {
    let west = progression.next_context().get();
    let Some(south_predictors) = south_predictors else {
        return Ok(HtVlcContext(west));
    };
    let south_west = *south_predictors
        .get(quad_column)
        .ok_or(HtLayoutError::SizeOverflow)?;
    let south_east = *south_predictors
        .get(quad_column + 1)
        .ok_or(HtLayoutError::SizeOverflow)?;
    let context = west | u8::from(south_west != 0) | (u8::from(south_east != 0) << 2);
    HtVlcContext::new(context).ok_or(HtLayoutError::SizeOverflow)
}

fn ht_cleanup_quad_kappa(
    codeword: HtVlcQuadCodeword,
    quad_column: usize,
    south_predictors: Option<&[u32]>,
) -> Result<u8, HtLayoutError> {
    let Some(south_predictors) = south_predictors else {
        return Ok(1);
    };
    if codeword.significance_bits().count_ones() <= 1 {
        return Ok(1);
    }
    let south_west = *south_predictors
        .get(quad_column)
        .ok_or(HtLayoutError::SizeOverflow)?;
    let south_east = *south_predictors
        .get(quad_column + 1)
        .ok_or(HtLayoutError::SizeOverflow)?;
    let predictor = south_west | south_east | 2;
    Ok((u32::BITS - 1 - predictor.leading_zeros()).max(1) as u8)
}

#[cfg(feature = "std")]
#[inline(always)]
fn ht_cleanup_full_quad_context(
    progression: HtVlcContextProgression,
    south_west: u32,
    south_east: u32,
) -> HtVlcContext {
    let context = progression.next_context().get()
        | u8::from(south_west != 0)
        | (u8::from(south_east != 0) << 2);
    debug_assert!(context <= HtVlcContext::MAX);
    HtVlcContext(context)
}

#[cfg(feature = "std")]
#[inline(always)]
fn ht_cleanup_full_quad_kappa(codeword: HtVlcQuadCodeword, south_west: u32, south_east: u32) -> u8 {
    if codeword.significance_bits().count_ones() <= 1 {
        return 1;
    }
    let predictor = south_west | south_east | 2;
    (u32::BITS - 1 - predictor.leading_zeros()).max(1) as u8
}

fn rebuild_ht_cleanup_south_predictors<M: HtCleanupMagnitude>(
    south_predictors: &mut [u32],
    outputs: &[HtVlcCleanupCoefficientOutputWithMagnitude<M>],
) -> Result<(), HtLayoutError> {
    south_predictors.fill(0);
    for output in outputs {
        let slot = output.position.quad_slot();
        if !matches!(slot, 1 | 3) || !output.significant {
            continue;
        }
        if output.magnitude_sign_bits > M::MAX_BITS {
            return Err(HtLayoutError::SizeOverflow);
        }
        let explicit_mask = (1_u32 << output.magnitude_sign_bits) - 1;
        let mut predictor = output.magnitude_sign_value.into() & explicit_mask;
        predictor |= u32::from(output.embedded_magnitude_bit)
            .checked_shl(u32::from(output.magnitude_sign_bits))
            .ok_or(HtLayoutError::SizeOverflow)?;
        predictor |= 1;

        let boundary = output.position.quad_column + usize::from(slot == 3);
        let target = south_predictors
            .get_mut(boundary)
            .ok_or(HtLayoutError::SizeOverflow)?;
        *target |= predictor;
    }
    Ok(())
}

#[cfg(feature = "std")]
const HT_DIRECT_SCALAR_SOUTH_PREDICTOR_CAPACITY: usize = 514;
#[cfg(feature = "std")]
const HT_DIRECT_SCALAR_64_WIDE_SOUTH_PREDICTOR_CAPACITY: usize = 33;

#[cfg(feature = "std")]
impl HtBlockLayout {
    /// Decode a prepared block's cleanup pass straight into `i32`
    /// coefficients with the scalar readers. A full octet whose explicit
    /// magnitude bits could carry a cleanup magnitude past the `i32`
    /// coefficient store is an error instead of being reconstructed. The full-octet materialisers wrap such a
    /// magnitude rather than refuse it; the per-quad path already refuses
    /// it. A magnitude of exactly one more than the store holds can still
    /// wrap, to a coefficient of `1 << (cleanup_bitplane - 1)`, which no
    /// significant sample has, so a caller that needs every overflow refused
    /// also refuses that value.
    pub(crate) fn try_decode_vlc_cleanup_segment_groups_direct_scalar_checked(
        self,
        prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
        missing_most_significant_bitplanes: u8,
        output: &mut [i32],
    ) -> Result<
        Option<(
            HtVlcBlockCleanupSegmentProgress,
            HtVlcCleanupOutputMaterializationProgress,
        )>,
        HtLayoutError,
    > {
        self.try_decode_vlc_cleanup_segment_groups_direct_scalar_with::<true>(
            prepared,
            missing_most_significant_bitplanes,
            output,
        )
    }

    #[inline(always)]
    fn try_decode_vlc_cleanup_segment_groups_direct_scalar_with<const CHECKED: bool>(
        self,
        prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
        missing_most_significant_bitplanes: u8,
        output: &mut [i32],
    ) -> Result<
        Option<(
            HtVlcBlockCleanupSegmentProgress,
            HtVlcCleanupOutputMaterializationProgress,
        )>,
        HtLayoutError,
    > {
        let required = self.dimensions().coefficient_count();
        if output.len() < required {
            return Err(HtLayoutError::BufferTooSmall {
                required,
                actual: output.len(),
            });
        }
        let predictor_count = self
            .quad_columns()
            .checked_add(1)
            .ok_or(HtLayoutError::SizeOverflow)?;
        if predictor_count > HT_DIRECT_SCALAR_SOUTH_PREDICTOR_CAPACITY {
            return Ok(None);
        }
        let cleanup_bitplane =
            cleanup_bitplane_from_missing_msbs(missing_most_significant_bitplanes)?;

        if predictor_count <= HT_DIRECT_SCALAR_64_WIDE_SOUTH_PREDICTOR_CAPACITY {
            return self
                .try_decode_vlc_cleanup_segment_groups_direct_scalar_with_predictor_capacity::<
                    HT_DIRECT_SCALAR_64_WIDE_SOUTH_PREDICTOR_CAPACITY,
                    CHECKED,
                >(
                    prepared,
                    missing_most_significant_bitplanes,
                    cleanup_bitplane,
                    required,
                    predictor_count,
                    output,
                );
        }
        self.try_decode_vlc_cleanup_segment_groups_direct_scalar_with_predictor_capacity::<
            HT_DIRECT_SCALAR_SOUTH_PREDICTOR_CAPACITY,
            CHECKED,
        >(
            prepared,
            missing_most_significant_bitplanes,
            cleanup_bitplane,
            required,
            predictor_count,
            output,
        )
    }

    #[inline(never)]
    fn try_decode_vlc_cleanup_segment_groups_direct_scalar_with_predictor_capacity<
        const PREDICTOR_CAPACITY: usize,
        const CHECKED: bool,
    >(
        self,
        prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
        missing_most_significant_bitplanes: u8,
        cleanup_bitplane: u8,
        required: usize,
        predictor_count: usize,
        output: &mut [i32],
    ) -> Result<
        Option<(
            HtVlcBlockCleanupSegmentProgress,
            HtVlcCleanupOutputMaterializationProgress,
        )>,
        HtLayoutError,
    > {
        debug_assert!(predictor_count <= PREDICTOR_CAPACITY);
        let mut south_predictor_storage = [0_u32; PREDICTOR_CAPACITY];
        let mut next_south_predictor_storage = [0_u32; PREDICTOR_CAPACITY];
        let mut south_predictors = &mut south_predictor_storage;
        let mut next_south_predictors = &mut next_south_predictor_storage;
        let width = usize::from(self.dimensions().width());
        let height = usize::from(self.dimensions().height());
        // The prepared full-octet materialiser is limited to 16 explicit
        // MagSgn bits per coefficient. Subband depths of 16 and 17 can require
        // a 17- or 18-bit explicit value, so they remain on the project-authored
        // per-quad scalar path below.
        let full_octets =
            width % 4 == 0 && height % 2 == 0 && missing_most_significant_bitplanes < 15;
        let mut summary = HtVlcBlockCleanupDecode {
            line_pair_count: 0,
            step_count: 0,
            symbol_count: 0,
        };

        if full_octets {
            summary = decode_vlc_cleanup_full_octets_direct_scalar::<CHECKED>(
                self,
                prepared,
                cleanup_bitplane,
                predictor_count,
                output,
                &mut south_predictors[..predictor_count],
                &mut next_south_predictors[..predictor_count],
            )?;
            if summary.symbol_count != required {
                return Err(HtLayoutError::VlcCleanupOutputCountMismatch {
                    required,
                    actual: summary.symbol_count,
                });
            }
            let side_input_counts = HtVlcLinePairCleanupSideInputCounts {
                quad_side_bits: 0,
                odd_tail_u_values: 0,
            };
            let progress = HtVlcBlockCleanupSegmentProgress {
                decode: summary,
                consumed_bits: prepared.consumed_bits(),
                remaining_bits: prepared.remaining_bits(),
                consumed_bytes: prepared.consumed_bytes(),
                remaining_bytes: prepared.remaining_bytes(),
                byte_alignment: prepared.byte_alignment(),
                side_input_consumed: side_input_counts,
                side_input_remaining: side_input_counts,
            };
            let materialization = HtVlcCleanupOutputMaterializationProgress {
                block: self,
                output_count: required,
                coefficient_count: required,
                missing_most_significant_bitplanes,
                cleanup_bitplane,
            };
            return Ok(Some((progress, materialization)));
        }

        for line_pair in 0..self.line_pair_count() {
            next_south_predictors[..predictor_count].fill(0);
            let previous_south = (line_pair != 0).then_some(&south_predictors[..predictor_count]);
            let mut progression = if line_pair == 0 {
                HtVlcContextProgression::initial()
            } else {
                HtVlcContextProgression::non_initial(HtVlcContext(0))
            };
            let table = progression.standard_lookup_table();
            let mut quad_column = 0;
            while quad_column < self.quad_columns() {
                let first_context =
                    ht_cleanup_quad_context(progression, quad_column, previous_south)?;
                let first_mel_event =
                    fast_cleanup::decode_zero_context_event(&mut prepared.mel, first_context)?;
                let first_codeword =
                    prepared
                        .vlc
                        .decode_codeword(table, first_context, first_mel_event)?;
                progression.advance_with_codeword(first_codeword);
                let first_kappa =
                    ht_cleanup_quad_kappa(first_codeword, quad_column, previous_south)?;

                if quad_column + 1 < self.quad_columns() {
                    let second_quad_column = quad_column + 1;
                    let second_context =
                        ht_cleanup_quad_context(progression, second_quad_column, previous_south)?;
                    let second_mel_event =
                        fast_cleanup::decode_zero_context_event(&mut prepared.mel, second_context)?;
                    let second_codeword =
                        prepared
                            .vlc
                            .decode_codeword(table, second_context, second_mel_event)?;
                    progression.advance_with_codeword(second_codeword);
                    let second_kappa =
                        ht_cleanup_quad_kappa(second_codeword, second_quad_column, previous_south)?;

                    let mut uvlc_pair = fast_cleanup::decode_uvlc_pair(
                        &mut prepared.vlc,
                        progression.mode(),
                        &mut prepared.mel,
                        first_codeword,
                        second_codeword,
                    )?;
                    uvlc_pair.first = uvlc_pair
                        .first
                        .checked_add(u16::from(first_kappa - 1))
                        .ok_or(HtLayoutError::SizeOverflow)?;
                    uvlc_pair.second = uvlc_pair
                        .second
                        .checked_add(u16::from(second_kappa - 1))
                        .ok_or(HtLayoutError::SizeOverflow)?;

                    let Some(first_count) = decode_vlc_cleanup_quad_direct_scalar(
                        &mut prepared.magnitude_sign,
                        first_codeword,
                        uvlc_pair.first,
                        width,
                        height,
                        line_pair,
                        quad_column,
                        cleanup_bitplane,
                        output,
                        &mut next_south_predictors[..predictor_count],
                    )?
                    else {
                        return Ok(None);
                    };
                    let Some(second_count) = decode_vlc_cleanup_quad_direct_scalar(
                        &mut prepared.magnitude_sign,
                        second_codeword,
                        uvlc_pair.second,
                        width,
                        height,
                        line_pair,
                        second_quad_column,
                        cleanup_bitplane,
                        output,
                        &mut next_south_predictors[..predictor_count],
                    )?
                    else {
                        return Ok(None);
                    };
                    summary.symbol_count = summary
                        .symbol_count
                        .checked_add(first_count + second_count)
                        .ok_or(HtLayoutError::SizeOverflow)?;
                    quad_column += 2;
                } else {
                    let u_value = prepared
                        .vlc
                        .decode_single_uvlc(first_codeword)?
                        .checked_add(u16::from(first_kappa - 1))
                        .ok_or(HtLayoutError::SizeOverflow)?;
                    let Some(count) = decode_vlc_cleanup_quad_direct_scalar(
                        &mut prepared.magnitude_sign,
                        first_codeword,
                        u_value,
                        width,
                        height,
                        line_pair,
                        quad_column,
                        cleanup_bitplane,
                        output,
                        &mut next_south_predictors[..predictor_count],
                    )?
                    else {
                        return Ok(None);
                    };
                    summary.symbol_count = summary
                        .symbol_count
                        .checked_add(count)
                        .ok_or(HtLayoutError::SizeOverflow)?;
                    quad_column += 1;
                }
                summary.step_count = summary
                    .step_count
                    .checked_add(1)
                    .ok_or(HtLayoutError::SizeOverflow)?;
            }

            summary.line_pair_count = summary
                .line_pair_count
                .checked_add(1)
                .ok_or(HtLayoutError::SizeOverflow)?;
            core::mem::swap(&mut south_predictors, &mut next_south_predictors);
        }

        if summary.symbol_count != required {
            return Err(HtLayoutError::VlcCleanupOutputCountMismatch {
                required,
                actual: summary.symbol_count,
            });
        }
        let side_input_counts = HtVlcLinePairCleanupSideInputCounts {
            quad_side_bits: 0,
            odd_tail_u_values: 0,
        };
        let progress = HtVlcBlockCleanupSegmentProgress {
            decode: summary,
            consumed_bits: prepared.consumed_bits(),
            remaining_bits: prepared.remaining_bits(),
            consumed_bytes: prepared.consumed_bytes(),
            remaining_bytes: prepared.remaining_bytes(),
            byte_alignment: prepared.byte_alignment(),
            side_input_consumed: side_input_counts,
            side_input_remaining: side_input_counts,
        };
        let materialization = HtVlcCleanupOutputMaterializationProgress {
            block: self,
            output_count: required,
            coefficient_count: required,
            missing_most_significant_bitplanes,
            cleanup_bitplane,
        };
        Ok(Some((progress, materialization)))
    }
}

/// Whether every significant sample of a full octet's two quads has at most
/// `31 - cleanup_shift` MagSgn bits, its sign bit and any embedded one
/// included. Its magnitude `mu` is then at most `2^(30 - cleanup_shift)`, so
/// its coefficient `(2 mu + 1) << cleanup_shift` exceeds `i32` only at that
/// largest magnitude.
#[cfg(feature = "std")]
#[inline(always)]
fn full_octet_magnitudes_fit(
    codewords: [HtVlcQuadCodeword; 2],
    u_values: [u16; 2],
    cleanup_shift: u32,
) -> bool {
    // A slot's magnitude takes at most `u + 1` bits, so a quad pair whose
    // larger `u` leaves room for that fits without a look at each slot.
    u32::from(u_values[0].max(u_values[1])) + cleanup_shift <= 30
        || slot_magnitudes_fit(codewords, u_values, cleanup_shift)
}

/// [`full_octet_magnitudes_fit`], slot by slot.
#[cfg(feature = "std")]
#[cold]
#[inline(never)]
fn slot_magnitudes_fit(
    codewords: [HtVlcQuadCodeword; 2],
    u_values: [u16; 2],
    cleanup_shift: u32,
) -> bool {
    codewords
        .into_iter()
        .zip(u_values)
        .all(|(codeword, u_value)| {
            (0..4).all(|slot| {
                let mask = 1_u8 << slot;
                codeword.significance_bits() & mask == 0 || {
                    let reduction =
                        u32::from(codeword.magnitude_exponent_reduction_bits() & mask != 0);
                    let embedded = u32::from(codeword.embedded_magnitude_bits() & mask != 0);
                    (u32::from(u_value) + embedded).saturating_sub(reduction) + cleanup_shift <= 31
                }
            })
        })
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "std")]
#[inline(always)]
fn decode_vlc_cleanup_full_octet_line_pair<const INITIAL: bool, const CHECKED: bool>(
    prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
    cleanup_bitplane: u8,
    top_row: &mut [i32],
    bottom_row: &mut [i32],
    previous_south: &[u32],
    next_south_predictors: &mut [u32],
) -> Result<(), HtLayoutError> {
    let previous_south = (!INITIAL).then_some(previous_south);
    let mut progression = if INITIAL {
        HtVlcContextProgression::initial()
    } else {
        HtVlcContextProgression::non_initial(HtVlcContext(0))
    };
    let table = progression.standard_lookup_table();

    for (octet_index, (top_output, bottom_output)) in top_row
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(bottom_row.as_chunks_mut::<4>().0.iter_mut())
        .enumerate()
    {
        let quad_column = octet_index * 2;
        let predictor_end = quad_column + 3;
        let south = if INITIAL {
            [0_u32; 3]
        } else {
            previous_south
                .expect("non-initial full-octet line has south predictors")
                .get(quad_column..predictor_end)
                .ok_or(HtLayoutError::SizeOverflow)?
                .try_into()
                .map_err(|_| HtLayoutError::SizeOverflow)?
        };
        let first_context = if INITIAL {
            progression.next_context()
        } else {
            ht_cleanup_full_quad_context(progression, south[0], south[1])
        };
        let first_mel_event =
            fast_cleanup::decode_zero_context_event(&mut prepared.mel, first_context)?;
        let first_codeword = if INITIAL || prepared.consumed_bits().vlc == 0 {
            prepared
                .vlc
                .decode_codeword(table, first_context, first_mel_event)?
        } else {
            prepared
                .vlc
                .decode_codeword_steady(table, first_context, first_mel_event)?
        };
        progression.advance_with_codeword(first_codeword);
        let first_kappa = if INITIAL {
            1
        } else {
            ht_cleanup_full_quad_kappa(first_codeword, south[0], south[1])
        };

        let second_context = if INITIAL {
            progression.next_context()
        } else {
            ht_cleanup_full_quad_context(progression, south[1], south[2])
        };
        let second_mel_event =
            fast_cleanup::decode_zero_context_event(&mut prepared.mel, second_context)?;
        let second_codeword = if INITIAL || prepared.consumed_bits().vlc == 0 {
            prepared
                .vlc
                .decode_codeword(table, second_context, second_mel_event)?
        } else {
            prepared
                .vlc
                .decode_codeword_steady(table, second_context, second_mel_event)?
        };
        progression.advance_with_codeword(second_codeword);
        let second_kappa = if INITIAL {
            1
        } else {
            ht_cleanup_full_quad_kappa(second_codeword, south[1], south[2])
        };

        let mut uvlc_pair = if INITIAL {
            fast_cleanup::decode_uvlc_pair(
                &mut prepared.vlc,
                progression.mode(),
                &mut prepared.mel,
                first_codeword,
                second_codeword,
            )?
        } else if prepared.consumed_bits().vlc == 0 {
            prepared
                .vlc
                .decode_noninitial_uvlc_pair(HtVlcNonInitialUvlcMode::from_u_offsets(
                    first_codeword.u_offset(),
                    second_codeword.u_offset(),
                ))?
        } else {
            prepared.vlc.decode_noninitial_uvlc_pair_steady(
                HtVlcNonInitialUvlcMode::from_u_offsets(
                    first_codeword.u_offset(),
                    second_codeword.u_offset(),
                ),
            )?
        };
        uvlc_pair.first = uvlc_pair
            .first
            .checked_add(u16::from(first_kappa - 1))
            .ok_or(HtLayoutError::SizeOverflow)?;
        uvlc_pair.second = uvlc_pair
            .second
            .checked_add(u16::from(second_kappa - 1))
            .ok_or(HtLayoutError::SizeOverflow)?;

        if CHECKED
            && !full_octet_magnitudes_fit(
                [first_codeword, second_codeword],
                [uvlc_pair.first, uvlc_pair.second],
                u32::from(cleanup_bitplane - 1),
            )
        {
            return Err(HtLayoutError::InvalidVlcCleanupOutput {
                reason: "cleanup magnitude may exceed the coefficient store",
            });
        }
        let predictors: &mut [u32; 3] = next_south_predictors
            .get_mut(quad_column..predictor_end)
            .ok_or(HtLayoutError::SizeOverflow)?
            .try_into()
            .map_err(|_| HtLayoutError::SizeOverflow)?;
        fast_cleanup::decode_full_octet(
            &mut prepared.magnitude_sign,
            first_codeword,
            second_codeword,
            uvlc_pair.first,
            uvlc_pair.second,
            u32::from(cleanup_bitplane - 1),
            top_output,
            bottom_output,
            predictors,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "std")]
#[inline(never)]
fn decode_vlc_cleanup_initial_full_octet_line_pair<const CHECKED: bool>(
    prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
    cleanup_bitplane: u8,
    top_row: &mut [i32],
    bottom_row: &mut [i32],
    next_south_predictors: &mut [u32],
) -> Result<(), HtLayoutError> {
    decode_vlc_cleanup_full_octet_line_pair::<true, CHECKED>(
        prepared,
        cleanup_bitplane,
        top_row,
        bottom_row,
        &[],
        next_south_predictors,
    )
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "std")]
#[inline(never)]
fn decode_vlc_cleanup_full_octets_direct_scalar<'a, const CHECKED: bool>(
    block: HtBlockLayout,
    prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
    cleanup_bitplane: u8,
    predictor_count: usize,
    output: &mut [i32],
    mut south_predictors: &'a mut [u32],
    mut next_south_predictors: &'a mut [u32],
) -> Result<HtVlcBlockCleanupDecode, HtLayoutError> {
    let width = usize::from(block.dimensions().width());
    let line_pair_count = block.line_pair_count();
    debug_assert!(width % 4 == 0);
    debug_assert!(usize::from(block.dimensions().height()) % 2 == 0);

    if line_pair_count != 0 {
        next_south_predictors[..predictor_count].fill(0);
        let rows = output
            .get_mut(..2 * width)
            .ok_or(HtLayoutError::SizeOverflow)?;
        let (top_row, bottom_row) = rows.split_at_mut(width);
        decode_vlc_cleanup_initial_full_octet_line_pair::<CHECKED>(
            prepared,
            cleanup_bitplane,
            top_row,
            bottom_row,
            &mut next_south_predictors[..predictor_count],
        )?;
        core::mem::swap(&mut south_predictors, &mut next_south_predictors);
    }

    for line_pair in 1..line_pair_count {
        next_south_predictors[..predictor_count].fill(0);
        let row_start = line_pair * 2 * width;
        let row_end = row_start + 2 * width;
        let rows = output
            .get_mut(row_start..row_end)
            .ok_or(HtLayoutError::SizeOverflow)?;
        let (top_row, bottom_row) = rows.split_at_mut(width);
        decode_vlc_cleanup_full_octet_line_pair::<false, CHECKED>(
            prepared,
            cleanup_bitplane,
            top_row,
            bottom_row,
            &south_predictors[..predictor_count],
            &mut next_south_predictors[..predictor_count],
        )?;
        core::mem::swap(&mut south_predictors, &mut next_south_predictors);
    }

    // Successful full-octet traversal fixes every progress total from geometry.
    Ok(HtVlcBlockCleanupDecode {
        line_pair_count,
        step_count: block.octet_count(),
        symbol_count: block.dimensions().coefficient_count(),
    })
}

#[allow(clippy::too_many_arguments)]
#[cfg(feature = "std")]
#[inline(always)]
fn decode_vlc_cleanup_quad_direct_scalar(
    magnitude_sign: &mut fast_cleanup::FastMagSgnReader<'_>,
    codeword: HtVlcQuadCodeword,
    u_value: u16,
    width: usize,
    height: usize,
    line_pair: usize,
    quad_column: usize,
    cleanup_bitplane: u8,
    output: &mut [i32],
    next_south_predictors: &mut [u32],
) -> Result<Option<usize>, HtLayoutError> {
    let x_base = quad_column * 2;
    let y_base = line_pair * 2;
    let has_right_column = x_base + 1 < width;
    let has_bottom_row = y_base + 1 < height;
    let present_mask = match (has_right_column, has_bottom_row) {
        (true, true) => 0b1111,
        (true, false) => 0b0101,
        (false, true) => 0b0011,
        (false, false) => 0b0001,
    };
    if codeword.significance_bits() & !present_mask != 0 {
        return Ok(None);
    }

    let top_left = y_base * width + x_base;
    let coefficient_indices = [
        top_left,
        top_left + width,
        top_left + 1,
        top_left + width + 1,
    ];
    if (0..4_u8).any(|slot| {
        present_mask & (1_u8 << slot) != 0 && coefficient_indices[usize::from(slot)] >= output.len()
    }) {
        return Err(HtLayoutError::SizeOverflow);
    }
    let predictor_end = quad_column
        .checked_add(2)
        .ok_or(HtLayoutError::SizeOverflow)?;
    if predictor_end > next_south_predictors.len() {
        return Err(HtLayoutError::SizeOverflow);
    }
    let cleanup_shift = cleanup_bitplane
        .checked_sub(1)
        .ok_or(HtLayoutError::SizeOverflow)?;

    let significance_bits = codeword.significance_bits();
    let embedded_bits = codeword.embedded_magnitude_bits();
    let exponent_reduction_bits = codeword.magnitude_exponent_reduction_bits();
    let mut count = 0;
    let mut decoded_coefficients = [0_i32; 4];
    let mut south_predictors = [0_u32; 2];

    for slot in 0..4_u8 {
        let slot_mask = 1_u8 << slot;
        if present_mask & slot_mask == 0 {
            continue;
        }
        let significant = significance_bits & slot_mask != 0;
        let embedded_magnitude_bit = embedded_bits & slot_mask != 0;
        let magnitude_exponent_reduction = exponent_reduction_bits & slot_mask != 0;
        let coefficient = if significant {
            let magnitude_sign_bits = u_value
                .checked_sub(u16::from(magnitude_exponent_reduction))
                .ok_or(HtLayoutError::SizeOverflow)?;
            // A 17-bit transformed magnitude can require 18 explicit bits
            // after the interleaved sign representation is included.
            if magnitude_sign_bits > 18 {
                return Err(HtLayoutError::StreamBitReadUnavailable {
                    stream: HtCleanupStreamKind::CleanupForward,
                    requested_bits: usize::from(magnitude_sign_bits),
                    remaining_bits: magnitude_sign.remaining_bits(),
                });
            }
            let magnitude_sign_value = magnitude_sign.take(u32::from(magnitude_sign_bits))?;
            let explicit_mask = 1_u32
                .checked_shl(u32::from(magnitude_sign_bits))
                .ok_or(HtLayoutError::SizeOverflow)?
                - 1;
            let mut magnitude_code = magnitude_sign_value & explicit_mask;
            magnitude_code |= u32::from(embedded_magnitude_bit) << u32::from(magnitude_sign_bits);
            magnitude_code |= 1;

            if matches!(slot, 1 | 3) {
                south_predictors[usize::from(slot == 3)] |= magnitude_code;
            }

            let centered_magnitude = u64::from(magnitude_code)
                .checked_add(2)
                .ok_or(HtLayoutError::SizeOverflow)?;
            let scaled = centered_magnitude
                .checked_shl(u32::from(cleanup_shift))
                .ok_or(HtLayoutError::SizeOverflow)?;
            if scaled > i32::MAX as u64 {
                return Err(HtLayoutError::SizeOverflow);
            }
            let magnitude = i32::try_from(scaled).map_err(|_| HtLayoutError::SizeOverflow)?;
            if magnitude_sign_value & 1 != 0 {
                magnitude.checked_neg().ok_or(HtLayoutError::SizeOverflow)?
            } else {
                magnitude
            }
        } else {
            if embedded_magnitude_bit || magnitude_exponent_reduction {
                return Err(HtLayoutError::InvalidVlcCleanupOutput {
                    reason: "insignificant coefficient declares magnitude/sign data",
                });
            }
            0
        };

        decoded_coefficients[usize::from(slot)] = coefficient;
        count += 1;
    }

    for slot in 0..4_u8 {
        if present_mask & (1_u8 << slot) != 0 {
            output[coefficient_indices[usize::from(slot)]] =
                decoded_coefficients[usize::from(slot)];
        }
    }
    for (target, predictor) in next_south_predictors[quad_column..predictor_end]
        .iter_mut()
        .zip(south_predictors)
    {
        *target |= predictor;
    }

    Ok(Some(count))
}

#[cfg(all(test, feature = "std"))]
mod direct_scalar_reconstruction_tests {
    use super::*;

    #[test]
    fn oversized_high_uvlc_magnitude_fails_without_materialising_the_quad() {
        let mut prepared = fast_cleanup::PreparedHtCleanupBlock::new(HtCleanupPassSegmentViews {
            magnitude_sign: &[0xff, 0xff, 0xff],
            mel_vlc: &[0, 0],
        })
        .unwrap();
        let codeword = HtVlcQuadCodeword::from_table_word(0x0110);
        let mut output = [0x0123_4567_i32];
        let mut south_predictors = [0x89ab_cdef_u32, 0x7654_3210];

        assert_eq!(
            decode_vlc_cleanup_quad_direct_scalar(
                &mut prepared.magnitude_sign,
                codeword,
                18,
                1,
                1,
                0,
                0,
                13,
                &mut output,
                &mut south_predictors,
            ),
            Err(HtLayoutError::SizeOverflow)
        );
        assert_eq!(output, [0x0123_4567]);
        assert_eq!(south_predictors, [0x89ab_cdef, 0x7654_3210]);
    }
}

/// Decoded HT cleanup VLC table word for one 2x2 quad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcQuadCodeword {
    raw: u16,
}

impl HtVlcQuadCodeword {
    /// Zero VLC result used when a zero-context MEL event suppresses the table
    /// result. This consumes no VLC bits and has no significant coefficients.
    pub const ZERO: Self = Self { raw: 0 };

    /// Wrap one raw VLC table word.
    pub const fn from_table_word(raw: u16) -> Self {
        Self { raw }
    }

    /// Raw decoded VLC table word.
    pub const fn raw(self) -> u16 {
        self.raw
    }

    /// Number of VLC bits consumed by this table result.
    pub const fn consumed_bits(self) -> u8 {
        (self.raw & 0x7) as u8
    }

    /// Whether this quad contributes a UVLC offset.
    pub const fn u_offset(self) -> bool {
        (self.raw & 0x8) != 0
    }

    /// Packed significance mask for the quad's four coefficient slots.
    pub const fn significance_bits(self) -> u8 {
        ((self.raw >> 4) & 0xf) as u8
    }

    /// Packed embedded magnitude bits for the quad's four coefficient slots.
    pub const fn embedded_magnitude_bits(self) -> u8 {
        ((self.raw >> 8) & 0xf) as u8
    }

    /// Packed exponent-reduction bits for the quad's four coefficient slots.
    pub const fn magnitude_exponent_reduction_bits(self) -> u8 {
        ((self.raw >> 12) & 0xf) as u8
    }

    /// Coefficient-local flags for one packed quad slot.
    pub fn coefficient_flags(self, quad_slot: u8) -> Option<HtVlcQuadCoefficientFlags> {
        if quad_slot >= 4 {
            return None;
        }
        let mask = 1_u16 << quad_slot;
        Some(HtVlcQuadCoefficientFlags {
            significant: (u16::from(self.significance_bits()) & mask) != 0,
            embedded_magnitude_bit: (u16::from(self.embedded_magnitude_bits()) & mask) != 0,
            magnitude_exponent_reduction: (u16::from(self.magnitude_exponent_reduction_bits())
                & mask)
                != 0,
        })
    }

    /// Build the magnitude/sign read plan for one real coefficient in this
    /// quad.
    pub fn coefficient_decode_plan(
        self,
        position: HtCoefficientPosition,
        u_value: u16,
    ) -> Option<HtVlcQuadCoefficientDecodePlan> {
        let flags = self.coefficient_flags(position.quad_slot())?;
        let magnitude_sign_bits = if flags.significant {
            u_value.checked_sub(flags.magnitude_exponent_reduction as u16)?
        } else {
            0
        };
        Some(HtVlcQuadCoefficientDecodePlan {
            position,
            significant: flags.significant,
            magnitude_sign_bits,
            embedded_magnitude_bit: flags.embedded_magnitude_bit,
            magnitude_exponent_reduction: flags.magnitude_exponent_reduction,
        })
    }

    /// Fill caller-owned per-coefficient plans for the real coefficients in a
    /// quad group.
    ///
    /// Returns `Ok(None)` if the VLC word marks a cropped/padding coefficient
    /// significant or if a per-coefficient plan cannot be represented.
    pub fn decode_plans_for_quad(
        self,
        group: HtQuadGroup,
        u_value: u16,
        output: &mut [HtVlcQuadCoefficientDecodePlan],
    ) -> Result<Option<usize>, HtLayoutError> {
        let required = group.present_count();
        if output.len() < required {
            return Err(HtLayoutError::BufferTooSmall {
                required,
                actual: output.len(),
            });
        }
        if (u16::from(self.significance_bits()) & !group.present_mask()) != 0 {
            return Ok(None);
        }

        let mut written = 0;
        for position in group.present_positions() {
            let Some(plan) = self.coefficient_decode_plan(position, u_value) else {
                return Ok(None);
            };
            output[written] = plan;
            written += 1;
        }
        Ok(Some(written))
    }

    /// Apply the zero-context MEL event gate used by cleanup VLC decoding.
    ///
    /// When the MEL event is false, the looked-up VLC table word is discarded
    /// and no VLC bits are consumed.
    pub const fn gated_by_zero_context_mel_event(self, mel_event: bool) -> Self {
        if mel_event { self } else { Self::ZERO }
    }

    /// Context value for the next initial-line quad.
    pub const fn next_initial_context(self) -> u8 {
        (((self.raw & 0x10) >> 4) | ((self.raw & 0xe0) >> 5)) as u8
    }

    /// West/south-west context value for the next non-initial-line quad.
    pub const fn next_noninitial_west_context(self) -> u8 {
        (((self.raw & 0x40) >> 5) | ((self.raw & 0x80) >> 6)) as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HtVlcUvlcPrefix {
    prefix_value: u16,
    prefix_bits: u8,
    suffix_bits: u8,
}

fn read_required_mel_bit_from_cursor(
    cursor: &mut HtForwardBitCursor<'_>,
) -> Result<u8, HtLayoutError> {
    if cursor.bits_remaining_in_current == 0 {
        let previous_byte_requires_unstuffing =
            (cursor.byte_offset != 0 || cursor.virtual_fill) && cursor.current == 0xff;
        let byte = match cursor.bytes.get(cursor.byte_offset).copied() {
            Some(stored) => {
                // In a cleanup segment the final MEL byte is byte `Lcup-2`,
                // which MEL reads see with its low nibble set (T.814 7.1.1).
                // Setting low bits cannot change the stuffing check below.
                let byte = if cursor.mel_cleanup_segment_end
                    && cursor.byte_offset + 1 == cursor.bytes.len()
                {
                    stored | 0x0f
                } else {
                    stored
                };
                if previous_byte_requires_unstuffing && byte > 0x8f {
                    return Err(HtLayoutError::StreamStuffedByteInvalid {
                        stream: HtCleanupStreamKind::Mel,
                        byte,
                        consumed_bits: cursor.consumed_bits(),
                    });
                }
                cursor.byte_offset += 1;
                byte
            }
            // T.814 7.1.3 supplies `0xFF` once a cleanup segment's MEL bytes
            // are exhausted.
            None if cursor.mel_cleanup_segment_end => {
                cursor.virtual_fill = true;
                0xff
            }
            None => {
                return Err(HtLayoutError::StreamBitReadUnavailable {
                    stream: HtCleanupStreamKind::Mel,
                    requested_bits: 1,
                    remaining_bits: cursor.remaining_bits(),
                });
            }
        };
        cursor.current = byte;
        cursor.bits_remaining_in_current = if previous_byte_requires_unstuffing {
            7
        } else {
            8
        };
    }

    cursor.bits_remaining_in_current -= 1;
    Ok((cursor.current >> cursor.bits_remaining_in_current) & 1)
}

fn decode_required_mel_run_from_segment_cursor(
    mel: &mut HtForwardBitCursor<'_>,
    state: &mut u8,
) -> Result<HtMelRun, HtLayoutError> {
    let exponent = HT_MEL_EXPONENTS[usize::from(*state)];
    let prefix = read_required_mel_bit_from_cursor(mel)?;

    if prefix != 0 {
        *state = (*state + 1).min(12);
        Ok(HtMelRun {
            zero_events: 1_u8 << exponent,
            terminates_with_one: false,
        })
    } else {
        let mut zero_events = 0_u8;
        for _ in 0..exponent {
            zero_events = (zero_events << 1) | read_required_mel_bit_from_cursor(mel)?;
        }
        *state = (*state).saturating_sub(1);
        Ok(HtMelRun {
            zero_events,
            terminates_with_one: true,
        })
    }
}

fn decode_required_initial_uvlc_pair_from_segment_cursor(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    mode: HtVlcInitialUvlcMode,
) -> Result<HtVlcUvlcPair, HtLayoutError> {
    match mode {
        HtVlcInitialUvlcMode::BothZero => Ok(HtVlcUvlcPair {
            first: 1,
            second: 1,
            consumed_bits: 0,
        }),
        HtVlcInitialUvlcMode::FirstUsesUvlc => {
            let mut consumed_bits = 0;
            let first = read_required_segment_vlc_uvlc_value(cursor, &mut consumed_bits)? + 1;
            Ok(HtVlcUvlcPair {
                first,
                second: 1,
                consumed_bits,
            })
        }
        HtVlcInitialUvlcMode::SecondUsesUvlc => {
            let mut consumed_bits = 0;
            let second = read_required_segment_vlc_uvlc_value(cursor, &mut consumed_bits)? + 1;
            Ok(HtVlcUvlcPair {
                first: 1,
                second,
                consumed_bits,
            })
        }
        HtVlcInitialUvlcMode::BothUseUvlc { mel_event: false } => {
            decode_required_initial_both_zero_mel_uvlc_pair_from_segment_cursor(cursor)
        }
        HtVlcInitialUvlcMode::BothUseUvlc { mel_event: true } => {
            let mut consumed_bits = 0;
            let first_prefix = read_required_segment_vlc_uvlc_prefix(cursor, &mut consumed_bits)?;
            let second_prefix = read_required_segment_vlc_uvlc_prefix(cursor, &mut consumed_bits)?;
            let first =
                finish_required_segment_vlc_uvlc_value(cursor, first_prefix, &mut consumed_bits)?
                    + 3;
            let second =
                finish_required_segment_vlc_uvlc_value(cursor, second_prefix, &mut consumed_bits)?
                    + 3;
            Ok(HtVlcUvlcPair {
                first,
                second,
                consumed_bits,
            })
        }
    }
}

fn decode_required_initial_both_zero_mel_uvlc_pair_from_segment_cursor(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
) -> Result<HtVlcUvlcPair, HtLayoutError> {
    let mut consumed_bits = 0;
    let first_prefix = read_required_segment_vlc_uvlc_prefix(cursor, &mut consumed_bits)?;

    let (first, second) = if first_prefix.prefix_bits > 2 {
        let second_prefix_value = u16::from(read_required_segment_vlc_lsb_bit(
            cursor,
            &mut consumed_bits,
        )?);
        let first =
            finish_required_segment_vlc_uvlc_value(cursor, first_prefix, &mut consumed_bits)? + 1;
        let second = second_prefix_value + 2;
        (first, second)
    } else {
        let second_prefix = read_required_segment_vlc_uvlc_prefix(cursor, &mut consumed_bits)?;
        let first =
            finish_required_segment_vlc_uvlc_value(cursor, first_prefix, &mut consumed_bits)? + 1;
        let second =
            finish_required_segment_vlc_uvlc_value(cursor, second_prefix, &mut consumed_bits)? + 1;
        (first, second)
    };

    Ok(HtVlcUvlcPair {
        first,
        second,
        consumed_bits,
    })
}

fn decode_required_noninitial_uvlc_pair_from_segment_cursor(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    mode: HtVlcNonInitialUvlcMode,
) -> Result<HtVlcUvlcPair, HtLayoutError> {
    match mode {
        HtVlcNonInitialUvlcMode::BothZero => Ok(HtVlcUvlcPair {
            first: 1,
            second: 1,
            consumed_bits: 0,
        }),
        HtVlcNonInitialUvlcMode::FirstUsesUvlc => {
            let mut consumed_bits = 0;
            let first = read_required_segment_vlc_uvlc_value(cursor, &mut consumed_bits)? + 1;
            Ok(HtVlcUvlcPair {
                first,
                second: 1,
                consumed_bits,
            })
        }
        HtVlcNonInitialUvlcMode::SecondUsesUvlc => {
            let mut consumed_bits = 0;
            let second = read_required_segment_vlc_uvlc_value(cursor, &mut consumed_bits)? + 1;
            Ok(HtVlcUvlcPair {
                first: 1,
                second,
                consumed_bits,
            })
        }
        HtVlcNonInitialUvlcMode::BothUseUvlc => {
            let mut consumed_bits = 0;
            let first_prefix = read_required_segment_vlc_uvlc_prefix(cursor, &mut consumed_bits)?;
            let second_prefix = read_required_segment_vlc_uvlc_prefix(cursor, &mut consumed_bits)?;
            let first =
                finish_required_segment_vlc_uvlc_value(cursor, first_prefix, &mut consumed_bits)?
                    + 1;
            let second =
                finish_required_segment_vlc_uvlc_value(cursor, second_prefix, &mut consumed_bits)?
                    + 1;
            Ok(HtVlcUvlcPair {
                first,
                second,
                consumed_bits,
            })
        }
    }
}

fn read_required_segment_vlc_uvlc_value(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    consumed_bits: &mut u8,
) -> Result<u16, HtLayoutError> {
    let prefix = read_required_segment_vlc_uvlc_prefix(cursor, consumed_bits)?;
    finish_required_segment_vlc_uvlc_value(cursor, prefix, consumed_bits)
}

fn read_required_segment_vlc_uvlc_prefix(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    consumed_bits: &mut u8,
) -> Result<HtVlcUvlcPrefix, HtLayoutError> {
    if read_required_segment_vlc_lsb_bit(cursor, consumed_bits)? != 0 {
        return Ok(HtVlcUvlcPrefix {
            prefix_value: 1,
            prefix_bits: 1,
            suffix_bits: 0,
        });
    }
    if read_required_segment_vlc_lsb_bit(cursor, consumed_bits)? != 0 {
        return Ok(HtVlcUvlcPrefix {
            prefix_value: 2,
            prefix_bits: 2,
            suffix_bits: 0,
        });
    }
    if read_required_segment_vlc_lsb_bit(cursor, consumed_bits)? != 0 {
        return Ok(HtVlcUvlcPrefix {
            prefix_value: 3,
            prefix_bits: 3,
            suffix_bits: 1,
        });
    }
    Ok(HtVlcUvlcPrefix {
        prefix_value: 5,
        prefix_bits: 3,
        suffix_bits: 5,
    })
}

fn finish_required_segment_vlc_uvlc_value(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    prefix: HtVlcUvlcPrefix,
    consumed_bits: &mut u8,
) -> Result<u16, HtLayoutError> {
    let suffix = read_required_segment_vlc_lsb_bits(cursor, prefix.suffix_bits, consumed_bits)?;
    Ok(prefix.prefix_value + suffix as u16)
}

fn read_required_segment_vlc_lsb_bits(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    count: u8,
    consumed_bits: &mut u8,
) -> Result<u32, HtLayoutError> {
    if count > 32 {
        return Err(HtLayoutError::StreamBitReadUnavailable {
            stream: HtCleanupStreamKind::Vlc,
            requested_bits: usize::from(count),
            remaining_bits: cursor.remaining_bits(),
        });
    }

    let mut value = 0_u32;
    for shift in 0..count {
        value |= u32::from(read_required_segment_vlc_lsb_bit(cursor, consumed_bits)?) << shift;
    }
    Ok(value)
}

fn read_required_segment_vlc_lsb_bit(
    cursor: &mut HtCleanupPassVlcReverseBitCursor<'_>,
    consumed_bits: &mut u8,
) -> Result<u8, HtLayoutError> {
    let bit = cursor.read_vlc_lsb_bits_in_place(1)? as u8;
    *consumed_bits += 1;
    Ok(bit)
}

fn read_required_vlc_cleanup_coefficient_from_segment_magnitude_sign<M: HtCleanupMagnitude>(
    magnitude_sign: &mut HtForwardBitCursor<'_>,
    plan: HtVlcQuadCoefficientDecodePlan,
) -> Result<HtVlcCleanupCoefficientOutputWithMagnitude<M>, HtLayoutError> {
    if plan.magnitude_sign_bits > M::MAX_BITS {
        return Err(HtLayoutError::StreamBitReadUnavailable {
            stream: HtCleanupStreamKind::CleanupForward,
            requested_bits: usize::from(plan.magnitude_sign_bits),
            remaining_bits: magnitude_sign.remaining_bits(),
        });
    }

    let magnitude_sign_value = if plan.significant {
        let requested_bits = plan.magnitude_sign_bits as u8;
        let mut next = magnitude_sign.clone();
        let value = next.read_magnitude_sign_lsb_bits(requested_bits).ok_or(
            HtLayoutError::StreamBitReadUnavailable {
                stream: HtCleanupStreamKind::CleanupForward,
                requested_bits: usize::from(requested_bits),
                remaining_bits: magnitude_sign.remaining_bits(),
            },
        )?;
        *magnitude_sign = next;
        M::from_u32(value)?
    } else {
        M::default()
    };

    Ok(HtVlcCleanupCoefficientOutputWithMagnitude {
        position: plan.position,
        significant: plan.significant,
        magnitude_sign_bits: plan.magnitude_sign_bits,
        magnitude_sign_value,
        embedded_magnitude_bit: plan.embedded_magnitude_bit,
        magnitude_exponent_reduction: plan.magnitude_exponent_reduction,
    })
}

fn decode_required_vlc_quad_cleanup_outputs_from_segment_codeword<M: HtCleanupMagnitude>(
    magnitude_sign: &mut HtForwardBitCursor<'_>,
    codeword: HtVlcQuadCodeword,
    group: HtQuadGroup,
    u_value: u16,
    output: &mut [HtVlcCleanupCoefficientOutputWithMagnitude<M>],
) -> Result<Option<usize>, HtLayoutError> {
    let required = group.present_count();
    if output.len() < required {
        return Err(HtLayoutError::BufferTooSmall {
            required,
            actual: output.len(),
        });
    }
    let Some(seed_position) = group.present_positions().next() else {
        return Ok(Some(0));
    };

    let seed_plan = HtVlcQuadCoefficientDecodePlan {
        position: seed_position,
        significant: false,
        magnitude_sign_bits: 0,
        embedded_magnitude_bit: false,
        magnitude_exponent_reduction: false,
    };
    let mut plans = [seed_plan; 4];
    let Some(syntax) = HtVlcQuadCleanupSyntax::new(group, codeword, u_value) else {
        return Ok(None);
    };
    let Some(plan_count) = syntax.decode_plans_into(&mut plans)? else {
        return Ok(None);
    };

    let seed_output = HtVlcCleanupCoefficientOutputWithMagnitude {
        position: seed_position,
        significant: false,
        magnitude_sign_bits: 0,
        magnitude_sign_value: M::default(),
        embedded_magnitude_bit: false,
        magnitude_exponent_reduction: false,
    };
    let mut decoded = [seed_output; 4];
    for index in 0..plan_count {
        decoded[index] = read_required_vlc_cleanup_coefficient_from_segment_magnitude_sign(
            magnitude_sign,
            plans[index],
        )?;
    }
    output[..plan_count].copy_from_slice(&decoded[..plan_count]);
    Ok(Some(plan_count))
}

/// MSB-first bit cursor over a forward HT stream.
#[derive(Debug, Clone)]
pub struct HtForwardBitCursor<'a> {
    bytes: &'a [u8],
    byte_offset: usize,
    current: u8,
    bits_remaining_in_current: u8,
    magnitude_sign_current_data_bits: u8,
    /// Set once the cursor has run past its bytes into synthesised `0xFF`
    /// fill; consumed and remaining counts then cover only the stored bytes.
    virtual_fill: bool,
    /// The cursor reads the MEL byte-stream of an HT cleanup segment: its last
    /// byte is byte `Lcup-2` and `0xFF` fill follows it.
    mel_cleanup_segment_end: bool,
}

impl<'a> HtForwardBitCursor<'a> {
    /// Start reading bits from the first byte of the stream.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            byte_offset: 0,
            current: 0,
            bits_remaining_in_current: 0,
            magnitude_sign_current_data_bits: 8,
            virtual_fill: false,
            mel_cleanup_segment_end: false,
        }
    }

    /// Start reading the MEL byte-stream of an HT cleanup segment.
    ///
    /// `bytes` runs from byte `Pcup` to byte `Lcup-2` of the segment. Following
    /// ISO/IEC 15444-15:2019 | ITU-T T.814, 7.1.1 and 7.1.3, MEL reads see the
    /// last of these bytes with its four least-significant bits set, and see
    /// `0xFF` bytes once these bytes are exhausted.
    fn new_cleanup_segment_mel(bytes: &'a [u8]) -> Self {
        Self {
            mel_cleanup_segment_end: true,
            ..Self::new(bytes)
        }
    }

    /// Number of stored bits already consumed by this cursor. Synthesised
    /// `0xFF` fill beyond the stored bytes is not counted.
    pub fn consumed_bits(&self) -> usize {
        if self.virtual_fill {
            return self.bytes.len() * 8;
        }
        self.byte_offset * 8 - usize::from(self.bits_remaining_in_current)
    }

    /// Number of stream bytes touched by this cursor.
    pub fn consumed_bytes(&self) -> usize {
        self.consumed_bits().div_ceil(8)
    }

    /// Number of unread stored bits left in this cursor; zero once reads have
    /// reached synthesised fill.
    pub fn remaining_bits(&self) -> usize {
        if self.virtual_fill {
            return 0;
        }
        (self.bytes.len() - self.byte_offset) * 8 + usize::from(self.bits_remaining_in_current)
    }

    /// Number of fully unread stream bytes left in this cursor.
    pub fn remaining_bytes(&self) -> usize {
        self.remaining_bits() / 8
    }

    /// True when the next read starts at a byte boundary.
    pub fn is_byte_aligned(&self) -> bool {
        self.bits_remaining_in_current == 0
    }

    /// Return MagSgn bits in LSB-first order while applying HT cleanup byte
    /// stuffing. A byte immediately following `0xff` contributes seven data
    /// bits; its most-significant bit is not part of the MagSgn bitstream.
    pub fn read_magnitude_sign_lsb_bits(&mut self, count: u8) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let mut value = 0_u32;
        for shift in 0..count {
            if self.bits_remaining_in_current == 0 {
                let follows_ff =
                    self.current == 0xff && (self.byte_offset != 0 || self.virtual_fill);
                if let Some(&byte) = self.bytes.get(self.byte_offset) {
                    self.current = byte;
                    self.byte_offset += 1;
                } else {
                    // Annex F defines an exhausted MagSgn stream as an
                    // unbounded sequence of 0xff fill bytes.
                    self.current = 0xff;
                    self.virtual_fill = true;
                }
                self.magnitude_sign_current_data_bits = if follows_ff { 7 } else { 8 };
                self.bits_remaining_in_current = self.magnitude_sign_current_data_bits;
            }
            let consumed_in_current =
                self.magnitude_sign_current_data_bits - self.bits_remaining_in_current;
            value |= u32::from((self.current >> consumed_in_current) & 1) << shift;
            self.bits_remaining_in_current -= 1;
        }
        Some(value)
    }
}

/// MSB-first bit cursor over a reverse HT stream.
#[derive(Debug, Clone)]
pub struct HtReverseBitCursor<'a> {
    bytes: &'a [u8],
    remaining_bytes: usize,
    current: u8,
    bits_remaining_in_current: u8,
}

impl<'a> HtReverseBitCursor<'a> {
    /// Start reading bits from the last byte of the stream.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            remaining_bytes: bytes.len(),
            current: 0,
            bits_remaining_in_current: 0,
        }
    }

    /// Number of bits already returned by this cursor.
    pub fn consumed_bits(&self) -> usize {
        (self.bytes.len() - self.remaining_bytes) * 8 - usize::from(self.bits_remaining_in_current)
    }

    /// Number of stream bytes touched by this cursor.
    pub fn consumed_bytes(&self) -> usize {
        self.consumed_bits().div_ceil(8)
    }

    /// True when the next read starts at a byte boundary.
    pub fn is_byte_aligned(&self) -> bool {
        self.bits_remaining_in_current == 0
    }

    /// Discard any buffered bits from the current byte so the next read starts
    /// at the next reverse stream byte.
    pub fn align_to_byte(&mut self) {
        self.bits_remaining_in_current = 0;
    }

    /// Return the next bit, reading stream bytes from back to front and reading
    /// the most-significant bit of each byte first.
    pub fn read_bit(&mut self) -> Option<u8> {
        if self.bits_remaining_in_current == 0 {
            self.remaining_bytes = self.remaining_bytes.checked_sub(1)?;
            self.current = self.bytes[self.remaining_bytes];
            self.bits_remaining_in_current = 8;
        }
        self.bits_remaining_in_current -= 1;
        Some((self.current >> self.bits_remaining_in_current) & 1)
    }
}

fn checked_add(lhs: usize, rhs: usize) -> Result<usize, HtLayoutError> {
    lhs.checked_add(rhs).ok_or(HtLayoutError::SizeOverflow)
}

fn checked_mul(lhs: usize, rhs: usize) -> Result<usize, HtLayoutError> {
    lhs.checked_mul(rhs).ok_or(HtLayoutError::SizeOverflow)
}

const LOW_BITS_MASKS: [u8; 9] = [0, 1, 3, 7, 15, 31, 63, 127, 255];

fn low_bits_mask(count: u8) -> u8 {
    LOW_BITS_MASKS[usize::from(count)]
}

fn range_slice(bytes: &[u8], range: HtByteRange) -> Result<&[u8], HtLayoutError> {
    let end = checked_add(range.offset, range.len)?;
    bytes
        .get(range.offset..end)
        .ok_or(HtLayoutError::BufferTooSmall {
            required: end,
            actual: bytes.len(),
        })
}

#[cfg(test)]
mod short_vlc_prefix_tests {
    use super::*;

    #[test]
    fn short_word_uses_only_known_syntax_and_rejects_missing_bits() {
        // Authored lookup with a three-bit word. All suffix completions agree;
        // the two-byte trailer supplies only its four-bit VLC nibble.
        let words = [0x13_u16; HT_VLC_LOOKUP_ENTRY_COUNT];
        let table = HtVlcLookupTable::new(&words);
        let context = HtVlcContext::new(0).unwrap();
        let mut cursor = HtCleanupPassVlcReverseBitCursor::new(&[0xa0, 2]).unwrap();
        assert_eq!(
            cursor
                .decode_required_vlc_quad_codeword(table, context, Some(true))
                .unwrap()
                .raw(),
            0x13
        );
        assert!(matches!(
            cursor.decode_required_vlc_quad_codeword(table, context, Some(true)),
            Err(HtLayoutError::StreamBitReadUnavailable { .. })
        ));
        assert_eq!(
            cursor
                .decode_required_vlc_quad_codeword(table, context, Some(false))
                .unwrap(),
            HtVlcQuadCodeword::ZERO
        );
    }

    #[test]
    fn unavailable_suffix_cannot_select_between_distinct_words() {
        let mut words = [0x13_u16; HT_VLC_LOOKUP_ENTRY_COUNT];
        for (i, word) in words.iter_mut().enumerate() {
            if i & 16 != 0 {
                *word = 0x23;
            }
        }
        let mut cursor = HtCleanupPassVlcReverseBitCursor::new(&[0xa0, 2]).unwrap();
        let context = HtVlcContext::new(0).unwrap();
        assert!(matches!(
            cursor.decode_required_vlc_quad_codeword(
                HtVlcLookupTable::new(&words),
                context,
                Some(true)
            ),
            Err(HtLayoutError::StreamBitReadUnavailable { .. })
        ));
        assert_eq!(cursor.consumed_bits(), 0);
    }
}

#[cfg(all(test, feature = "std"))]
mod cleanup_mel_segment_end_tests {
    //! MEL reads at the end of an HT cleanup segment, after ISO/IEC
    //! 15444-15:2019 | ITU-T T.814, 7.1.3 (physical page 14) and the modified
    //! segment view of 7.1.1 (physical page 12); retrieval
    //! 10baf9472429d52f5d6b5f9b7a892dbed395b1db. MEL reads see byte `Lcup-2`
    //! with its low nibble set, and `0xFF` beyond it. The fast and checked
    //! readers are compared with each other and with a plain bit-by-bit model.

    use super::*;
    use alloc::vec::Vec;

    /// Bit-by-bit model of the MEL bits read from a cleanup segment's combined
    /// MEL/VLC suffix, bytes `Pcup` to `Lcup-1`.
    struct MelBitModel<'a> {
        suffix: &'a [u8],
        fetched: usize,
        byte: u8,
        bits: u8,
    }

    impl MelBitModel<'_> {
        /// Return the next MEL bit, or `None` where the decoder rejects a
        /// stored byte above `0x8F` after `0xFF`.
        fn bit(&mut self) -> Option<u8> {
            if self.bits == 0 {
                let after_ff = self.byte == 0xff;
                let last_stored = self.suffix.len() - 2;
                self.byte = if self.fetched < last_stored {
                    self.suffix[self.fetched]
                } else if self.fetched == last_stored {
                    self.suffix[self.fetched] | 0x0f
                } else {
                    0xff
                };
                if self.fetched <= last_stored && after_ff && self.byte > 0x8f {
                    return None;
                }
                self.fetched += 1;
                self.bits = if after_ff { 7 } else { 8 };
            }
            self.bits -= 1;
            Some((self.byte >> self.bits) & 1)
        }
    }

    /// Model events and the number of MEL bytes, stored or fill, fetched.
    fn model_events(suffix: &[u8], count: usize) -> Option<(Vec<HtMelEvent>, usize)> {
        let mut bits = MelBitModel {
            suffix,
            fetched: 0,
            byte: 0,
            bits: 0,
        };
        let mut state = 0;
        let mut events = Vec::new();
        while events.len() < count {
            let exponent = HT_MEL_EXPONENTS[state];
            if bits.bit()? == 1 {
                events.extend(core::iter::repeat_n(HtMelEvent::Zero, 1 << exponent));
                state = (state + 1).min(12);
            } else {
                let mut zeros = 0;
                for _ in 0..exponent {
                    zeros = (zeros << 1) | usize::from(bits.bit()?);
                }
                events.extend(core::iter::repeat_n(HtMelEvent::Zero, zeros));
                events.push(HtMelEvent::One);
                state = state.saturating_sub(1);
            }
        }
        events.truncate(count);
        Some((events, bits.fetched))
    }

    #[derive(Debug, PartialEq, Eq)]
    struct ReaderResult {
        events: Result<Vec<HtMelEvent>, HtLayoutError>,
        consumed_bits: usize,
        remaining_bits: usize,
    }

    fn fast_events(suffix: &[u8], count: usize) -> ReaderResult {
        let mut reader = fast_cleanup::FastMelReader::new_cleanup_segment(suffix);
        let events = (0..count).map(|_| reader.decode_event()).collect();
        ReaderResult {
            events,
            consumed_bits: reader.consumed_bits(),
            remaining_bits: reader.remaining_bits(),
        }
    }

    fn checked_events(suffix: &[u8], count: usize) -> ReaderResult {
        let mut cursors = HtCleanupPassSegmentViews {
            magnitude_sign: &[],
            mel_vlc: suffix,
        }
        .bit_cursors()
        .unwrap();
        let mut state = HtMelEventState::new();
        let events = (0..count)
            .map(|_| state.decode_event_from_segment_mel(&mut cursors.mel))
            .collect();
        ReaderResult {
            events,
            consumed_bits: cursors.mel.consumed_bits(),
            remaining_bits: cursors.mel.remaining_bits(),
        }
    }

    /// Decode through both readers, require agreement, and return the result.
    fn agreed_events(suffix: &[u8], count: usize) -> ReaderResult {
        let fast = fast_events(suffix, count);
        assert_eq!(fast, checked_events(suffix, count), "suffix {suffix:02x?}");
        fast
    }

    #[test]
    fn byte_lcup_minus_2_is_read_with_its_low_nibble_set() {
        // Stored, 0xF2 gives a one event at its fifth bit; seen as 0xFF, its
        // first six bits give eight zero events.
        let result = agreed_events(&[0xf2, 0x00], 8);
        assert_eq!(result.events, Ok(vec![HtMelEvent::Zero; 8]));
        assert_eq!((result.consumed_bits, result.remaining_bits), (6, 2));
    }

    #[test]
    fn reads_past_the_mel_bytes_yield_ff_fill() {
        // Byte `Lcup-2` already has its low nibble set, so only the fill is
        // under test. Fill bits are not counted as consumed.
        let suffix = [0x5a, 0x3f, 0x00];
        let (expected, fetched) = model_events(&suffix, 64).unwrap();
        assert!(fetched > suffix.len() - 1, "the events must need fill");
        assert!(expected.contains(&HtMelEvent::One));
        let result = agreed_events(&suffix, 64);
        assert_eq!(result.events, Ok(expected));
        assert_eq!((result.consumed_bits, result.remaining_bits), (16, 0));
    }

    #[test]
    fn stuffing_rules_carry_across_the_segment_end() {
        // 0x0F after 0xFF contributes seven bits; 0xF3 is seen as 0xFF, so
        // the first fill byte contributes seven bits.
        for suffix in [[0xff, 0x0f, 0x00], [0x12, 0xf3, 0x00], [0x00, 0xff, 0x00]] {
            let (expected, fetched) = model_events(&suffix, 128).unwrap();
            assert!(fetched > suffix.len() - 1);
            let result = agreed_events(&suffix, 128);
            assert_eq!(result.events, Ok(expected), "suffix {suffix:02x?}");
            assert_eq!(result.consumed_bits, 16);
            assert_eq!(result.remaining_bits, 0);
        }
    }

    #[test]
    fn invalid_stuffing_in_byte_lcup_minus_2_is_still_rejected() {
        let suffix = [0xff, 0x9f, 0x00];
        assert!(model_events(&suffix, 32).is_none());
        assert!(matches!(
            agreed_events(&suffix, 32).events,
            Err(HtLayoutError::StreamStuffedByteInvalid {
                stream: HtCleanupStreamKind::Mel,
                byte: 0x9f,
                ..
            })
        ));
    }

    #[test]
    fn fast_and_checked_readers_match_the_model_on_varied_suffixes() {
        const BYTES: [u8; 8] = [0x00, 0x0f, 0x5a, 0x7f, 0x80, 0x8f, 0xf0, 0xff];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut accepted, mut rejected, mut filled) = (0, 0, 0);
        for _ in 0..4000 {
            let len = 2 + (next() % 6) as usize;
            let suffix: Vec<u8> = (0..len)
                .map(|_| {
                    let value = next();
                    if value & 1 == 0 {
                        BYTES[(value >> 1) as usize % BYTES.len()]
                    } else {
                        (value >> 8) as u8
                    }
                })
                .collect();
            let count = (next() % 201) as usize;
            let result = agreed_events(&suffix, count);
            let stored_bits = (len - 1) * 8;
            assert!(result.consumed_bits <= stored_bits);
            match model_events(&suffix, count) {
                Some((expected, fetched)) => {
                    assert_eq!(result.events, Ok(expected), "suffix {suffix:02x?}");
                    assert_eq!(result.consumed_bits + result.remaining_bits, stored_bits);
                    accepted += 1;
                    if fetched > len - 1 {
                        filled += 1;
                    }
                }
                None => {
                    assert!(
                        matches!(
                            result.events,
                            Err(HtLayoutError::StreamStuffedByteInvalid { .. })
                        ),
                        "suffix {suffix:02x?}"
                    );
                    rejected += 1;
                }
            }
        }
        assert!(accepted > 1000 && rejected > 100 && filled > 500);
    }
}

mod wide_cleanup;
pub use wide_cleanup::HtCleanupMagnitude;
