//! JP2 and JPH files: the two ways that a container decoder holds one, the
//! operations with ICC options and cancellation, and metadata boxes. The
//! contract is `docs/c-abi-safety-contract.md`, under "Files read on demand",
//! "ICC options" and "Metadata".

use super::*;
use emuella_j2k::{
    FileMetadata, FileMetadataBox, FileMetadataLimits, FileMetadataPlace, IccRenderingIntent,
    SourceFileDecoder, SourceFileLimits, decode_partial_with_stop, decode_rendered_description,
    decode_rendered_partial_description, decode_rendered_partial_with_stop, decode_with_stop,
    read_source_file_metadata,
};

/// A metadata box at the top level of a file.
pub const EMUELLA_J2K_METADATA_PLACE_FILE: u8 = 0;
/// A metadata box in the JP2 Header box.
pub const EMUELLA_J2K_METADATA_PLACE_JP2_HEADER: u8 = 1;

/// Render only the ICC profiles that Part 1 admits.
pub const EMUELLA_J2K_ICC_INTENT_NONE: u8 = 0;
/// Render any ICC profile with the perceptual intent.
pub const EMUELLA_J2K_ICC_INTENT_PERCEPTUAL: u8 = 1;
/// Render any ICC profile with the media-relative colorimetric intent.
pub const EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC: u8 = 2;
/// Render any ICC profile with the saturation intent.
pub const EMUELLA_J2K_ICC_INTENT_SATURATION: u8 = 3;
/// Render any ICC profile with the ICC-absolute colorimetric intent.
pub const EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC: u8 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Limits on the boxes of a file that is read through a positioned source. A
/// null pointer to this structure is as one with every field after `reserved`
/// zero.
pub struct EmuellaJ2kBoxLimitsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Most bytes in the contents of the boxes that are kept, together, or zero
    /// for 256 MiB. The contents of a codestream box are never kept.
    pub max_bytes: u64,
    /// Most boxes at the top level of the file and directly in its JP2 Header
    /// box, with the compatible brands in its File Type box, all together, or
    /// zero for 65536. Each takes up to 400 bytes of memory besides its
    /// contents.
    pub max_boxes: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// How a rendered request treats an ICC profile that Part 1 does not admit. A
/// null pointer to this structure is as one with every field after `reserved`
/// zero, and refuses such a file.
///
/// The options change nothing for a file that renders without them.
pub struct EmuellaJ2kIccOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// An `EMUELLA_J2K_ICC_INTENT_*` value.
    pub any_profile_intent: u8,
    /// One for black point compensation, or zero. It needs an intent, and the
    /// ICC-absolute colorimetric one has none.
    pub black_point_compensation: u8,
    pub reserved_bytes: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// One metadata box that was read.
pub struct EmuellaJ2kFileMetadataInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes that `emuella_j2k_file_metadata_copy_data` gives.
    pub data_bytes: usize,
    /// Identifiers of 16 bytes each that `emuella_j2k_file_metadata_copy_ids`
    /// gives.
    pub id_count: u32,
    /// An `EMUELLA_J2K_METADATA_*` value, which says what the data and the
    /// identifiers are, as in `EmuellaJ2kFileMetadataV0`.
    pub kind: u8,
    /// An `EMUELLA_J2K_METADATA_PLACE_*` value.
    pub place: u8,
    pub reserved_bytes: [u8; 2],
}

/// The metadata boxes of a file, immutable and owned by the library.
pub enum EmuellaJ2kFileMetadata {}

input_structure!(EmuellaJ2kBoxLimitsV0, "box_limits", |value| {
    value.reserved_word == 0
});
input_structure!(EmuellaJ2kIccOptionsV0, "icc_options", |value| {
    value.reserved_bytes == [0; 6]
});

/// A JP2 or JPH file that is open for requests.
pub(crate) enum ContainerDecoderState {
    /// Read once into Rust-owned memory, with the facade's inspection of it.
    Memory {
        bytes: Vec<u8>,
        metadata: Box<Metadata>,
    },
    /// Read through the consumer's callback as requests need it.
    Positioned(Box<SourceFileDecoder<CallbackSource>>),
}

impl ContainerDecoderState {
    pub(crate) fn metadata(&self) -> &Metadata {
        match self {
            Self::Memory { metadata, .. } => metadata,
            Self::Positioned(file) => file.metadata(),
        }
    }

    fn rendered_shape(&self, options: &DecodeOptions) -> Result<DecodeShape, J2kError> {
        match self {
            Self::Memory { bytes, .. } => decode_shape(bytes, options),
            Self::Positioned(file) => file.rendered_shape(options),
        }
    }

    /// Describe a component request, or refuse a rendered one.
    pub(crate) fn describe(
        &self,
        request: &ContainerRequest,
    ) -> Result<InspectionState, AbiFailure> {
        match (self, request) {
            (Self::Memory { bytes, .. }, ContainerRequest::Components(options)) => {
                Ok(InspectionState {
                    image: decode_partial_info(bytes, options)?,
                    components: decode_partial_component_info(bytes, options)?,
                })
            }
            (Self::Positioned(file), ContainerRequest::Components(options)) => {
                Ok(InspectionState {
                    image: file.partial_info(options)?,
                    components: file.partial_component_info(options)?,
                })
            }
            (Self::Memory { bytes, .. }, ContainerRequest::Rendered(options)) => {
                decode_component_info(bytes, options)?;
                Err(rendered_description_refusal())
            }
            (Self::Positioned(file), ContainerRequest::Rendered(options)) => {
                file.rendered_shape(options)?;
                Err(rendered_description_refusal())
            }
            (Self::Memory { bytes, .. }, ContainerRequest::RenderedPartial(options)) => {
                decode_rendered_partial_info(bytes, options)?;
                Err(rendered_description_refusal())
            }
            (Self::Positioned(file), ContainerRequest::RenderedPartial(options)) => {
                file.rendered_partial_info(options)?;
                Err(rendered_description_refusal())
            }
        }
    }

    fn describe_rendered(&self, request: &ContainerRequest) -> Result<InspectionState, AbiFailure> {
        let description = match (self, request) {
            (Self::Memory { bytes, .. }, ContainerRequest::Rendered(options)) => {
                decode_rendered_description(bytes, options)?
            }
            (Self::Memory { bytes, .. }, ContainerRequest::RenderedPartial(options)) => {
                decode_rendered_partial_description(bytes, options)?
            }
            (Self::Positioned(file), ContainerRequest::Rendered(options)) => {
                file.rendered_description(options)?
            }
            (Self::Positioned(file), ContainerRequest::RenderedPartial(options)) => {
                file.rendered_partial_description(options)?
            }
            (_, ContainerRequest::Components(_)) => {
                return Err(AbiFailure::invalid(
                    "rendered descriptions require rendered mode",
                ));
            }
        };
        Ok(InspectionState {
            image: description.image,
            components: description.channels,
        })
    }

    fn decode(&self, request: &ContainerRequest, stop: &AtomicBool) -> Result<Image, J2kError> {
        match (self, request) {
            (Self::Memory { bytes, .. }, ContainerRequest::Components(options)) => {
                decode_partial_with_stop(bytes, options, stop)
            }
            (Self::Memory { bytes, .. }, ContainerRequest::Rendered(options)) => {
                decode_with_stop(bytes, options, stop)
            }
            (Self::Memory { bytes, .. }, ContainerRequest::RenderedPartial(options)) => {
                decode_rendered_partial_with_stop(bytes, options, stop)
            }
            (Self::Positioned(file), ContainerRequest::Components(options)) => {
                file.decode_partial_with_stop(options, stop)
            }
            (Self::Positioned(file), ContainerRequest::Rendered(options)) => {
                file.decode_rendered_with_stop(options, stop)
            }
            (Self::Positioned(file), ContainerRequest::RenderedPartial(options)) => {
                file.decode_rendered_partial_with_stop(options, stop)
            }
        }
    }
}

/// # Safety
/// The caller supplies null, or a readable limits structure of the size that
/// its prefix states.
pub(crate) unsafe fn box_limits(
    limits: *const EmuellaJ2kBoxLimitsV0,
) -> Result<FileMetadataLimits, AbiFailure> {
    let mut boxes = FileMetadataLimits::default();
    // SAFETY: The caller supplies the limits structure of a non-null pointer.
    let Some(limits) = unsafe { optional(limits) }? else {
        return Ok(boxes);
    };
    if limits.max_boxes != 0 {
        boxes = boxes.with_max_boxes(usize::try_from(limits.max_boxes).unwrap_or(usize::MAX));
    }
    if limits.max_bytes != 0 {
        boxes = boxes.with_max_bytes(limits.max_bytes);
    }
    Ok(boxes)
}

/// The ICC options of the facade: an intent, and black point compensation.
type IccOptions = (Option<IccRenderingIntent>, bool);

/// # Safety
/// The caller supplies null, or a readable options structure of the size that
/// its prefix states.
pub(crate) unsafe fn icc_options(
    icc: *const EmuellaJ2kIccOptionsV0,
) -> Result<IccOptions, AbiFailure> {
    // SAFETY: The caller supplies the options structure of a non-null pointer.
    let Some(icc) = unsafe { optional(icc) }? else {
        return Ok((None, false));
    };
    let intent = match icc.any_profile_intent {
        EMUELLA_J2K_ICC_INTENT_NONE => None,
        EMUELLA_J2K_ICC_INTENT_PERCEPTUAL => Some(IccRenderingIntent::Perceptual),
        EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC => {
            Some(IccRenderingIntent::MediaRelativeColorimetric)
        }
        EMUELLA_J2K_ICC_INTENT_SATURATION => Some(IccRenderingIntent::Saturation),
        EMUELLA_J2K_ICC_INTENT_ABSOLUTE_COLORIMETRIC => {
            Some(IccRenderingIntent::IccAbsoluteColorimetric)
        }
        _ => return Err(unknown("any_profile_intent")),
    };
    let compensation = flag(icc.black_point_compensation, "black_point_compensation")?;
    require(intent.is_some() || !compensation, || {
        "black_point_compensation needs an any_profile_intent".into()
    })?;
    Ok((intent, compensation))
}

/// Add the ICC options to a request that uses them.
pub(crate) fn with_icc(
    request: ContainerRequest,
    (intent, compensation): IccOptions,
) -> Result<ContainerRequest, AbiFailure> {
    match request {
        ContainerRequest::Rendered(options) => Ok(ContainerRequest::Rendered(
            options
                .with_any_icc_profile(intent)
                .with_icc_black_point_compensation(compensation),
        )),
        ContainerRequest::RenderedPartial(options) => Ok(ContainerRequest::RenderedPartial(
            options
                .with_any_icc_profile(intent)
                .with_icc_black_point_compensation(compensation),
        )),
        request => {
            require(intent.is_none(), || {
                "ICC options apply only to a rendered request".into()
            })?;
            Ok(request)
        }
    }
}

#[unsafe(no_mangle)]
/// Open a container decoder that reads a JP2 or JPH file as requests need it.
///
/// The handle is as one from `emuella_j2k_container_decoder_create`, and every
/// operation that takes one takes it. Creation reads the box headers of the
/// top level, the contents of the signature, File Type and JP2 Header boxes, and
/// the headers of the codestream and its tile-parts. A decode then reads the
/// packets of the tiles that it needs. The file's size has no ceiling.
///
/// `box_limits` bounds the boxes and what is kept of them, and `index_limits`
/// what is kept of the codestream's headers; past either, creation fails, with
/// `RESOURCE_LIMIT` for the boxes. Both may be null for the defaults.
///
/// A file is refused as the decoder in memory refuses it, but for this: a file
/// whose codestream the general path does not admit is refused here, and damage
/// in the packets of an HTJ2K codestream fails the request that reads them. A
/// raw codestream is `UNSUPPORTED` with `EMUELLA_J2K_FEATURE_INPUT_FORMAT`.
///
/// # Safety
/// The obligations of `emuella_j2k_decoder_create` for `source`, `output` and
/// `error_output` apply. The source's context, callback and bytes must stay
/// valid and unchanged until the handle is destroyed, and concurrent use of the
/// handle calls the callback concurrently. Each non-null limits pointer must
/// provide a readable, initialised size/version prefix and, when it advertises
/// the full size, the complete initialised structure, for this call and
/// disjoint from writable outputs.
pub unsafe extern "C" fn emuella_j2k_container_decoder_create_positioned(
    source: *const EmuellaJ2kSourceV0,
    box_limits: *const EmuellaJ2kBoxLimitsV0,
    index_limits: *const EmuellaJ2kSourceIndexOptionsV0,
    output: *mut *mut EmuellaJ2kContainerDecoder,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "container_decoder_output") }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        // SAFETY: The export supplies the box limits of a non-null pointer.
        let boxes = unsafe { self::box_limits(box_limits) }?;
        let mut limits = SourceFileLimits::default().with_boxes(boxes);
        if !index_limits.is_null() {
            // SAFETY: The export supplies the index limits of a non-null pointer.
            limits = limits.with_codestream(unsafe { super::index_limits(index_limits) }?);
        }
        let file = SourceFileDecoder::open_with_limits(source, limits)?;
        let decoder = Box::new(ContainerDecoderState::Positioned(Box::new(file)));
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
/// Resolve the whole-image rendered output shape of a request with ICC options,
/// as `emuella_j2k_container_decoder_rendered_shape` does without.
///
/// `icc` may be null. A file whose rendering the options do not admit returns
/// that refusal.
///
/// # Safety
/// The obligations of `emuella_j2k_container_decoder_rendered_shape` apply. A
/// non-null `icc` must provide a readable, initialised size/version prefix and,
/// when it advertises the full size, the complete initialised structure, for
/// this call and disjoint from writable outputs.
pub unsafe extern "C" fn emuella_j2k_container_decoder_rendered_shape_with(
    decoder: *const EmuellaJ2kContainerDecoder,
    icc: *const EmuellaJ2kIccOptionsV0,
    output: *mut EmuellaJ2kRenderedShapeV0,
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
        // SAFETY: The export supplies the ICC options of a non-null pointer.
        let (intent, compensation) = unsafe { icc_options(icc) }?;
        let options = DecodeOptions::default()
            .with_any_icc_profile(intent)
            .with_icc_black_point_compensation(compensation);
        let shape = rendered_shape(&decoder.rendered_shape(&options)?);
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, shape, "rendered_shape_output") }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Describe a whole or partial rendered request without reading the source
/// or reconstructing samples. Use the request and optional `icc` of
/// `emuella_j2k_container_decode_with`. Component mode is `INVALID_ARGUMENT`.
/// Packet or palette-index damage can still prevent decoding.
///
/// Read the image geometry and colour model with
/// `emuella_j2k_inspection_image_info` and `emuella_j2k_inspection_color_model`.
/// Use `emuella_j2k_inspection_component_info` in output order for each channel's
/// geometry and sample format. Each has `EMUELLA_J2K_SOURCE_COMPONENT_NONE`.
/// Destroy a successful result with `emuella_j2k_inspection_destroy`.
///
/// # Safety
/// The obligations of `emuella_j2k_container_decoder_describe` apply. A
/// non-null `icc` must provide a readable, initialised size/version prefix and,
/// when it advertises the full size, the complete initialised structure, for
/// this call and disjoint from writable outputs.
pub unsafe extern "C" fn emuella_j2k_container_decoder_describe_rendered(
    decoder: *const EmuellaJ2kContainerDecoder,
    request: *const EmuellaJ2kContainerDecodeRequestV0,
    icc: *const EmuellaJ2kIccOptionsV0,
    output: *mut *mut EmuellaJ2kInspection,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller supplies exclusive, disjoint storage for the handle.
        unsafe { checked_write(output, ptr::null_mut(), "inspection_output") }?;
        // SAFETY: The caller keeps the matching handle live throughout this call.
        let decoder = unsafe {
            handle_ref::<EmuellaJ2kContainerDecoder, ContainerDecoderState>(
                decoder,
                "container_decoder",
            )
        }?;
        // SAFETY: The caller provides readable prefixes and the complete inputs
        // for supported sizes. A null ICC pointer selects the defaults.
        let request = unsafe { container_request(request) }?;
        // SAFETY: The ICC input follows the same contract as the request above.
        let request = with_icc(request, unsafe { icc_options(icc) }?)?;
        let inspection = Box::new(decoder.describe_rendered(&request)?);
        // SAFETY: The validated output slot remains exclusive and disjoint.
        unsafe {
            checked_write(
                output,
                Box::into_raw(inspection).cast::<EmuellaJ2kInspection>(),
                "inspection_output",
            )
        }
    };
    // SAFETY: The caller reserves the error slot. No workspace is involved.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Decode as `emuella_j2k_container_decode` does, with ICC options and until
/// `cancel` is requested. Both may be null.
///
/// With an intent in `icc`, a rendered request also renders the ICC profiles
/// that Part 1 does not admit, as sRGB with any opacity after it. A component
/// request with an intent is `INVALID_ARGUMENT`.
///
/// A request to cancel that is seen returns `EMUELLA_J2K_STATUS_CANCELLED`,
/// clears `output` to null and leaves the decoder ready for more. It is looked
/// for before each tile and code-block and before colours are converted, which
/// runs to its end. A read that is waiting in a source callback is not
/// interrupted.
///
/// # Safety
/// The obligations of `emuella_j2k_container_decode` apply. A non-null `icc`
/// must provide a readable, initialised size/version prefix and, when it
/// advertises the full size, the complete initialised structure, for this call
/// and disjoint from writable outputs. `cancel` must be null or an exact live
/// cancellation handle from this library, not destroyed during the call.
pub unsafe extern "C" fn emuella_j2k_container_decode_with(
    decoder: *const EmuellaJ2kContainerDecoder,
    request: *const EmuellaJ2kContainerDecodeRequestV0,
    icc: *const EmuellaJ2kIccOptionsV0,
    cancel: *const EmuellaJ2kCancel,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { checked_write(output, ptr::null_mut(), "image_output") }?;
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
        // SAFETY: The export supplies the ICC options of a non-null pointer.
        let request = with_icc(request, unsafe { icc_options(icc) }?)?;
        // SAFETY: The export keeps a non-null cancellation handle live for this call.
        let stop = unsafe { stop_flag(cancel) }?;
        #[cfg(test)]
        if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
            panic!("C ABI container panic containment test");
        }
        let image = decoder.decode(&request, stop.unwrap_or(&AtomicBool::new(false)));
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { publish_image(image, output) }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// A metadata box with contents of its own.
struct MetadataEntry {
    kind: u8,
    place: u8,
    id_count: u32,
    ids: Vec<u8>,
    data: Vec<u8>,
}

struct FileMetadataState {
    boxes: Vec<MetadataEntry>,
}

pub(crate) fn owned(bytes: &[u8]) -> Result<Vec<u8>, AbiFailure> {
    let mut owned = Vec::new();
    owned
        .try_reserve_exact(bytes.len())
        .map_err(|_| AbiFailure::allocation("metadata allocation failed"))?;
    owned.extend_from_slice(bytes);
    Ok(owned)
}

impl MetadataEntry {
    fn new(found: &FileMetadataBox<'_>) -> Result<Self, AbiFailure> {
        let unknown = || AbiFailure {
            status: EMUELLA_J2K_STATUS_INTERNAL,
            feature: EMUELLA_J2K_FEATURE_NONE,
            message: "a metadata box has no value in this ABI".into(),
        };
        let place = match found.place {
            FileMetadataPlace::File => EMUELLA_J2K_METADATA_PLACE_FILE,
            FileMetadataPlace::Jp2Header => EMUELLA_J2K_METADATA_PLACE_JP2_HEADER,
            _ => return Err(unknown()),
        };
        let (kind, ids, data): (_, &[[u8; 16]], _) = match &found.metadata {
            FileMetadata::Xml(data) => (EMUELLA_J2K_METADATA_XML, &[], *data),
            FileMetadata::Uuid { id, data } => {
                (EMUELLA_J2K_METADATA_UUID, std::slice::from_ref(id), *data)
            }
            FileMetadata::UuidInfo { ids, url } => {
                (EMUELLA_J2K_METADATA_UUID_INFO, ids, url.as_bytes())
            }
            FileMetadata::IntellectualProperty(data) => {
                (EMUELLA_J2K_METADATA_INTELLECTUAL_PROPERTY, &[], *data)
            }
            _ => return Err(unknown()),
        };
        Ok(Self {
            kind,
            place,
            id_count: u32::try_from(ids.len()).map_err(|_| unknown())?,
            ids: owned(ids.as_flattened())?,
            data: owned(data)?,
        })
    }
}

impl FileMetadataState {
    fn entry(&self, index: usize) -> Result<&MetadataEntry, AbiFailure> {
        self.boxes.get(index).ok_or_else(|| {
            AbiFailure::invalid(format!(
                "index {index} is not one of {} metadata boxes",
                self.boxes.len()
            ))
        })
    }
}

#[unsafe(no_mangle)]
/// Read the XML, UUID, UUID Info and Intellectual Property boxes of a JP2 or
/// JPH file, at its top level and in its JP2 Header box, in file order.
///
/// It gives every such box or fails, and does not judge the codestream, whose
/// contents it never reads. `limits` bounds the boxes and brands that its
/// `max_boxes` counts, and the bytes that are kept; past either, the reading
/// fails with `RESOURCE_LIMIT`. It may be null for the defaults. A file without
/// such boxes gives a handle to none.
///
/// The handle keeps a copy of what was read, so this call can briefly hold
/// about twice the `max_bytes` of `limits`, besides what `max_boxes` allows for
/// each box and brand. Allow for that where memory is scarce or the file is not
/// trusted.
///
/// The contents are the file's, and are not to be trusted: the library parses
/// no XML and follows no URL.
///
/// # Safety
/// The obligations of `emuella_j2k_decoder_create` for `source`, `output` and
/// `error_output` apply for the duration of this call only: the handle retains
/// no source, context or callback. A non-null `limits` must provide a readable,
/// initialised size/version prefix and, when it advertises the full size, the
/// complete initialised structure, for this call and disjoint from writable
/// outputs. The handle belongs to the caller and must be released exactly once
/// with `emuella_j2k_file_metadata_destroy`.
pub unsafe extern "C" fn emuella_j2k_file_metadata_read(
    source: *const EmuellaJ2kSourceV0,
    limits: *const EmuellaJ2kBoxLimitsV0,
    output: *mut *mut EmuellaJ2kFileMetadata,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "file_metadata_output") }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        // SAFETY: The export supplies the box limits of a non-null pointer.
        let limits = unsafe { box_limits(limits) }?;
        let read = read_source_file_metadata(&source, &limits)?;
        let found = read.boxes()?;
        let mut boxes = Vec::new();
        boxes
            .try_reserve_exact(found.len())
            .map_err(|_| AbiFailure::allocation("metadata allocation failed"))?;
        for found in &found {
            boxes.push(MetadataEntry::new(found)?);
        }
        let metadata = Box::into_raw(Box::new(FileMetadataState { boxes }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                metadata.cast::<EmuellaJ2kFileMetadata>(),
                "file_metadata_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// Call `read` with a metadata handle, for an export that has one.
///
/// # Safety
/// The caller supplies null or an exact live metadata handle, and a valid
/// optional error slot; `read` upholds its own pointer obligations.
unsafe fn read_file_metadata_handle(
    metadata: *const EmuellaJ2kFileMetadata,
    error_output: *mut *mut EmuellaJ2kError,
    read: impl FnOnce(&FileMetadataState) -> Result<(), AbiFailure>,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        read(unsafe {
            handle_ref::<EmuellaJ2kFileMetadata, FileMetadataState>(metadata, "file_metadata")
        }?)
    };
    // SAFETY: The caller reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Read how many metadata boxes a handle has.
///
/// # Safety
/// `metadata` must be null or an exact live handle from this library, kept alive
/// for the call. `output` must provide writable storage for one value and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_file_metadata_count(
    metadata: *const EmuellaJ2kFileMetadata,
    output: *mut usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive, disjoint output storage.
    let read = |state: &FileMetadataState| unsafe {
        checked_write(output, state.boxes.len(), "count_output")
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_metadata_handle(metadata, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe the metadata box at `index`, from zero.
///
/// # Safety
/// `metadata` must be null or an exact live handle from this library, kept alive
/// for the call. `output` must provide writable storage for one structure and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_file_metadata_info(
    metadata: *const EmuellaJ2kFileMetadata,
    index: usize,
    output: *mut EmuellaJ2kFileMetadataInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |state: &FileMetadataState| {
        let entry = state.entry(index)?;
        let info = EmuellaJ2kFileMetadataInfoV0 {
            struct_size: size_of::<EmuellaJ2kFileMetadataInfoV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            data_bytes: entry.data.len(),
            id_count: entry.id_count,
            kind: entry.kind,
            place: entry.place,
            reserved_bytes: [0; 2],
        };
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, info, "file_metadata_info_output") }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_metadata_handle(metadata, error_output, read) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// The File Type box of a JP2 or JPH file. A brand is exactly four bytes,
/// including any spaces or zero bytes. The decoder's format is reported
/// separately by `emuella_j2k_container_decoder_info`.
pub struct EmuellaJ2kContainerFileTypeV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Number of four-byte entries for
    /// `emuella_j2k_container_decoder_copy_compatible_brands`.
    pub compatible_brand_count: usize,
    pub brand: [u8; 4],
    pub reserved_bytes: [u8; 4],
}

/// # Safety
/// The caller keeps the decoder live and reserves disjoint error storage.
unsafe fn read_container_brands(
    decoder: *const EmuellaJ2kContainerDecoder,
    error_output: *mut *mut EmuellaJ2kError,
    read: impl FnOnce(&emuella_j2k::ContainerInfo) -> Result<(), AbiFailure>,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps this exact immutable handle live for the call.
        let decoder = unsafe {
            handle_ref::<EmuellaJ2kContainerDecoder, ContainerDecoderState>(
                decoder,
                "container_decoder",
            )
        }?;
        let container = decoder
            .metadata()
            .container
            .as_ref()
            .ok_or_else(|| AbiFailure {
                status: EMUELLA_J2K_STATUS_INTERNAL,
                feature: EMUELLA_J2K_FEATURE_NONE,
                message: "container decoder has no container metadata".into(),
            })?;
        read(container)
    };
    // SAFETY: The caller reserves the error slot. There is no workspace.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Report the brand and compatible brand count without reading the source.
/// A JPX file listing JP2 compatibility opens here as JP2. With several
/// contiguous codestreams, only the first is available, as native components.
/// For layers, frames and JPX departures use `emuella_j2k_jpx_file_create_positioned`.
///
/// # Safety
/// `decoder` must be null or an exact live container decoder kept alive for the
/// call. Supply exclusive writable storage for one `output` and, if non-null,
/// one error pointer at `error_output`, disjoint from each other and the handle.
pub unsafe extern "C" fn emuella_j2k_container_decoder_file_type(
    decoder: *const EmuellaJ2kContainerDecoder,
    output: *mut EmuellaJ2kContainerFileTypeV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |container: &emuella_j2k::ContainerInfo| {
        let info = EmuellaJ2kContainerFileTypeV0 {
            struct_size: size_of::<EmuellaJ2kContainerFileTypeV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            compatible_brand_count: container.compatible_brand_bytes.len(),
            brand: container.brand_bytes,
            reserved_bytes: [0; 4],
        };
        // SAFETY: The caller supplies exclusive writable storage for one value.
        unsafe { checked_write(output, info, "file_type_output") }
    };
    // SAFETY: The caller keeps the decoder live and reserves the error slot.
    unsafe { read_container_brands(decoder, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy all compatible brands in file order, including duplicates, four bytes
/// per entry with no terminators. A capacity below four times
/// `compatible_brand_count` returns `INVALID_ARGUMENT` without writing anything.
/// Bytes beyond the list are untouched. This call makes no source reads.
///
/// # Safety
/// `decoder` must be null or an exact live container decoder kept alive for the
/// call. Supply `capacity` writable bytes at `destination` (null is allowed
/// for an empty list) and, if non-null, one error pointer at `error_output`.
/// Both outputs must be exclusive and disjoint from each other and the handle.
pub unsafe extern "C" fn emuella_j2k_container_decoder_copy_compatible_brands(
    decoder: *const EmuellaJ2kContainerDecoder,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |container: &emuella_j2k::ContainerInfo| {
        let bytes = container.compatible_brand_bytes.as_flattened();
        // SAFETY: The caller provides exclusive storage for the stated capacity.
        unsafe { copy_whole(destination, capacity, bytes) }
    };
    // SAFETY: The caller keeps the decoder live and reserves the error slot.
    unsafe { read_container_brands(decoder, error_output, read) }
}

/// # Safety
/// The caller supplies exclusive writable storage of `capacity` bytes.
pub(crate) unsafe fn copy_whole(
    destination: *mut u8,
    capacity: usize,
    bytes: &[u8],
) -> Result<(), AbiFailure> {
    require(capacity >= bytes.len(), || {
        format!(
            "destination has {capacity} bytes, and {} are needed",
            bytes.len()
        )
    })?;
    // SAFETY: The caller supplies exclusive writable storage for the checked capacity.
    unsafe { checked_copy(destination, bytes) }
}

#[unsafe(no_mangle)]
/// Copy the data of the metadata box at `index` to caller-owned memory.
///
/// A `capacity` below its `data_bytes` fails with `INVALID_ARGUMENT` before a
/// byte is written. Bytes beyond them are left as they are, and text has no
/// terminating NUL.
///
/// # Safety
/// `metadata` must be null or an exact live handle from this library, kept alive
/// for the call. `destination` must provide `capacity` writable bytes,
/// exclusively accessible during the call and disjoint from the handle. A
/// non-null `error_output` must provide writable, disjoint storage for one error
/// pointer.
pub unsafe extern "C" fn emuella_j2k_file_metadata_copy_data(
    metadata: *const EmuellaJ2kFileMetadata,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive writable storage of the capacity.
    let read = |state: &FileMetadataState| unsafe {
        copy_whole(destination, capacity, &state.entry(index)?.data)
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_metadata_handle(metadata, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the identifiers of the metadata box at `index`, 16 bytes each, to
/// caller-owned memory.
///
/// A `capacity` below 16 bytes for each of its `id_count` fails with
/// `INVALID_ARGUMENT` before a byte is written.
///
/// # Safety
/// As `emuella_j2k_file_metadata_copy_data`.
pub unsafe extern "C" fn emuella_j2k_file_metadata_copy_ids(
    metadata: *const EmuellaJ2kFileMetadata,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive writable storage of the capacity.
    let read = |state: &FileMetadataState| unsafe {
        copy_whole(destination, capacity, &state.entry(index)?.ids)
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_metadata_handle(metadata, error_output, read) }
}

#[unsafe(no_mangle)]
/// Destroy a metadata handle.
///
/// # Safety
/// `metadata` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call
/// using it has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_file_metadata_destroy(metadata: *mut EmuellaJ2kFileMetadata) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kFileMetadata, FileMetadataState>(metadata) }
    }));
}

#[cfg(test)]
pub(crate) mod tests;
