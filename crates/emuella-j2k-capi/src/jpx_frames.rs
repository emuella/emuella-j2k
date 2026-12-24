//! What a JPX file shows: its codestreams, its compositing layers and the
//! pictures of its composition. The contract is
//! `docs/c-abi-safety-contract.md`, under "JPX files".

use super::*;
use emuella_j2k::{
    JpxFrameLimits, JpxPausedFrames, compose_jpx_thread, decode_jpx_layer, read_jpx_codestream,
};
use std::sync::{Arc, PoisonError};

/// The pictures of one presentation thread of a JPX file, made one at a time.
pub enum EmuellaJ2kJpxFrames {}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Options for decoding a compositing layer or the pictures of a JPX file. A
/// null pointer to this structure is as one with every field after `reserved`
/// zero.
pub struct EmuellaJ2kJpxDecodeOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Most samples in the layer or picture, and in all the codestream
    /// components that a layer uses. Zero is the built-in ceiling.
    pub max_output_samples: u64,
    /// Most threads for one codestream, or zero for the library's default.
    pub max_threads: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// Limits on the making of pictures. A null pointer to this structure is as one
/// with every field after `reserved` zero.
pub struct EmuellaJ2kJpxFrameOptionsV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Most instructions for one picture, those that show nothing included, or
    /// zero for 65536.
    pub max_frame_instructions: u64,
    /// Most samples that are worked on for one picture, or zero for 2^30.
    pub max_frame_samples: u64,
    /// Most samples of layers that are held because a later instruction has them
    /// again, or zero for 2^28.
    pub max_held_samples: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// When a picture is to be shown.
pub struct EmuellaJ2kJpxFrameInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The milliseconds until the next picture, when `has_duration` is one.
    /// Zero for a last picture that the file gives no time.
    pub duration: u64,
    /// The milliseconds from the start of the first picture to that of this
    /// one, when `has_start` is one. A picture stays until the next one starts,
    /// which can be later than its duration says.
    pub start: u64,
    /// Zero for a picture that waits for the user.
    pub has_duration: u8,
    /// Zero after a picture that waits for the user.
    pub has_start: u8,
    pub reserved_bytes: [u8; 6],
}

input_structure!(
    EmuellaJ2kJpxDecodeOptionsV0,
    "jpx_decode_options",
    |value| { value.reserved_word == 0 }
);
input_structure!(EmuellaJ2kJpxFrameOptionsV0, "jpx_frame_options", |_value| {
    true
});

/// Pictures between two calls. They keep the bytes of their file, so that they
/// do not need its handle.
struct FramesState {
    contents: Arc<JpxContents>,
    /// None once they have ended.
    paused: Mutex<Option<JpxPausedFrames>>,
}

/// # Safety
/// The caller supplies null, or readable options structures of the size that
/// their prefixes state.
unsafe fn decode_options(
    options: *const EmuellaJ2kJpxDecodeOptionsV0,
    icc: *const EmuellaJ2kIccOptionsV0,
) -> Result<DecodeOptions, AbiFailure> {
    // SAFETY: The caller supplies the options structure of a non-null pointer.
    let options = unsafe { optional(options) }?.unwrap_or_default();
    // SAFETY: The caller supplies the ICC options of a non-null pointer.
    let (intent, compensation) = unsafe { icc_options(icc) }?;
    let mut limits = DecodeLimits::default();
    if options.max_threads != 0 {
        limits = limits.with_max_threads(
            usize::try_from(options.max_threads)
                .map_err(|_| AbiFailure::invalid("max_threads exceeds usize"))?,
        );
    }
    if options.max_output_samples != 0 {
        limits = limits.with_max_output_samples(options.max_output_samples);
    }
    Ok(DecodeOptions::default()
        .with_limits(limits)
        .with_any_icc_profile(intent)
        .with_icc_black_point_compensation(compensation))
}

/// # Safety
/// The caller supplies null, or a readable options structure of the size that
/// its prefix states.
unsafe fn frame_limits(
    options: *const EmuellaJ2kJpxFrameOptionsV0,
) -> Result<JpxFrameLimits, AbiFailure> {
    // SAFETY: The caller supplies the options structure of a non-null pointer.
    let options = unsafe { optional(options) }?.unwrap_or_default();
    let mut limits = JpxFrameLimits::default();
    if options.max_frame_instructions != 0 {
        limits = limits.with_max_frame_instructions(options.max_frame_instructions);
    }
    if options.max_frame_samples != 0 {
        limits = limits.with_max_frame_samples(options.max_frame_samples);
    }
    if options.max_held_samples != 0 {
        limits = limits.with_max_held_samples(options.max_held_samples);
    }
    Ok(limits)
}

#[unsafe(no_mangle)]
/// Copy codestream `index` of a file, with its fragments joined, to a handle of
/// its own.
///
/// The bytes are read from it with the functions for encoded codestreams, and a
/// raw decoder decodes them. A codestream with a fragment in another file, or
/// whose compression type is not JPEG 2000, is `UNSUPPORTED`. So is any of a
/// file that leaves a picture in doubt.
///
/// # Safety
/// `file` must be null or an exact live handle from this library, kept alive for
/// the call. `output` must provide writable storage for one handle and a
/// non-null `error_output` for one error pointer, disjoint from each other and
/// from the handle. The new handle belongs to the caller, does not need the
/// file, and must be released exactly once with `emuella_j2k_encoded_destroy`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_read_codestream(
    file: *const EmuellaJ2kJpxFile,
    index: usize,
    output: *mut *mut EmuellaJ2kEncoded,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "encoded_output") }?;
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let state = unsafe { handle_ref::<EmuellaJ2kJpxFile, JpxFileState>(file, "jpx_file") }?;
        let file = state.contents.read()?;
        let bytes = owned(&read_jpx_codestream(&file, index)?)?;
        let encoded = Box::into_raw(Box::new(EncodedState { bytes }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                encoded.cast::<EmuellaJ2kEncoded>(),
                "encoded_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Render compositing layer `index` of a file, alone, whole and at full
/// resolution, on the layer's own grid.
///
/// The image has the planes of its colour model: greyscale, RGB or, with
/// opacity or a chroma key, RGBA, with colours converted to sRGB. A layer in
/// enumerated CMYK is `EMUELLA_J2K_COLOR_MODEL_CMYK`, which is not converted.
/// The composition does not apply: `emuella_j2k_jpx_frames_create` is for that.
///
/// `options` and `icc` may be null. With an intent in `icc`, ICC profiles of any
/// kind are rendered, as in a decode of a JP2 file. The decode cannot be
/// cancelled, and has no choice of region, resolution, component or quality
/// layer.
///
/// # Safety
/// The obligations of `emuella_j2k_jpx_file_read_codestream` apply to `file`,
/// `output` and `error_output`. Non-null `options` and `icc` must each provide a
/// readable, initialised size/version prefix and, when it advertises the full
/// size, the complete initialised structure, for this call and disjoint from
/// writable outputs. The image belongs to the caller, does not need the file,
/// and must be released exactly once with `emuella_j2k_image_destroy`.
pub unsafe extern "C" fn emuella_j2k_jpx_file_decode_layer(
    file: *const EmuellaJ2kJpxFile,
    index: usize,
    options: *const EmuellaJ2kJpxDecodeOptionsV0,
    icc: *const EmuellaJ2kIccOptionsV0,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "image_output") }?;
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let state = unsafe { handle_ref::<EmuellaJ2kJpxFile, JpxFileState>(file, "jpx_file") }?;
        // SAFETY: The export supplies the options of non-null pointers.
        let options = unsafe { decode_options(options, icc) }?;
        #[cfg(test)]
        if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
            panic!("C ABI JPX layer panic containment test");
        }
        let image = decode_jpx_layer(&state.contents.read()?, index, &options);
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { publish_image(image, output) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Prepare the pictures that presentation thread `thread` of a file shows. None
/// is made yet: `emuella_j2k_jpx_frames_next` makes each.
///
/// Thread 0 is the composition alone. The others, up to the file's
/// `presentation_thread_count`, add what the layer extensions repeat. A thread
/// that there is not and a file without a composition are `INVALID_ARGUMENT`.
///
/// `options`, `icc` and `frame_options` may be null.
///
/// # Safety
/// The obligations of `emuella_j2k_jpx_file_decode_layer` apply, those of `icc`
/// to `frame_options` too. The pictures belong to the caller, do not need the
/// file's handle, and must be released exactly once with
/// `emuella_j2k_jpx_frames_destroy`.
pub unsafe extern "C" fn emuella_j2k_jpx_frames_create(
    file: *const EmuellaJ2kJpxFile,
    thread: usize,
    options: *const EmuellaJ2kJpxDecodeOptionsV0,
    icc: *const EmuellaJ2kIccOptionsV0,
    frame_options: *const EmuellaJ2kJpxFrameOptionsV0,
    output: *mut *mut EmuellaJ2kJpxFrames,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "jpx_frames_output") }?;
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let state = unsafe { handle_ref::<EmuellaJ2kJpxFile, JpxFileState>(file, "jpx_file") }?;
        // SAFETY: The export supplies the options of non-null pointers.
        let options = unsafe { decode_options(options, icc) }?;
        // SAFETY: The export supplies the options of a non-null pointer.
        let limits = unsafe { frame_limits(frame_options) }?;
        let file = state.contents.read()?;
        let paused = compose_jpx_thread(&file, thread, &options, &limits)?.pause();
        let frames = Box::into_raw(Box::new(FramesState {
            contents: Arc::clone(&state.contents),
            paused: Mutex::new(Some(paused)),
        }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                frames.cast::<EmuellaJ2kJpxFrames>(),
                "jpx_frames_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Make the next picture, in red, green, blue and opacity, and say when it is
/// to be shown.
///
/// Once there are no more, `output` is null and the status is `OK`. A failure
/// ends the pictures too: the calls after it say that there are none. Threads
/// that call this for the same pictures wait for one another, and each picture
/// goes to one of them.
///
/// A file can repeat its pictures without end, so a caller decides when it has
/// enough. Making one cannot be cancelled.
///
/// # Safety
/// `frames` must be null or an exact live handle from this library, kept alive
/// for the call. `output` must provide writable storage for one image handle,
/// `info_output` for one structure, and a non-null `error_output` for one error
/// pointer, all disjoint from one another and from the handle. The image belongs
/// to the caller, does not need the pictures or the file, and must be released
/// exactly once with `emuella_j2k_image_destroy`.
pub unsafe extern "C" fn emuella_j2k_jpx_frames_next(
    frames: *const EmuellaJ2kJpxFrames,
    output: *mut *mut EmuellaJ2kImage,
    info_output: *mut EmuellaJ2kJpxFrameInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "image_output") }?;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(info_output, Default::default(), "jpx_frame_info_output") }?;
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        let state =
            unsafe { handle_ref::<EmuellaJ2kJpxFrames, FramesState>(frames, "jpx_frames") }?;
        // A panic leaves none, which is a value like any other.
        let mut paused = state.paused.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(taken) = paused.take() else {
            return Ok(());
        };
        #[cfg(test)]
        if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
            panic!("C ABI JPX picture panic containment test");
        }
        let file = state.contents.read()?;
        let mut pictures = taken.resume(&file)?;
        let Some(picture) = pictures.next().transpose()? else {
            return Ok(());
        };
        let pictures = pictures.pause();
        let info = output_structure!(EmuellaJ2kJpxFrameInfoV0 {
            duration: picture.duration.unwrap_or(0),
            start: picture.start.unwrap_or(0),
            has_duration: picture.duration.is_some().into(),
            has_start: picture.start.is_some().into(),
        });
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(info_output, info, "jpx_frame_info_output") }?;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { publish_image(Ok(picture.image), output) }?;
        *paused = Some(pictures);
        Ok(())
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy the pictures of a presentation thread. The images that they gave stay
/// as they are.
///
/// # Safety
/// `frames` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call using
/// it has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_jpx_frames_destroy(frames: *mut EmuellaJ2kJpxFrames) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kJpxFrames, FramesState>(frames) }
    }));
}

#[cfg(test)]
pub(crate) mod tests;
