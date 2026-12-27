//! Experimental C ABI for JPEG 2000 Part 1 and HTJ2K codestreams and JP2 and
//! JPH files: decoding from positioned sources, and encoding. JPX files: reading
//! their descriptions, layers and pictures, and writing. Motion JPEG 2000
//! files: reading their tracks, frames and audio, and writing.
#![doc = include_str!("rust-safety.md")]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(panic = "abort")]
compile_error!("emuella-j2k-capi requires panic=unwind for ABI containment");

use std::ffi::{c_char, c_void};
use std::mem::{align_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use emuella_j2k::{CodestreamSource, SourceError, SourceErrorKind};
use emuella_j2k::{
    ColorModel, ComponentLayout, DecodeMode, DecodeOptions, DecodeShape, GridResolution,
    InputFormat, InspectOptions, Metadata, SupportStatus, UnsupportedFeature,
    decode_component_info, decode_partial_component_info, decode_partial_info,
    decode_rendered_partial_info, decode_shape, inspect,
};
use emuella_j2k::{
    ComponentDomain, ComponentInfo, ComponentSelection, DecodeLimits, Image, ImageData, ImageInfo,
    ImageViewMut, J2kError, Part1DecodeWorkspace, Part1ExecutionOptions, Part1SourceIndex,
    Part1SourceIndexLimits, PartialDecodeOptions, PlaneMut, Region, ResolutionLevel, SampleEndian,
    SampleFormat, SourceDecoder, TileSelection, execute_prepared_part1_decode,
    inspect_part1_source, prepare_part1_decode_from_source,
};

mod cancel;
mod encode;
mod encode_part2;
mod files;
mod icc_profiles;
mod jpx;
mod jpx_frames;
mod jpx_write;
mod mj2;
mod mj2_write;
pub use cancel::*;
pub use encode::*;
pub use encode_part2::*;
pub use files::*;
pub use icc_profiles::*;
pub use jpx::*;
pub use jpx_frames::*;
pub use jpx_write::*;
pub use mj2::*;
pub use mj2_write::*;

pub type EmuellaJ2kStatus = u32;
pub const EMUELLA_J2K_STATUS_OK: EmuellaJ2kStatus = 0;
/// An argument that this library refuses before it reads or codes anything, or
/// a parameter that the codec names.
pub const EMUELLA_J2K_STATUS_INVALID_ARGUMENT: EmuellaJ2kStatus = 1;
/// Damaged or truncated input, or a sample outside its declared precision. The
/// codec also reports so an image whose dimensions, stride or step overflow its
/// arithmetic.
pub const EMUELLA_J2K_STATUS_INVALID_INPUT: EmuellaJ2kStatus = 2;
pub const EMUELLA_J2K_STATUS_UNSUPPORTED: EmuellaJ2kStatus = 3;
pub const EMUELLA_J2K_STATUS_SOURCE_IO: EmuellaJ2kStatus = 4;
/// A stated limit was exceeded, or there was no storage for the work.
/// `emuella_j2k_error_allocation_failed` tells the two apart.
pub const EMUELLA_J2K_STATUS_RESOURCE_LIMIT: EmuellaJ2kStatus = 5;
pub const EMUELLA_J2K_STATUS_INTERNAL: EmuellaJ2kStatus = 6;
pub const EMUELLA_J2K_STATUS_PANIC: EmuellaJ2kStatus = 7;

/// Experimental ABI version. Major zero carries no compatibility promise.
pub const EMUELLA_J2K_ABI_VERSION: u32 = 0;
pub const EMUELLA_J2K_ENDIAN_NONE: u8 = 0;
pub const EMUELLA_J2K_ENDIAN_LITTLE: u8 = 1;
pub const EMUELLA_J2K_ENDIAN_BIG: u8 = 2;
/// A general request decodes the whole image.
pub const EMUELLA_J2K_WINDOW_IMAGE: u8 = 0;
/// A general request decodes its image-relative region.
pub const EMUELLA_J2K_WINDOW_REGION: u8 = 1;
/// A general request decodes one tile of the SIZ tile grid, clipped to the image.
pub const EMUELLA_J2K_WINDOW_TILE: u8 = 2;
/// Reconstructed image components, after any inverse component transform.
pub const EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE: u8 = 0;
/// Codestream components, before any inverse component transform.
pub const EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM: u8 = 1;
/// Inline component slots of a general request; a C request limit, not codec admission.
pub const EMUELLA_J2K_GENERAL_COMPONENT_SLOTS: u16 = 16;

/// A positioned-read callback fills the complete requested destination range.
/// The range has at least one byte.
/// Any non-zero return is translated to source I/O failure.
pub type EmuellaJ2kReadAtFn = Option<
    unsafe extern "C" fn(
        context: *mut c_void,
        offset: u64,
        destination: *mut u8,
        length: usize,
    ) -> EmuellaJ2kStatus,
>;

#[repr(C)]
#[derive(Clone, Copy)]
/// Consumer-owned positioned source descriptor borrowed by a decoder.
pub struct EmuellaJ2kSourceV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub length: u64,
    pub context: *mut c_void,
    pub read_at: EmuellaJ2kReadAtFn,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Explicit positive ceilings for required retained Part 1 source indexing.
/// Marker bytes exclude metadata overhead; counts bound retained descriptors.
/// Zero ceilings or a non-zero reserved field are invalid arguments.
pub struct EmuellaJ2kSourceIndexOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub max_header_bytes: u64,
    pub max_markers: u32,
    pub max_tile_parts: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Reference-image properties or decoded image properties. The sample
/// fields are image-level. For mixed precision, signedness or subsampling,
/// use each `EmuellaJ2kComponentInfoV0` for the plane's format and geometry.
pub struct EmuellaJ2kImageInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub width: u32,
    pub height: u32,
    pub component_count: u16,
    pub bits_per_sample: u8,
    pub is_signed: u8,
    pub byte_order: u8,
    pub reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Geometry and sample representation of a native component or rendered channel.
pub struct EmuellaJ2kComponentInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Native source index for raw and general decodes. Rendered channels
    /// use `EMUELLA_J2K_SOURCE_COMPONENT_NONE`.
    pub source_component: u16,
    pub bits_per_sample: u8,
    pub is_signed: u8,
    pub byte_order: u8,
    pub horizontal_separation: u8,
    pub vertical_separation: u8,
    pub reserved_byte: u8,
    pub width: u32,
    pub height: u32,
    pub x_origin: u32,
    pub y_origin: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// One-component decode request in full-resolution image-relative coordinates.
pub struct EmuellaJ2kDecodeRequestV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub component: u16,
    /// Zero means all quality layers; otherwise the leading layer count.
    pub max_quality_layers: u16,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub discard_levels: u8,
    pub reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// One to four distinct components in caller order, sharing one regional plan.
/// The four-component bound belongs to this ABI, not codec admission. Unused
/// component slots and reserved fields must be zero. Collection is opt-in.
pub struct EmuellaJ2kDecodeComponentsRequestV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub component_count: u16,
    /// Zero means all quality layers; otherwise the leading layer count.
    pub max_quality_layers: u16,
    pub components: [u16; 4],
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub discard_levels: u8,
    /// Zero disables observations; one collects execution work counters.
    pub collect_work: u8,
    pub reserved_bytes: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Immutable observations for one successful decode with collect_work enabled.
/// Work includes unrequested MCT dependencies. Capacities are retained storage,
/// not allocation counts or per-call growth. Source callback bytes are excluded.
pub struct EmuellaJ2kDecodeWorkV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Exactly one preparation per successful call. An indexed decoder keeps
    /// bounded tile plans between calls; a plain decoder keeps none.
    pub preparation_count: u64,
    pub code_blocks_decoded: u64,
    pub tier1_coefficients: u64,
    pub dwt_samples: u64,
    pub synthesis_coefficients_loaded: u64,
    pub synthesis_horizontal_values: u64,
    pub synthesis_vertical_values: u64,
    pub synthesis_lifting_updates: u64,
    pub synthesis_output_samples: u64,
    pub windowed_synthesis_component_tiles: u64,
    pub full_synthesis_component_tiles: u64,
    /// Logical bytes requested for the new C ABI owned output-plane buffers.
    /// Excludes descriptors, plans, workspace, allocator metadata and copies.
    pub output_allocation_bytes: u64,
    /// Actual combined capacity in bytes of those output-plane buffers.
    pub output_capacity_bytes: u64,
    /// Largest retained code-block coefficient capacity, in sample slots.
    pub coefficient_capacity: u64,
    /// Retained fragmented codeword assembly capacity, in bytes.
    pub segment_capacity: u64,
    /// Largest retained tile-axis transform scratch capacity, in sample slots.
    pub transform_capacity: u64,
    /// Largest retained full coefficient-plane capacity, in sample slots.
    pub full_coefficient_plane_capacity: u64,
    /// Largest retained full-transform scratch capacity, in sample slots.
    pub full_transform_scratch_capacity: u64,
    /// Successful output-plane buffer reservation requests in this C ABI call.
    /// Excludes all other allocations; this is not a process allocator count.
    pub output_allocation_count: u64,
    /// Capacity-based heap bytes retained by the complete workspace after this
    /// execution, including private workers; excludes allocator metadata.
    pub workspace_retained_heap_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// One request to a general decoder over a raw Part 1 or HTJ2K codestream.
/// Zero-initialised storage with `struct_size` and `abi_version` set requests
/// the whole image, every component, every layer and the image domain. Fields
/// that the chosen window does not use and every reserved field must be zero.
pub struct EmuellaJ2kGeneralDecodeRequestV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// `EMUELLA_J2K_WINDOW_IMAGE`, `EMUELLA_J2K_WINDOW_REGION` or
    /// `EMUELLA_J2K_WINDOW_TILE`.
    pub window: u8,
    /// Resolution levels to discard; zero decodes at full resolution.
    pub discard_levels: u8,
    /// `EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE` or
    /// `EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM`.
    pub component_domain: u8,
    pub reserved_byte: u8,
    /// Zero selects every component in codestream order; otherwise the count
    /// of leading `components` entries, at most
    /// `EMUELLA_J2K_GENERAL_COMPONENT_SLOTS`. Output follows their order.
    pub component_count: u16,
    /// Zero means all quality layers; otherwise the leading layer count.
    pub max_quality_layers: u16,
    pub components: [u16; 16],
    /// Image-relative full-resolution region for `EMUELLA_J2K_WINDOW_REGION`.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Zero-based SIZ tile-grid position for `EMUELLA_J2K_WINDOW_TILE`.
    pub tile_x: u32,
    pub tile_y: u32,
    /// Zero keeps the facade's default thread budget, one thread unless the
    /// library is built with the facade's `parallel` feature, which makes it
    /// rayon's current pool size; otherwise the most threads one decode may
    /// use, counting the calling thread. The facade caps this budget at 64.
    /// Output does not change.
    pub max_threads: u32,
    pub reserved_word: u32,
    /// Zero keeps the built-in output-sample budget; otherwise the budget for
    /// the summed width times height of every output component.
    pub max_output_samples: u64,
}

/// `EmuellaJ2kComponentInfoV0::source_component` for a rendered channel, which
/// has no single source component. No codestream component has this index.
pub const EMUELLA_J2K_SOURCE_COMPONENT_NONE: u16 = 0xffff;

/// A JP2 file (ISO/IEC 15444-1 Annex I).
pub const EMUELLA_J2K_FORMAT_JP2: u8 = 1;
/// A JPH file (ISO/IEC 15444-15 Annex D).
pub const EMUELLA_J2K_FORMAT_JPH: u8 = 2;

/// Rendered output: the container's colour, palette, channel and opacity
/// presentation. Zero, so a zero-initialised container request renders.
pub const EMUELLA_J2K_DECODE_MODE_RENDERED: u8 = 0;
/// Native codestream components, without the container's presentation boxes.
pub const EMUELLA_J2K_DECODE_MODE_COMPONENTS: u8 = 1;

/// Inspection reports support. Check rendered shape for presentation of
/// the whole file, particularly when several codestreams are present.
pub const EMUELLA_J2K_SUPPORT_SUPPORTED: u8 = 0;
/// Inspection refuses rendering; the feature field names the reason.
pub const EMUELLA_J2K_SUPPORT_UNSUPPORTED: u8 = 1;
/// Inspection could not classify rendering support.
pub const EMUELLA_J2K_SUPPORT_UNKNOWN: u8 = 2;

/// No unsupported feature: the value for every result other than an
/// `UNSUPPORTED` facade refusal.
pub const EMUELLA_J2K_FEATURE_NONE: u8 = 0;
/// Input file or codestream family or profile.
pub const EMUELLA_J2K_FEATURE_INPUT_FORMAT: u8 = 1;
/// Requested encoded output format.
pub const EMUELLA_J2K_FEATURE_OUTPUT_FORMAT: u8 = 2;
/// Container box or presentation structure.
pub const EMUELLA_J2K_FEATURE_CONTAINER_BOX: u8 = 3;
/// Codestream marker or marker segment.
pub const EMUELLA_J2K_FEATURE_MARKER_SEGMENT: u8 = 4;
/// Packet progression order.
pub const EMUELLA_J2K_FEATURE_PROGRESSION_ORDER: u8 = 5;
/// Wavelet transform or decomposition.
pub const EMUELLA_J2K_FEATURE_WAVELET_TRANSFORM: u8 = 6;
/// Entropy coding mode.
pub const EMUELLA_J2K_FEATURE_ENTROPY_CODER: u8 = 7;
/// Colour interpretation or conversion.
pub const EMUELLA_J2K_FEATURE_COLOR_MODEL: u8 = 8;
/// Component selection or storage layout.
pub const EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT: u8 = 9;
/// Region, tile or reduced-resolution request.
pub const EMUELLA_J2K_FEATURE_PARTIAL_DECODE_MODE: u8 = 10;
/// Incremental input operation.
pub const EMUELLA_J2K_FEATURE_INCREMENTAL_INPUT: u8 = 11;
/// A feature added by a later facade release that has no value here yet.
pub const EMUELLA_J2K_FEATURE_OTHER: u8 = 255;

/// No colour interpretation inferred.
pub const EMUELLA_J2K_COLOR_MODEL_UNKNOWN: u8 = 0;
/// One greyscale channel.
pub const EMUELLA_J2K_COLOR_MODEL_GRAYSCALE: u8 = 1;
/// Red, green and blue.
pub const EMUELLA_J2K_COLOR_MODEL_RGB: u8 = 2;
/// Red, green, blue and straight (unassociated) alpha.
pub const EMUELLA_J2K_COLOR_MODEL_RGBA: u8 = 3;
/// Red, green, blue and premultiplied alpha, returned as stored.
pub const EMUELLA_J2K_COLOR_MODEL_RGBA_PREMULTIPLIED: u8 = 4;
/// Luma and two chroma channels.
pub const EMUELLA_J2K_COLOR_MODEL_YCBCR: u8 = 5;
/// Cyan, magenta, yellow and black, as a layer of a JPX file has them.
pub const EMUELLA_J2K_COLOR_MODEL_CMYK: u8 = 6;

/// Default ceiling on the bytes a container decoder reads into memory: 256 MiB.
pub const EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES: u64 = 256 << 20;

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Options for opening a container decoder.
pub struct EmuellaJ2kContainerOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Zero keeps `EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES`; otherwise the
    /// largest source length the decoder reads into memory.
    pub max_file_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// One grid resolution of a JP2 or JPH Resolution box, as stored: vertical and
/// horizontal numerator, denominator and exponent, in reference grid points
/// per metre.
pub struct EmuellaJ2kGridResolutionV0 {
    pub vertical_numerator: u16,
    pub vertical_denominator: u16,
    pub horizontal_numerator: u16,
    pub horizontal_denominator: u16,
    pub vertical_exponent: i8,
    pub horizontal_exponent: i8,
    pub reserved_bytes: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Container properties that inspection reports for a JP2 or JPH file.
pub struct EmuellaJ2kContainerInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// `EMUELLA_J2K_FORMAT_JP2` or `EMUELLA_J2K_FORMAT_JPH`.
    pub format: u8,
    /// An `EMUELLA_J2K_SUPPORT_*` value for rendering the whole file.
    pub support: u8,
    /// An `EMUELLA_J2K_FEATURE_*` value when `support` is unsupported.
    pub unsupported_feature: u8,
    /// One when `capture` holds a stored capture resolution (`resc`).
    pub has_capture_resolution: u8,
    /// One when `display` holds a stored default display resolution (`resd`).
    pub has_display_resolution: u8,
    pub reserved_bytes: [u8; 3],
    /// Contiguous codestream boxes in the file.
    pub codestream_count: u32,
    pub reserved_word: u32,
    pub capture: EmuellaJ2kGridResolutionV0,
    pub display: EmuellaJ2kGridResolutionV0,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// The full-image rendered output shape, resolved without decoding samples.
pub struct EmuellaJ2kRenderedShapeV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub width: u32,
    pub height: u32,
    /// Components in the codestream.
    pub codestream_components: u16,
    /// Rendered colour channels, excluding opacity.
    pub colour_channels: u16,
    /// Rendered output channels, including opacity.
    pub output_components: u16,
    /// An `EMUELLA_J2K_COLOR_MODEL_*` value.
    pub color_model: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// One request to a container decoder over a JP2 or JPH file. The fields after
/// `mode` mean what they mean in `EmuellaJ2kGeneralDecodeRequestV0`.
/// Zero-initialised storage with `struct_size` and `abi_version` set requests
/// the whole rendered image. Rendered requests for a window other than the
/// whole image, or with discarded resolution levels, go to the facade's
/// rendered partial operation; a whole-image rendered request uses the image
/// component domain. Fields that the chosen window does not use and every reserved field
/// must be zero.
pub struct EmuellaJ2kContainerDecodeRequestV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub window: u8,
    pub discard_levels: u8,
    pub component_domain: u8,
    /// `EMUELLA_J2K_DECODE_MODE_RENDERED` or `EMUELLA_J2K_DECODE_MODE_COMPONENTS`.
    pub mode: u8,
    pub component_count: u16,
    pub max_quality_layers: u16,
    pub components: [u16; 16],
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub tile_x: u32,
    pub tile_y: u32,
    pub max_threads: u32,
    pub reserved_word: u32,
    pub max_output_samples: u64,
}

// Both arrays are part of the existing V0 layouts. Keep their literal
// lengths for cbindgen and check them against the advertised slot count.
const _: fn(
    EmuellaJ2kGeneralDecodeRequestV0,
) -> [u16; EMUELLA_J2K_GENERAL_COMPONENT_SLOTS as usize] = |request| request.components;
const _: fn(
    EmuellaJ2kContainerDecodeRequestV0,
) -> [u16; EMUELLA_J2K_GENERAL_COMPONENT_SLOTS as usize] = |request| request.components;

#[repr(C)]
#[derive(Clone, Copy)]
struct AbiHeader {
    struct_size: usize,
    abi_version: u32,
}

pub enum EmuellaJ2kDecoder {}
pub enum EmuellaJ2kInspection {}
pub enum EmuellaJ2kWorkspace {}
pub enum EmuellaJ2kImage {}
pub enum EmuellaJ2kError {}
pub enum EmuellaJ2kGeneralDecoder {}
pub enum EmuellaJ2kContainerDecoder {}

#[derive(Clone, Copy)]
struct CallbackSource {
    context_address: usize,
    length: u64,
    read_at: unsafe extern "C" fn(*mut c_void, u64, *mut u8, usize) -> EmuellaJ2kStatus,
}

impl CodestreamSource for CallbackSource {
    fn len(&self) -> Result<u64, SourceError> {
        Ok(self.length)
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), SourceError> {
        let requested = destination.len() as u64;
        let available = self.length.saturating_sub(offset);
        let end = offset.checked_add(requested).ok_or_else(|| {
            SourceError::new(
                SourceErrorKind::OutOfRange,
                offset,
                requested,
                available,
                "positioned callback range overflowed u64",
            )
        })?;
        if end > self.length {
            return Err(SourceError::new(
                SourceErrorKind::ShortRead,
                offset,
                requested,
                available,
                "positioned callback range exceeds the declared source length",
            ));
        }
        if destination.is_empty() {
            // The pointer to no bytes is not one that C could use.
            return Ok(());
        }
        // SAFETY: source creation validated the callback pointer and retained
        // the context's exposed-provenance address. The consumer contract keeps
        // that allocation valid and the callback non-unwinding for the decoder
        // lifetime. `destination` is valid, aligned byte storage, exclusively
        // borrowed for this synchronous call, and the callback may neither
        // retain it nor write beyond `destination.len()`.
        let status = unsafe {
            (self.read_at)(
                ptr::with_exposed_provenance_mut(self.context_address),
                offset,
                destination.as_mut_ptr(),
                destination.len(),
            )
        };
        if status == EMUELLA_J2K_STATUS_OK {
            Ok(())
        } else {
            Err(SourceError::new(
                SourceErrorKind::Io,
                offset,
                requested,
                available,
                format!("positioned callback returned status {status}"),
            ))
        }
    }
}

struct DecoderState {
    source: CallbackSource,
    index_limits: Option<Part1SourceIndexLimits>,
    index: OnceLock<Part1SourceIndex<CallbackSource>>,
    index_initialisation: Mutex<()>,
}

impl DecoderState {
    fn index(&self) -> Result<&Part1SourceIndex<CallbackSource>, AbiFailure> {
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        // Only construction is serialised. A failed attempt publishes nothing;
        // transient callback failures can be retried. A contained construction panic
        // also leaves no partial index, so a poisoned construction lock is safe
        // to recover. Successful reads and decodes share immutable metadata.
        let _guard = self
            .index_initialisation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        let limits = self.index_limits.ok_or_else(|| {
            AbiFailure::invalid("decoder did not request retained source indexing")
        })?;
        let index =
            Part1SourceIndex::new_with_limits(self.source, limits).map_err(AbiFailure::from)?;
        Ok(self.index.get_or_init(|| index))
    }
}

/// The facade's open-once general decoder over the consumer's callback source.
type GeneralDecoderState = SourceDecoder<CallbackSource>;

struct InspectionState {
    image: ImageInfo,
    components: Vec<ComponentInfo>,
}

struct WorkspaceState {
    poisoned: AtomicBool,
    inner: Mutex<Part1DecodeWorkspace>,
}

struct ImageState {
    image: Image,
    work: Option<EmuellaJ2kDecodeWorkV0>,
}

struct ErrorState {
    status: EmuellaJ2kStatus,
    feature: u8,
    allocation_failed: bool,
    message: Vec<u8>,
}

/// What `AbiFailure::feature` holds for storage that could not be had. It is not
/// a value of this ABI: `make_error` turns it into a mark of its own.
const ALLOCATION_FAILED: u8 = 254;

struct AbiFailure {
    status: EmuellaJ2kStatus,
    /// An `EMUELLA_J2K_FEATURE_*` value for `UNSUPPORTED` facade refusals, or
    /// `ALLOCATION_FAILED`.
    feature: u8,
    message: String,
}

impl AbiFailure {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            status: EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
            feature: EMUELLA_J2K_FEATURE_NONE,
            message: message.into(),
        }
    }

    /// Storage that this library could not have.
    fn allocation(message: impl Into<String>) -> Self {
        Self {
            status: EMUELLA_J2K_STATUS_RESOURCE_LIMIT,
            feature: ALLOCATION_FAILED,
            message: message.into(),
        }
    }
}

impl From<J2kError> for AbiFailure {
    fn from(error: J2kError) -> Self {
        let status = match error {
            J2kError::InvalidParameter { .. }
            | J2kError::BufferTooSmall { .. }
            | J2kError::LayerTargetTooSmall { .. }
            | J2kError::LayerTargetTooHigh { .. } => EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
            J2kError::InvalidInput { .. }
            | J2kError::TruncatedInput { .. }
            | J2kError::SampleOutOfRange { .. } => EMUELLA_J2K_STATUS_INVALID_INPUT,
            J2kError::Unsupported { .. } => EMUELLA_J2K_STATUS_UNSUPPORTED,
            J2kError::Source { .. } => EMUELLA_J2K_STATUS_SOURCE_IO,
            J2kError::LimitExceeded { .. } | J2kError::AllocationFailed { .. } => {
                EMUELLA_J2K_STATUS_RESOURCE_LIMIT
            }
            J2kError::Cancelled => EMUELLA_J2K_STATUS_CANCELLED,
            J2kError::InternalInvariant { .. } => EMUELLA_J2K_STATUS_INTERNAL,
            // A variant added by a later core release has no dedicated status yet.
            _ => EMUELLA_J2K_STATUS_INTERNAL,
        };
        let feature = match &error {
            J2kError::Unsupported { feature, .. } => unsupported_feature(*feature),
            J2kError::AllocationFailed { .. } => ALLOCATION_FAILED,
            _ => EMUELLA_J2K_FEATURE_NONE,
        };
        Self {
            status,
            feature,
            message: error.to_string(),
        }
    }
}

/// # Safety
/// For non-null aligned pointers, the caller supplies a readable, initialised T, immutable
/// during the read.
unsafe fn checked_read<T: Copy>(pointer: *const T, name: &'static str) -> Result<T, AbiFailure> {
    if pointer.is_null() || !(pointer as usize).is_multiple_of(align_of::<T>()) {
        return Err(AbiFailure::invalid(format!(
            "{name} must be non-null and aligned"
        )));
    }
    // SAFETY: the caller contract requires `pointer` to name an initialised,
    // readable `T` for this synchronous call. Null and alignment were checked;
    // `T: Copy` prevents a foreign read from transferring Rust ownership, and
    // the returned value no longer borrows foreign storage.
    Ok(unsafe { pointer.read() })
}

/// # Safety
/// For non-null aligned pointers, the caller supplies exclusive writable storage for one T,
/// disjoint from all inputs.
unsafe fn checked_write<T>(
    pointer: *mut T,
    value: T,
    name: &'static str,
) -> Result<(), AbiFailure> {
    if pointer.is_null() || !(pointer as usize).is_multiple_of(align_of::<T>()) {
        return Err(AbiFailure::invalid(format!(
            "{name} must be non-null and aligned"
        )));
    }
    // SAFETY: the caller contract requires `pointer` to name initialised or
    // writable storage for one `T`, exclusively writable for this synchronous
    // call. Null and alignment were checked. `write` publishes exactly one
    // value and does not retain a foreign borrow.
    unsafe { pointer.write(value) };
    Ok(())
}

/// # Safety
/// The caller supplies a null/rejected pointer or the exact live Box<S> handle, with no
/// destruction or incompatible access for the returned borrow's lifetime.
unsafe fn handle_ref<'a, O, S>(pointer: *const O, name: &'static str) -> Result<&'a S, AbiFailure> {
    if pointer.is_null() || !(pointer as usize).is_multiple_of(align_of::<S>()) {
        return Err(AbiFailure::invalid(format!(
            "{name} must be a non-null aligned live handle"
        )));
    }
    // SAFETY: the nominal opaque handle contract requires `pointer` to be the
    // unchanged pointer returned for an allocation of `S`, still live for this
    // call and not concurrently destroyed. Allocation alignment was checked;
    // the shared reference is limited to the call and no mutable reference to
    // immutable handle state is created.
    Ok(unsafe { &*(pointer.cast::<S>()) })
}

/// # Safety
/// The caller transfers the exact live Box<S> allocation once, after all uses quiesce; null is
/// permitted.
unsafe fn destroy_handle<O, S>(pointer: *mut O) {
    if pointer.is_null() {
        return;
    }
    // SAFETY: the opaque ownership contract requires this to be the exact live
    // pointer returned by `Box<S>`, destroyed once after all calls quiesce. The
    // pointee layout is private, no foreign allocation is reconstructed, and
    // `Box::from_raw` immediately restores Rust ownership for one drop.
    unsafe { drop(Box::from_raw(pointer.cast::<S>())) };
}

/// # Safety
/// The caller supplies exclusive writable storage for source.len() bytes, disjoint from source;
/// null is rejected for a non-empty copy.
unsafe fn checked_copy(destination: *mut u8, source: &[u8]) -> Result<(), AbiFailure> {
    if source.is_empty() {
        return Ok(());
    }
    if destination.is_null() {
        return Err(AbiFailure::invalid("destination must be non-null"));
    }
    // SAFETY: the caller contract provides a writable range of at least
    // `source.len()` bytes, exclusively writable for this synchronous call and
    // disjoint from Rust-owned immutable image/error storage. The source slice
    // is valid, byte alignment is one, and no foreign borrow is retained.
    unsafe { ptr::copy_nonoverlapping(source.as_ptr(), destination, source.len()) };
    Ok(())
}

fn make_error(failure: &AbiFailure) -> Box<ErrorState> {
    let mut message = failure.message.as_bytes().to_vec();
    message.push(0);
    let allocation_failed = failure.feature == ALLOCATION_FAILED;
    Box::new(ErrorState {
        status: failure.status,
        feature: if allocation_failed {
            EMUELLA_J2K_FEATURE_NONE
        } else {
            failure.feature
        },
        allocation_failed,
        message,
    })
}

/// # Safety
/// The caller supplies null or exclusive writable storage for one error pointer, disjoint from
/// inputs and other outputs.
unsafe fn write_error(
    output: *mut *mut EmuellaJ2kError,
    failure: Option<&AbiFailure>,
) -> Result<(), AbiFailure> {
    if output.is_null() {
        return Ok(());
    }
    if !(output as usize).is_multiple_of(align_of::<*mut EmuellaJ2kError>()) {
        return Err(AbiFailure::invalid(
            "error_output must be null or aligned writable storage",
        ));
    }
    let value = failure.map_or(ptr::null_mut(), |failure| {
        Box::into_raw(make_error(failure)).cast::<EmuellaJ2kError>()
    });
    // SAFETY: The export contract supplies exclusive, disjoint output storage for this value.
    unsafe { checked_write(output, value, "error_output") }
}

/// # Safety
/// The caller supplies a valid optional error output and a null or live workspace kept alive
/// through panic recovery; operation preserves these obligations.
unsafe fn boundary<F>(
    error_output: *mut *mut EmuellaJ2kError,
    poison_workspace: *const EmuellaJ2kWorkspace,
    operation: F,
) -> EmuellaJ2kStatus
where
    F: FnOnce() -> Result<(), AbiFailure>,
{
    // Validate and clear the optional diagnostic output before the operation
    // can allocate or publish any other output. A detectable bad diagnostic
    // pointer therefore cannot turn a successful operation into a leaking
    // failure after the fact.
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller reserves this optional, disjoint error slot for the complete
        // boundary call.
        unsafe { write_error(error_output, None) }?;
        operation()
    }));
    match result {
        Ok(Ok(())) => EMUELLA_J2K_STATUS_OK,
        Ok(Err(failure)) => {
            let status = failure.status;
            match catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: The caller reserves this optional, disjoint error slot for the
                // complete boundary call.
                unsafe { write_error(error_output, Some(&failure)) }
            })) {
                Ok(Ok(())) => status,
                Ok(Err(_)) => EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
                Err(_) => EMUELLA_J2K_STATUS_PANIC,
            }
        }
        Err(_) => {
            // Diagnostic construction is itself inside a final containment
            // barrier. If fallback diagnostics fail, the panic status remains
            // usable and no unwind reaches the foreign caller.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: The caller keeps the workspace live through panic recovery.
                if let Ok(workspace) = unsafe {
                    handle_ref::<EmuellaJ2kWorkspace, WorkspaceState>(poison_workspace, "workspace")
                } {
                    workspace.poisoned.store(true, Ordering::Release);
                }
                let failure = AbiFailure {
                    status: EMUELLA_J2K_STATUS_PANIC,
                    feature: EMUELLA_J2K_FEATURE_NONE,
                    message: "contained Rust panic".into(),
                };
                // SAFETY: The caller reserves this optional, disjoint error slot for the
                // complete boundary call.
                let _ = unsafe { write_error(error_output, Some(&failure)) };
            }));
            EMUELLA_J2K_STATUS_PANIC
        }
    }
}

fn validate_header(struct_size: usize, abi_version: u32, minimum: usize) -> Result<(), AbiFailure> {
    if struct_size < minimum {
        return Err(AbiFailure::invalid(
            "structure is smaller than the required version",
        ));
    }
    if abi_version != EMUELLA_J2K_ABI_VERSION {
        return Err(AbiFailure::invalid("structure ABI version is incompatible"));
    }
    Ok(())
}

fn byte_order(format: SampleFormat) -> u8 {
    match format.byte_order {
        None => EMUELLA_J2K_ENDIAN_NONE,
        Some(SampleEndian::Little) => EMUELLA_J2K_ENDIAN_LITTLE,
        Some(SampleEndian::Big) => EMUELLA_J2K_ENDIAN_BIG,
    }
}

fn image_info(info: &ImageInfo) -> EmuellaJ2kImageInfoV0 {
    EmuellaJ2kImageInfoV0 {
        struct_size: size_of::<EmuellaJ2kImageInfoV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        width: info.width,
        height: info.height,
        component_count: info.components,
        bits_per_sample: info.sample_format.bits_per_sample,
        is_signed: u8::from(info.sample_format.signed),
        byte_order: byte_order(info.sample_format),
        reserved_bytes: [0; 7],
    }
}

fn component_info(info: &ComponentInfo) -> Result<EmuellaJ2kComponentInfoV0, AbiFailure> {
    Ok(EmuellaJ2kComponentInfoV0 {
        struct_size: size_of::<EmuellaJ2kComponentInfoV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        source_component: info
            .source_component
            .unwrap_or(EMUELLA_J2K_SOURCE_COMPONENT_NONE),
        bits_per_sample: info.sample_format.bits_per_sample,
        is_signed: u8::from(info.sample_format.signed),
        byte_order: byte_order(info.sample_format),
        horizontal_separation: info.horizontal_separation,
        vertical_separation: info.vertical_separation,
        reserved_byte: 0,
        width: info.width,
        height: info.height,
        x_origin: info.x_origin,
        y_origin: info.y_origin,
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn emuella_j2k_abi_version() -> u32 {
    EMUELLA_J2K_ABI_VERSION
}

static PACKAGE_VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

/// Return a library-owned NUL-terminated package version string.
#[unsafe(no_mangle)]
pub extern "C" fn emuella_j2k_package_version() -> *const c_char {
    PACKAGE_VERSION.as_ptr().cast::<c_char>()
}

#[unsafe(no_mangle)]
/// Create a decoder that borrows the source descriptor's context and callback.
///
/// # Safety
/// `source` must contain a readable, initialised size/version prefix; if it
/// advertises the supported full size, the complete source structure must be
/// readable and initialised. The descriptor is copied. Its callback, context,
/// stable length and immutable source bytes must remain valid until the returned
/// decoder is destroyed and all its operations finish. The callback must support
/// concurrent calls, fill each successful requested range, retain no destination,
/// neither re-enter related handles nor destroy or mutate any Emuella handle,
/// and return normally without unwinding. `output` must provide writable storage for one value
/// of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_decoder_create(
    source: *const EmuellaJ2kSourceV0,
    output: *mut *mut EmuellaJ2kDecoder,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "decoder_output") }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let decoder = unsafe { decoder_from_source(source, None) }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(decoder).cast::<EmuellaJ2kDecoder>(),
                "decoder_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

// SAFETY: The caller supplies a readable source prefix and, after size
// validation, a complete source descriptor; the callback contract remains valid
// for the lifetime of the returned decoder. This helper publishes no raw handle.
unsafe fn decoder_from_source(
    source: *const EmuellaJ2kSourceV0,
    index_limits: Option<Part1SourceIndexLimits>,
) -> Result<Box<DecoderState>, AbiFailure> {
    // SAFETY: The caller supplies the complete source descriptor and callback lifetime.
    let source = unsafe { callback_source(source) }?;
    let decoder = Box::new(DecoderState {
        index_limits,
        index: OnceLock::new(),
        index_initialisation: Mutex::new(()),
        source,
    });
    Ok(decoder)
}

// SAFETY: The caller supplies a readable source prefix and, after size
// validation, a complete source descriptor; the callback contract remains valid
// for the lifetime of every decoder that copies the returned source.
unsafe fn callback_source(source: *const EmuellaJ2kSourceV0) -> Result<CallbackSource, AbiFailure> {
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let header = unsafe { checked_read(source.cast::<AbiHeader>(), "source") }?;
    validate_header(
        header.struct_size,
        header.abi_version,
        size_of::<EmuellaJ2kSourceV0>(),
    )?;
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let source = unsafe { checked_read(source, "source") }?;
    if source.reserved != 0 {
        return Err(AbiFailure::invalid("source reserved field must be zero"));
    }
    let read_at = source
        .read_at
        .ok_or_else(|| AbiFailure::invalid("source read_at callback is required"))?;
    Ok(CallbackSource {
        context_address: source.context.expose_provenance(),
        length: source.length,
        read_at,
    })
}

// SAFETY: The caller supplies a readable options prefix and, after size
// validation, the complete options structure. Nothing is retained.
unsafe fn index_limits(
    options: *const EmuellaJ2kSourceIndexOptionsV0,
) -> Result<Part1SourceIndexLimits, AbiFailure> {
    // SAFETY: The export supplies a readable options prefix before full-size validation.
    let header = unsafe { checked_read(options.cast::<AbiHeader>(), "index_options") }?;
    validate_header(
        header.struct_size,
        header.abi_version,
        size_of::<EmuellaJ2kSourceIndexOptionsV0>(),
    )?;
    // SAFETY: The export supplies the full readable options structure after size validation.
    let options = unsafe { checked_read(options, "index_options") }?;
    if options.reserved != 0
        || options.max_header_bytes == 0
        || options.max_markers == 0
        || options.max_tile_parts == 0
    {
        return Err(AbiFailure::invalid(
            "index ceilings must be positive and reserved must be zero",
        ));
    }
    Ok(Part1SourceIndexLimits::default()
        .with_header_bytes(
            usize::try_from(options.max_header_bytes).map_err(|_| {
                AbiFailure::invalid("index header ceiling exceeds addressable memory")
            })?,
        )
        .with_markers(
            usize::try_from(options.max_markers).map_err(|_| {
                AbiFailure::invalid("index marker ceiling exceeds addressable memory")
            })?,
        )
        .with_tile_parts(usize::try_from(options.max_tile_parts).map_err(|_| {
            AbiFailure::invalid("index tile-part ceiling exceeds addressable memory")
        })?))
}

#[unsafe(no_mangle)]
/// Create a decoder that requires a retained Part 1 source index with explicit limits.
///
/// Creation validates and copies descriptors without reading source bytes. The
/// first inspection or decode builds the index; exceeding any ceiling fails as
/// unsupported input, without falling back to repeated header traversal. A
/// successful index is shared by subsequent inspection and regional requests.
/// Existing `emuella_j2k_decoder_create` retains its one-shot source semantics.
///
/// # Safety
/// All source, callback, context, output and error-output obligations of
/// `emuella_j2k_decoder_create` apply. `options` must provide a readable,
/// initialised size/version prefix and, when the full size is advertised, the
/// complete initialised options structure. Its storage must remain valid and
/// correctly aligned for this call, and disjoint from writable outputs.
pub unsafe extern "C" fn emuella_j2k_decoder_create_indexed(
    source: *const EmuellaJ2kSourceV0,
    options: *const EmuellaJ2kSourceIndexOptionsV0,
    output: *mut *mut EmuellaJ2kDecoder,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "decoder_output") }?;
        // SAFETY: The export supplies a readable options prefix and, after size
        // validation, the complete options structure.
        let limits = unsafe { index_limits(options) }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let decoder = unsafe { decoder_from_source(source, Some(limits)) }?;
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                Box::into_raw(decoder).cast::<EmuellaJ2kDecoder>(),
                "decoder_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy a decoder after all calls and callbacks using it have quiesced.
///
/// # Safety
/// `decoder` must be null or the exact live decoder handle returned by this
/// library. A non-null handle transfers ownership back exactly once; all calls,
/// callbacks and borrowed observations using it must have quiesced. It must not
/// be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_decoder_destroy(decoder: *mut EmuellaJ2kDecoder) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kDecoder, DecoderState>(decoder) }
    }));
}

#[unsafe(no_mangle)]
/// Inspect raw Part 1 geometry without decoding packet bodies.
///
/// # Safety
/// `decoder` must be null or an exact live decoder from this library, kept
/// alive for the call. Its creation-time source and callback obligations still
/// apply, including concurrent callback safety. `output` must provide writable storage for one
/// value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_decoder_inspect(
    decoder: *const EmuellaJ2kDecoder,
    output: *mut *mut EmuellaJ2kInspection,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "inspection_output") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let decoder = unsafe { handle_ref::<EmuellaJ2kDecoder, DecoderState>(decoder, "decoder") }?;
        let inspected = if decoder.index_limits.is_some() {
            decoder.index()?.inspect()
        } else {
            inspect_part1_source(&decoder.source)
        }
        .map_err(AbiFailure::from)?;
        let inspection = Box::new(InspectionState {
            image: inspected.image,
            components: inspected.components,
        });
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(inspection).cast::<EmuellaJ2kInspection>(),
                "inspection_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy an immutable inspection handle.
///
/// # Safety
/// `inspection` must be null or the exact live inspection handle returned by this
/// library. A non-null handle transfers ownership back exactly once; all calls,
/// callbacks and borrowed observations using it must have quiesced. It must not
/// be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_inspection_destroy(inspection: *mut EmuellaJ2kInspection) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kInspection, InspectionState>(inspection) }
    }));
}

#[unsafe(no_mangle)]
/// Copy reference-image properties into caller-owned storage.
///
/// # Safety
/// `inspection` must be null or an exact live inspection handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_inspection_image_info(
    inspection: *const EmuellaJ2kInspection,
    output: *mut EmuellaJ2kImageInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let inspection = unsafe {
            handle_ref::<EmuellaJ2kInspection, InspectionState>(inspection, "inspection")
        }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, image_info(&inspection.image), "image_info_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Copy the inspection's colour model as an `EMUELLA_J2K_COLOR_MODEL_*`
/// value. Rendered RGB channels are red, green and blue, in that order.
/// Both RGBA models add opacity last. In `RGBA_PREMULTIPLIED` the colour
/// channels already include the opacity factor.
///
/// # Safety
/// The obligations of `emuella_j2k_inspection_image_info` apply, with
/// writable storage for one byte at `output`.
pub unsafe extern "C" fn emuella_j2k_inspection_color_model(
    inspection: *const EmuellaJ2kInspection,
    output: *mut u8,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live throughout this call.
        let inspection = unsafe {
            handle_ref::<EmuellaJ2kInspection, InspectionState>(inspection, "inspection")
        }?;
        let model = color_model(inspection.image.color_model);
        // SAFETY: The caller supplies exclusive, disjoint storage for one byte.
        unsafe { checked_write(output, model, "color_model_output") }
    };
    // SAFETY: The caller reserves the error slot. No workspace is involved.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Copy one inspected component descriptor into caller-owned storage.
///
/// # Safety
/// `inspection` must be null or an exact live inspection handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_inspection_component_info(
    inspection: *const EmuellaJ2kInspection,
    component: u16,
    output: *mut EmuellaJ2kComponentInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let inspection = unsafe {
            handle_ref::<EmuellaJ2kInspection, InspectionState>(inspection, "inspection")
        }?;
        let component = inspection
            .components
            .get(usize::from(component))
            .ok_or_else(|| AbiFailure::invalid("component index is out of bounds"))?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, component_info(component)?, "component_info_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Create an exclusively used, reusable decode workspace.
///
/// # Safety
/// `output` must provide writable storage for one value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_workspace_create(
    output: *mut *mut EmuellaJ2kWorkspace,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "workspace_output") }?;
        let workspace = Box::new(WorkspaceState {
            poisoned: AtomicBool::new(false),
            inner: Mutex::new(Part1DecodeWorkspace::new()),
        });
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(workspace).cast::<EmuellaJ2kWorkspace>(),
                "workspace_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy an idle workspace, including a workspace poisoned by panic.
///
/// # Safety
/// `workspace` must be null or the exact live workspace handle returned by this
/// library. A non-null handle transfers ownership back exactly once; all calls,
/// callbacks and borrowed observations using it must have quiesced. It must not
/// be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_workspace_destroy(workspace: *mut EmuellaJ2kWorkspace) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kWorkspace, WorkspaceState>(workspace) }
    }));
}

#[unsafe(no_mangle)]
/// Decode one component region into a new immutable Rust-owned image.
///
/// # Safety
/// `decoder` and `workspace` must be null or exact live handles of their
/// respective types from this library, kept alive for the call. No other active
/// operation may use this workspace. The decoder creation-time source and
/// callback obligations still apply, including concurrent callback safety.
/// `request` must contain a readable, initialised size/version prefix and, when
/// it advertises the supported full size, the complete initialised request. `output` must
/// provide writable storage for one value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_decode_component_region(
    decoder: *const EmuellaJ2kDecoder,
    workspace: *const EmuellaJ2kWorkspace,
    request: *const EmuellaJ2kDecodeRequestV0,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "image_output") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let decoder = unsafe { handle_ref::<EmuellaJ2kDecoder, DecoderState>(decoder, "decoder") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let workspace =
            unsafe { handle_ref::<EmuellaJ2kWorkspace, WorkspaceState>(workspace, "workspace") }?;
        if workspace.poisoned.load(Ordering::Acquire) {
            return Err(AbiFailure::invalid(
                "workspace is poisoned and may only be destroyed",
            ));
        }
        // SAFETY: The export contract supplies initialised input storage; size validation
        // precedes full-structure reads.
        let header = unsafe { checked_read(request.cast::<AbiHeader>(), "request") }?;
        validate_header(
            header.struct_size,
            header.abi_version,
            size_of::<EmuellaJ2kDecodeRequestV0>(),
        )?;
        // SAFETY: The export contract supplies initialised input storage; size validation
        // precedes full-structure reads.
        let request = unsafe { checked_read(request, "request") }?;
        if request.reserved != 0 || request.reserved_bytes != [0; 7] {
            return Err(AbiFailure::invalid("request reserved fields must be zero"));
        }
        if request.width == 0 || request.height == 0 {
            return Err(AbiFailure::invalid(
                "request width and height must be non-zero",
            ));
        }
        let image = decode_components(
            decoder,
            workspace,
            emuella_j2k::Part1ComponentDecodeRequest {
                component_indices: &[request.component],
                region: emuella_j2k::TileRegionRequest {
                    x: request.x,
                    y: request.y,
                    width: request.width,
                    height: request.height,
                },
                discard_levels: request.discard_levels,
                max_layers: (request.max_quality_layers != 0).then_some(request.max_quality_layers),
            },
            false,
        )?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(image).cast::<EmuellaJ2kImage>(),
                "image_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, workspace, operation) }
}

#[unsafe(no_mangle)]
/// Decode selected components of one region into a new immutable Rust-owned image.
/// Planes follow request order. Failure clears output to null; workspace scratch
/// may grow on failure. No partially decoded image is published.
///
/// # Safety
/// `decoder` and `workspace` must be null or exact live handles of their
/// respective types from this library, kept alive for the call. No other active
/// operation may use this workspace. The decoder creation-time source and
/// callback obligations still apply, including concurrent callback safety.
/// `request` must contain a readable, initialised size/version prefix and, when
/// it advertises the supported full size, the complete initialised request. `output` must
/// provide writable storage for one value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_decode_components_region(
    decoder: *const EmuellaJ2kDecoder,
    workspace: *const EmuellaJ2kWorkspace,
    request: *const EmuellaJ2kDecodeComponentsRequestV0,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "image_output") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let decoder = unsafe { handle_ref::<EmuellaJ2kDecoder, DecoderState>(decoder, "decoder") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let workspace =
            unsafe { handle_ref::<EmuellaJ2kWorkspace, WorkspaceState>(workspace, "workspace") }?;
        if workspace.poisoned.load(Ordering::Acquire) {
            return Err(AbiFailure::invalid(
                "workspace is poisoned and may only be destroyed",
            ));
        }
        // SAFETY: The export contract supplies initialised input storage; size validation
        // precedes full-structure reads.
        let header = unsafe { checked_read(request.cast::<AbiHeader>(), "request") }?;
        validate_header(
            header.struct_size,
            header.abi_version,
            size_of::<EmuellaJ2kDecodeComponentsRequestV0>(),
        )?;
        // SAFETY: The export contract supplies initialised input storage; size validation
        // precedes full-structure reads.
        let request = unsafe { checked_read(request, "request") }?;
        if request.reserved != 0 || request.reserved_bytes != [0; 6] {
            return Err(AbiFailure::invalid("request reserved fields must be zero"));
        }
        if request.width == 0 || request.height == 0 {
            return Err(AbiFailure::invalid(
                "request width and height must be non-zero",
            ));
        }
        if request.collect_work > 1 {
            return Err(AbiFailure::invalid("collect_work must be zero or one"));
        }
        let count = usize::from(request.component_count);
        if !(1..=4).contains(&count) {
            return Err(AbiFailure::invalid(
                "component count must be between one and four",
            ));
        }
        if request.components[count..]
            .iter()
            .any(|&component| component != 0)
        {
            return Err(AbiFailure::invalid("unused component slots must be zero"));
        }
        let indices = &request.components[..count];
        if indices
            .iter()
            .enumerate()
            .any(|(index, component)| indices[..index].contains(component))
        {
            return Err(AbiFailure::invalid("component indices must be distinct"));
        }
        let image = decode_components(
            decoder,
            workspace,
            emuella_j2k::Part1ComponentDecodeRequest {
                component_indices: indices,
                region: emuella_j2k::TileRegionRequest {
                    x: request.x,
                    y: request.y,
                    width: request.width,
                    height: request.height,
                },
                discard_levels: request.discard_levels,
                max_layers: (request.max_quality_layers != 0).then_some(request.max_quality_layers),
            },
            request.collect_work == 1,
        )?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(image).cast::<EmuellaJ2kImage>(),
                "image_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, workspace, operation) }
}

fn decode_components(
    decoder: &DecoderState,
    workspace: &WorkspaceState,
    request: emuella_j2k::Part1ComponentDecodeRequest<'_>,
    collect_work: bool,
) -> Result<Box<ImageState>, AbiFailure> {
    let prepared = if decoder.index_limits.is_some() {
        decoder.index()?.prepare(request)
    } else {
        prepare_part1_decode_from_source(&decoder.source, request)
    }
    .map_err(AbiFailure::from)?;
    let info = prepared.info().clone();
    let components = prepared.component_info().to_vec();
    let mut samples = Vec::with_capacity(components.len());
    let mut strides = Vec::with_capacity(components.len());
    for component in &components {
        let sample_bytes = usize::from(component.sample_format.bits_per_sample).div_ceil(8);
        let stride = usize::try_from(component.width)
            .ok()
            .and_then(|width| width.checked_mul(sample_bytes))
            .ok_or_else(|| AbiFailure {
                status: EMUELLA_J2K_STATUS_RESOURCE_LIMIT,
                feature: EMUELLA_J2K_FEATURE_NONE,
                message: "decoded row byte size overflowed".into(),
            })?;
        let length = usize::try_from(component.height)
            .ok()
            .and_then(|height| stride.checked_mul(height))
            .ok_or_else(|| AbiFailure {
                status: EMUELLA_J2K_STATUS_RESOURCE_LIMIT,
                feature: EMUELLA_J2K_FEATURE_NONE,
                message: "decoded image byte size overflowed".into(),
            })?;
        let mut plane = Vec::new();
        plane
            .try_reserve_exact(length)
            .map_err(|_| AbiFailure::allocation("decoded image allocation failed"))?;
        plane.resize(length, 0);
        samples.push(plane);
        strides.push(stride);
    }
    let mut planes = samples
        .iter_mut()
        .zip(&components)
        .zip(strides)
        .map(|((samples, component), stride)| {
            PlaneMut::new(
                samples,
                component.width,
                component.height,
                stride,
                component.sample_format,
            )
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(AbiFailure::from)?;
    let mut target = ImageViewMut::Planar {
        info: &info,
        planes: &mut planes,
    };
    let mut workspace = workspace.inner.lock().map_err(|_| AbiFailure {
        status: EMUELLA_J2K_STATUS_PANIC,
        feature: EMUELLA_J2K_FEATURE_NONE,
        message: "workspace mutex was poisoned".into(),
    })?;
    #[cfg(test)]
    if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
        panic!("C ABI panic containment test");
    }
    let work_counters = execute_prepared_part1_decode(
        &prepared,
        &mut target,
        &mut workspace,
        &Part1ExecutionOptions::default().with_collect_work_counters(collect_work),
    )
    .map_err(AbiFailure::from)?;
    let work = collect_work.then(|| EmuellaJ2kDecodeWorkV0 {
        struct_size: size_of::<EmuellaJ2kDecodeWorkV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        preparation_count: 1,
        code_blocks_decoded: work_counters.code_blocks_decoded,
        tier1_coefficients: work_counters.tier1_coefficients,
        dwt_samples: work_counters.dwt_samples,
        synthesis_coefficients_loaded: work_counters.synthesis_coefficients_loaded,
        synthesis_horizontal_values: work_counters.synthesis_horizontal_values,
        synthesis_vertical_values: work_counters.synthesis_vertical_values,
        synthesis_lifting_updates: work_counters.synthesis_lifting_updates,
        synthesis_output_samples: work_counters.synthesis_output_samples,
        windowed_synthesis_component_tiles: work_counters.windowed_synthesis_component_tiles,
        full_synthesis_component_tiles: work_counters.full_synthesis_component_tiles,
        output_allocation_bytes: samples.iter().map(|plane| plane.len() as u64).sum(),
        output_capacity_bytes: samples.iter().map(|plane| plane.capacity() as u64).sum(),
        coefficient_capacity: workspace.coefficient_capacity() as u64,
        segment_capacity: workspace.segment_capacity() as u64,
        transform_capacity: workspace.transform_capacity() as u64,
        full_coefficient_plane_capacity: workspace.full_coefficient_plane_capacity() as u64,
        full_transform_scratch_capacity: workspace.full_transform_scratch_capacity() as u64,
        output_allocation_count: samples.len() as u64,
        workspace_retained_heap_bytes: workspace.retained_heap_bytes(),
    });
    Ok(Box::new(ImageState {
        image: Image {
            info,
            component_info: components,
            data: ImageData::Planes(samples),
        },
        work,
    }))
}

#[unsafe(no_mangle)]
/// Destroy an immutable decoded image.
///
/// # Safety
/// `image` must be null or the exact live image handle returned by this
/// library. A non-null handle transfers ownership back exactly once; all calls,
/// callbacks and borrowed observations using it must have quiesced. It must not
/// be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_image_destroy(image: *mut EmuellaJ2kImage) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kImage, ImageState>(image) }
    }));
}

#[unsafe(no_mangle)]
/// Copy decoded image properties into caller-owned storage.
///
/// # Safety
/// `image` must be null or an exact live image handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_info(
    image: *const EmuellaJ2kImage,
    output: *mut EmuellaJ2kImageInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let image = unsafe { handle_ref::<EmuellaJ2kImage, ImageState>(image, "image") }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, image_info(&image.image.info), "image_info_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Copy opt-in regional work observations. Return `UNSUPPORTED` without
/// modifying output for images without them. For a general decode, use
/// `emuella_j2k_general_decode_with_work` at decode time.
///
/// # Safety
/// `image` must be null or an exact live image handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_decode_work(
    image: *const EmuellaJ2kImage,
    output: *mut EmuellaJ2kDecodeWorkV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let image = unsafe { handle_ref::<EmuellaJ2kImage, ImageState>(image, "image") }?;
        let work = image.work.ok_or_else(|| AbiFailure {
            status: EMUELLA_J2K_STATUS_UNSUPPORTED,
            feature: EMUELLA_J2K_FEATURE_NONE,
            message: "decode work collection was disabled".into(),
        })?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, work, "decode_work_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// Copy the first decoded component descriptor into caller-owned storage.
#[unsafe(no_mangle)]
///
/// # Safety
/// `image` must be null or an exact live image handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_component_info(
    image: *const EmuellaJ2kImage,
    output: *mut EmuellaJ2kComponentInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: This legacy entry point forwards the same handle and storage
    // obligations to the indexed operation for the first output component.
    unsafe { emuella_j2k_image_component_info_at(image, 0, output, error_output) }
}

#[unsafe(no_mangle)]
/// Copy the descriptor at a zero-based output position in request order.
///
/// # Safety
/// `image` must be null or an exact live image handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_component_info_at(
    image: *const EmuellaJ2kImage,
    output_index: u16,
    output: *mut EmuellaJ2kComponentInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let image = unsafe { handle_ref::<EmuellaJ2kImage, ImageState>(image, "image") }?;
        let component = image
            .image
            .component_info
            .get(usize::from(output_index))
            .ok_or_else(|| AbiFailure::invalid("output component index is out of bounds"))?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, component_info(component)?, "component_info_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Copy the first output component into a bounded buffer with explicit row stride.
///
/// # Safety
/// `image` must be null or an exact live image from this library, kept alive
/// throughout the copy. `destination` must provide `capacity` exclusively writable
/// bytes, disjoint from the image and all other inputs and outputs. The checked
/// stride and capacity determine the rows written. A non-null `error_output`
/// must provide writable storage for one error pointer, owned by the caller on
/// return and released once with `emuella_j2k_error_destroy`.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_copy(
    image: *const EmuellaJ2kImage,
    destination: *mut u8,
    capacity: usize,
    stride_bytes: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: This legacy entry point forwards the same handle and storage
    // obligations to the indexed operation for the first output component.
    unsafe {
        emuella_j2k_image_copy_component(
            image,
            0,
            destination,
            capacity,
            stride_bytes,
            error_output,
        )
    }
}

#[unsafe(no_mangle)]
/// Copy rows at a zero-based output position in request order with explicit stride.
/// Bounds failure leaves destination bytes unchanged; successful copies preserve
/// row padding. This operation does not decode directly into foreign storage.
///
/// # Safety
/// `image` must be null or an exact live image from this library, kept alive
/// throughout the copy. `destination` must provide `capacity` exclusively writable
/// bytes, disjoint from the image and all other inputs and outputs. The checked
/// stride and capacity determine the rows written. A non-null `error_output`
/// must provide writable storage for one error pointer, owned by the caller on
/// return and released once with `emuella_j2k_error_destroy`.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_copy_component(
    image: *const EmuellaJ2kImage,
    output_index: u16,
    destination: *mut u8,
    capacity: usize,
    stride_bytes: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let image = unsafe { handle_ref::<EmuellaJ2kImage, ImageState>(image, "image") }?;
        let ImageData::Planes(planes) = &image.image.data else {
            return Err(AbiFailure::invalid("image is not planar"));
        };
        let source = planes
            .get(usize::from(output_index))
            .ok_or_else(|| AbiFailure::invalid("output component index is out of bounds"))?;
        let component = image
            .image
            .component_info
            .get(usize::from(output_index))
            .ok_or_else(|| AbiFailure::invalid("output component index is out of bounds"))?;
        let sample_bytes = usize::from(component.sample_format.bits_per_sample).div_ceil(8);
        let row_bytes = usize::try_from(component.width)
            .ok()
            .and_then(|width| width.checked_mul(sample_bytes))
            .ok_or_else(|| AbiFailure::invalid("image row byte size overflowed"))?;
        if stride_bytes < row_bytes {
            return Err(AbiFailure::invalid(
                "destination stride is smaller than one row",
            ));
        }
        let height = usize::try_from(component.height)
            .map_err(|_| AbiFailure::invalid("image height exceeds usize"))?;
        let required = if height == 0 {
            0
        } else {
            (height - 1)
                .checked_mul(stride_bytes)
                .and_then(|prefix| prefix.checked_add(row_bytes))
                .ok_or_else(|| AbiFailure::invalid("destination extent overflowed"))?
        };
        if capacity < required {
            return Err(AbiFailure::invalid(format!(
                "destination capacity {capacity} is smaller than required {required}"
            )));
        }
        if required != 0 && destination.is_null() {
            return Err(AbiFailure::invalid("destination must be non-null"));
        }
        for row in 0..height {
            let source_start = row
                .checked_mul(row_bytes)
                .ok_or_else(|| AbiFailure::invalid("source row offset overflowed"))?;
            let destination_start = row
                .checked_mul(stride_bytes)
                .ok_or_else(|| AbiFailure::invalid("destination row offset overflowed"))?;
            let destination_row = destination.wrapping_add(destination_start);
            // SAFETY: Capacity and offsets were checked; the caller supplies exclusive
            // destination storage disjoint from the source.
            unsafe {
                checked_copy(
                    destination_row,
                    &source[source_start..source_start + row_bytes],
                )
            }?;
        }
        Ok(())
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy an immutable diagnostic handle.
///
/// # Safety
/// `error` must be null or the exact live error handle returned by this
/// library. A non-null handle transfers ownership back exactly once; all calls,
/// callbacks and borrowed observations using it must have quiesced. It must not
/// be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_error_destroy(error: *mut EmuellaJ2kError) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kError, ErrorState>(error) }
    }));
}

#[unsafe(no_mangle)]
/// Return the status retained by an immutable diagnostic handle.
///
/// # Safety
/// `error` must be null or an exact live diagnostic from this library, with
/// no destruction during the call. Concurrent immutable observations are allowed.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_error_status(
    error: *const EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        unsafe { handle_ref::<EmuellaJ2kError, ErrorState>(error, "error") }
            .map_or(EMUELLA_J2K_STATUS_INVALID_ARGUMENT, |error| error.status)
    }))
    .unwrap_or(EMUELLA_J2K_STATUS_PANIC)
}

#[unsafe(no_mangle)]
/// Return the diagnostic byte count, including its terminating NUL byte.
///
/// # Safety
/// `error` must be null or an exact live diagnostic from this library, with
/// no destruction during the call. `output` must provide exclusive writable
/// storage for one usize, disjoint from the diagnostic allocation.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_error_message_size(
    error: *const EmuellaJ2kError,
    output: *mut usize,
) -> EmuellaJ2kStatus {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let error = unsafe { handle_ref::<EmuellaJ2kError, ErrorState>(error, "error") }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, error.message.len(), "message_size_output") }
    }))
    .map_or(EMUELLA_J2K_STATUS_PANIC, |result| {
        result.map_or_else(|failure| failure.status, |()| EMUELLA_J2K_STATUS_OK)
    })
}

#[unsafe(no_mangle)]
/// Copy the complete NUL-terminated UTF-8 diagnostic into caller storage.
///
/// # Safety
/// `error` must be null or an exact live diagnostic from this library, with
/// no destruction during the call. `destination` must provide `capacity`
/// exclusively writable bytes disjoint from the diagnostic allocation.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_error_message_copy(
    error: *const EmuellaJ2kError,
    destination: *mut u8,
    capacity: usize,
) -> EmuellaJ2kStatus {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let error = unsafe { handle_ref::<EmuellaJ2kError, ErrorState>(error, "error") }?;
        if capacity < error.message.len() {
            return Err(AbiFailure::invalid("diagnostic destination is too small"));
        }
        // SAFETY: Capacity and offsets were checked; the caller supplies exclusive destination
        // storage disjoint from the source.
        unsafe { checked_copy(destination, &error.message) }
    }))
    .map_or(EMUELLA_J2K_STATUS_PANIC, |result| {
        result.map_or_else(|failure| failure.status, |()| EMUELLA_J2K_STATUS_OK)
    })
}

// SAFETY: The caller supplies a readable request prefix and, after size
// validation, the complete request structure. Nothing is retained.
unsafe fn general_request(
    request: *const EmuellaJ2kGeneralDecodeRequestV0,
) -> Result<PartialDecodeOptions, AbiFailure> {
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let header = unsafe { checked_read(request.cast::<AbiHeader>(), "request") }?;
    validate_header(
        header.struct_size,
        header.abi_version,
        size_of::<EmuellaJ2kGeneralDecodeRequestV0>(),
    )?;
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let request = unsafe { checked_read(request, "request") }?;
    general_options(&request)
}

/// Translate a general request into facade options. Values that the facade
/// itself checks, such as region bounds, tile positions, reductions, component
/// indices and duplicates, are left to its typed refusals.
fn general_options(
    request: &EmuellaJ2kGeneralDecodeRequestV0,
) -> Result<PartialDecodeOptions, AbiFailure> {
    if request.reserved != 0 || request.reserved_byte != 0 || request.reserved_word != 0 {
        return Err(AbiFailure::invalid("request reserved fields must be zero"));
    }
    let region = [request.x, request.y, request.width, request.height];
    let tile = [request.tile_x, request.tile_y];
    let (region, tile) = match request.window {
        EMUELLA_J2K_WINDOW_IMAGE if region == [0; 4] && tile == [0; 2] => (None, None),
        EMUELLA_J2K_WINDOW_REGION if tile == [0; 2] => (
            Some(Region {
                x: request.x,
                y: request.y,
                width: request.width,
                height: request.height,
            }),
            None,
        ),
        EMUELLA_J2K_WINDOW_TILE if region == [0; 4] => (
            None,
            Some(TileSelection {
                tile_x: request.tile_x,
                tile_y: request.tile_y,
            }),
        ),
        EMUELLA_J2K_WINDOW_IMAGE | EMUELLA_J2K_WINDOW_REGION | EMUELLA_J2K_WINDOW_TILE => {
            return Err(AbiFailure::invalid(
                "region and tile fields the window does not use must be zero",
            ));
        }
        _ => return Err(AbiFailure::invalid("window is not a known value")),
    };
    let count = usize::from(request.component_count);
    if count > request.components.len() {
        return Err(AbiFailure::invalid(
            "component count exceeds the inline component slots",
        ));
    }
    if request.components[count..]
        .iter()
        .any(|&component| component != 0)
    {
        return Err(AbiFailure::invalid("unused component slots must be zero"));
    }
    let components = if count == 0 {
        ComponentSelection::All
    } else {
        ComponentSelection::Indices(request.components[..count].to_vec())
    };
    let component_domain = match request.component_domain {
        EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE => ComponentDomain::Image,
        EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM => ComponentDomain::Codestream,
        _ => return Err(AbiFailure::invalid("component domain is not a known value")),
    };
    let resolution = match request.discard_levels {
        0 => ResolutionLevel::Full,
        discard_levels => ResolutionLevel::Reduced { discard_levels },
    };
    let mut limits = DecodeLimits::default();
    if request.max_threads != 0 {
        limits = limits.with_max_threads(
            usize::try_from(request.max_threads)
                .map_err(|_| AbiFailure::invalid("max_threads exceeds usize"))?,
        );
    }
    if request.max_output_samples != 0 {
        limits = limits.with_max_output_samples(request.max_output_samples);
    }
    Ok(PartialDecodeOptions::default()
        .with_region(region)
        .with_tile(tile)
        .with_resolution(resolution)
        .with_components(components)
        .with_max_quality_layers(
            (request.max_quality_layers != 0).then_some(request.max_quality_layers),
        )
        .with_component_domain(component_domain)
        .with_limits(limits))
}

#[unsafe(no_mangle)]
/// Open a general decoder over a raw Part 1 or HTJ2K codestream.
///
/// Opening reads the main header and every tile-part header once, within the
/// index ceilings, and admits the codestream to the general Part 1 path. A null
/// `options` selects the facade's default ceilings: 16 MiB of header bytes,
/// 65,536 markers and 65,536 tile-parts. Requests then read only the tile-part
/// payloads they need. A codestream the general path refuses fails here with
/// its typed status; damaged input fails closed.
///
/// # Safety
/// All source, callback, context, output and error-output obligations of
/// `emuella_j2k_decoder_create` apply, for the lifetime of the returned general
/// decoder. A non-null `options` must provide a readable, initialised
/// size/version prefix and, when the full size is advertised, the complete
/// initialised options structure, valid and correctly aligned for this call and
/// disjoint from writable outputs.
pub unsafe extern "C" fn emuella_j2k_general_decoder_create(
    source: *const EmuellaJ2kSourceV0,
    options: *const EmuellaJ2kSourceIndexOptionsV0,
    output: *mut *mut EmuellaJ2kGeneralDecoder,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "general_decoder_output") }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        let limits = if options.is_null() {
            Part1SourceIndexLimits::default()
        } else {
            // SAFETY: The export supplies a readable non-null options prefix and, after size
            // validation, the complete options structure.
            unsafe { index_limits(options) }?
        };
        let decoder = Box::new(
            GeneralDecoderState::open_with_limits(source, limits).map_err(AbiFailure::from)?,
        );
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                Box::into_raw(decoder).cast::<EmuellaJ2kGeneralDecoder>(),
                "general_decoder_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy a general decoder after all calls and callbacks using it have quiesced.
///
/// # Safety
/// `decoder` must be null or the exact live general decoder handle returned by
/// this library. A non-null handle transfers ownership back exactly once; all
/// calls, callbacks and borrowed observations using it must have quiesced. It
/// must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_general_decoder_destroy(
    decoder: *mut EmuellaJ2kGeneralDecoder,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kGeneralDecoder, GeneralDecoderState>(decoder) }
    }));
}

#[unsafe(no_mangle)]
/// Describe the image and components that `emuella_j2k_general_decode` returns
/// for `request`, without source reads. The inspection's component positions
/// follow the request's output order; read them with
/// `emuella_j2k_inspection_image_info` and `emuella_j2k_inspection_component_info`.
///
/// # Safety
/// `decoder` must be null or an exact live general decoder from this library,
/// kept alive for the call. `request` must contain a readable, initialised
/// size/version prefix and, when it advertises the supported full size, the
/// complete initialised request. `output` must provide writable storage for one
/// value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_general_decoder_describe(
    decoder: *const EmuellaJ2kGeneralDecoder,
    request: *const EmuellaJ2kGeneralDecodeRequestV0,
    output: *mut *mut EmuellaJ2kInspection,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "inspection_output") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let decoder = unsafe {
            handle_ref::<EmuellaJ2kGeneralDecoder, GeneralDecoderState>(decoder, "general_decoder")
        }?;
        // SAFETY: The export supplies a readable request prefix and, after size validation,
        // the complete request.
        let options = unsafe { general_request(request) }?;
        let inspection = Box::new(InspectionState {
            image: decoder.info(&options).map_err(AbiFailure::from)?,
            components: decoder.component_info(&options).map_err(AbiFailure::from)?,
        });
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(inspection).cast::<EmuellaJ2kInspection>(),
                "inspection_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Decode one general request into a new immutable Rust-owned planar image.
///
/// Planes follow the request's output order and use the existing image
/// descriptor and copy operations. Samples wider than eight bits occupy their
/// precision rounded up to whole bytes, in the byte order each component
/// descriptor reports. The image carries no work observations, so
/// `emuella_j2k_image_decode_work` returns `UNSUPPORTED`. To obtain execution
/// counters use `emuella_j2k_general_decode_with_work` instead. Failure clears
/// `output` to null and publishes no partial image. The decoder holds no
/// mutable request state, and concurrent calls on one decoder are permitted.
///
/// # Safety
/// `decoder` must be null or an exact live general decoder from this library,
/// kept alive for the call. Its creation-time source and callback obligations
/// still apply, including concurrent callback safety, because a decode on
/// more than one thread reads the source from several threads. `request`
/// must contain a readable, initialised size/version prefix and, when it
/// advertises the supported full size, the complete initialised request.
/// `output` must provide writable storage for one value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_general_decode(
    decoder: *const EmuellaJ2kGeneralDecoder,
    request: *const EmuellaJ2kGeneralDecodeRequestV0,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export's obligations are those of the companion, and a null
    // cancellation handle has none.
    unsafe {
        emuella_j2k_general_decode_cancellable(decoder, request, ptr::null(), output, error_output)
    }
}

/// A translated container request.
enum ContainerRequest {
    /// Native components through the facade's partial operations.
    Components(PartialDecodeOptions),
    /// The whole rendered image through the facade's full decode.
    Rendered(DecodeOptions),
    /// A rendered window or reduction through the facade's rendered partial
    /// operation.
    RenderedPartial(PartialDecodeOptions),
}

fn unsupported_feature(feature: UnsupportedFeature) -> u8 {
    match feature {
        UnsupportedFeature::InputFormat => EMUELLA_J2K_FEATURE_INPUT_FORMAT,
        UnsupportedFeature::OutputFormat => EMUELLA_J2K_FEATURE_OUTPUT_FORMAT,
        UnsupportedFeature::ContainerBox => EMUELLA_J2K_FEATURE_CONTAINER_BOX,
        UnsupportedFeature::MarkerSegment => EMUELLA_J2K_FEATURE_MARKER_SEGMENT,
        UnsupportedFeature::ProgressionOrder => EMUELLA_J2K_FEATURE_PROGRESSION_ORDER,
        UnsupportedFeature::WaveletTransform => EMUELLA_J2K_FEATURE_WAVELET_TRANSFORM,
        UnsupportedFeature::EntropyCoder => EMUELLA_J2K_FEATURE_ENTROPY_CODER,
        UnsupportedFeature::ColorModel => EMUELLA_J2K_FEATURE_COLOR_MODEL,
        UnsupportedFeature::ComponentLayout => EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT,
        UnsupportedFeature::PartialDecodeMode => EMUELLA_J2K_FEATURE_PARTIAL_DECODE_MODE,
        UnsupportedFeature::IncrementalInput => EMUELLA_J2K_FEATURE_INCREMENTAL_INPUT,
        // A feature added by a later core release has no dedicated value yet.
        _ => EMUELLA_J2K_FEATURE_OTHER,
    }
}

fn color_model(model: ColorModel) -> u8 {
    match model {
        ColorModel::Grayscale => EMUELLA_J2K_COLOR_MODEL_GRAYSCALE,
        ColorModel::Rgb => EMUELLA_J2K_COLOR_MODEL_RGB,
        ColorModel::Rgba => EMUELLA_J2K_COLOR_MODEL_RGBA,
        ColorModel::RgbaPremultiplied => EMUELLA_J2K_COLOR_MODEL_RGBA_PREMULTIPLIED,
        ColorModel::YCbCr => EMUELLA_J2K_COLOR_MODEL_YCBCR,
        ColorModel::Cmyk => EMUELLA_J2K_COLOR_MODEL_CMYK,
        // Unknown, and any model a later core release adds.
        _ => EMUELLA_J2K_COLOR_MODEL_UNKNOWN,
    }
}

fn grid_resolution(resolution: Option<&GridResolution>) -> (u8, EmuellaJ2kGridResolutionV0) {
    resolution.map_or((0, EmuellaJ2kGridResolutionV0::default()), |resolution| {
        (
            1,
            EmuellaJ2kGridResolutionV0 {
                vertical_numerator: resolution.vertical_numerator,
                vertical_denominator: resolution.vertical_denominator,
                horizontal_numerator: resolution.horizontal_numerator,
                horizontal_denominator: resolution.horizontal_denominator,
                vertical_exponent: resolution.vertical_exponent,
                horizontal_exponent: resolution.horizontal_exponent,
                reserved_bytes: [0; 6],
            },
        )
    })
}

fn container_info(metadata: &Metadata) -> Result<EmuellaJ2kContainerInfoV0, AbiFailure> {
    let format = match metadata.format {
        InputFormat::Jp2 => EMUELLA_J2K_FORMAT_JP2,
        InputFormat::Jph => EMUELLA_J2K_FORMAT_JPH,
        _ => {
            return Err(AbiFailure {
                status: EMUELLA_J2K_STATUS_INTERNAL,
                feature: EMUELLA_J2K_FEATURE_NONE,
                message: "container decoder holds a file that is not JP2 or JPH".into(),
            });
        }
    };
    let (support, unsupported) = match &metadata.support {
        SupportStatus::Supported => (EMUELLA_J2K_SUPPORT_SUPPORTED, EMUELLA_J2K_FEATURE_NONE),
        SupportStatus::Unsupported { feature, .. } => (
            EMUELLA_J2K_SUPPORT_UNSUPPORTED,
            unsupported_feature(*feature),
        ),
        _ => (EMUELLA_J2K_SUPPORT_UNKNOWN, EMUELLA_J2K_FEATURE_NONE),
    };
    let container = metadata.container.as_ref();
    let resolution = container.and_then(|container| container.resolution.as_ref());
    let (has_capture_resolution, capture) =
        grid_resolution(resolution.and_then(|resolution| resolution.capture.as_ref()));
    let (has_display_resolution, display) =
        grid_resolution(resolution.and_then(|resolution| resolution.default_display.as_ref()));
    Ok(EmuellaJ2kContainerInfoV0 {
        struct_size: size_of::<EmuellaJ2kContainerInfoV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        format,
        support,
        unsupported_feature: unsupported,
        has_capture_resolution,
        has_display_resolution,
        reserved_bytes: [0; 3],
        codestream_count: container.map_or(0, |container| container.codestream_count),
        reserved_word: 0,
        capture,
        display,
    })
}

fn rendered_shape(shape: &DecodeShape) -> EmuellaJ2kRenderedShapeV0 {
    EmuellaJ2kRenderedShapeV0 {
        struct_size: size_of::<EmuellaJ2kRenderedShapeV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        width: shape.width,
        height: shape.height,
        codestream_components: shape.codestream_components,
        colour_channels: shape.colour_channels,
        output_components: shape.output_components,
        color_model: color_model(shape.color_model),
        reserved_byte: 0,
    }
}

// SAFETY: The caller supplies a readable options prefix and, after size
// validation, the complete options structure. Nothing is retained.
unsafe fn container_max_file_bytes(
    options: *const EmuellaJ2kContainerOptionsV0,
) -> Result<u64, AbiFailure> {
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let header = unsafe { checked_read(options.cast::<AbiHeader>(), "container_options") }?;
    validate_header(
        header.struct_size,
        header.abi_version,
        size_of::<EmuellaJ2kContainerOptionsV0>(),
    )?;
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let options = unsafe { checked_read(options, "container_options") }?;
    if options.reserved != 0 {
        return Err(AbiFailure::invalid(
            "container options reserved field must be zero",
        ));
    }
    Ok(if options.max_file_bytes == 0 {
        EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES
    } else {
        options.max_file_bytes
    })
}

/// Read the whole source once into Rust-owned memory within the ceiling.
fn materialise(source: &CallbackSource, max_file_bytes: u64) -> Result<Vec<u8>, AbiFailure> {
    let limit = |message: &str| AbiFailure {
        status: EMUELLA_J2K_STATUS_RESOURCE_LIMIT,
        feature: EMUELLA_J2K_FEATURE_NONE,
        message: message.into(),
    };
    if source.length > max_file_bytes {
        return Err(limit(
            "source length exceeds the container file-size ceiling",
        ));
    }
    let length = usize::try_from(source.length)
        .map_err(|_| limit("source length exceeds the address space"))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| AbiFailure::allocation("container file allocation failed"))?;
    bytes.resize(length, 0);
    if length != 0 {
        source
            .read_exact_at(0, &mut bytes)
            .map_err(|error| AbiFailure {
                status: EMUELLA_J2K_STATUS_SOURCE_IO,
                feature: EMUELLA_J2K_FEATURE_NONE,
                message: error.to_string(),
            })?;
    }
    Ok(bytes)
}

fn rendered_description_refusal() -> AbiFailure {
    AbiFailure {
        status: EMUELLA_J2K_STATUS_UNSUPPORTED,
        feature: EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT,
        message: "use emuella_j2k_container_decoder_describe_rendered for rendered channels".into(),
    }
}

// SAFETY: The caller supplies a readable request prefix and, after size
// validation, the complete request structure. Nothing is retained.
unsafe fn container_request(
    request: *const EmuellaJ2kContainerDecodeRequestV0,
) -> Result<ContainerRequest, AbiFailure> {
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let header = unsafe { checked_read(request.cast::<AbiHeader>(), "request") }?;
    validate_header(
        header.struct_size,
        header.abi_version,
        size_of::<EmuellaJ2kContainerDecodeRequestV0>(),
    )?;
    // SAFETY: The export contract supplies initialised input storage; size validation
    // precedes full-structure reads.
    let request = unsafe { checked_read(request, "request") }?;
    container_options(&request)
}

/// Translate a container request through the general request's checks, then
/// select the facade operation for its mode.
fn container_options(
    request: &EmuellaJ2kContainerDecodeRequestV0,
) -> Result<ContainerRequest, AbiFailure> {
    let options = general_options(&EmuellaJ2kGeneralDecodeRequestV0 {
        struct_size: size_of::<EmuellaJ2kGeneralDecodeRequestV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: request.reserved,
        window: request.window,
        discard_levels: request.discard_levels,
        component_domain: request.component_domain,
        reserved_byte: 0,
        component_count: request.component_count,
        max_quality_layers: request.max_quality_layers,
        components: request.components,
        x: request.x,
        y: request.y,
        width: request.width,
        height: request.height,
        tile_x: request.tile_x,
        tile_y: request.tile_y,
        max_threads: request.max_threads,
        reserved_word: request.reserved_word,
        max_output_samples: request.max_output_samples,
    })?;
    match request.mode {
        EMUELLA_J2K_DECODE_MODE_COMPONENTS => Ok(ContainerRequest::Components(options)),
        EMUELLA_J2K_DECODE_MODE_RENDERED
            if request.window != EMUELLA_J2K_WINDOW_IMAGE || request.discard_levels != 0 =>
        {
            Ok(ContainerRequest::RenderedPartial(options))
        }
        EMUELLA_J2K_DECODE_MODE_RENDERED
            if request.component_domain != EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE =>
        {
            Err(AbiFailure::invalid(
                "a whole-image rendered request uses the image component domain",
            ))
        }
        EMUELLA_J2K_DECODE_MODE_RENDERED => Ok(ContainerRequest::Rendered(
            DecodeOptions::default()
                .with_mode(DecodeMode::Rendered)
                .with_requested_components(options.components)
                .with_max_quality_layers(options.max_quality_layers)
                .with_target_layout(ComponentLayout::Planar)
                .with_limits(options.limits),
        )),
        _ => Err(AbiFailure::invalid("decode mode is not a known value")),
    }
}

#[unsafe(no_mangle)]
/// Open a container decoder over a JP2 or JPH file.
///
/// Opening reads the whole source once, in one positioned read, into
/// Rust-owned memory, then inspects it; the source is not read again. A null
/// `options` selects `EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES`; a longer
/// source fails with `RESOURCE_LIMIT` before any read. A raw codestream fails
/// with `UNSUPPORTED`: open it with `emuella_j2k_general_decoder_create`.
/// Damaged input fails closed with its typed status. A file whose rendering
/// inspection refuses still opens, since its components may decode; read the
/// refusal with `emuella_j2k_container_decoder_info`. To read a file only as
/// requests need it, use `emuella_j2k_container_decoder_create_positioned`.
///
/// # Safety
/// All source, callback, context, output and error-output obligations of
/// `emuella_j2k_decoder_create` apply for the duration of this call only: the
/// returned decoder retains no source, context or callback. A non-null
/// `options` must provide a readable, initialised size/version prefix and,
/// when the full size is advertised, the complete initialised options
/// structure, valid and correctly aligned for this call and disjoint from
/// writable outputs.
pub unsafe extern "C" fn emuella_j2k_container_decoder_create(
    source: *const EmuellaJ2kSourceV0,
    options: *const EmuellaJ2kContainerOptionsV0,
    output: *mut *mut EmuellaJ2kContainerDecoder,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "container_decoder_output") }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        let max_file_bytes = if options.is_null() {
            EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES
        } else {
            // SAFETY: The export supplies a readable non-null options prefix and, after size
            // validation, the complete options structure.
            unsafe { container_max_file_bytes(options) }?
        };
        let bytes = materialise(&source, max_file_bytes)?;
        let metadata = inspect(&bytes, &InspectOptions::default()).map_err(AbiFailure::from)?;
        if !matches!(metadata.format, InputFormat::Jp2 | InputFormat::Jph) {
            return Err(AbiFailure {
                status: EMUELLA_J2K_STATUS_UNSUPPORTED,
                feature: EMUELLA_J2K_FEATURE_INPUT_FORMAT,
                message: "the container decoder opens JP2 and JPH files; open raw codestreams \
                          with the general decoder"
                    .into(),
            });
        }
        let decoder = Box::new(ContainerDecoderState::Memory {
            bytes,
            metadata: Box::new(metadata),
        });
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                Box::into_raw(decoder).cast::<EmuellaJ2kContainerDecoder>(),
                "container_decoder_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy a container decoder after all calls using it have quiesced.
///
/// # Safety
/// `decoder` must be null or the exact live container decoder handle returned
/// by this library. A non-null handle transfers ownership back exactly once;
/// all calls and borrowed observations using it must have quiesced. It must
/// not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_container_decoder_destroy(
    decoder: *mut EmuellaJ2kContainerDecoder,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kContainerDecoder, ContainerDecoderState>(decoder) }
    }));
}

#[unsafe(no_mangle)]
/// Copy the container properties that inspection reported: the format,
/// rendering support with any refused feature, the codestream count and the
/// stored Resolution box values.
///
/// # Safety
/// `decoder` must be null or an exact live container decoder from this
/// library, kept alive for the call. Concurrent immutable observations are
/// allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_container_decoder_info(
    decoder: *const EmuellaJ2kContainerDecoder,
    output: *mut EmuellaJ2kContainerInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let decoder = unsafe {
            handle_ref::<EmuellaJ2kContainerDecoder, ContainerDecoderState>(
                decoder,
                "container_decoder",
            )
        }?;
        let info = container_info(decoder.metadata())?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, info, "container_info_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Resolve the whole-image rendered output shape without decoding samples:
/// the facade's `decode_shape` for a default rendered request. A file whose
/// rendering the facade refuses returns that refusal, with its feature on the
/// error handle.
///
/// # Safety
/// `decoder` must be null or an exact live container decoder from this
/// library, kept alive for the call. Concurrent immutable observations are
/// allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_container_decoder_rendered_shape(
    decoder: *const EmuellaJ2kContainerDecoder,
    output: *mut EmuellaJ2kRenderedShapeV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export's obligations are those of the companion, and null ICC
    // options have none.
    unsafe {
        emuella_j2k_container_decoder_rendered_shape_with(
            decoder,
            ptr::null(),
            output,
            error_output,
        )
    }
}

#[unsafe(no_mangle)]
/// Describe the image and components that `emuella_j2k_container_decode`
/// returns for a component-mode `request`, without decoding samples, through
/// the facade's `decode_partial_info` and `decode_partial_component_info`.
/// A rendered request retains its previous refusal. Use
/// `emuella_j2k_container_decoder_describe_rendered` for rendered channels.
///
/// # Safety
/// `decoder` must be null or an exact live container decoder from this
/// library, kept alive for the call. `request` must contain a readable,
/// initialised size/version prefix and, when it advertises the supported full
/// size, the complete initialised request. `output` must provide writable
/// storage for one value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_container_decoder_describe(
    decoder: *const EmuellaJ2kContainerDecoder,
    request: *const EmuellaJ2kContainerDecodeRequestV0,
    output: *mut *mut EmuellaJ2kInspection,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "inspection_output") }?;
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let decoder = unsafe {
            handle_ref::<EmuellaJ2kContainerDecoder, ContainerDecoderState>(
                decoder,
                "container_decoder",
            )
        }?;
        // SAFETY: The export supplies a readable request prefix and, after size validation,
        // the complete request.
        let request = unsafe { container_request(request) }?;
        let inspection = decoder.describe(&request)?;
        let inspection = Box::new(inspection);
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                Box::into_raw(inspection).cast::<EmuellaJ2kInspection>(),
                "inspection_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Decode one container request into a new immutable Rust-owned planar image.
///
/// Component mode calls the facade's `decode_partial`: native components in
/// request order, without the file's presentation boxes. Rendered mode calls
/// the facade's `decode` for the whole image, or `decode_rendered_partial`
/// for a window or reduction, and applies only the presentation the facade
/// admits; its channel descriptors report `EMUELLA_J2K_SOURCE_COMPONENT_NONE`
/// and `emuella_j2k_image_color_model` reports the rendered model. Refusals
/// keep the facade's typed status and feature, so rendering an ICC profile that
/// Part 1 does not admit returns `UNSUPPORTED` with
/// `EMUELLA_J2K_FEATURE_COLOR_MODEL`; `emuella_j2k_container_decode_with` takes
/// the options that render it, and a cancellation handle. The image
/// carries no work observations. Failure clears `output` to null and
/// publishes no partial image. Concurrent calls on one decoder are permitted.
///
/// # Safety
/// `decoder` must be null or an exact live container decoder from this
/// library, kept alive for the call. The source and callback obligations of one
/// that reads its file on demand still apply, including concurrent callback
/// safety. `request` must contain a readable,
/// initialised size/version prefix and, when it advertises the supported full
/// size, the complete initialised request. `output` must provide writable
/// storage for one value of its declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_container_decode(
    decoder: *const EmuellaJ2kContainerDecoder,
    request: *const EmuellaJ2kContainerDecodeRequestV0,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export's obligations are those of the companion, and null ICC
    // options and a null cancellation handle have none.
    unsafe {
        emuella_j2k_container_decode_with(
            decoder,
            request,
            ptr::null(),
            ptr::null(),
            output,
            error_output,
        )
    }
}

#[unsafe(no_mangle)]
/// Copy a decoded image's colour model as an `EMUELLA_J2K_COLOR_MODEL_*` value.
///
/// # Safety
/// `image` must be null or an exact live image handle from this library,
/// kept alive without destruction throughout the call. Concurrent immutable
/// observations are allowed. `output` must provide writable storage for one value of its
/// declared type.
/// A non-null `error_output` must provide writable storage for one error pointer.
/// Returned handles belong to the caller and must be released exactly once with
/// their matching destroy function; output slots do not release previous handles.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_image_color_model(
    image: *const EmuellaJ2kImage,
    output: *mut u8,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let image = unsafe { handle_ref::<EmuellaJ2kImage, ImageState>(image, "image") }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                color_model(image.image.info.color_model),
                "color_model_output",
            )
        }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Copy the `EMUELLA_J2K_FEATURE_*` value a diagnostic retains: the refused
/// feature of an `UNSUPPORTED` facade refusal, otherwise
/// `EMUELLA_J2K_FEATURE_NONE`.
///
/// # Safety
/// `error` must be null or an exact live diagnostic from this library, with
/// no destruction during the call. `output` must provide exclusive writable
/// storage for one byte, disjoint from the diagnostic allocation.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_error_unsupported_feature(
    error: *const EmuellaJ2kError,
    output: *mut u8,
) -> EmuellaJ2kStatus {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let error = unsafe { handle_ref::<EmuellaJ2kError, ErrorState>(error, "error") }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, error.feature, "feature_output") }
    }))
    .map_or(EMUELLA_J2K_STATUS_PANIC, |result| {
        result.map_or_else(|failure| failure.status, |()| EMUELLA_J2K_STATUS_OK)
    })
}

#[unsafe(no_mangle)]
/// Copy whether a diagnostic is about storage that could not be had: one for a
/// `RESOURCE_LIMIT` failure of an allocation, which another call may not meet,
/// and zero for a stated limit and for every other status.
///
/// # Safety
/// `error` must be null or an exact live diagnostic from this library, with
/// no destruction during the call. `output` must provide exclusive writable
/// storage for one byte, disjoint from the diagnostic allocation.
/// All non-null storage pointers must be valid for the accessed extent and
/// correctly aligned throughout this synchronous call. Writable storage must be
/// exclusively accessible and disjoint from inputs, other outputs, live handle
/// allocations and callback storage. Null or misaligned arguments are rejected
/// where checked; these checks do not establish allocation validity.
pub unsafe extern "C" fn emuella_j2k_error_allocation_failed(
    error: *const EmuellaJ2kError,
    output: *mut u8,
) -> EmuellaJ2kStatus {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller guarantees the matching live handle remains valid for this call;
        // null and alignment are checked.
        let error = unsafe { handle_ref::<EmuellaJ2kError, ErrorState>(error, "error") }?;
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe {
            checked_write(
                output,
                u8::from(error.allocation_failed),
                "allocation_failed_output",
            )
        }
    }))
    .map_or(EMUELLA_J2K_STATUS_PANIC, |result| {
        result.map_or_else(|failure| failure.status, |()| EMUELLA_J2K_STATUS_OK)
    })
}

#[cfg(test)]
std::thread_local! {
    static FORCE_DECODE_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use static_assertions::assert_impl_all;

    pub(crate) struct TestSource {
        pub(crate) bytes: Vec<u8>,
        pub(crate) fail_reads: bool,
        pub(crate) reads: Mutex<Vec<(u64, usize)>>,
    }

    pub(crate) unsafe extern "C" fn test_read_at(
        context: *mut c_void,
        offset: u64,
        destination: *mut u8,
        length: usize,
    ) -> EmuellaJ2kStatus {
        // SAFETY: every test call keeps its boxed `TestSource` alive through
        // decoder destruction. Production code passes an exclusively borrowed
        // Rust destination valid for `length` bytes. Bounds are checked before
        // the copy, byte alignment is one, ranges do not overlap, and neither
        // reference escapes this synchronous callback.
        unsafe {
            let source = &*(context.cast::<TestSource>());
            source.reads.lock().unwrap().push((offset, length));
            if source.fail_reads {
                return 91;
            }
            let Ok(start) = usize::try_from(offset) else {
                return 92;
            };
            let Some(end) = start.checked_add(length) else {
                return 93;
            };
            let Some(bytes) = source.bytes.get(start..end) else {
                return 94;
            };
            ptr::copy_nonoverlapping(bytes.as_ptr(), destination, length);
        }
        EMUELLA_J2K_STATUS_OK
    }

    fn fixture() -> (Box<TestSource>, Vec<u8>) {
        let samples = (0_u8..16).collect::<Vec<_>>();
        let bytes =
            emuella_j2k_codestream::encode_planar_u8_no_decomp_test_fixture(4, 4, &[&samples])
                .unwrap();
        (
            Box::new(TestSource {
                bytes,
                reads: Mutex::new(Vec::new()),
                fail_reads: false,
            }),
            samples,
        )
    }

    fn heterogeneous_fixture() -> Box<TestSource> {
        let planes = [vec![0_u8; 16], vec![0_u8; 8], vec![0_u8; 4]];
        let mut bytes = emuella_j2k_codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            4,
            4,
            &[
                emuella_j2k_codestream::SubsampledU8TestComponent {
                    horizontal_separation: 1,
                    vertical_separation: 1,
                    samples: &planes[0],
                },
                emuella_j2k_codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 1,
                    samples: &planes[1],
                },
                emuella_j2k_codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: &planes[2],
                },
            ],
        )
        .unwrap();
        assert_eq!(&bytes[..4], &[0xff, 0x4f, 0xff, 0x51]);
        bytes[45] = 0x8b;
        bytes[48] = 0x0f;
        Box::new(TestSource {
            bytes,
            reads: Mutex::new(Vec::new()),
            fail_reads: false,
        })
    }

    pub(crate) fn source_descriptor(source: &mut TestSource) -> EmuellaJ2kSourceV0 {
        EmuellaJ2kSourceV0 {
            struct_size: size_of::<EmuellaJ2kSourceV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            length: source.bytes.len() as u64,
            context: ptr::from_mut(source).cast::<c_void>(),
            read_at: Some(test_read_at),
        }
    }

    // SAFETY: the caller must keep the source allocation and bytes stable until
    // the returned decoder is destroyed and all its callbacks have finished.
    unsafe fn decoder(source: &mut TestSource) -> *mut EmuellaJ2kDecoder {
        let descriptor = source_descriptor(source);
        let mut decoder = ptr::null_mut();
        assert_eq!(
            // SAFETY: The caller keeps the source stable; the descriptor and output are
            // disjoint local storage.
            unsafe { emuella_j2k_decoder_create(&descriptor, &mut decoder, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        assert!(!decoder.is_null());
        decoder
    }

    assert_impl_all!(CallbackSource: Send, Sync);
    assert_impl_all!(DecoderState: Send, Sync);
    assert_impl_all!(WorkspaceState: Send, Sync);
    assert_impl_all!(InspectionState: Send, Sync);
    assert_impl_all!(ImageState: Send, Sync);
    assert_impl_all!(ErrorState: Send, Sync);

    #[test]
    fn decoder_retains_successful_index_retries_io_failure_and_reuses_it_for_new_windows() {
        let (mut source, _) = fixture();
        let payload_start = emuella_j2k_codestream::parse(&source.bytes).unwrap().tiles[0]
            .payload_offset
            .unwrap() as u64;
        let descriptor = source_descriptor(&mut source);
        let decoder = DecoderState {
            source: CallbackSource {
                context_address: descriptor.context.expose_provenance(),
                length: descriptor.length,
                read_at: descriptor.read_at.unwrap(),
            },
            index_limits: Some(Part1SourceIndexLimits::default()),
            index: OnceLock::new(),
            index_initialisation: Mutex::new(()),
        };
        source.fail_reads = true;
        assert!(matches!(
            decoder.index(),
            Err(AbiFailure {
                status: EMUELLA_J2K_STATUS_SOURCE_IO,
                ..
            })
        ));
        assert!(decoder.index.get().is_none());
        source.fail_reads = false;
        let index = decoder
            .index()
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(index.inspect().unwrap().image.width, 4);
        source.reads.lock().unwrap().clear();
        source.fail_reads = true;
        // Inspection is served entirely by immutable metadata after construction.
        assert!(
            decoder
                .index()
                .unwrap_or_else(|error| panic!("{}", error.message))
                .inspect()
                .is_ok()
        );
        assert!(source.reads.lock().unwrap().is_empty());
        source.fail_reads = false;
        let workspace = WorkspaceState {
            poisoned: AtomicBool::new(false),
            inner: Mutex::new(Part1DecodeWorkspace::new()),
        };
        for x in [0, 2] {
            let request = emuella_j2k::Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: emuella_j2k::TileRegionRequest {
                    x,
                    y: 0,
                    width: 2,
                    height: 4,
                },
                discard_levels: 0,
                max_layers: None,
            };
            let image = decode_components(&decoder, &workspace, request, true)
                .unwrap_or_else(|error| panic!("{}", error.message));
            assert_eq!(image.image.info.width, 2);
        }
        assert!(!source.reads.lock().unwrap().is_empty());
        assert!(
            source
                .reads
                .lock()
                .unwrap()
                .iter()
                .all(|(offset, _)| *offset >= payload_start)
        );
    }

    #[test]
    fn an_empty_range_is_not_asked_of_the_callback() {
        let (mut source, _) = fixture();
        let descriptor = source_descriptor(&mut source);
        // SAFETY: The source outlives this local copy of its description.
        let callback = unsafe { callback_source(&descriptor) }
            .unwrap_or_else(|error| panic!("{}", error.message));
        for offset in [0, callback.length] {
            callback.read_exact_at(offset, &mut []).unwrap();
        }
        assert!(
            callback
                .read_exact_at(callback.length + 1, &mut [])
                .is_err()
        );
        assert!(source.reads.lock().unwrap().is_empty());
    }

    #[test]
    fn indexed_constructor_validates_options_and_keeps_legacy_admission_separate() {
        let (mut source, _) = fixture();
        let descriptor = source_descriptor(&mut source);
        let valid = EmuellaJ2kSourceIndexOptionsV0 {
            struct_size: size_of::<EmuellaJ2kSourceIndexOptionsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            max_header_bytes: 8,
            max_markers: 65_536,
            max_tile_parts: 65_536,
        };
        for options in [
            EmuellaJ2kSourceIndexOptionsV0 {
                struct_size: 0,
                ..valid
            },
            EmuellaJ2kSourceIndexOptionsV0 {
                abi_version: u32::MAX,
                ..valid
            },
            EmuellaJ2kSourceIndexOptionsV0 {
                reserved: 1,
                ..valid
            },
            EmuellaJ2kSourceIndexOptionsV0 {
                max_header_bytes: 0,
                ..valid
            },
            EmuellaJ2kSourceIndexOptionsV0 {
                max_markers: 0,
                ..valid
            },
            EmuellaJ2kSourceIndexOptionsV0 {
                max_tile_parts: 0,
                ..valid
            },
        ] {
            let mut decoder = ptr::null_mut();
            // SAFETY: Complete descriptors and disjoint outputs remain live for this call.
            assert_eq!(
                unsafe {
                    emuella_j2k_decoder_create_indexed(
                        &descriptor,
                        &options,
                        &mut decoder,
                        ptr::null_mut(),
                    )
                },
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(decoder.is_null());
        }
        assert!(source.reads.lock().unwrap().is_empty());
        let mut indexed = ptr::null_mut();
        // SAFETY: The boxed immutable bytes and callback remain live through decoder destruction.
        assert_eq!(
            unsafe {
                emuella_j2k_decoder_create_indexed(
                    &descriptor,
                    &valid,
                    &mut indexed,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_OK
        );
        assert!(source.reads.lock().unwrap().is_empty());
        let mut inspection = ptr::null_mut();
        // SAFETY: The decoder is live and the output is disjoint writable storage.
        assert_eq!(
            unsafe { emuella_j2k_decoder_inspect(indexed, &mut inspection, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_UNSUPPORTED
        );
        assert!(inspection.is_null());
        // SAFETY: No operation remains active and this transfers the handle exactly once.
        unsafe { emuella_j2k_decoder_destroy(indexed) };
        // SAFETY: The same source remains stable and valid through decoder destruction.
        let legacy = unsafe { decoder(&mut source) };
        // SAFETY: The legacy decoder is live and the output is disjoint writable storage.
        assert_eq!(
            unsafe { emuella_j2k_decoder_inspect(legacy, &mut inspection, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        // SAFETY: Both handles are live and quiescent and are released exactly once.
        unsafe {
            emuella_j2k_inspection_destroy(inspection);
            emuella_j2k_decoder_destroy(legacy);
        }
    }

    #[test]
    fn invalid_null_outputs_are_rejected_without_ub() {
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_workspace_create(ptr::null_mut(), ptr::null_mut()) },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_error_message_size(ptr::null(), ptr::null_mut()) },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );
        let mut aligned_storage = [0_usize; 2];
        let misaligned_output = aligned_storage
            .as_mut_ptr()
            .cast::<u8>()
            .wrapping_add(1)
            .cast::<*mut EmuellaJ2kWorkspace>();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_workspace_create(misaligned_output, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );

        let mut workspace = ptr::null_mut();
        let misaligned_error = aligned_storage
            .as_mut_ptr()
            .cast::<u8>()
            .wrapping_add(1)
            .cast::<*mut EmuellaJ2kError>();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_workspace_create(&mut workspace, misaligned_error) },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );
        assert!(workspace.is_null());
    }

    // Keep both journeys small enough for Miri. Use the real callback and
    // destroy the decoders before observing the separately owned images.
    #[test]
    fn general_and_container_images_outlive_their_decoders() {
        use emuella_j2k::{FileColor, FileFormat, FileWriteOptions, wrap_codestream};

        let (mut source, expected) = fixture();
        let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
        let file = wrap_codestream(&source.bytes, &options).unwrap();
        // SAFETY: The boxed source is stable until the general decoder is
        // destroyed. The JP2 decoder copies its input during creation. Each
        // output slot and buffer is disjoint and live for the synchronous
        // call. Each handle is released exactly once after its final use.
        unsafe {
            let (status, decoder) = general_create(&mut source, None);
            assert_eq!(status, EMUELLA_J2K_STATUS_OK);
            let mut request = general_request_for(&GENERAL_CASES[0]);
            let mut raw = ptr::dangling_mut();
            let mut work = EmuellaJ2kGeneralDecodeWorkV0 {
                code_blocks_decoded: u64::MAX,
                ..Default::default()
            };
            let mut error = ptr::null_mut();
            let before = work;
            request.reserved = 1;
            assert_eq!(
                emuella_j2k_general_decode_with_work(
                    decoder,
                    &request,
                    ptr::null(),
                    &mut raw,
                    &mut work,
                    &mut error,
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(raw.is_null());
            assert_eq!(work, before);
            assert_eq!(
                emuella_j2k_error_status(error),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            emuella_j2k_error_destroy(error);

            request.reserved = 0;
            assert_eq!(
                emuella_j2k_general_decode_with_work(
                    decoder,
                    &request,
                    ptr::null(),
                    &mut raw,
                    &mut work,
                    &mut error,
                ),
                EMUELLA_J2K_STATUS_OK
            );
            assert!(error.is_null());
            assert_eq!(work.code_blocks_decoded, 1);
            emuella_j2k_general_decoder_destroy(decoder);
            emuella_j2k_general_decoder_destroy(ptr::null_mut());
            drop(source);

            let (status, decoder, error) = container_create(&mut general_source(&file), None);
            assert_eq!(status, EMUELLA_J2K_STATUS_OK);
            assert!(error.is_null());
            let request = container_request_for(&CONTAINER_CASES[0]);
            let rendered = container_decode_result(decoder, &request).unwrap();
            emuella_j2k_container_decoder_destroy(decoder);
            emuella_j2k_container_decoder_destroy(ptr::null_mut());

            for image in [raw, rendered] {
                let mut bytes = [0xa5; 20];
                assert_eq!(
                    emuella_j2k_image_copy_component(
                        image,
                        0,
                        bytes.as_mut_ptr(),
                        bytes.len(),
                        5,
                        ptr::null_mut(),
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                for (row, samples) in bytes
                    .as_chunks::<5>()
                    .0
                    .iter()
                    .zip(expected.as_chunks::<4>().0)
                {
                    assert_eq!(&row[..4], samples);
                    assert_eq!(row[4], 0xa5);
                }
                emuella_j2k_image_destroy(image);
            }
        }
    }

    #[test]
    fn inspect_decode_copy_and_workspace_reuse_are_failure_atomic() {
        let (mut source, expected) = fixture();
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut source) };
        let mut inspection = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and decoder remain live; the local output slots are exclusive
            // and disjoint.
            unsafe { emuella_j2k_decoder_inspect(decoder, &mut inspection, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        let mut info = EmuellaJ2kImageInfoV0::default();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_inspection_image_info(inspection, &mut info, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        assert_eq!((info.width, info.height, info.component_count), (4, 4, 1));
        let mut component = EmuellaJ2kComponentInfoV0::default();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe {
                emuella_j2k_inspection_component_info(
                    inspection,
                    0,
                    &mut component,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_OK
        );
        assert_eq!((component.width, component.height), (4, 4));
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe {
                emuella_j2k_inspection_component_info(
                    inspection,
                    1,
                    &mut component,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );

        let mut workspace = ptr::null_mut();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        let request = EmuellaJ2kDecodeRequestV0 {
            struct_size: size_of::<EmuellaJ2kDecodeRequestV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            component: 0,
            max_quality_layers: 0,
            x: 1,
            y: 1,
            width: 2,
            height: 2,
            discard_levels: 0,
            reserved_bytes: [0; 7],
        };
        for _ in 0..2 {
            let mut image = ptr::null_mut();
            assert_eq!(
                // SAFETY: The source and handles remain live; this call exclusively uses the
                // workspace and local outputs.
                unsafe {
                    emuella_j2k_decode_component_region(
                        decoder,
                        workspace,
                        &request,
                        &mut image,
                        ptr::null_mut(),
                    )
                },
                EMUELLA_J2K_STATUS_OK
            );
            let mut decoded_component = EmuellaJ2kComponentInfoV0::default();
            assert_eq!(
                // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
                // pointers are rejected before access.
                unsafe {
                    emuella_j2k_image_component_info(image, &mut decoded_component, ptr::null_mut())
                },
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(
                (
                    decoded_component.width,
                    decoded_component.height,
                    decoded_component.x_origin,
                    decoded_component.y_origin,
                ),
                (2, 2, 1, 1)
            );
            let mut too_small = [0xa5; 3];
            assert_eq!(
                // SAFETY: The handle is live and the disjoint local buffer has the stated
                // capacity.
                unsafe {
                    emuella_j2k_image_copy(
                        image,
                        too_small.as_mut_ptr(),
                        too_small.len(),
                        2,
                        ptr::null_mut(),
                    )
                },
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(too_small, [0xa5; 3]);
            let mut actual = [0_u8; 4];
            assert_eq!(
                // SAFETY: The handle is live and the disjoint local buffer has the stated
                // capacity.
                unsafe {
                    emuella_j2k_image_copy(
                        image,
                        actual.as_mut_ptr(),
                        actual.len(),
                        2,
                        ptr::null_mut(),
                    )
                },
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(
                actual,
                [expected[5], expected[6], expected[9], expected[10]]
            );
            // SAFETY: This matching handle is released once, after its last synchronous use.
            unsafe { emuella_j2k_image_destroy(image) };
        }
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_inspection_destroy(inspection) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_workspace_destroy(workspace) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };
    }

    #[test]
    fn satellite_precision_and_rgb16_cross_tile_regions_preserve_native_words() {
        use emuella_j2k::{
            ColorModel, ComponentLayout, EncodeOptions, ImageInfo, ImageView, OutputFormat,
            SampleEndian, SampleFormat, TileSize, encode,
        };
        for (bits, bands) in [(11, 1_u16), (16, 3)] {
            let format =
                SampleFormat::with_byte_order(bits, false, Some(SampleEndian::Little)).unwrap();
            let info = ImageInfo::new(
                67,
                53,
                bands,
                format,
                if bands == 1 {
                    ColorModel::Grayscale
                } else {
                    ColorModel::Rgb
                },
                ComponentLayout::Interleaved,
            )
            .unwrap();
            let value = |x: u32, y: u32, c: u16| {
                ((x * 997 + y * 617 + x * y * 13 + u32::from(c) * 1237) & ((1_u32 << bits) - 1))
                    as u16
            };
            let mut samples = Vec::new();
            for y in 0..53 {
                for x in 0..67 {
                    for c in 0..bands {
                        samples.extend_from_slice(&value(x, y, c).to_le_bytes());
                    }
                }
            }
            let bytes = encode(
                ImageView::Interleaved {
                    info: &info,
                    samples: &samples,
                    stride_bytes: 67 * usize::from(bands) * 2,
                },
                &EncodeOptions::default()
                    .with_format(OutputFormat::J2kCodestream)
                    .with_decomposition_levels(2)
                    .with_tile_size(Some(TileSize {
                        width: 32,
                        height: 32,
                    })),
            )
            .unwrap();
            let mut source = Box::new(TestSource {
                bytes,
                reads: Mutex::new(Vec::new()),
                fail_reads: false,
            });
            // SAFETY: Source storage and handles remain live; all destinations are disjoint local buffers.
            unsafe {
                let decoder = decoder(&mut source);
                let mut workspace = ptr::null_mut();
                assert_eq!(
                    emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()),
                    EMUELLA_J2K_STATUS_OK
                );
                let request = EmuellaJ2kDecodeComponentsRequestV0 {
                    struct_size: size_of::<EmuellaJ2kDecodeComponentsRequestV0>(),
                    component_count: bands,
                    components: if bands == 3 { [2, 0, 1, 0] } else { [0; 4] },
                    x: 29,
                    y: 27,
                    width: 9,
                    height: 11,
                    collect_work: 1,
                    ..Default::default()
                };
                for _ in 0..2 {
                    let mut image = ptr::null_mut();
                    assert_eq!(
                        emuella_j2k_decode_components_region(
                            decoder,
                            workspace,
                            &request,
                            &mut image,
                            ptr::null_mut()
                        ),
                        EMUELLA_J2K_STATUS_OK
                    );
                    for index in 0..bands {
                        let mut component = EmuellaJ2kComponentInfoV0::default();
                        assert_eq!(
                            emuella_j2k_image_component_info_at(
                                image,
                                index,
                                &mut component,
                                ptr::null_mut()
                            ),
                            EMUELLA_J2K_STATUS_OK
                        );
                        assert_eq!(component.bits_per_sample, bits);
                        assert_eq!(component.is_signed, 0);
                        assert_eq!((component.width, component.height), (9, 11));

                        let mut output = [0xa5; 25 * 11 + 7];
                        assert_eq!(
                            emuella_j2k_image_copy_component(
                                image,
                                index,
                                output.as_mut_ptr(),
                                output.len(),
                                25,
                                ptr::null_mut()
                            ),
                            EMUELLA_J2K_STATUS_OK
                        );
                        for y in 0..11 {
                            for x in 0..9 {
                                let offset = y * 25 + x * 2;
                                assert_eq!(
                                    u16::from_le_bytes([output[offset], output[offset + 1]]),
                                    value(
                                        29 + x as u32,
                                        27 + y as u32,
                                        request.components[index as usize]
                                    )
                                );
                            }
                            assert!(output[y * 25 + 18..(y + 1) * 25].iter().all(|v| *v == 0xa5));
                        }
                        assert!(output[25 * 11..].iter().all(|v| *v == 0xa5));
                    }
                    let mut work = EmuellaJ2kDecodeWorkV0::default();
                    assert_eq!(
                        emuella_j2k_image_decode_work(image, &mut work, ptr::null_mut()),
                        EMUELLA_J2K_STATUS_OK
                    );
                    assert_eq!(work.output_allocation_bytes, 9 * 11 * 2 * u64::from(bands));
                    emuella_j2k_image_destroy(image);
                }
                emuella_j2k_workspace_destroy(workspace);
                emuella_j2k_decoder_destroy(decoder);
            }
        }
    }

    #[test]
    fn four_independent_components_use_all_inline_slots() {
        let originals = [vec![11; 16], vec![23; 16], vec![37; 16], vec![49; 16]];
        let bytes = emuella_j2k_codestream::encode_planar_u8_no_decomp_test_fixture(
            4,
            4,
            &[&originals[0], &originals[1], &originals[2], &originals[3]],
        )
        .unwrap();
        let mut source = Box::new(TestSource {
            bytes,
            reads: Mutex::new(Vec::new()),
            fail_reads: false,
        });
        // SAFETY: The source and handles remain live; every output is disjoint local storage.
        unsafe {
            let decoder = decoder(&mut source);
            let mut workspace = ptr::null_mut();
            assert_eq!(
                emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            let request = EmuellaJ2kDecodeComponentsRequestV0 {
                struct_size: size_of::<EmuellaJ2kDecodeComponentsRequestV0>(),
                component_count: 4,
                components: [3, 1, 0, 2],
                width: 4,
                height: 4,
                collect_work: 1,
                ..Default::default()
            };
            let mut image = ptr::null_mut();
            assert_eq!(
                emuella_j2k_decode_components_region(
                    decoder,
                    workspace,
                    &request,
                    &mut image,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_OK
            );
            for (index, source_component) in request.components.into_iter().enumerate() {
                let mut samples = [0; 16];
                assert_eq!(
                    emuella_j2k_image_copy_component(
                        image,
                        index as u16,
                        samples.as_mut_ptr(),
                        16,
                        4,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(samples.as_slice(), originals[source_component as usize]);
            }
            let mut work = EmuellaJ2kDecodeWorkV0::default();
            assert_eq!(
                emuella_j2k_image_decode_work(image, &mut work, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(work.output_allocation_count, 4);
            assert_eq!(work.output_allocation_bytes, 64);
            emuella_j2k_image_destroy(image);
            emuella_j2k_workspace_destroy(workspace);
            emuella_j2k_decoder_destroy(decoder);
        }
    }

    #[test]
    fn combined_mct_preserves_order_and_reconstructs_dependencies_once() {
        let fixture = emuella_j2k_test_support::native_planes::reversible_mct_region_fixture();
        let mut source = Box::new(TestSource {
            bytes: fixture.tnsot_one,
            reads: Mutex::new(Vec::new()),
            fail_reads: false,
        });
        // SAFETY: Source storage remains live and immutable through decoder destruction.
        let decoder = unsafe { decoder(&mut source) };
        let mut workspace = ptr::null_mut();
        // SAFETY: All handles remain live and all outputs are disjoint local storage.
        unsafe {
            assert_eq!(
                emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            let mut request = EmuellaJ2kDecodeComponentsRequestV0 {
                struct_size: size_of::<EmuellaJ2kDecodeComponentsRequestV0>(),
                component_count: 3,
                components: [2, 0, 1, 0],
                x: 61,
                y: 63,
                width: 7,
                height: 5,
                collect_work: 1,
                ..Default::default()
            };
            let mut combined = EmuellaJ2kDecodeWorkV0::default();
            for repetition in 0..2 {
                let mut image = ptr::null_mut();
                assert_eq!(
                    emuella_j2k_decode_components_region(
                        decoder,
                        workspace,
                        &request,
                        &mut image,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                let mut info = EmuellaJ2kImageInfoV0::default();
                assert_eq!(
                    emuella_j2k_image_info(image, &mut info, ptr::null_mut()),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!((info.width, info.height, info.component_count), (7, 5, 3));
                let mut work = EmuellaJ2kDecodeWorkV0::default();
                assert_eq!(
                    emuella_j2k_image_decode_work(image, &mut work, ptr::null_mut()),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(work.preparation_count, 1);
                assert!(work.code_blocks_decoded > 0 && work.tier1_coefficients > 0);
                assert!(work.synthesis_lifting_updates > 0);
                assert_eq!(work.output_allocation_bytes, 105);
                assert_eq!(work.output_allocation_count, 3);
                assert!(work.output_capacity_bytes >= 105);
                // The workspace keeps the general path's coefficient planes
                // and code-block scratch, and reports their capacities.
                assert!(work.full_coefficient_plane_capacity >= 35);
                assert!(work.coefficient_capacity > 0);
                assert!(work.workspace_retained_heap_bytes > 0);
                if repetition == 0 {
                    combined = work;
                } else {
                    // The second call reuses what the first kept. When the
                    // core's `parallel` feature is enabled it may run on more
                    // threads than the first, whose thread workspaces the
                    // workspace then also keeps.
                    assert!(
                        work.workspace_retained_heap_bytes
                            >= combined.workspace_retained_heap_bytes
                    );
                    assert_eq!(
                        work.full_coefficient_plane_capacity,
                        combined.full_coefficient_plane_capacity
                    );
                    assert_eq!(work.code_blocks_decoded, combined.code_blocks_decoded);
                }
                for (index, source_index) in [2_usize, 0, 1].into_iter().enumerate() {
                    let mut component = EmuellaJ2kComponentInfoV0::default();
                    assert_eq!(
                        emuella_j2k_image_component_info_at(
                            image,
                            index as u16,
                            &mut component,
                            ptr::null_mut()
                        ),
                        EMUELLA_J2K_STATUS_OK
                    );
                    assert_eq!(component.source_component as usize, source_index);
                    assert_eq!(
                        (
                            component.x_origin,
                            component.y_origin,
                            component.width,
                            component.height
                        ),
                        (61, 63, 7, 5)
                    );
                    let mut actual = [0xa5_u8; 45];
                    assert_eq!(
                        emuella_j2k_image_copy_component(
                            image,
                            index as u16,
                            actual.as_mut_ptr(),
                            actual.len(),
                            9,
                            ptr::null_mut()
                        ),
                        EMUELLA_J2K_STATUS_OK
                    );
                    for row in 0..5 {
                        let start = (row + 63) * fixture.width as usize + 61;
                        assert_eq!(
                            &actual[row * 9..row * 9 + 7],
                            &fixture.planes[source_index][start..start + 7]
                        );
                        assert_eq!(&actual[row * 9 + 7..row * 9 + 9], &[0xa5; 2]);
                    }
                    let sentinel = actual;
                    for (bad_index, capacity, stride) in
                        [(3, 45, 9), (0, 42, 9), (0, 45, 6), (0, 45, usize::MAX)]
                    {
                        assert_eq!(
                            emuella_j2k_image_copy_component(
                                image,
                                bad_index,
                                actual.as_mut_ptr(),
                                capacity,
                                stride,
                                ptr::null_mut()
                            ),
                            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
                        );
                        assert_eq!(actual, sentinel);
                    }
                    let sentinel_component = component.source_component;
                    assert_eq!(
                        emuella_j2k_image_component_info_at(
                            image,
                            3,
                            &mut component,
                            ptr::null_mut()
                        ),
                        EMUELLA_J2K_STATUS_INVALID_ARGUMENT
                    );
                    assert_eq!(component.source_component, sentinel_component);
                }
                let mut first = [0; 35];
                let mut legacy = [0; 35];
                assert_eq!(
                    emuella_j2k_image_copy_component(
                        image,
                        0,
                        first.as_mut_ptr(),
                        35,
                        7,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(
                    emuella_j2k_image_copy(image, legacy.as_mut_ptr(), 35, 7, ptr::null_mut()),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(first, legacy);
                let mut component = EmuellaJ2kComponentInfoV0::default();
                assert_eq!(
                    emuella_j2k_image_component_info(image, &mut component, ptr::null_mut()),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(component.source_component, 2);
                emuella_j2k_image_destroy(image);
            }
            for index in 0..3 {
                request.component_count = 1;
                request.components = [index, 0, 0, 0];
                let mut image = ptr::null_mut();
                assert_eq!(
                    emuella_j2k_decode_components_region(
                        decoder,
                        workspace,
                        &request,
                        &mut image,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                let mut work = EmuellaJ2kDecodeWorkV0::default();
                assert_eq!(
                    emuella_j2k_image_decode_work(image, &mut work, ptr::null_mut()),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(work.code_blocks_decoded, combined.code_blocks_decoded);
                assert_eq!(work.tier1_coefficients, combined.tier1_coefficients);
                assert_eq!(
                    work.synthesis_lifting_updates,
                    combined.synthesis_lifting_updates
                );
                assert_eq!(
                    work.synthesis_output_samples,
                    combined.synthesis_output_samples
                );
                assert_eq!(
                    work.windowed_synthesis_component_tiles,
                    combined.windowed_synthesis_component_tiles
                );
                assert_eq!(
                    work.full_synthesis_component_tiles,
                    combined.full_synthesis_component_tiles
                );
                assert_eq!(work.output_allocation_bytes, 35);
                emuella_j2k_image_destroy(image);
            }
            request.collect_work = 0;
            let mut image = ptr::null_mut();
            assert_eq!(
                emuella_j2k_decode_components_region(
                    decoder,
                    workspace,
                    &request,
                    &mut image,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_OK
            );
            let mut work = EmuellaJ2kDecodeWorkV0 {
                preparation_count: 99,
                ..Default::default()
            };
            assert_eq!(
                emuella_j2k_image_decode_work(image, &mut work, ptr::null_mut()),
                EMUELLA_J2K_STATUS_UNSUPPORTED
            );
            assert_eq!(work.preparation_count, 99);
            emuella_j2k_image_destroy(image);
            emuella_j2k_workspace_destroy(workspace);
            emuella_j2k_decoder_destroy(decoder);
        }
    }

    #[test]
    fn combined_requests_validate_before_publication_and_contain_panics() {
        let (mut source, _) = fixture();
        // SAFETY: Source storage remains live and immutable through decoder destruction.
        let decoder = unsafe { decoder(&mut source) };
        // SAFETY: All handles remain live, request storage is initialised and outputs are disjoint.
        unsafe {
            let mut workspace = ptr::null_mut();
            assert_eq!(
                emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            let valid = EmuellaJ2kDecodeComponentsRequestV0 {
                struct_size: size_of::<EmuellaJ2kDecodeComponentsRequestV0>(),
                component_count: 1,
                width: 2,
                height: 2,
                ..Default::default()
            };
            let invalid = [
                EmuellaJ2kDecodeComponentsRequestV0 {
                    struct_size: size_of::<AbiHeader>(),
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    abi_version: 1,
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    component_count: 0,
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    component_count: 5,
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    component_count: 2,
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    components: [0, 1, 0, 0],
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    collect_work: 2,
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    reserved: 1,
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    reserved_bytes: [1; 6],
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 { width: 0, ..valid },
            ];
            for request in invalid {
                let mut image = ptr::dangling_mut();
                assert_eq!(
                    emuella_j2k_decode_components_region(
                        decoder,
                        workspace,
                        &request,
                        &mut image,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_INVALID_ARGUMENT
                );
                assert!(image.is_null());
            }
            for request in [
                EmuellaJ2kDecodeComponentsRequestV0 {
                    components: [1, 0, 0, 0],
                    ..valid
                },
                EmuellaJ2kDecodeComponentsRequestV0 {
                    x: u32::MAX,
                    ..valid
                },
            ] {
                let mut image = ptr::dangling_mut();
                assert_ne!(
                    emuella_j2k_decode_components_region(
                        decoder,
                        workspace,
                        &request,
                        &mut image,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                assert!(image.is_null());
            }
            let mut image = ptr::null_mut();
            assert_eq!(
                emuella_j2k_decode_components_region(
                    decoder,
                    workspace,
                    &valid,
                    &mut image,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_OK
            );
            emuella_j2k_image_destroy(image);
            FORCE_DECODE_PANIC.with(|force| force.set(true));
            assert_eq!(
                emuella_j2k_decode_components_region(
                    decoder,
                    workspace,
                    &valid,
                    &mut image,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_PANIC
            );
            assert!(image.is_null());
            assert_eq!(
                emuella_j2k_decode_components_region(
                    decoder,
                    workspace,
                    &valid,
                    &mut image,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            emuella_j2k_workspace_destroy(workspace);
            emuella_j2k_decoder_destroy(decoder);
        }
    }

    #[test]
    fn reversible_mct_region_preserves_the_one_plane_abi() {
        let fixture = emuella_j2k_test_support::native_planes::reversible_mct_region_fixture();
        let mut source = Box::new(TestSource {
            bytes: fixture.tnsot_zero,
            reads: Mutex::new(Vec::new()),
            fail_reads: false,
        });
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut source) };
        let mut workspace = ptr::null_mut();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        let request = EmuellaJ2kDecodeRequestV0 {
            struct_size: size_of::<EmuellaJ2kDecodeRequestV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            component: 2,
            max_quality_layers: 0,
            x: 61,
            y: 63,
            width: 7,
            height: 5,
            discard_levels: 0,
            reserved_bytes: [0; 7],
        };
        let mut image = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and handles remain live; this call exclusively uses the
            // workspace and local outputs.
            unsafe {
                emuella_j2k_decode_component_region(
                    decoder,
                    workspace,
                    &request,
                    &mut image,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_OK
        );
        let mut info = EmuellaJ2kImageInfoV0::default();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_image_info(image, &mut info, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        assert_eq!((info.width, info.height, info.component_count), (7, 5, 1));
        let mut component = EmuellaJ2kComponentInfoV0::default();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_image_component_info(image, &mut component, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        assert_eq!(
            (
                component.source_component,
                component.width,
                component.height
            ),
            (2, 7, 5)
        );
        let mut actual = [0_u8; 35];
        assert_eq!(
            // SAFETY: The handle is live and the disjoint local buffer has the stated capacity.
            unsafe {
                emuella_j2k_image_copy(image, actual.as_mut_ptr(), actual.len(), 7, ptr::null_mut())
            },
            EMUELLA_J2K_STATUS_OK
        );
        let mut expected = Vec::new();
        for y in 63_usize..68 {
            expected.extend_from_slice(
                &fixture.planes[2]
                    [y * fixture.width as usize + 61..y * fixture.width as usize + 68],
            );
        }
        assert_eq!(actual.as_slice(), expected);
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_image_destroy(image) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_workspace_destroy(workspace) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };
    }

    #[test]
    fn inspection_exposes_heterogeneous_component_metadata() {
        let mut source = heterogeneous_fixture();
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut source) };
        let mut inspection = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and decoder remain live; the local output slots are exclusive
            // and disjoint.
            unsafe { emuella_j2k_decoder_inspect(decoder, &mut inspection, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        let expected = [(8, 0, 1, 1, 4, 4), (12, 1, 2, 1, 2, 4), (16, 0, 2, 2, 2, 2)];
        for (index, expected) in expected.into_iter().enumerate() {
            let mut component = EmuellaJ2kComponentInfoV0::default();
            assert_eq!(
                // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
                // pointers are rejected before access.
                unsafe {
                    emuella_j2k_inspection_component_info(
                        inspection,
                        u16::try_from(index).unwrap(),
                        &mut component,
                        ptr::null_mut(),
                    )
                },
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(
                (
                    component.bits_per_sample,
                    component.is_signed,
                    component.horizontal_separation,
                    component.vertical_separation,
                    component.width,
                    component.height,
                ),
                expected
            );
        }
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_inspection_destroy(inspection) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };
    }

    #[test]
    fn callback_failure_is_source_io_with_owned_diagnostic() {
        let (mut source, _) = fixture();
        source.fail_reads = true;
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut source) };
        let mut inspection = ptr::null_mut();
        let mut error = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and decoder remain live; the local output slots are exclusive
            // and disjoint.
            unsafe { emuella_j2k_decoder_inspect(decoder, &mut inspection, &mut error) },
            EMUELLA_J2K_STATUS_SOURCE_IO
        );
        assert!(inspection.is_null());
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_error_status(error) },
            EMUELLA_J2K_STATUS_SOURCE_IO
        );
        let mut required = 0;
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_error_message_size(error, &mut required) },
            EMUELLA_J2K_STATUS_OK
        );
        let mut message = vec![0; required];
        assert_eq!(
            // SAFETY: The handle is live and the disjoint local buffer has the stated capacity.
            unsafe { emuella_j2k_error_message_copy(error, message.as_mut_ptr(), message.len()) },
            EMUELLA_J2K_STATUS_OK
        );
        let message = std::ffi::CStr::from_bytes_with_nul(&message).unwrap();
        assert!(message.to_string_lossy().contains("byte 0"));
        assert!(message.to_string_lossy().contains("status 91"));
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_error_destroy(error) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };
    }

    #[test]
    fn malformed_later_marker_is_invalid_input_not_source_io() {
        let (mut malformed, _) = fixture();
        let eoc_prefix = malformed.bytes.len() - 2;
        assert_eq!(&malformed.bytes[eoc_prefix..], &[0xff, 0xd9]);
        malformed.bytes[eoc_prefix] = 0xfe;
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut malformed) };
        let mut inspection = ptr::null_mut();
        let mut error = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and decoder remain live; the local output slots are exclusive
            // and disjoint.
            unsafe { emuella_j2k_decoder_inspect(decoder, &mut inspection, &mut error) },
            EMUELLA_J2K_STATUS_INVALID_INPUT
        );
        assert!(inspection.is_null());
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_error_status(error) },
            EMUELLA_J2K_STATUS_INVALID_INPUT
        );
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_error_destroy(error) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };
    }

    #[test]
    fn malformed_input_and_undersized_structures_are_rejected() {
        let (mut malformed, _) = fixture();
        malformed.bytes[1] = 0x50;
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut malformed) };
        let mut inspection = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and decoder remain live; the local output slots are exclusive
            // and disjoint.
            unsafe { emuella_j2k_decoder_inspect(decoder, &mut inspection, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_INVALID_INPUT
        );
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };

        let header = AbiHeader {
            struct_size: size_of::<AbiHeader>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
        };
        let sentinel = ptr::dangling_mut::<EmuellaJ2kDecoder>();
        let mut output = sentinel;
        assert_eq!(
            // SAFETY: The caller keeps the source stable; the descriptor and output are
            // disjoint local storage.
            unsafe {
                emuella_j2k_decoder_create(
                    ptr::from_ref(&header).cast::<EmuellaJ2kSourceV0>(),
                    &mut output,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );
        assert!(output.is_null());
    }

    #[test]
    fn panic_is_contained_and_workspace_is_poisoned() {
        let (mut source, _) = fixture();
        let decoder = // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
unsafe { decoder(&mut source) };
        let mut workspace = ptr::null_mut();
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        let request = EmuellaJ2kDecodeRequestV0 {
            struct_size: size_of::<EmuellaJ2kDecodeRequestV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            component: 0,
            max_quality_layers: 0,
            x: 0,
            y: 0,
            width: 4,
            height: 4,
            discard_levels: 0,
            reserved_bytes: [0; 7],
        };
        FORCE_DECODE_PANIC.with(|force| force.set(true));
        let mut image = ptr::null_mut();
        let mut error = ptr::null_mut();
        assert_eq!(
            // SAFETY: The source and handles remain live; this call exclusively uses the
            // workspace and local outputs.
            unsafe {
                emuella_j2k_decode_component_region(
                    decoder, workspace, &request, &mut image, &mut error,
                )
            },
            EMUELLA_J2K_STATUS_PANIC
        );
        assert!(image.is_null());
        assert!(!error.is_null());
        assert_eq!(
            // SAFETY: Handles remain live and outputs are disjoint local storage; invalid
            // pointers are rejected before access.
            unsafe { emuella_j2k_error_status(error) },
            EMUELLA_J2K_STATUS_PANIC
        );
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_error_destroy(error) };
        assert_eq!(
            // SAFETY: The source and handles remain live; this call exclusively uses the
            // workspace and local outputs.
            unsafe {
                emuella_j2k_decode_component_region(
                    decoder,
                    workspace,
                    &request,
                    &mut image,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_INVALID_ARGUMENT
        );
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_workspace_destroy(workspace) };
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_decoder_destroy(decoder) };
    }

    #[test]
    fn caller_decode_limit_failures_report_resource_limit() {
        let failure = AbiFailure::from(J2kError::LimitExceeded {
            limit: "max_output_samples",
            requested: 4,
            maximum: 3,
        });
        assert_eq!(failure.status, EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
        assert!(failure.message.contains("max_output_samples"));
    }

    /// The status, feature and mark of storage in an error handle.
    fn seen(failure: &AbiFailure) -> (EmuellaJ2kStatus, u8, u8) {
        let (mut feature, mut allocation_failed) = (0xee, 0xee);
        let error = Box::into_raw(make_error(failure)).cast::<EmuellaJ2kError>();
        // SAFETY: The handle is live until it is destroyed once; the rest is local storage.
        unsafe {
            let status = emuella_j2k_error_status(error);
            for status in [
                emuella_j2k_error_unsupported_feature(error, &mut feature),
                emuella_j2k_error_allocation_failed(error, &mut allocation_failed),
            ] {
                assert_eq!(status, EMUELLA_J2K_STATUS_OK);
            }
            emuella_j2k_error_destroy(error);
            (status, feature, allocation_failed)
        }
    }

    #[test]
    fn a_list_that_no_storage_holds_is_told_from_a_limit() {
        assert!(encode::list_of::<u64>(3, "a list").is_ok_and(|list| list.capacity() >= 3));
        let failure = encode::list_of::<u64>(usize::MAX / 8, "a list").unwrap_err();
        assert_eq!(failure.status, EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
        assert_eq!(failure.feature, ALLOCATION_FAILED);
    }

    #[test]
    fn storage_is_marked_apart_from_a_limit_an_overflow_and_damage() {
        let limited = J2kError::LimitExceeded {
            limit: "max_output_samples",
            requested: 4,
            maximum: 3,
        };
        let invalid = |message: &str| J2kError::InvalidInput {
            offset: None,
            message: message.into(),
        };
        let unsupported = J2kError::Unsupported {
            feature: UnsupportedFeature::ColorModel,
            detail: "a profile".into(),
        };
        for (error, expected) in [
            (
                J2kError::AllocationFailed { bytes: Some(9) },
                (EMUELLA_J2K_STATUS_RESOURCE_LIMIT, 0, 1),
            ),
            (limited, (EMUELLA_J2K_STATUS_RESOURCE_LIMIT, 0, 0)),
            (
                invalid("codestream size overflowed parser limits"),
                (EMUELLA_J2K_STATUS_INVALID_INPUT, 0, 0),
            ),
            (
                invalid("a damaged box"),
                (EMUELLA_J2K_STATUS_INVALID_INPUT, 0, 0),
            ),
            (
                unsupported,
                (
                    EMUELLA_J2K_STATUS_UNSUPPORTED,
                    EMUELLA_J2K_FEATURE_COLOR_MODEL,
                    0,
                ),
            ),
        ] {
            assert_eq!(seen(&AbiFailure::from(error)), expected);
        }
        let own = AbiFailure::allocation("no storage");
        assert_eq!(seen(&own), (EMUELLA_J2K_STATUS_RESOURCE_LIMIT, 0, 1));
        // No feature that the facade can name has the value of the mark.
        const { assert!(ALLOCATION_FAILED > EMUELLA_J2K_FEATURE_INCREMENTAL_INPUT) };
        assert_ne!(ALLOCATION_FAILED, EMUELLA_J2K_FEATURE_OTHER);
    }

    include!("../tests/native/general_fixtures.rs");

    assert_impl_all!(GeneralDecoderState: Send, Sync);

    pub(crate) fn general_source(bytes: &[u8]) -> Box<TestSource> {
        Box::new(TestSource {
            bytes: bytes.to_vec(),
            reads: Mutex::new(Vec::new()),
            fail_reads: false,
        })
    }

    pub(crate) fn general_request_for(case: &GeneralCase) -> EmuellaJ2kGeneralDecodeRequestV0 {
        let mut request = EmuellaJ2kGeneralDecodeRequestV0 {
            struct_size: size_of::<EmuellaJ2kGeneralDecodeRequestV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            ..EmuellaJ2kGeneralDecodeRequestV0::default()
        };
        if let Some((x, y, width, height)) = case.region {
            request.window = EMUELLA_J2K_WINDOW_REGION;
            (request.x, request.y, request.width, request.height) = (x, y, width, height);
        }
        if let Some((tile_x, tile_y)) = case.tile {
            request.window = EMUELLA_J2K_WINDOW_TILE;
            (request.tile_x, request.tile_y) = (tile_x, tile_y);
        }
        request.discard_levels = case.discard_levels;
        request.component_count = u16::try_from(case.components.len()).unwrap();
        request.components[..case.components.len()].copy_from_slice(case.components);
        request.max_quality_layers = case.max_quality_layers;
        if case.codestream_domain {
            request.component_domain = EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM;
        }
        request.max_threads = case.max_threads;
        request
    }

    // SAFETY: the caller must keep the source allocation and bytes stable until
    // the returned decoder is destroyed and all its callbacks have finished.
    pub(crate) unsafe fn general_create(
        source: &mut TestSource,
        options: Option<&EmuellaJ2kSourceIndexOptionsV0>,
    ) -> (EmuellaJ2kStatus, *mut EmuellaJ2kGeneralDecoder) {
        let descriptor = source_descriptor(source);
        let mut decoder = ptr::NonNull::dangling().as_ptr();
        let options = options.map_or(ptr::null(), ptr::from_ref);
        // SAFETY: The caller keeps the source stable; the descriptor, options and output are
        // disjoint local storage.
        let status = unsafe {
            emuella_j2k_general_decoder_create(&descriptor, options, &mut decoder, ptr::null_mut())
        };
        (status, decoder)
    }

    // SAFETY: `decoder` must be null or a live general decoder whose source stays stable.
    unsafe fn general_decode_status(
        decoder: *const EmuellaJ2kGeneralDecoder,
        request: &EmuellaJ2kGeneralDecodeRequestV0,
    ) -> (EmuellaJ2kStatus, *mut EmuellaJ2kImage) {
        let mut image = ptr::NonNull::dangling().as_ptr();
        // SAFETY: The caller keeps the decoder and source live; the request and output are
        // disjoint local storage.
        let status =
            unsafe { emuella_j2k_general_decode(decoder, request, &mut image, ptr::null_mut()) };
        (status, image)
    }

    // SAFETY: `decoder` must be null or a live general decoder whose source stays stable.
    unsafe fn general_describe_status(
        decoder: *const EmuellaJ2kGeneralDecoder,
        request: &EmuellaJ2kGeneralDecodeRequestV0,
    ) -> (EmuellaJ2kStatus, *mut EmuellaJ2kInspection) {
        let mut inspection = ptr::NonNull::dangling().as_ptr();
        // SAFETY: The caller keeps the decoder and source live; the request and output are
        // disjoint local storage.
        let status = unsafe {
            emuella_j2k_general_decoder_describe(decoder, request, &mut inspection, ptr::null_mut())
        };
        (status, inspection)
    }

    type ImageFields = (usize, u32, u32, u32, u32, u16, u8, u8, u8, [u8; 7]);
    type ComponentFields = (u16, u8, u8, u8, u8, u8, u8, u32, u32, u32, u32);

    fn image_fields(info: &EmuellaJ2kImageInfoV0) -> ImageFields {
        (
            info.struct_size,
            info.abi_version,
            info.reserved,
            info.width,
            info.height,
            info.component_count,
            info.bits_per_sample,
            info.is_signed,
            info.byte_order,
            info.reserved_bytes,
        )
    }

    fn component_fields(info: &EmuellaJ2kComponentInfoV0) -> ComponentFields {
        (
            info.source_component,
            info.bits_per_sample,
            info.is_signed,
            info.byte_order,
            info.horizontal_separation,
            info.vertical_separation,
            info.reserved_byte,
            info.width,
            info.height,
            info.x_origin,
            info.y_origin,
        )
    }

    /// The facade's own descriptor for one output component, spelt out field
    /// by field rather than through the ABI conversion under test.
    fn facade_component_fields(info: &ComponentInfo) -> ComponentFields {
        (
            info.source_component.unwrap(),
            info.sample_format.bits_per_sample,
            u8::from(info.sample_format.signed),
            match info.sample_format.byte_order {
                None => EMUELLA_J2K_ENDIAN_NONE,
                Some(SampleEndian::Little) => EMUELLA_J2K_ENDIAN_LITTLE,
                Some(SampleEndian::Big) => EMUELLA_J2K_ENDIAN_BIG,
            },
            info.horizontal_separation,
            info.vertical_separation,
            0,
            info.width,
            info.height,
            info.x_origin,
            info.y_origin,
        )
    }

    // SAFETY: `image` must be a live image handle; `inspection` must be a live
    // inspection handle.
    unsafe fn assert_general_output(
        label: &str,
        image: *const EmuellaJ2kImage,
        inspection: *const EmuellaJ2kInspection,
        expected: &Image,
    ) {
        let ImageData::Planes(planes) = &expected.data else {
            panic!("{label}: facade output is not planar");
        };
        let expected_image = (
            size_of::<EmuellaJ2kImageInfoV0>(),
            EMUELLA_J2K_ABI_VERSION,
            0,
            expected.info.width,
            expected.info.height,
            expected.info.components,
            expected.info.sample_format.bits_per_sample,
            u8::from(expected.info.sample_format.signed),
            match expected.info.sample_format.byte_order {
                None => EMUELLA_J2K_ENDIAN_NONE,
                Some(SampleEndian::Little) => EMUELLA_J2K_ENDIAN_LITTLE,
                Some(SampleEndian::Big) => EMUELLA_J2K_ENDIAN_BIG,
            },
            [0; 7],
        );
        let mut described = EmuellaJ2kImageInfoV0::default();
        let mut decoded = EmuellaJ2kImageInfoV0::default();
        // SAFETY: The caller keeps both handles live; the outputs are disjoint local storage.
        unsafe {
            assert_eq!(
                emuella_j2k_inspection_image_info(inspection, &mut described, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(
                emuella_j2k_image_info(image, &mut decoded, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
        }
        assert_eq!(image_fields(&described), expected_image, "{label}");
        assert_eq!(image_fields(&decoded), expected_image, "{label}");
        assert_eq!(planes.len(), expected.component_info.len(), "{label}");
        for (index, (plane, component)) in planes.iter().zip(&expected.component_info).enumerate() {
            let output_index = u16::try_from(index).unwrap();
            let mut described = EmuellaJ2kComponentInfoV0::default();
            let mut decoded = EmuellaJ2kComponentInfoV0::default();
            // SAFETY: The caller keeps both handles live; the outputs are disjoint local storage.
            unsafe {
                assert_eq!(
                    emuella_j2k_inspection_component_info(
                        inspection,
                        output_index,
                        &mut described,
                        ptr::null_mut(),
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(
                    emuella_j2k_image_component_info_at(
                        image,
                        output_index,
                        &mut decoded,
                        ptr::null_mut(),
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
            }
            let expected_component = facade_component_fields(component);
            assert_ne!(
                decoded.source_component, EMUELLA_J2K_SOURCE_COMPONENT_NONE,
                "{label}"
            );
            assert_eq!(component_fields(&described), expected_component, "{label}");
            assert_eq!(component_fields(&decoded), expected_component, "{label}");
            let sample_bytes = usize::from(component.sample_format.bits_per_sample).div_ceil(8);
            let row_bytes = component.width as usize * sample_bytes;
            let stride = row_bytes + 3;
            let height = component.height as usize;
            assert_eq!(plane.len(), row_bytes * height, "{label}");
            let mut copied = vec![0xa5_u8; stride * height];
            // SAFETY: The caller keeps the image live; the destination is disjoint local
            // storage with the stated capacity.
            let status = unsafe {
                emuella_j2k_image_copy_component(
                    image,
                    output_index,
                    copied.as_mut_ptr(),
                    copied.len(),
                    stride,
                    ptr::null_mut(),
                )
            };
            assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
            for row in 0..height {
                let start = row * stride;
                assert_eq!(
                    &copied[start..start + row_bytes],
                    &plane[row * row_bytes..(row + 1) * row_bytes],
                    "{label} component {index} row {row}"
                );
                assert!(
                    copied[start + row_bytes..start + stride]
                        .iter()
                        .all(|&byte| byte == 0xa5),
                    "{label} component {index} row {row} padding"
                );
            }
        }
    }

    #[test]
    fn general_requests_match_the_in_memory_facade_without_payload_reads_for_description() {
        let explicit = EmuellaJ2kSourceIndexOptionsV0 {
            struct_size: size_of::<EmuellaJ2kSourceIndexOptionsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            max_header_bytes: 1 << 20,
            max_markers: 4096,
            max_tile_parts: 4096,
        };
        for fixture in general_fixtures().into_iter().chain([
            component_transform_fixture(),
            point_transform_fixture(),
            offset_and_deadzone_fixture(),
            trellis_fixture(),
            decomposition_fixture(),
            kernel_fixture(),
            precinct_fixture(),
            masking_fixture(),
        ]) {
            for options in [None, Some(&explicit)] {
                let mut source = general_source(&fixture.bytes);
                // SAFETY: The boxed source stays live and unchanged until the decoder is
                // destroyed.
                let (status, decoder) = unsafe { general_create(&mut source, options) };
                assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{}", fixture.name);
                for (index, case) in GENERAL_CASES.iter().enumerate() {
                    let label = format!("{} case {index}", fixture.name);
                    let request = general_request_for(case);
                    let expected = emuella_j2k::decode_partial(&fixture.bytes, &case.options());
                    // Under a Part 2 transform or DC offset the facade refuses
                    // codestream components, and so does each call.
                    let refuses = !fixture.name.starts_with("general-")
                        && !["trellis", "decomposition", "kernel", "precinct", "masking"]
                            .contains(&fixture.name);
                    if refuses && case.codestream_domain {
                        assert!(matches!(expected, Err(J2kError::Unsupported { .. })));
                        // SAFETY: The decoder and source stay live for these calls.
                        let (status, inspection) =
                            unsafe { general_describe_status(decoder, &request) };
                        assert_eq!(status, EMUELLA_J2K_STATUS_UNSUPPORTED, "{label}");
                        assert!(inspection.is_null());
                        // SAFETY: The decoder and source stay live for these calls.
                        let (status, image) = unsafe { general_decode_status(decoder, &request) };
                        assert_eq!(status, EMUELLA_J2K_STATUS_UNSUPPORTED, "{label}");
                        assert!(image.is_null());
                        continue;
                    }
                    let expected = expected.unwrap_or_else(|error| panic!("{label}: {error}"));
                    source.reads.lock().unwrap().clear();
                    // SAFETY: The decoder and source stay live for these calls.
                    let (status, inspection) =
                        unsafe { general_describe_status(decoder, &request) };
                    assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
                    assert!(source.reads.lock().unwrap().is_empty(), "{label}");
                    // SAFETY: The decoder and source stay live for these calls.
                    let (status, image) = unsafe { general_decode_status(decoder, &request) };
                    assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
                    // SAFETY: Both handles are live until destroyed below.
                    unsafe { assert_general_output(&label, image, inspection, &expected) };
                    let mut work = EmuellaJ2kDecodeWorkV0::default();
                    assert_eq!(
                        // SAFETY: The image is live and the output is disjoint local storage.
                        unsafe { emuella_j2k_image_decode_work(image, &mut work, ptr::null_mut()) },
                        EMUELLA_J2K_STATUS_UNSUPPORTED
                    );
                    // SAFETY: These matching handles are released once, after their last use.
                    unsafe {
                        emuella_j2k_image_destroy(image);
                        emuella_j2k_inspection_destroy(inspection);
                    }
                }
                // SAFETY: This matching handle is released once, after its last synchronous use.
                unsafe { emuella_j2k_general_decoder_destroy(decoder) };
            }
        }
    }

    #[test]
    fn general_descriptors_report_wide_signed_subsampled_and_codestream_components() {
        let fixture = general_fixtures().into_iter().next().unwrap();
        let mut source = general_source(&fixture.bytes);
        // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
        let (status, decoder) = unsafe { general_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        let whole = general_request_for(&GENERAL_CASES[0]);
        // SAFETY: The decoder and source stay live for this call.
        let (status, inspection) = unsafe { general_describe_status(decoder, &whole) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        let mut component = EmuellaJ2kComponentInfoV0::default();
        assert_eq!(
            // SAFETY: The inspection is live and the output is disjoint local storage.
            unsafe {
                emuella_j2k_inspection_component_info(
                    inspection,
                    3,
                    &mut component,
                    ptr::null_mut(),
                )
            },
            EMUELLA_J2K_STATUS_OK
        );
        assert_eq!(
            (
                component.source_component,
                component.bits_per_sample,
                component.is_signed,
                component.horizontal_separation,
                component.vertical_separation,
                component.width,
                component.height,
            ),
            (3, 20, 1, 1, 3, 37, 10)
        );
        assert_ne!(component.byte_order, EMUELLA_J2K_ENDIAN_NONE);
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_inspection_destroy(inspection) };
        let codestream = general_request_for(&GENERAL_CASES[4]);
        // SAFETY: The decoder and source stay live for this call.
        let (status, image) = unsafe { general_decode_status(decoder, &codestream) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        assert_eq!(
            // SAFETY: The image is live and the output is disjoint local storage.
            unsafe { emuella_j2k_image_component_info(image, &mut component, ptr::null_mut()) },
            EMUELLA_J2K_STATUS_OK
        );
        assert_eq!(
            (component.source_component, component.bits_per_sample),
            (0, 12)
        );
        // SAFETY: These matching handles are released once, after their last use.
        unsafe {
            emuella_j2k_image_destroy(image);
            emuella_j2k_general_decoder_destroy(decoder);
        }
    }

    #[test]
    fn inline_slots_limit_selection_length_only() {
        use emuella_j2k::{
            GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode_general,
        };

        let count = EMUELLA_J2K_GENERAL_COMPONENT_SLOTS + 1;
        let planes: Vec<_> = (0..count).map(|index| [index as u8; 4]).collect();
        let components: Vec<_> = planes
            .iter()
            .map(|plane| GeneralEncodeComponent::new(8, false, plane, 2))
            .collect();
        let bytes = encode_general(
            &GeneralEncodeImage::new(2, 2, &components),
            &GeneralEncodeOptions::default(),
        )
        .unwrap();
        let mut source = general_source(&bytes);
        // SAFETY: The boxed source stays live and unchanged through decoder destruction.
        let (status, decoder) = unsafe { general_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        let all = general_request_for(&GENERAL_CASES[0]);
        let mut selected = all;
        selected.component_count = EMUELLA_J2K_GENERAL_COMPONENT_SLOTS;
        for (slot, index) in selected.components.iter_mut().zip((1..count).rev()) {
            *slot = index;
        }
        for (request, expected) in [
            (all, (0..count).collect::<Vec<_>>()),
            (selected, (1..count).rev().collect()),
        ] {
            // SAFETY: The decoder stays live. The returned image is read into
            // disjoint local outputs and destroyed after the last observation.
            unsafe {
                let (status, image) = general_decode_status(decoder, &request);
                assert_eq!(status, EMUELLA_J2K_STATUS_OK);
                let mut info = EmuellaJ2kImageInfoV0::default();
                assert_eq!(emuella_j2k_image_info(image, &mut info, ptr::null_mut()), 0);
                assert_eq!(usize::from(info.component_count), expected.len());
                for (index, source) in expected.into_iter().enumerate() {
                    let mut component = EmuellaJ2kComponentInfoV0::default();
                    assert_eq!(
                        emuella_j2k_image_component_info_at(
                            image,
                            index as u16,
                            &mut component,
                            ptr::null_mut()
                        ),
                        0
                    );
                    assert_eq!(component.source_component, source);
                }
                emuella_j2k_image_destroy(image);
            }
        }
        // SAFETY: The decoder has no active calls.
        unsafe { emuella_j2k_general_decoder_destroy(decoder) };
    }

    #[test]
    fn the_largest_thread_budget_uses_the_facade_cap() {
        let mut request = general_request_for(&GENERAL_CASES[0]);
        request.max_threads = u32::MAX;
        let options = general_options(&request).unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(options.limits.max_threads, u32::MAX as usize);
        assert_eq!(
            options.limits.decode_threads(),
            DecodeLimits::BUILT_IN_MAX_THREADS
        );
    }

    #[test]
    fn general_requests_validate_before_reads_or_publication() {
        type Mutation = fn(&mut EmuellaJ2kGeneralDecodeRequestV0);
        let mutations: [(&str, Mutation); 15] = [
            ("reserved", |request| request.reserved = 1),
            ("reserved byte", |request| request.reserved_byte = 1),
            ("reserved word", |request| request.reserved_word = 1),
            ("unknown window", |request| request.window = 3),
            ("image window with region", |request| request.width = 1),
            ("image window with tile", |request| request.tile_y = 1),
            ("region window with tile", |request| {
                request.window = EMUELLA_J2K_WINDOW_REGION;
                (request.width, request.height, request.tile_x) = (1, 1, 1);
            }),
            ("tile window with region", |request| {
                request.window = EMUELLA_J2K_WINDOW_TILE;
                request.y = 1;
            }),
            ("component count", |request| {
                request.component_count = EMUELLA_J2K_GENERAL_COMPONENT_SLOTS + 1;
            }),
            ("unused slot", |request| {
                request.component_count = 1;
                request.components[1] = 1;
            }),
            ("unused slot with all components", |request| {
                request.components[15] = 2;
            }),
            ("component domain", |request| request.component_domain = 2),
            ("undersized", |request| {
                request.struct_size = size_of::<AbiHeader>()
            }),
            ("zero size", |request| request.struct_size = 0),
            ("abi version", |request| request.abi_version += 1),
        ];
        let fixture = general_fixtures().into_iter().nth(1).unwrap();
        let mut source = general_source(&fixture.bytes);
        // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
        let (status, decoder) = unsafe { general_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        source.reads.lock().unwrap().clear();
        for (label, mutate) in mutations {
            let mut request = general_request_for(&GENERAL_CASES[0]);
            mutate(&mut request);
            // SAFETY: The decoder and source stay live for these calls.
            let (status, inspection) = unsafe { general_describe_status(decoder, &request) };
            assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT, "{label}");
            assert!(inspection.is_null(), "{label}");
            // SAFETY: The decoder and source stay live for these calls.
            let (status, image) = unsafe { general_decode_status(decoder, &request) };
            assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT, "{label}");
            assert!(image.is_null(), "{label}");
        }
        let request = general_request_for(&GENERAL_CASES[0]);
        let mut image = ptr::NonNull::dangling().as_ptr();
        let mut aligned = [0xabab_u64; 13];
        let misaligned = aligned.as_mut_ptr().cast::<u8>().wrapping_add(1).cast();
        // SAFETY: The misaligned pointer is rejected before access. All
        // storage is disjoint and the decoder remains live.
        let status = unsafe {
            emuella_j2k_general_decode_with_work(
                decoder,
                &request,
                ptr::null(),
                &mut image,
                misaligned,
                ptr::null_mut(),
            )
        };
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(image.is_null());
        assert_eq!(aligned, [0xabab_u64; 13]);
        // SAFETY: Null handles and requests are rejected before access; outputs are local.
        unsafe {
            assert_eq!(
                emuella_j2k_general_decode(ptr::null(), &request, &mut image, ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(image.is_null());
            assert_eq!(
                emuella_j2k_general_decode(decoder, ptr::null(), &mut image, ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_general_decode(decoder, &request, ptr::null_mut(), ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_general_decoder_describe(
                    decoder,
                    &request,
                    ptr::null_mut(),
                    ptr::null_mut(),
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
        }
        assert!(source.reads.lock().unwrap().is_empty());
        // Requests the facade refuses fail without publishing an image.
        for case in [
            GeneralCase {
                region: Some((0, 0, 24, 1)),
                ..WHOLE_IMAGE
            },
            GeneralCase {
                components: &[3],
                ..WHOLE_IMAGE
            },
        ] {
            let request = general_request_for(&case);
            // SAFETY: The decoder and source stay live for this call.
            let (status, image) = unsafe { general_decode_status(decoder, &request) };
            assert_ne!(status, EMUELLA_J2K_STATUS_OK);
            assert!(image.is_null());
        }
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_general_decoder_destroy(decoder) };
    }

    #[test]
    fn general_creation_validates_arguments_and_fails_closed_on_damage() {
        let fixture = general_fixtures().into_iter().next().unwrap();
        let mut source = general_source(&fixture.bytes);
        let zero = EmuellaJ2kSourceIndexOptionsV0 {
            struct_size: size_of::<EmuellaJ2kSourceIndexOptionsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            ..EmuellaJ2kSourceIndexOptionsV0::default()
        };
        // SAFETY: The boxed source stays live; failed creation retains nothing.
        let (status, decoder) = unsafe { general_create(&mut source, Some(&zero)) };
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(decoder.is_null());
        let tight = EmuellaJ2kSourceIndexOptionsV0 {
            max_header_bytes: 1 << 20,
            max_markers: 4096,
            max_tile_parts: 1,
            ..zero
        };
        // SAFETY: The boxed source stays live; failed creation retains nothing.
        let (status, decoder) = unsafe { general_create(&mut source, Some(&tight)) };
        assert_ne!(status, EMUELLA_J2K_STATUS_OK);
        assert!(decoder.is_null());
        let descriptor = source_descriptor(&mut source);
        // SAFETY: Null outputs and sources are rejected before access.
        unsafe {
            assert_eq!(
                emuella_j2k_general_decoder_create(
                    &descriptor,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            let mut decoder = ptr::NonNull::dangling().as_ptr();
            assert_eq!(
                emuella_j2k_general_decoder_create(
                    ptr::null(),
                    ptr::null(),
                    &mut decoder,
                    ptr::null_mut(),
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(decoder.is_null());
            emuella_j2k_general_decoder_destroy(ptr::null_mut());
        }

        source.fail_reads = true;
        // SAFETY: The boxed source stays live; failed creation retains nothing.
        let (status, decoder) = unsafe { general_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_SOURCE_IO);
        assert!(decoder.is_null());

        let mut truncated = general_source(&fixture.bytes[..fixture.bytes.len() / 2]);
        // SAFETY: The boxed source stays live; failed creation retains nothing.
        let (status, decoder) = unsafe { general_create(&mut truncated, None) };
        // A tile-part that runs past the declared length is a short source read.
        assert!(matches!(
            status,
            EMUELLA_J2K_STATUS_INVALID_INPUT | EMUELLA_J2K_STATUS_SOURCE_IO
        ));
        assert!(decoder.is_null());

        let mut damaged = general_source(&fixture.bytes);
        damaged.bytes[1] = 0x00;
        // SAFETY: The boxed source stays live; failed creation retains nothing.
        let (status, decoder) = unsafe { general_create(&mut damaged, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_INPUT);
        assert!(decoder.is_null());
    }

    #[test]
    fn general_decode_failures_publish_nothing_and_leave_the_decoder_usable() {
        let fixture = general_fixtures().into_iter().nth(1).unwrap();
        let expected =
            emuella_j2k::decode_partial(&fixture.bytes, &GENERAL_CASES[0].options()).unwrap();
        let mut source = general_source(&fixture.bytes);
        // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
        let (status, decoder) = unsafe { general_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        let request = general_request_for(&GENERAL_CASES[0]);

        source.fail_reads = true;
        let mut image = ptr::NonNull::dangling().as_ptr();
        let mut error = ptr::null_mut();
        assert_eq!(
            // SAFETY: The decoder and source stay live; the outputs are disjoint local storage.
            unsafe { emuella_j2k_general_decode(decoder, &request, &mut image, &mut error) },
            EMUELLA_J2K_STATUS_SOURCE_IO
        );
        assert!(image.is_null());
        assert_eq!(
            // SAFETY: The error handle is live.
            unsafe { emuella_j2k_error_status(error) },
            EMUELLA_J2K_STATUS_SOURCE_IO
        );
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_error_destroy(error) };
        source.fail_reads = false;

        let mut limited = request;
        limited.max_output_samples = 1;
        // SAFETY: The decoder and source stay live for this call.
        let (status, image) = unsafe { general_decode_status(decoder, &limited) };
        assert_eq!(status, EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
        assert!(image.is_null());

        FORCE_DECODE_PANIC.with(|force| force.set(true));
        let mut error = ptr::null_mut();
        let mut image = ptr::NonNull::dangling().as_ptr();
        assert_eq!(
            // SAFETY: The decoder and source stay live; the outputs are disjoint local storage.
            unsafe { emuella_j2k_general_decode(decoder, &request, &mut image, &mut error) },
            EMUELLA_J2K_STATUS_PANIC
        );
        assert!(image.is_null());
        assert!(!error.is_null());
        // SAFETY: This matching handle is released once, after its last synchronous use.
        unsafe { emuella_j2k_error_destroy(error) };

        // SAFETY: The decoder and source stay live for these calls.
        let (status, image) = unsafe { general_decode_status(decoder, &request) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        // SAFETY: The decoder and source stay live for these calls.
        let (status, inspection) = unsafe { general_describe_status(decoder, &request) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        // SAFETY: Both handles are live until destroyed below.
        unsafe { assert_general_output("after failures", image, inspection, &expected) };
        // SAFETY: These matching handles are released once, after their last use.
        unsafe {
            emuella_j2k_image_destroy(image);
            emuella_j2k_inspection_destroy(inspection);
            emuella_j2k_general_decoder_destroy(decoder);
        }
    }

    #[test]
    fn one_general_decoder_serves_concurrent_requests() {
        for fixture in general_fixtures() {
            let expected = GENERAL_CASES
                .iter()
                .map(|case| emuella_j2k::decode_partial(&fixture.bytes, &case.options()).unwrap())
                .collect::<Vec<_>>();
            let mut source = general_source(&fixture.bytes);
            // SAFETY: The boxed source stays live and unchanged until the decoder is destroyed.
            let (status, decoder) = unsafe { general_create(&mut source, None) };
            assert_eq!(status, EMUELLA_J2K_STATUS_OK);
            let address = decoder.expose_provenance();
            std::thread::scope(|scope| {
                for thread in 0..4 {
                    let expected = &expected;
                    let name = fixture.name;
                    scope.spawn(move || {
                        let decoder =
                            ptr::with_exposed_provenance::<EmuellaJ2kGeneralDecoder>(address);
                        for offset in 0..GENERAL_CASES.len() {
                            let index = (thread + offset) % GENERAL_CASES.len();
                            let request = general_request_for(&GENERAL_CASES[index]);
                            let label = format!("{name} thread {thread} case {index}");
                            // SAFETY: The decoder and source outlive the scope.
                            let (status, image) =
                                unsafe { general_decode_status(decoder, &request) };
                            assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
                            // SAFETY: The decoder and source outlive the scope.
                            let (status, inspection) =
                                unsafe { general_describe_status(decoder, &request) };
                            assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
                            // SAFETY: Both handles are live until destroyed below.
                            unsafe {
                                assert_general_output(&label, image, inspection, &expected[index]);
                                emuella_j2k_image_destroy(image);
                                emuella_j2k_inspection_destroy(inspection);
                            }
                        }
                    });
                }
            });
            // SAFETY: Every scoped call has finished; the handle is released once.
            unsafe { emuella_j2k_general_decoder_destroy(decoder) };
        }
    }

    include!("../tests/native/container_fixtures.rs");
    include!("../tests/native/file_fixtures.rs");
    include!("../tests/native/jpx_fixtures.rs");
    include!("../tests/native/jpx_answers.rs");
    include!("../tests/native/mj2_fixtures.rs");
    include!("../tests/native/mj2_answers.rs");

    assert_impl_all!(ContainerDecoderState: Send, Sync);

    // SAFETY: the source must stay live for this call only; the returned
    // decoder retains no source.
    pub(crate) unsafe fn container_create(
        source: &mut TestSource,
        options: Option<&EmuellaJ2kContainerOptionsV0>,
    ) -> (
        EmuellaJ2kStatus,
        *mut EmuellaJ2kContainerDecoder,
        *mut EmuellaJ2kError,
    ) {
        let descriptor = source_descriptor(source);
        let mut decoder = ptr::NonNull::dangling().as_ptr();
        let mut error = ptr::null_mut();
        let options = options.map_or(ptr::null(), ptr::from_ref);
        // SAFETY: The source is live for the call; the descriptor, options and outputs are
        // disjoint local storage.
        let status = unsafe {
            emuella_j2k_container_decoder_create(&descriptor, options, &mut decoder, &mut error)
        };
        (status, decoder, error)
    }

    // SAFETY: `error` must be null or a live error handle, released here.
    pub(crate) unsafe fn take_refusal(error: *mut EmuellaJ2kError) -> [u8; 2] {
        let mut feature = 0xee;
        // SAFETY: The caller supplies a live error handle; the output is local storage.
        unsafe {
            let status = emuella_j2k_error_status(error);
            assert_eq!(
                emuella_j2k_error_unsupported_feature(error, &mut feature),
                EMUELLA_J2K_STATUS_OK
            );
            emuella_j2k_error_destroy(error);
            [u8::try_from(status).unwrap(), feature]
        }
    }

    pub(crate) fn container_request_for(
        case: &ContainerCase,
    ) -> EmuellaJ2kContainerDecodeRequestV0 {
        let mut request = EmuellaJ2kContainerDecodeRequestV0 {
            struct_size: size_of::<EmuellaJ2kContainerDecodeRequestV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            ..EmuellaJ2kContainerDecodeRequestV0::default()
        };
        if !case.rendered {
            request.mode = EMUELLA_J2K_DECODE_MODE_COMPONENTS;
        }
        if let Some((x, y, width, height)) = case.region {
            request.window = EMUELLA_J2K_WINDOW_REGION;
            (request.x, request.y, request.width, request.height) = (x, y, width, height);
        }
        request.discard_levels = case.discard_levels;
        request.component_count = u16::try_from(case.components.len()).unwrap();
        request.components[..case.components.len()].copy_from_slice(case.components);
        request.max_quality_layers = case.max_quality_layers;
        if case.codestream_domain {
            request.component_domain = EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM;
        }
        request.max_threads = case.max_threads;
        request
    }

    // SAFETY: `decoder` must be null or a live container decoder.
    unsafe fn container_decode_result(
        decoder: *const EmuellaJ2kContainerDecoder,
        request: &EmuellaJ2kContainerDecodeRequestV0,
    ) -> Result<*mut EmuellaJ2kImage, [u8; 2]> {
        let mut image = ptr::NonNull::dangling().as_ptr();
        let mut error = ptr::null_mut();
        // SAFETY: The caller keeps the decoder live; the request and outputs are disjoint
        // local storage.
        let status =
            unsafe { emuella_j2k_container_decode(decoder, request, &mut image, &mut error) };
        if status == EMUELLA_J2K_STATUS_OK {
            assert!(error.is_null() && !image.is_null());
            Ok(image)
        } else {
            assert!(image.is_null());
            // SAFETY: A failed call publishes one live error handle.
            Err(unsafe { take_refusal(error) })
        }
    }

    // SAFETY: `decoder` must be null or a live container decoder.
    unsafe fn container_describe_result(
        decoder: *const EmuellaJ2kContainerDecoder,
        request: &EmuellaJ2kContainerDecodeRequestV0,
    ) -> Result<*mut EmuellaJ2kInspection, [u8; 2]> {
        let mut inspection = ptr::NonNull::dangling().as_ptr();
        let mut error = ptr::null_mut();
        // SAFETY: The caller keeps the decoder live; the request and outputs are disjoint
        // local storage.
        let status = unsafe {
            emuella_j2k_container_decoder_describe(decoder, request, &mut inspection, &mut error)
        };
        if status == EMUELLA_J2K_STATUS_OK {
            assert!(error.is_null() && !inspection.is_null());
            Ok(inspection)
        } else {
            assert!(inspection.is_null());
            // SAFETY: A failed call publishes one live error handle.
            Err(unsafe { take_refusal(error) })
        }
    }

    // SAFETY: `image` must be a live image handle.
    unsafe fn assert_image_output(label: &str, image: *const EmuellaJ2kImage, expected: &Image) {
        let ImageData::Planes(planes) = &expected.data else {
            panic!("{label}: facade output is not planar");
        };
        let mut decoded = EmuellaJ2kImageInfoV0::default();
        let mut model = 0xee;
        // SAFETY: The caller keeps the image live; the outputs are disjoint local storage.
        unsafe {
            assert_eq!(
                emuella_j2k_image_info(image, &mut decoded, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(
                emuella_j2k_image_color_model(image, &mut model, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
        }
        assert_eq!(
            model,
            expected_color_model(expected.info.color_model),
            "{label}"
        );
        assert_eq!(
            (decoded.width, decoded.height, decoded.component_count),
            (
                expected.info.width,
                expected.info.height,
                expected.info.components
            ),
            "{label}"
        );
        assert_eq!(
            (decoded.bits_per_sample, decoded.is_signed),
            (
                expected.info.sample_format.bits_per_sample,
                u8::from(expected.info.sample_format.signed)
            ),
            "{label}"
        );
        assert_eq!(planes.len(), expected.component_info.len(), "{label}");
        for (index, (plane, component)) in planes.iter().zip(&expected.component_info).enumerate() {
            let output_index = u16::try_from(index).unwrap();
            let mut decoded = EmuellaJ2kComponentInfoV0::default();
            // SAFETY: The caller keeps the image live; the output is disjoint local storage.
            let status = unsafe {
                emuella_j2k_image_component_info_at(
                    image,
                    output_index,
                    &mut decoded,
                    ptr::null_mut(),
                )
            };
            assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
            let mut source_set = component.clone();
            source_set.source_component = Some(0);
            let mut expected_component = facade_component_fields(&source_set);
            expected_component.0 = component.source_component.unwrap_or(0xffff);
            assert_eq!(component_fields(&decoded), expected_component, "{label}");
            let sample_bytes = usize::from(component.sample_format.bits_per_sample).div_ceil(8);
            let row_bytes = component.width as usize * sample_bytes;
            let stride = row_bytes + 3;
            let height = component.height as usize;
            assert_eq!(plane.len(), row_bytes * height, "{label}");
            let mut copied = vec![0xa5_u8; stride * height];
            // SAFETY: The caller keeps the image live; the destination is disjoint local
            // storage with the stated capacity.
            let status = unsafe {
                emuella_j2k_image_copy_component(
                    image,
                    output_index,
                    copied.as_mut_ptr(),
                    copied.len(),
                    stride,
                    ptr::null_mut(),
                )
            };
            assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{label}");
            for row in 0..height {
                let start = row * stride;
                assert_eq!(
                    &copied[start..start + row_bytes],
                    &plane[row * row_bytes..(row + 1) * row_bytes],
                    "{label} component {index} row {row}"
                );
                assert!(
                    copied[start + row_bytes..start + stride]
                        .iter()
                        .all(|&byte| byte == 0xa5),
                    "{label} component {index} row {row} padding"
                );
            }
        }
    }

    // SAFETY: `decoder` must be a live container decoder over `fixture`.
    unsafe fn assert_container_case(
        label: &str,
        decoder: *const EmuellaJ2kContainerDecoder,
        fixture: &ContainerFixture,
        case: &ContainerCase,
        positioned: bool,
    ) {
        let request = container_request_for(case);
        let expected = case.facade(&fixture.bytes);
        // SAFETY: The caller keeps the decoder live.
        let decoded = unsafe { container_decode_result(decoder, &request) };
        match (&expected, decoded) {
            (Ok(expected), Ok(image)) => {
                // SAFETY: The image is live until destroyed here.
                unsafe {
                    assert_image_output(label, image, expected);
                    emuella_j2k_image_destroy(image);
                }
            }
            (Err(error), Err(refusal)) => {
                assert_eq!(refusal, expected_refusal(error), "{label}: {error}");
            }
            (expected, decoded) => panic!(
                "{label}: facade {:?}, C ABI {:?}",
                expected.as_ref().err(),
                decoded.err()
            ),
        }
        // SAFETY: The caller keeps the decoder live.
        let described = unsafe { container_describe_result(decoder, &request) };
        if case.rendered {
            // The original whole-image memory query asks for native descriptors
            // and refuses rendered layout before resolving colour. The positioned
            // and partial queries check presentation first.
            let layout = [
                EMUELLA_J2K_STATUS_UNSUPPORTED as u8,
                EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT,
            ];
            let refusal = match &expected {
                Err(error) if positioned || case.region.is_some() || case.discard_levels != 0 => {
                    expected_refusal(error)
                }
                _ => layout,
            };
            assert_eq!(
                described.err(),
                Some(refusal),
                "{label}, positioned={positioned}"
            );
        } else {
            let inspection = described.unwrap_or_else(|refusal| {
                panic!("{label}: component description refused {refusal:?}")
            });
            let image = expected.as_ref().unwrap();
            // SAFETY: A fresh decode and the description are live until destroyed below.
            unsafe {
                let decoded = container_decode_result(decoder, &request).unwrap();
                assert_general_output(label, decoded, inspection, image);
                emuella_j2k_image_destroy(decoded);
                emuella_j2k_inspection_destroy(inspection);
            }
        }
    }

    #[test]
    fn container_brands_keep_raw_bytes_order_and_duplicates_without_reads() {
        let grey = container_fixtures().swap_remove(0).bytes;
        let mut bytes = jpx_add(&grey, b"ftyp", 8, b"\x80\0. jp2 ");
        let at = jpx_find(&bytes, b"ftyp").start + 8;
        bytes[at..at + 4].copy_from_slice(b"\xff.\0 ");
        let metadata = inspect(&bytes, &InspectOptions::default())
            .unwrap()
            .container
            .unwrap();
        assert_eq!(metadata.brand.as_deref(), Some("... "));
        assert_eq!(metadata.compatible_brands, ["... ", "jp2 ", "jp2 "]);
        assert_eq!(metadata.brand_bytes, *b"\xff.\0 ");
        assert_eq!(
            metadata.compatible_brand_bytes,
            [*b"\x80\0. ", *b"jp2 ", *b"jp2 "]
        );

        for positioned in [false, true] {
            let mut source = general_source(&bytes);
            // SAFETY: The boxed source stays live through decoder destruction.
            let (status, decoder, error) = unsafe {
                if positioned {
                    files::tests::positioned_create(&mut source, None, None)
                } else {
                    container_create(&mut source, None)
                }
            };
            assert_eq!(status, 0);
            assert!(error.is_null());
            source.reads.lock().unwrap().clear();
            let mut info = EmuellaJ2kContainerFileTypeV0::default();
            let mut list = [0xa5; 13];
            // SAFETY: The decoder stays live. Outputs are disjoint local storage.
            unsafe {
                assert_eq!(
                    emuella_j2k_container_decoder_file_type(decoder, &mut info, ptr::null_mut()),
                    0
                );
                assert_eq!(info.brand, metadata.brand_bytes);
                assert_eq!(info.compatible_brand_count, 3);
                let copy = |list: &mut [u8]| {
                    emuella_j2k_container_decoder_copy_compatible_brands(
                        decoder,
                        list.as_mut_ptr(),
                        list.len(),
                        ptr::null_mut(),
                    )
                };
                assert_eq!(copy(&mut list[..11]), EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
                assert_eq!(list, [0xa5; 13]);
                assert_eq!(copy(&mut list), 0);
                assert_eq!(&list[..12], metadata.compatible_brand_bytes.as_flattened());
                assert_eq!(list[12], 0xa5);
                assert_eq!(
                    emuella_j2k_container_decoder_file_type(
                        decoder,
                        ptr::null_mut(),
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_INVALID_ARGUMENT
                );
                assert_eq!(
                    emuella_j2k_container_decoder_copy_compatible_brands(
                        decoder,
                        ptr::null_mut(),
                        12,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_INVALID_ARGUMENT
                );
                emuella_j2k_container_decoder_destroy(decoder);
            }
            assert!(source.reads.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn a_jp2_brand_can_have_an_empty_compatibility_list() {
        let mut bytes = container_fixtures().swap_remove(0).bytes;
        bytes.splice(jpx_find(&bytes, b"ftyp"), jpx_box(b"ftyp", b"jp2 \0\0\0\0"));
        let mut source = general_source(&bytes);
        let mut info = EmuellaJ2kContainerFileTypeV0::default();
        // SAFETY: The source stays live, info is disjoint and the copy names zero bytes.
        unsafe {
            let (status, decoder, _) = container_create(&mut source, None);
            assert_eq!(status, 0);
            assert_eq!(
                emuella_j2k_container_decoder_file_type(decoder, &mut info, ptr::null_mut()),
                0
            );
            assert_eq!(info.brand, *b"jp2 ");
            assert_eq!(info.compatible_brand_count, 0);
            assert_eq!(
                emuella_j2k_container_decoder_copy_compatible_brands(
                    decoder,
                    ptr::null_mut(),
                    0,
                    ptr::null_mut()
                ),
                0
            );
            emuella_j2k_container_decoder_destroy(decoder);
        }
    }

    #[test]
    fn container_requests_match_the_in_memory_facade() {
        let explicit = EmuellaJ2kContainerOptionsV0 {
            struct_size: size_of::<EmuellaJ2kContainerOptionsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            max_file_bytes: 1 << 20,
        };
        // The third is a decoder that reads the file on demand.
        for fixture in container_fixtures() {
            // The fixtures' own expectations, independent of the C ABI.
            match (fixture.rendered, CONTAINER_CASES[0].facade(&fixture.bytes)) {
                (Some(model), Ok(image)) => assert_eq!(image.info.color_model, model),
                (None, Err(error)) => assert!(matches!(
                    error,
                    J2kError::Unsupported {
                        feature: UnsupportedFeature::ColorModel,
                        ..
                    }
                )),
                (rendered, result) => panic!("{}: {rendered:?} {:?}", fixture.name, result.err()),
            }
            for options in [Some(None), Some(Some(&explicit)), None] {
                let mut source = general_source(&fixture.bytes);
                // SAFETY: The boxed source is live until the decoder is destroyed below.
                let (status, decoder, error) = unsafe {
                    match options {
                        Some(options) => container_create(&mut source, options),
                        None => files::tests::positioned_create(&mut source, None, None),
                    }
                };
                assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{}", fixture.name);
                assert!(error.is_null());
                if options.is_some() {
                    assert_eq!(
                        *source.reads.lock().unwrap(),
                        [(0, fixture.bytes.len())],
                        "{}: one whole-file read",
                        fixture.name
                    );
                    // No request reads the source again.
                    source.fail_reads = true;
                }

                let mut info = EmuellaJ2kContainerInfoV0::default();
                // SAFETY: The decoder is live; the output is local storage.
                let status = unsafe {
                    emuella_j2k_container_decoder_info(decoder, &mut info, ptr::null_mut())
                };
                assert_eq!(status, EMUELLA_J2K_STATUS_OK);
                assert_eq!(
                    (info.struct_size, info.abi_version, info.reserved),
                    (
                        size_of::<EmuellaJ2kContainerInfoV0>(),
                        EMUELLA_J2K_ABI_VERSION,
                        0
                    )
                );
                let format = if fixture.extension == "jph" {
                    EMUELLA_J2K_FORMAT_JPH
                } else {
                    EMUELLA_J2K_FORMAT_JP2
                };
                let support = if fixture.rendered.is_some() {
                    (EMUELLA_J2K_SUPPORT_SUPPORTED, EMUELLA_J2K_FEATURE_NONE)
                } else {
                    (
                        EMUELLA_J2K_SUPPORT_UNSUPPORTED,
                        EMUELLA_J2K_FEATURE_COLOR_MODEL,
                    )
                };
                assert_eq!(info.format, format, "{}", fixture.name);
                assert_eq!(
                    (info.support, info.unsupported_feature),
                    support,
                    "{}",
                    fixture.name
                );
                assert_eq!(info.codestream_count, 1);
                assert_eq!((info.reserved_bytes, info.reserved_word), ([0; 3], 0));
                let grid = |grid: &EmuellaJ2kGridResolutionV0| {
                    (
                        [
                            grid.vertical_numerator,
                            grid.vertical_denominator,
                            grid.horizontal_numerator,
                            grid.horizontal_denominator,
                        ],
                        [grid.vertical_exponent, grid.horizontal_exponent],
                        grid.reserved_bytes,
                    )
                };
                if fixture.name == "container-grey" {
                    assert_eq!(
                        (info.has_capture_resolution, info.has_display_resolution),
                        (1, 1)
                    );
                    assert_eq!(grid(&info.capture), ([300, 1, 254, 2], [2, -1], [0; 6]));
                    assert_eq!(grid(&info.display), ([72, 5, 96, 7], [0, 3], [0; 6]));
                } else {
                    assert_eq!(
                        (info.has_capture_resolution, info.has_display_resolution),
                        (0, 0)
                    );
                    assert_eq!(grid(&info.capture), ([0; 4], [0; 2], [0; 6]));
                }

                let mut shape = EmuellaJ2kRenderedShapeV0::default();
                let mut error = ptr::null_mut();
                // SAFETY: The decoder is live; the outputs are local storage.
                let status = unsafe {
                    emuella_j2k_container_decoder_rendered_shape(decoder, &mut shape, &mut error)
                };
                match emuella_j2k::decode_shape(&fixture.bytes, &DecodeOptions::default()) {
                    Ok(expected) => {
                        assert_eq!(status, EMUELLA_J2K_STATUS_OK, "{}", fixture.name);
                        assert_eq!(
                            (
                                shape.struct_size,
                                shape.width,
                                shape.height,
                                shape.codestream_components,
                                shape.colour_channels,
                                shape.output_components,
                                shape.color_model,
                                shape.reserved_byte,
                            ),
                            (
                                size_of::<EmuellaJ2kRenderedShapeV0>(),
                                expected.width,
                                expected.height,
                                expected.codestream_components,
                                expected.colour_channels,
                                expected.output_components,
                                expected_color_model(expected.color_model),
                                0,
                            ),
                            "{}",
                            fixture.name
                        );
                    }
                    Err(expected) => {
                        // SAFETY: The failed call published one live error handle.
                        let refusal = unsafe { take_refusal(error) };
                        assert_eq!(refusal, expected_refusal(&expected), "{}", fixture.name);
                    }
                }

                for (index, case) in CONTAINER_CASES.iter().enumerate() {
                    let label = format!("{} case {index}", fixture.name);
                    // SAFETY: The decoder is live until destroyed below.
                    unsafe {
                        assert_container_case(&label, decoder, &fixture, case, options.is_none())
                    };
                }
                let selection = ContainerCase {
                    components: &[0],
                    ..CONTAINER_CASES[0]
                };
                let refusal = selection.facade(&fixture.bytes).unwrap_err();
                assert_eq!(expected_refusal(&refusal), [3, 9]);
                // SAFETY: The decoder is live until destroyed below.
                unsafe {
                    assert_container_case(
                        "whole rendered selection",
                        decoder,
                        &fixture,
                        &selection,
                        options.is_none(),
                    )
                };
                // Component mode decodes every fixture, including the one
                // whose rendering is refused.
                assert!(CONTAINER_CASES[2].facade(&fixture.bytes).is_ok());
                // SAFETY: Every call has finished; the handle is released once.
                unsafe { emuella_j2k_container_decoder_destroy(decoder) };
            }
        }
    }

    #[test]
    fn malformed_restricted_icc_rendering_reports_the_facade_refusal() {
        let fixture = container_fixtures()
            .into_iter()
            .find(|fixture| fixture.name == "container-icc")
            .unwrap();
        let mut source = general_source(&fixture.bytes);
        // SAFETY: The boxed source is live for the call.
        let (status, decoder, _) = unsafe { container_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        // SAFETY: The decoder is live until destroyed below.
        unsafe {
            let rendered =
                container_decode_result(decoder, &container_request_for(&CONTAINER_CASES[0]));
            assert_eq!(
                rendered.err(),
                Some([
                    u8::try_from(EMUELLA_J2K_STATUS_UNSUPPORTED).unwrap(),
                    EMUELLA_J2K_FEATURE_COLOR_MODEL
                ])
            );
            let components =
                container_decode_result(decoder, &container_request_for(&CONTAINER_CASES[2]))
                    .unwrap();
            let mut model = 0xee;
            assert_eq!(
                emuella_j2k_image_color_model(components, &mut model, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            emuella_j2k_image_destroy(components);
            emuella_j2k_container_decoder_destroy(decoder);
        }
    }

    #[test]
    fn container_creation_validates_arguments_and_fails_closed() {
        let fixture = container_fixtures().swap_remove(1);
        let mut source = general_source(&fixture.bytes);
        let descriptor = source_descriptor(&mut source);
        let mut decoder = ptr::NonNull::dangling().as_ptr();
        // SAFETY: Null arguments are rejected before any dereference.
        unsafe {
            assert_eq!(
                emuella_j2k_container_decoder_create(
                    ptr::null(),
                    ptr::null(),
                    &mut decoder,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(decoder.is_null());
            assert_eq!(
                emuella_j2k_container_decoder_create(
                    &descriptor,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
        }
        let valid = EmuellaJ2kContainerOptionsV0 {
            struct_size: size_of::<EmuellaJ2kContainerOptionsV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            max_file_bytes: 0,
        };
        for (options, expected) in [
            (
                EmuellaJ2kContainerOptionsV0 {
                    struct_size: 8,
                    ..valid
                },
                [1, 0],
            ),
            (
                EmuellaJ2kContainerOptionsV0 {
                    abi_version: 1,
                    ..valid
                },
                [1, 0],
            ),
            (
                EmuellaJ2kContainerOptionsV0 {
                    reserved: 1,
                    ..valid
                },
                [1, 0],
            ),
            (
                EmuellaJ2kContainerOptionsV0 {
                    max_file_bytes: fixture.bytes.len() as u64 - 1,
                    ..valid
                },
                [5, 0],
            ),
        ] {
            // SAFETY: The boxed source is live for the call.
            let (status, decoder, error) = unsafe { container_create(&mut source, Some(&options)) };
            assert_ne!(status, EMUELLA_J2K_STATUS_OK);
            assert!(decoder.is_null());
            // SAFETY: The failed call published one live error handle.
            assert_eq!(unsafe { take_refusal(error) }, expected);
        }
        assert!(
            source.reads.lock().unwrap().is_empty(),
            "no read before validation"
        );

        // An exact ceiling opens the file.
        let exact = EmuellaJ2kContainerOptionsV0 {
            max_file_bytes: fixture.bytes.len() as u64,
            ..valid
        };
        // SAFETY: The boxed source is live for the call.
        let (status, decoder, _) = unsafe { container_create(&mut source, Some(&exact)) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        // SAFETY: The handle is released once.
        unsafe { emuella_j2k_container_decoder_destroy(decoder) };

        // A failing source read is a source error.
        source.fail_reads = true;
        // SAFETY: The boxed source is live for the call.
        let (status, decoder, error) = unsafe { container_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_SOURCE_IO);
        assert!(decoder.is_null());
        // SAFETY: The failed call published one live error handle.
        unsafe { emuella_j2k_error_destroy(error) };

        // A raw codestream belongs to the general decoder.
        let [raw, _] = general_fixtures();
        let mut raw_source = general_source(&raw.bytes);
        // SAFETY: The boxed source is live for the call.
        let (status, decoder, error) = unsafe { container_create(&mut raw_source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_UNSUPPORTED);
        assert!(decoder.is_null());
        // SAFETY: The failed call published one live error handle.
        assert_eq!(
            unsafe { take_refusal(error) },
            [3, EMUELLA_J2K_FEATURE_INPUT_FORMAT]
        );

        // Damaged and truncated files fail closed with the facade's status.
        let mut damaged_signature = fixture.bytes.clone();
        damaged_signature[8] ^= 0xff;
        let truncated = fixture.bytes[..fixture.bytes.len() / 2].to_vec();
        let mut damaged_header = fixture.bytes.clone();
        // The ihdr box length, inside jp2h: claim more bytes than jp2h holds.
        let ihdr = damaged_header
            .windows(4)
            .position(|window| window == b"ihdr")
            .unwrap();
        damaged_header[ihdr - 2] = 0xff;
        for (label, bytes) in [
            ("signature", damaged_signature),
            ("truncated", truncated),
            ("header", damaged_header),
            ("empty", Vec::new()),
        ] {
            let expected = emuella_j2k::inspect(&bytes, &emuella_j2k::InspectOptions::default());
            let mut source = general_source(&bytes);
            // SAFETY: The boxed source is live for the call.
            let (status, decoder, error) = unsafe { container_create(&mut source, None) };
            assert_ne!(status, EMUELLA_J2K_STATUS_OK, "{label}");
            assert!(decoder.is_null(), "{label}");
            // SAFETY: The failed call published one live error handle.
            let refusal = unsafe { take_refusal(error) };
            match expected {
                Err(error) => assert_eq!(refusal, expected_refusal(&error), "{label}"),
                Ok(metadata) => {
                    assert!(
                        !matches!(metadata.format, InputFormat::Jp2 | InputFormat::Jph),
                        "{label}"
                    );
                    assert_eq!(refusal, [3, EMUELLA_J2K_FEATURE_INPUT_FORMAT], "{label}");
                }
            }
        }
    }

    #[test]
    fn container_requests_validate_before_publication_and_contain_panics() {
        let fixture = container_fixtures().swap_remove(3);
        let mut source = general_source(&fixture.bytes);
        // SAFETY: The boxed source is live for the call.
        let (status, decoder, _) = unsafe { container_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        let valid = container_request_for(&CONTAINER_CASES[2]);
        let rendered = container_request_for(&CONTAINER_CASES[0]);
        let invalid = [
            EmuellaJ2kContainerDecodeRequestV0 {
                reserved: 1,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 {
                reserved_word: 1,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 { mode: 2, ..valid },
            EmuellaJ2kContainerDecodeRequestV0 { window: 3, ..valid },
            EmuellaJ2kContainerDecodeRequestV0 { x: 1, ..valid },
            EmuellaJ2kContainerDecodeRequestV0 {
                component_count: EMUELLA_J2K_GENERAL_COMPONENT_SLOTS + 1,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 {
                component_domain: 2,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 {
                struct_size: 8,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 {
                abi_version: 1,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 {
                component_domain: EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM,
                ..rendered
            },
        ];
        for (index, request) in invalid.iter().enumerate() {
            // SAFETY: The decoder is live for these calls.
            unsafe {
                assert_eq!(
                    container_decode_result(decoder, request).err(),
                    Some([1, 0]),
                    "request {index}"
                );
                assert_eq!(
                    container_describe_result(decoder, request).err(),
                    Some([1, 0]),
                    "request {index}"
                );
            }
        }
        for request in [
            EmuellaJ2kContainerDecodeRequestV0 {
                max_output_samples: 1,
                ..valid
            },
            EmuellaJ2kContainerDecodeRequestV0 {
                max_output_samples: 1,
                ..rendered
            },
        ] {
            // SAFETY: The decoder is live for this call.
            let refusal = unsafe { container_decode_result(decoder, &request) }.err();
            assert_eq!(refusal, Some([5, 0]));
        }

        // Null handles and outputs fail without publication.
        let mut image = ptr::NonNull::dangling().as_ptr();
        let mut info = EmuellaJ2kContainerInfoV0::default();
        let mut shape = EmuellaJ2kRenderedShapeV0::default();
        let mut byte = 0;
        // SAFETY: Null arguments are rejected before any dereference.
        unsafe {
            assert_eq!(
                emuella_j2k_container_decode(ptr::null(), &valid, &mut image, ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(image.is_null());
            assert_eq!(
                emuella_j2k_container_decode(decoder, ptr::null(), &mut image, ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_container_decoder_info(ptr::null(), &mut info, ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_container_decoder_info(decoder, ptr::null_mut(), ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_container_decoder_rendered_shape(
                    ptr::null(),
                    &mut shape,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_image_color_model(ptr::null(), &mut byte, ptr::null_mut()),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_error_unsupported_feature(ptr::null(), &mut byte),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert_eq!(
                emuella_j2k_error_allocation_failed(ptr::null(), &mut byte),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            emuella_j2k_container_decoder_destroy(ptr::null_mut());
        }

        FORCE_DECODE_PANIC.with(|force| force.set(true));
        let mut error = ptr::null_mut();
        let mut image = ptr::NonNull::dangling().as_ptr();
        assert_eq!(
            // SAFETY: The decoder is live; the outputs are disjoint local storage.
            unsafe { emuella_j2k_container_decode(decoder, &valid, &mut image, &mut error) },
            EMUELLA_J2K_STATUS_PANIC
        );
        assert!(image.is_null());
        // SAFETY: The failed call published one live error handle.
        assert_eq!(unsafe { take_refusal(error) }, [7, 0]);

        // The decoder still serves both modes after the failures.
        for case in [&CONTAINER_CASES[0], &CONTAINER_CASES[2]] {
            let expected = case.facade(&fixture.bytes).unwrap();
            // SAFETY: The decoder is live; the image is released once.
            unsafe {
                let image = container_decode_result(decoder, &container_request_for(case)).unwrap();
                assert_image_output("after failures", image, &expected);
                emuella_j2k_image_destroy(image);
            }
        }
        // SAFETY: Every call has finished; the handle is released once.
        unsafe { emuella_j2k_container_decoder_destroy(decoder) };
    }

    #[test]
    fn rendered_channels_report_no_source_component() {
        let fixture = container_fixtures().swap_remove(3);
        let mut source = general_source(&fixture.bytes);
        // SAFETY: The boxed source is live for the call.
        let (status, decoder, _) = unsafe { container_create(&mut source, None) };
        assert_eq!(status, EMUELLA_J2K_STATUS_OK);
        // SAFETY: The decoder and image are live until destroyed below.
        unsafe {
            let image =
                container_decode_result(decoder, &container_request_for(&CONTAINER_CASES[0]))
                    .unwrap();
            let mut model = 0;
            assert_eq!(
                emuella_j2k_image_color_model(image, &mut model, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(model, EMUELLA_J2K_COLOR_MODEL_RGBA);
            for index in 0..4 {
                let mut component = EmuellaJ2kComponentInfoV0::default();
                assert_eq!(
                    emuella_j2k_image_component_info_at(
                        image,
                        index,
                        &mut component,
                        ptr::null_mut()
                    ),
                    EMUELLA_J2K_STATUS_OK
                );
                assert_eq!(
                    component.source_component,
                    EMUELLA_J2K_SOURCE_COMPONENT_NONE
                );
            }
            emuella_j2k_image_destroy(image);
            emuella_j2k_container_decoder_destroy(decoder);
        }
    }

    #[test]
    fn one_container_decoder_serves_concurrent_requests() {
        for fixture in container_fixtures() {
            let mut source = general_source(&fixture.bytes);
            // SAFETY: The boxed source is live for the call.
            let (status, decoder, _) = unsafe { container_create(&mut source, None) };
            assert_eq!(status, EMUELLA_J2K_STATUS_OK);
            let address = decoder.expose_provenance();
            let fixture = &fixture;
            std::thread::scope(|scope| {
                for thread in 0..4 {
                    scope.spawn(move || {
                        let decoder =
                            ptr::with_exposed_provenance::<EmuellaJ2kContainerDecoder>(address);
                        for offset in 0..CONTAINER_CASES.len() {
                            let index = (thread + offset) % CONTAINER_CASES.len();
                            let label = format!("{} thread {thread} case {index}", fixture.name);
                            // SAFETY: The decoder outlives the scope.
                            unsafe {
                                assert_container_case(
                                    &label,
                                    decoder,
                                    fixture,
                                    &CONTAINER_CASES[index],
                                    false,
                                );
                            }
                        }
                    });
                }
            });
            // SAFETY: Every scoped call has finished; the handle is released once.
            unsafe { emuella_j2k_container_decoder_destroy(decoder) };
        }
    }

    /// The C ABI decoder's fixtures for parity with the general path: the
    /// structure of Part 4 Profile 0 point P0.09, three 8-bit components,
    /// a reversible component transform region profile and the native
    /// multi-tile greyscale profile, all with synthetic samples.
    fn prepared_family_fixtures() -> Vec<(&'static str, Vec<u8>, u32, u32, u16)> {
        use emuella_j2k_codestream::general_part1_fixture::{
            SyntheticSpec, encode, synthetic_component,
        };
        let synthetic = |spec: &SyntheticSpec, components: u16| {
            let planes = (0..usize::from(components))
                .map(|index| {
                    let (width, height) = spec.component_dimensions(index);
                    synthetic_component(8, false, width, height, index as u32 + 7)
                })
                .collect::<Vec<_>>();
            encode(spec, &planes)
        };
        let mut p0_09 = SyntheticSpec::new(17, 37);
        p0_09.irreversible = true;
        p0_09.decomposition_levels = 5;
        p0_09.code_block_exponents = (6, 6);
        p0_09.guard_bits = 1;
        let three = SyntheticSpec::new(61, 47);
        let samples = (0..131 * 99_u32)
            .map(|index| ((index * 37 + index / 131 * 19 + 11) % 251) as u8)
            .collect::<Vec<_>>();
        let multitile = emuella_j2k_codestream::encode_grayscale_u8_two_decomp_multitile(
            emuella_j2k_codestream::GrayscaleU8Encode {
                width: 131,
                height: 99,
                samples: &samples,
                stride_bytes: 131,
            },
            emuella_j2k_codestream::TileSize {
                width: 64,
                height: 48,
            },
        )
        .unwrap();
        let rgb = (0..96 * 80 * 3_u32)
            .map(|index| ((index * 13 + index / 288 * 7) % 251) as u8)
            .collect::<Vec<_>>();
        let rct = emuella_j2k_codestream::encode_part1_reversible_mct_region_test_fixture(
            emuella_j2k_codestream::RgbU8Encode {
                width: 96,
                height: 80,
                samples: &rgb,
                stride_bytes: 96 * 3,
            },
            false,
        )
        .unwrap();
        vec![
            ("p0-09-shape", synthetic(&p0_09, 1), 17, 37, 1),
            ("three-u8", synthetic(&three, 3), 61, 47, 3),
            ("native-multitile", multitile, 131, 99, 1),
            ("rct-region", rct, 96, 80, 3),
        ]
    }

    /// The work fields that the C ABI copies from the prepared execution.
    fn executed_work(work: &EmuellaJ2kDecodeWorkV0) -> [u64; 10] {
        [
            work.code_blocks_decoded,
            work.tier1_coefficients,
            work.dwt_samples,
            work.synthesis_coefficients_loaded,
            work.synthesis_horizontal_values,
            work.synthesis_vertical_values,
            work.synthesis_lifting_updates,
            work.synthesis_output_samples,
            work.windowed_synthesis_component_tiles,
            work.full_synthesis_component_tiles,
        ]
    }

    /// The same fields of a `Part1DecodeWork`.
    fn part1_work(work: &emuella_j2k::Part1DecodeWork) -> [u64; 10] {
        [
            work.code_blocks_decoded,
            work.tier1_coefficients,
            work.dwt_samples,
            work.synthesis_coefficients_loaded,
            work.synthesis_horizontal_values,
            work.synthesis_vertical_values,
            work.synthesis_lifting_updates,
            work.synthesis_output_samples,
            work.windowed_synthesis_component_tiles,
            work.full_synthesis_component_tiles,
        ]
    }

    /// One C ABI region request: its label, region, components, discarded
    /// levels and layer limit (0 for all).
    struct AbiRequest {
        label: String,
        region: (u32, u32, u32, u32),
        components: Vec<u16>,
        discard_levels: u8,
        layers: u16,
    }

    /// What the plain and indexed C ABI decoders returned against the
    /// general path: the requests each served and declined, and each
    /// difference by input, request and decoder.
    #[derive(Default)]
    struct AbiSurvey {
        served: [usize; 2],
        declined: [Vec<String>; 2],
        findings: Vec<String>,
    }

    const ABI_DECODERS: [&str; 2] = ["plain", "indexed"];

    /// Decodes each request through the plain and the indexed C ABI decoder
    /// and compares the outcome, samples, image description (without the
    /// colour model, which the C ABI does not publish) and component
    /// descriptors with the general path's `SourceDecoder`, and the work
    /// counters with the source-backed prepared execution, R23.
    fn compare_abi_decoders(name: &str, bytes: &[u8], requests: &[AbiRequest]) -> AbiSurvey {
        let mut survey = AbiSurvey::default();
        let general = SourceDecoder::open(emuella_j2k::SliceSource::new(bytes)).unwrap();
        let index = Part1SourceIndex::new(emuella_j2k::SliceSource::new(bytes)).unwrap();
        let mut source = Box::new(TestSource {
            bytes: bytes.to_vec(),
            reads: Mutex::new(Vec::new()),
            fail_reads: false,
        });
        // SAFETY: Source storage and handles remain live until destroyed
        // below; all destinations are disjoint local storage.
        unsafe {
            let descriptor = source_descriptor(&mut source);
            let index_options = EmuellaJ2kSourceIndexOptionsV0 {
                struct_size: size_of::<EmuellaJ2kSourceIndexOptionsV0>(),
                abi_version: EMUELLA_J2K_ABI_VERSION,
                reserved: 0,
                max_header_bytes: 1 << 20,
                max_markers: 65_536,
                max_tile_parts: 65_536,
            };
            let mut indexed = ptr::null_mut();
            assert_eq!(
                emuella_j2k_decoder_create_indexed(
                    &descriptor,
                    &index_options,
                    &mut indexed,
                    ptr::null_mut()
                ),
                EMUELLA_J2K_STATUS_OK
            );
            let plain = decoder(&mut source);
            let mut workspace = ptr::null_mut();
            assert_eq!(
                emuella_j2k_workspace_create(&mut workspace, ptr::null_mut()),
                EMUELLA_J2K_STATUS_OK
            );
            for request in requests {
                let (x, y, width, height) = request.region;
                let mut indices = [0_u16; 4];
                indices[..request.components.len()].copy_from_slice(&request.components);
                let abi_request = EmuellaJ2kDecodeComponentsRequestV0 {
                    struct_size: size_of::<EmuellaJ2kDecodeComponentsRequestV0>(),
                    component_count: request.components.len() as u16,
                    components: indices,
                    x,
                    y,
                    width,
                    height,
                    discard_levels: request.discard_levels,
                    max_quality_layers: request.layers,
                    collect_work: 1,
                    ..Default::default()
                };
                let options = PartialDecodeOptions::default()
                    .with_region(Some(Region {
                        x,
                        y,
                        width,
                        height,
                    }))
                    .with_components(ComponentSelection::Indices(request.components.clone()))
                    .with_resolution(if request.discard_levels == 0 {
                        ResolutionLevel::Full
                    } else {
                        ResolutionLevel::Reduced {
                            discard_levels: request.discard_levels,
                        }
                    })
                    .with_max_quality_layers((request.layers > 0).then_some(request.layers));
                let expected = general.decode(&options);
                for (slot, (kind, handle)) in
                    ABI_DECODERS.into_iter().zip([plain, indexed]).enumerate()
                {
                    let place = format!("{name} {} {kind}", request.label);
                    let mut image = ptr::null_mut();
                    let status = emuella_j2k_decode_components_region(
                        handle,
                        workspace,
                        &abi_request,
                        &mut image,
                        ptr::null_mut(),
                    );
                    match (status == EMUELLA_J2K_STATUS_OK, &expected) {
                        (true, Ok(general_image)) => {
                            survey.served[slot] += 1;
                            let state = handle_ref::<EmuellaJ2kImage, ImageState>(image, "image")
                                .unwrap_or_else(|_| panic!("image handle"));
                            let mut info = state.image.info.clone();
                            if info.color_model != ColorModel::Unknown {
                                survey.findings.push(format!("{place}: colour model"));
                            }
                            info.color_model = general_image.info.color_model;
                            if info != general_image.info {
                                survey.findings.push(format!("{place}: image description"));
                            }
                            if state.image.component_info != general_image.component_info {
                                survey.findings.push(format!("{place}: descriptors"));
                            }
                            if state.image.data != general_image.data {
                                survey.findings.push(format!("{place}: samples differ"));
                            }
                            let prepared = index
                                .prepare(emuella_j2k::Part1ComponentDecodeRequest {
                                    component_indices: &request.components,
                                    region: emuella_j2k::TileRegionRequest {
                                        x,
                                        y,
                                        width,
                                        height,
                                    },
                                    discard_levels: request.discard_levels,
                                    max_layers: (request.layers > 0).then_some(request.layers),
                                })
                                .unwrap();
                            let mut planes = general_image
                                .component_info
                                .iter()
                                .map(|component| {
                                    vec![
                                        0_u8;
                                        component.width as usize
                                            * component.height as usize
                                            * component.sample_format.bytes_per_sample()
                                    ]
                                })
                                .collect::<Vec<_>>();
                            let mut views = planes
                                .iter_mut()
                                .zip(&general_image.component_info)
                                .map(|(plane, component)| {
                                    PlaneMut::new(
                                        plane,
                                        component.width,
                                        component.height,
                                        component.width as usize
                                            * component.sample_format.bytes_per_sample(),
                                        component.sample_format,
                                    )
                                    .unwrap()
                                })
                                .collect::<Vec<_>>();
                            let executed = execute_prepared_part1_decode(
                                &prepared,
                                &mut ImageViewMut::Planar {
                                    info: prepared.info(),
                                    planes: &mut views,
                                },
                                &mut Part1DecodeWorkspace::new(),
                                &Part1ExecutionOptions::default().with_collect_work_counters(true),
                            )
                            .unwrap();
                            let work = state.work.unwrap();
                            if work.preparation_count != 1
                                || executed_work(&work) != part1_work(&executed)
                            {
                                survey
                                    .findings
                                    .push(format!("{place}: work differs from R23"));
                            }
                            // The workspace keeps the decode's coefficient
                            // planes, and its capacities report them.
                            if work.full_coefficient_plane_capacity == 0
                                || work.workspace_retained_heap_bytes == 0
                            {
                                survey
                                    .findings
                                    .push(format!("{place}: no retained coefficient plane"));
                            }
                            emuella_j2k_image_destroy(image);
                        }
                        (false, Err(_)) => assert!(image.is_null()),
                        (true, Err(error)) => {
                            survey
                                .findings
                                .push(format!("{place}: serves; general {error:?}"));
                            emuella_j2k_image_destroy(image);
                        }
                        (false, Ok(_)) => {
                            survey.declined[slot].push(request.label.clone());
                            survey.findings.push(format!("{place}: refuses"));
                        }
                    }
                }
            }
            emuella_j2k_workspace_destroy(workspace);
            emuella_j2k_decoder_destroy(plain);
            emuella_j2k_decoder_destroy(indexed);
        }
        survey
    }

    /// R23 through the C ABI: the plain and indexed decoders return, for
    /// whole, region, component, reduced and layer-limited requests, the
    /// samples, image description and component descriptors that the
    /// general path's `SourceDecoder` returns, and refuse what it refuses.
    /// The C ABI publishes no colour model, so the image description is
    /// compared without it. Its work counters are those of the source-backed
    /// prepared execution, R23, whose differences from the general path's
    /// counters the core parity tests list exactly.
    #[test]
    fn decoder_regions_equal_the_general_path() {
        let mut findings = Vec::new();
        let mut served = 0;
        for (name, bytes, width, height, components) in prepared_family_fixtures() {
            let all = (0..components).collect::<Vec<_>>();
            let whole = (0, 0, width, height);
            let interior = (width / 5, height / 4, width / 2, height / 3);
            let requests = [
                ("whole", whole, all.clone(), 0, 0),
                ("region", interior, all.clone(), 0, 0),
                (
                    "one-sample",
                    (width / 2, height / 2, 1, 1),
                    all.clone(),
                    0,
                    0,
                ),
                ("component-region", interior, vec![components - 1], 0, 0),
                ("reduced", whole, all.clone(), 1, 0),
                ("reduced-region", interior, all.clone(), 1, 0),
                ("layer-limited", whole, all.clone(), 0, 1),
                ("region-outside", (width - 2, 0, 3, 1), all, 0, 0),
            ]
            .map(
                |(label, region, components, discard_levels, layers)| AbiRequest {
                    label: label.into(),
                    region,
                    components,
                    discard_levels,
                    layers,
                },
            );
            let survey = compare_abi_decoders(name, &bytes, &requests);
            served += survey.served.iter().sum::<usize>();
            findings.extend(survey.findings);
        }
        // The C ABI decoders take the general path: every request it serves
        // they serve with the same samples, and every refusal is shared.
        assert_eq!(findings, Vec::<String>::new());
        assert_eq!(served, 56);
    }

    /// Images whose component holds more than 64 Mi samples, one of tiles and
    /// one of a single tile: both decoders serve their windows with the
    /// general path's samples, and refuse a request above 256 Mi samples. The
    /// core tests compare those samples with the retired engine's.
    #[test]
    fn decoder_regions_of_images_above_64_mi_samples_equal_the_general_path() {
        use emuella_j2k_codestream::general_part1_fixture::{
            SyntheticSpec, encode, repeat_precincts, repeat_tiles, synthetic_component,
        };
        let encoded =
            |spec: &SyntheticSpec| encode(spec, &[synthetic_component(8, false, 256, 256, 7)]);
        let mut spec = SyntheticSpec::new(256, 256);
        spec.decomposition_levels = 2;
        spec.tile_size = Some((128, 128));
        let tiles = repeat_tiles(&encoded(&spec), 130, 130);
        let mut spec = SyntheticSpec::new(256, 256);
        spec.decomposition_levels = 1;
        spec.code_block_exponents = (6, 6);
        spec.precincts = Some(vec![(6, 6), (7, 7)]);
        spec.sop = true;
        let one_tile = repeat_precincts(&encoded(&spec), &spec, 1, 65);
        for (name, bytes) in [("tiles", tiles), ("one-tile", one_tile)] {
            let requests = [
                ("window", (9000, 7000, 32, 32), 0),
                ("across", (12_750, 12_700, 200, 300), 0),
                ("reduced", (12_544, 256, 512, 256), 1),
                ("edge", (16_600, 16_630, 40, 10), 0),
                ("above-256-mi", (0, 0, 16_384, 16_385), 0),
                ("whole", (0, 0, 16_640, 16_640), 0),
            ]
            .map(|(label, region, discard_levels)| AbiRequest {
                label: label.into(),
                region,
                components: vec![0],
                discard_levels,
                layers: 0,
            });
            let survey = compare_abi_decoders(name, &bytes, &requests);
            assert_eq!(survey.findings, Vec::<String>::new());
            assert_eq!(survey.served, [4, 4], "{name}");
        }
    }

    /// The C ABI decoder's part of the local, read-only realistic-input
    /// bit-identity probe: each input that the core probe reads, from the
    /// artefact root that `EMUELLA_PREPARED_FAMILY_PROBE_ROOT` names, is
    /// decoded in memory through the plain and indexed decoders and the
    /// general path. Nothing is written; one JSON line per input and
    /// decoder carries the input's path and size, the number of requests
    /// served, the verdict, the requests declined and the differences. The
    /// core probe publishes each input's
    /// SHA-256 digest. The probe fails if any served answer's samples
    /// differ from the general path's.
    #[test]
    #[ignore = "reads the local approved stores named by EMUELLA_PREPARED_FAMILY_PROBE_ROOT"]
    fn realistic_input_decoder_probe() {
        let root = std::path::PathBuf::from(
            std::env::var_os("EMUELLA_PREPARED_FAMILY_PROBE_ROOT")
                .expect("EMUELLA_PREPARED_FAMILY_PROBE_ROOT names the artefact root"),
        );
        let inputs = [
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-MS16-style0.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-MS16-style1.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-PAN16-style0.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-PAN16-style1.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB16-style0.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB16-style1.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB8-style0.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB8-style1.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-regression-v1/streams/105_104001002F92BB00-RGB8-style0.j2k",
            "rareplanes-expanded-v1/real-scene-viewing-classic-regression-v1/streams/105_104001002F92BB00-RGB8-style1.j2k",
            "jpeg-2000/conformance/15444-4-2024-ed4/files/codestreams_profile0/p0_09.j2k",
        ];
        let mut differing = Vec::new();
        for path in inputs {
            let bytes = std::fs::read(root.join(path)).unwrap();
            let info = SourceDecoder::open(emuella_j2k::SliceSource::new(&bytes))
                .unwrap()
                .info(&PartialDecodeOptions::default())
                .unwrap();
            let (width, height) = (info.width, info.height);
            // The C ABI selects at most four components.
            let first = (0..info.components.min(4)).collect::<Vec<_>>();
            let last = vec![info.components - 1];
            let whole = (0, 0, width, height);
            let interior = (
                width / 3,
                height / 4,
                (width / 3).max(1),
                (height / 3).max(1),
            );
            let edge = (
                width - (width / 7).max(1),
                height - (height / 5).max(1),
                (width / 7).max(1),
                (height / 5).max(1),
            );
            let mut requests = vec![
                ("whole".to_string(), whole, first.clone(), 0, 0),
                ("interior".into(), interior, first.clone(), 0, 0),
                ("edge".into(), edge, first.clone(), 0, 0),
                (
                    "one-sample".into(),
                    (width / 2, height / 2, 1, 1),
                    first.clone(),
                    0,
                    0,
                ),
                ("component-interior".into(), interior, last, 0, 0),
                ("reduced".into(), whole, first.clone(), 1, 0),
                ("reduced-interior".into(), interior, first.clone(), 1, 0),
                ("reduced-two-interior".into(), interior, first.clone(), 2, 0),
                (
                    "layer-limited-interior".into(),
                    interior,
                    first.clone(),
                    0,
                    1,
                ),
            ];
            for row in 0..2 {
                for column in 0..3 {
                    let x = width * column / 3;
                    let y = height * row / 2;
                    requests.push((
                        format!("grid-{}", row * 3 + column),
                        (
                            x,
                            y,
                            width * (column + 1) / 3 - x,
                            height * (row + 1) / 2 - y,
                        ),
                        first.clone(),
                        0,
                        0,
                    ));
                }
            }
            let requests = requests
                .into_iter()
                .map(
                    |(label, region, components, discard_levels, layers)| AbiRequest {
                        label,
                        region,
                        components,
                        discard_levels,
                        layers,
                    },
                )
                .collect::<Vec<_>>();
            let survey = compare_abi_decoders("", &bytes, &requests);
            for (slot, kind) in ABI_DECODERS.into_iter().enumerate() {
                let suffix = format!(" {kind}: ");
                let mine = survey
                    .findings
                    .iter()
                    .filter_map(|finding| {
                        finding.find(&suffix).map(|at| {
                            format!(
                                "{}: {}",
                                finding[1..at].trim(),
                                &finding[at + suffix.len()..]
                            )
                        })
                    })
                    .collect::<Vec<_>>();
                let samples_differ = mine
                    .iter()
                    .any(|finding| finding.ends_with("samples differ"));
                let differences = mine
                    .iter()
                    .filter(|finding| !finding.ends_with(": refuses"))
                    .map(|finding| format!("{finding:?}"))
                    .collect::<Vec<_>>();
                let verdict = if survey.served[slot] == 0 {
                    "not-served"
                } else if differences.is_empty() {
                    "bit-identical"
                } else if !samples_differ {
                    "samples-bit-identical"
                } else {
                    "samples-differ"
                };
                println!(
                    "{{\"endpoint\":\"C ABI {kind} decoder\",\"path\":{path:?},\"bytes\":{},\"width\":{width},\"height\":{height},\"components\":{},\"served\":{},\"verdict\":\"{verdict}\",\"declined\":{:?},\"differences\":[{}]}}",
                    bytes.len(),
                    info.components,
                    survey.served[slot],
                    survey.declined[slot],
                    differences.join(","),
                );
                if samples_differ {
                    differing.push(format!("{kind} {path}"));
                }
            }
        }
        assert!(differing.is_empty(), "{differing:#?}");
    }
}
