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
//! This crate owns HT block decoding, the encoding of HT cleanup passes and of
//! the refinement passes that follow one, and explicit unsupported-case
//! reporting for unimplemented HT modes.

extern crate alloc;

use core::fmt;

mod block_encoder;
mod code_block;
#[cfg(feature = "std")]
#[path = "openjph_fast_cleanup.rs"]
mod fast_cleanup;
mod ht_vlc_tables;
#[cfg(feature = "std")]
mod openjph_decoder;
mod refinement_encoder;

#[cfg(feature = "std")]
use openjph_decoder::cleanup_bitplane_from_missing_msbs;

pub use block_encoder::{
    HtCleanupBlockError, HtCleanupEncodeError, HtCleanupEncodedBlock, encode_ht_cleanup_block,
    try_encode_ht_cleanup_block,
};
#[cfg(feature = "std")]
pub use code_block::trace_ht_cleanup;
pub use code_block::{
    HT_CLEANUP_TRACE_MAX_MAGNITUDE_SIGN_BITS, HT_SET_MAX_MAGNITUDE_BITPLANES, HtCleanupSample,
    HtCleanupTraceEnd, HtSetDecodeError, HtSetDecodeErrorKind, HtSetDecodeRequest, HtSetForm,
    HtSetScratch, decode_ht_set, decode_ht_set_as, validate_ht_refinement_segment,
};
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use code_block::{HtCleanupAudit, audit_ht_cleanup};

pub use ht_vlc_tables::{
    HtVlcStandardTableKind, ht_vlc_initial_lookup_table, ht_vlc_noninitial_lookup_table,
    ht_vlc_standard_lookup_table,
};
pub use refinement_encoder::{
    HtRefinementEncodeError, HtRefinementEncodeRequest, HtRefinementEncodedSegment,
    encode_ht_refinement_segment,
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
    /// Both fields zero denote refused storage, which can also be tested
    /// with [`Self::is_allocation_failure`].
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
    Mel,
    Vlc,
}

impl HtLayoutError {
    #[cfg(feature = "std")]
    const fn allocation_failed() -> Self {
        Self::BufferTooSmall {
            required: 0,
            actual: 0,
        }
    }

    /// The system refused storage. A short buffer always requires more
    /// than was supplied, so the two cases are distinct.
    #[must_use]
    pub const fn is_allocation_failure(&self) -> bool {
        matches!(
            self,
            Self::BufferTooSmall {
                required: 0,
                actual: 0
            }
        )
    }
}

impl fmt::Display for HtLayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            error if error.is_allocation_failure() => {
                f.write_str("could not allocate HT cleanup reader storage")
            }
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

    /// Total HT octets in the code-block.
    pub fn octet_count(self) -> usize {
        self.line_pairs * self.octet_columns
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

    #[cfg(feature = "std")]
    fn advance_with_codeword(&mut self, codeword: HtVlcQuadCodeword) {
        self.next_context = match self.mode {
            HtVlcContextProgressionMode::Initial => HtVlcContext(codeword.next_initial_context()),
            HtVlcContextProgressionMode::NonInitial => {
                HtVlcContext(codeword.next_noninitial_west_context())
            }
        };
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

/// Consumed or remaining side-input item counts for stateful HT cleanup VLC
/// traversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtVlcLinePairCleanupSideInputCounts {
    pub quad_side_bits: usize,
    pub odd_tail_u_values: usize,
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

#[cfg(feature = "std")]
#[inline(always)]
fn ht_cleanup_south_context(south_west: u32, south_east: u32) -> u8 {
    u8::from(south_west != 0) | (u8::from(south_east != 0) << 2)
}

#[cfg(feature = "std")]
#[inline(always)]
fn ht_cleanup_quad_kappa(codeword: HtVlcQuadCodeword, south_west: u32, south_east: u32) -> u8 {
    if codeword.significance_bits().count_ones() <= 1 {
        return 1;
    }
    let predictor = south_west | south_east | 2;
    (u32::BITS - 1 - predictor.leading_zeros()).max(1) as u8
}

#[cfg(feature = "std")]
#[inline(always)]
fn decode_vlc_cleanup_pair(
    prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
    progression: &mut HtVlcContextProgression,
    south: [u32; 3],
) -> Result<(HtVlcQuadCodeword, HtVlcQuadCodeword, HtVlcUvlcPair), HtLayoutError> {
    decode_cleanup_pair::<false>(&mut prepared.vlc, &mut prepared.mel, progression, south)
}

#[cfg(feature = "std")]
#[inline(always)]
fn decode_cleanup_pair<const READ_AHEAD: bool>(
    vlc: &mut fast_cleanup::FastVlcReader<'_>,
    mel: &mut fast_cleanup::FastMelReader<'_>,
    progression: &mut HtVlcContextProgression,
    south: [u32; 3],
) -> Result<(HtVlcQuadCodeword, HtVlcQuadCodeword, HtVlcUvlcPair), HtLayoutError> {
    let (first, second, mut pair) = read_cleanup_pair::<READ_AHEAD>(
        vlc,
        mel,
        progression,
        ht_cleanup_south_context(south[0], south[1]),
        ht_cleanup_south_context(south[1], south[2]),
    )?;
    let first_kappa = ht_cleanup_quad_kappa(first, south[0], south[1]);
    let second_kappa = ht_cleanup_quad_kappa(second, south[1], south[2]);
    pair.first = pair
        .first
        .checked_add(u16::from(first_kappa - 1))
        .ok_or(HtLayoutError::SizeOverflow)?;
    pair.second = pair
        .second
        .checked_add(u16::from(second_kappa - 1))
        .ok_or(HtLayoutError::SizeOverflow)?;
    Ok((first, second, pair))
}

// The VLC contexts use only significance. Leave the predictor contribution
// to the caller so a row can resolve its magnitude bounds in parallel.
#[cfg(feature = "std")]
#[inline(always)]
fn read_cleanup_pair<const READ_AHEAD: bool>(
    vlc: &mut fast_cleanup::FastVlcReader<'_>,
    mel: &mut fast_cleanup::FastMelReader<'_>,
    progression: &mut HtVlcContextProgression,
    first_south: u8,
    second_south: u8,
) -> Result<(HtVlcQuadCodeword, HtVlcQuadCodeword, HtVlcUvlcPair), HtLayoutError> {
    let first_context = HtVlcContext::new(progression.next_context().get() | first_south)
        .ok_or(HtLayoutError::SizeOverflow)?;
    let (first, second, pair) = if progression.mode() == HtVlcContextProgressionMode::NonInitial
        && let Some(decoded) =
            vlc.try_decode_noninitial_pair::<READ_AHEAD>(first_context, second_south)
    {
        decoded
    } else {
        decode_vlc_cleanup_pair_separately(vlc, mel, *progression, first_context, second_south)?
    };
    progression.advance_with_codeword(second);
    Ok((first, second, pair))
}

// Keep the initial line, potential MEL events, stuffing and short tails in
// stream order. A run of suppressed codewords may leave the initial nibble
// unread even on later lines. Keep the MEL gates in the loop so sparse
// pairs without offsets need no call to the UVLC reader.
#[cfg(feature = "std")]
#[inline(always)]
fn decode_vlc_cleanup_pair_separately(
    vlc: &mut fast_cleanup::FastVlcReader<'_>,
    mel: &mut fast_cleanup::FastMelReader<'_>,
    mut progression: HtVlcContextProgression,
    first_context: HtVlcContext,
    second_south: u8,
) -> Result<(HtVlcQuadCodeword, HtVlcQuadCodeword, HtVlcUvlcPair), HtLayoutError> {
    let table = progression.standard_lookup_table();
    let first_event = fast_cleanup::decode_zero_context_event(mel, first_context)?;
    let first = vlc.decode_codeword(table, first_context, first_event)?;
    progression.advance_with_codeword(first);
    let second_context = HtVlcContext::new(progression.next_context().get() | second_south)
        .ok_or(HtLayoutError::SizeOverflow)?;
    let second_event = fast_cleanup::decode_zero_context_event(mel, second_context)?;
    let second = vlc.decode_codeword(table, second_context, second_event)?;
    let pair = if first.u_offset() || second.u_offset() {
        fast_cleanup::decode_uvlc_pair(vlc, progression.mode(), mel, first, second)?
    } else {
        HtVlcUvlcPair {
            first: 1,
            second: 1,
            consumed_bits: 0,
        }
    };
    Ok((first, second, pair))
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
        let full_octets = width % 4 == 0 && height % 2 == 0;
        let mut summary = HtVlcBlockCleanupDecode {
            line_pair_count: 0,
            step_count: 0,
            symbol_count: 0,
        };

        if full_octets {
            // Deeper blocks can exceed the 16-bit octet reader. Select
            // their checked quad materialiser once for the entire block.
            let decode = if missing_most_significant_bitplanes >= 15 {
                decode_vlc_cleanup_full_octets_direct_scalar::<CHECKED, true>
            } else {
                decode_vlc_cleanup_full_octets_direct_scalar::<CHECKED, false>
            };
            summary = decode(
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
            let mut quad_column = 0;
            while quad_column < self.quad_columns() {
                if quad_column + 1 < self.quad_columns() {
                    let second_quad_column = quad_column + 1;
                    let south = match previous_south {
                        Some(predictors) => *predictors
                            .get(quad_column..)
                            .and_then(|tail| tail.first_chunk::<3>())
                            .ok_or(HtLayoutError::SizeOverflow)?,
                        None => [0; 3],
                    };
                    let (first_codeword, second_codeword, uvlc_pair) =
                        decode_vlc_cleanup_pair(prepared, &mut progression, south)?;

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
                    let [west, east] = match previous_south {
                        Some(predictors) => *predictors
                            .get(quad_column..)
                            .and_then(|tail| tail.first_chunk::<2>())
                            .ok_or(HtLayoutError::SizeOverflow)?,
                        None => [0; 2],
                    };
                    let context = HtVlcContext::new(
                        progression.next_context().get() | ht_cleanup_south_context(west, east),
                    )
                    .ok_or(HtLayoutError::SizeOverflow)?;
                    let event =
                        fast_cleanup::decode_zero_context_event(&mut prepared.mel, context)?;
                    let first_codeword = prepared.vlc.decode_codeword(
                        progression.standard_lookup_table(),
                        context,
                        event,
                    )?;
                    let first_kappa = ht_cleanup_quad_kappa(first_codeword, west, east);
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
fn decode_vlc_cleanup_full_octet_line_pair<
    const INITIAL: bool,
    const CHECKED: bool,
    const WIDE: bool,
>(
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
        let (first_codeword, second_codeword, uvlc_pair) =
            decode_vlc_cleanup_pair(prepared, &mut progression, south)?;

        if !WIDE
            && CHECKED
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
        if WIDE {
            let first = decode_wide_quad(
                &mut prepared.magnitude_sign,
                first_codeword,
                uvlc_pair.first,
                cleanup_bitplane,
                &mut predictors[..2],
            )?;
            top_output[..2].copy_from_slice(&first[..2]);
            bottom_output[..2].copy_from_slice(&first[2..]);
            let second = decode_wide_quad(
                &mut prepared.magnitude_sign,
                second_codeword,
                uvlc_pair.second,
                cleanup_bitplane,
                &mut predictors[1..],
            )?;
            top_output[2..].copy_from_slice(&second[..2]);
            bottom_output[2..].copy_from_slice(&second[2..]);
            continue;
        }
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
fn decode_vlc_cleanup_initial_full_octet_line_pair<const CHECKED: bool, const WIDE: bool>(
    prepared: &mut fast_cleanup::PreparedHtCleanupBlock<'_>,
    cleanup_bitplane: u8,
    top_row: &mut [i32],
    bottom_row: &mut [i32],
    next_south_predictors: &mut [u32],
) -> Result<(), HtLayoutError> {
    decode_vlc_cleanup_full_octet_line_pair::<true, CHECKED, WIDE>(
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
fn decode_vlc_cleanup_full_octets_direct_scalar<'a, const CHECKED: bool, const WIDE: bool>(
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
        decode_vlc_cleanup_initial_full_octet_line_pair::<CHECKED, WIDE>(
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
        decode_vlc_cleanup_full_octet_line_pair::<false, CHECKED, WIDE>(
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

/// End offsets and explicit-bit masks in the single word for a dense quad.
/// Each of the four exponent reductions removes one bit from its slot.
#[cfg(feature = "std")]
#[derive(Clone, Copy)]
struct DenseQuadLayout {
    ends: [u8; 4],
    masks: [u16; 4],
}

#[cfg(feature = "std")]
static DENSE_QUAD_LAYOUTS: [[DenseQuadLayout; 16]; 14] = {
    let mut layouts = [[DenseQuadLayout {
        ends: [0; 4],
        masks: [0; 4],
    }; 16]; 14];
    let mut u = 1;
    while u <= 14 {
        let mut reductions = 0;
        while reductions < 16 {
            let layout = &mut layouts[u - 1][reductions];
            let mut slot = 0;
            let mut end = 0;
            while slot < 4 {
                let length = u - ((reductions >> slot) & 1);
                end += length;
                layout.ends[slot] = end as u8;
                layout.masks[slot] = (1 << length) - 1;
                slot += 1;
            }
            reductions += 1;
        }
        u += 1;
    }
    layouts
};

/// Return a complete quad in row order. Blocks on this path have at least 15
/// skipped bitplanes, so the cleanup shift is at most 14. With at most 14
/// explicit bits even an embedded bit and the centring increment fit the
/// signed store after scaling.
#[cfg(feature = "std")]
#[inline(always)]
fn decode_wide_quad(
    magnitude_sign: &mut fast_cleanup::FastMagSgnReader<'_>,
    codeword: HtVlcQuadCodeword,
    u_value: u16,
    cleanup_bitplane: u8,
    predictors: &mut [u32],
) -> Result<[i32; 4], HtLayoutError> {
    debug_assert!((1..=15).contains(&cleanup_bitplane));
    if !fast_cleanup::dense_quad_fits(codeword, u_value) {
        return decode_wide_quad_checked(
            magnitude_sign,
            codeword,
            u_value,
            cleanup_bitplane,
            predictors,
        );
    }
    let layout = &DENSE_QUAD_LAYOUTS[usize::from(u_value - 1)]
        [usize::from(codeword.magnitude_exponent_reduction_bits())];
    let word = magnitude_sign.take_dense_quad_word(u32::from(layout.ends[3]));
    let sample = |slot: usize, bits: u64| {
        let mask = u32::from(layout.masks[slot]);
        let raw = bits as u32 & mask;
        let embedded = if codeword.embedded_magnitude_bits() & (1 << slot) != 0 {
            mask + 1
        } else {
            0
        };
        let predictor = raw | embedded | 1;
        let magnitude = ((predictor + 2) << (cleanup_bitplane - 1)) as i32;
        let coefficient = if raw & 1 == 0 { magnitude } else { -magnitude };
        (coefficient, predictor)
    };
    let (a, _) = sample(0, word);
    let (b, left) = sample(1, word >> layout.ends[0]);
    let (c, _) = sample(2, word >> layout.ends[1]);
    let (d, right) = sample(3, word >> layout.ends[2]);
    predictors[0] |= left;
    predictors[1] |= right;
    Ok([a, c, b, d])
}

/// Sparse or wider quad. Keep the original per-sample checks and commit
/// neither output nor predictors if a sample fails.
#[cfg(feature = "std")]
#[inline(never)]
fn decode_wide_quad_checked(
    magnitude_sign: &mut fast_cleanup::FastMagSgnReader<'_>,
    codeword: HtVlcQuadCodeword,
    u_value: u16,
    cleanup_bitplane: u8,
    predictors: &mut [u32],
) -> Result<[i32; 4], HtLayoutError> {
    let mut quad = [0_i32; 4];
    let Some(4) = decode_vlc_cleanup_quad_direct_scalar(
        magnitude_sign,
        codeword,
        u_value,
        2,
        2,
        0,
        0,
        cleanup_bitplane,
        &mut quad,
        predictors,
    )?
    else {
        return Err(HtLayoutError::SizeOverflow);
    };
    Ok(quad)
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

    // Four significant slots in a complete quad can share a single read.
    // Even with an embedded bit above U explicit bits, adding two and
    // shifting then fits i32. Keep the individual checks for larger values.
    if present_mask == 0x0f
        && fast_cleanup::dense_quad_fits(codeword, u_value)
        && u32::from(u_value) + u32::from(cleanup_shift) <= 29
    {
        let [a, b, c, d] = fast_cleanup::decode_dense_quad(
            magnitude_sign,
            codeword,
            u_value,
            u32::from(cleanup_shift),
        );
        output[top_left] = a.coefficient;
        output[top_left + width] = b.coefficient;
        output[top_left + 1] = c.coefficient;
        output[top_left + width + 1] = d.coefficient;
        next_south_predictors[quad_column] |= b.predictor;
        next_south_predictors[quad_column + 1] |= d.predictor;
        return Ok(Some(4));
    }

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
    fn every_dense_layout_matches_scalar_quads_in_deeper_blocks() {
        let prepared = fast_cleanup::PreparedHtCleanupBlock::new(HtCleanupPassSegmentViews {
            magnitude_sign: &[0x95, 0xff, 0x53, 0x27, 0x90, 0xbd, 0x18, 0x4a],
            mel_vlc: &[0, 0],
        })
        .unwrap();
        for offset in 0..8 {
            let mut start = prepared.clone();
            start.magnitude_sign.take(offset).unwrap();
            for u in 1..=14 {
                for reductions in 0..16 {
                    // At U = 1 reduced slots consume no explicit bits.
                    for (plane, embedded) in [(1, 0), (15, reductions)] {
                        let codeword = HtVlcQuadCodeword::from_table_word(
                            (reductions << 12) | (embedded << 8) | 0xf0,
                        );
                        let mut grouped = start.clone();
                        let mut scalar = start.clone();
                        let mut actual = [0x50, 0xa0];
                        let mut expected = actual;
                        let row = decode_wide_quad(
                            &mut grouped.magnitude_sign,
                            codeword,
                            u,
                            plane,
                            &mut actual,
                        )
                        .unwrap();
                        let reference = decode_wide_quad_checked(
                            &mut scalar.magnitude_sign,
                            codeword,
                            u,
                            plane,
                            &mut expected,
                        )
                        .unwrap();
                        assert_eq!(row, reference);
                        assert_eq!(actual, expected);
                        assert_eq!(grouped.consumed_bits(), scalar.consumed_bits());
                        assert_eq!(
                            grouped.magnitude_sign.take(12),
                            scalar.magnitude_sign.take(12)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn wide_octets_match_quad_progress_and_partial_writes() {
        use emuella_j2k_accel::{HtCleanupBackend, ht_cleanup_dispatch_for_backend};

        // A zero last column lets the same segment drive both the complete
        // octets and a cropped layout that always uses individual quads.
        let rows = [
            [3, -5, 7, -11, 4, 6, -131_070, 1, 12, -33, 7, 0],
            [-12, 8, 11, 71, -9, -1, 3, 65_535, 4, 1, -8, 0],
            [29, -1, 2, 3, 65_534, -1, 8, 1, -8, 7, 1, 0],
            [8, -15, 3, 9, -2, 3, 1, -8, -3, 5, 2, 0],
        ];
        let samples = rows.as_flattened();
        let encoded = encode_ht_cleanup_block(samples, 12, 4, 12, 17)
            .unwrap()
            .unwrap();
        let segment = &encoded.segment;
        let views = HtCleanupPassSegmentLayout::from_cleanup_pass_bytes(segment)
            .unwrap()
            .split_segment(segment)
            .unwrap();
        for skipped in [15, 16, 29] {
            let mut full = fast_cleanup::PreparedHtCleanupBlock::new_for_block_with_magsgn_storage(
                views,
                samples.len(),
                fast_cleanup::PreparedMagSgnStorage::default(),
                ht_cleanup_dispatch_for_backend(HtCleanupBackend::Scalar).unwrap(),
            )
            .unwrap();
            let mut cropped = full.clone();
            let mut actual = [[i32::MIN; 12]; 4];
            let mut expected = [[i32::MIN; 11]; 4];
            let reference = HtBlockLayout::new(HtCodeBlockDimensions::new(11, 4).unwrap())
                .try_decode_vlc_cleanup_segment_groups_direct_scalar_checked(
                    &mut cropped,
                    skipped,
                    expected.as_flattened_mut(),
                );
            let result = decode_vlc_cleanup_full_octets_direct_scalar::<true, true>(
                HtBlockLayout::new(HtCodeBlockDimensions::new(12, 4).unwrap()),
                &mut full,
                cleanup_bitplane_from_missing_msbs(skipped).unwrap(),
                7,
                actual.as_flattened_mut(),
                &mut [0; 7],
                &mut [0; 7],
            );
            if skipped == 15 {
                assert_eq!(reference, Err(HtLayoutError::SizeOverflow));
                assert_eq!(result, Err(HtLayoutError::SizeOverflow));
            } else {
                assert!(reference.unwrap().is_some());
                assert_eq!(result.unwrap().symbol_count, 48);
            }
            for (row, cropped_row) in actual.iter().zip(&expected) {
                assert_eq!(&row[..11], cropped_row);
            }
            assert_eq!(full.consumed_bits(), cropped.consumed_bits());
        }
    }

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

    /// Number of stored bits already consumed by this cursor. Synthesised
    /// `0xFF` fill beyond the stored bytes is not counted.
    pub fn consumed_bits(&self) -> usize {
        if self.virtual_fill {
            return self.bytes.len() * 8;
        }
        self.byte_offset * 8 - usize::from(self.bits_remaining_in_current)
    }

    /// Number of unread stored bits left in this cursor; zero once reads have
    /// reached synthesised fill.
    pub fn remaining_bits(&self) -> usize {
        if self.virtual_fill {
            return 0;
        }
        (self.bytes.len() - self.byte_offset) * 8 + usize::from(self.bits_remaining_in_current)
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
}
