//! Cancellation: a flag that the library owns, and the operations over a raw
//! codestream that take it. The contract is `docs/c-abi-safety-contract.md`,
//! under "Cancellation".

use super::*;

/// The operation was given a cancellation handle, and saw its request.
pub const EMUELLA_J2K_STATUS_CANCELLED: EmuellaJ2kStatus = 9;

/// A request to stop operations, owned by the library.
///
/// One handle may be given to any number of operations, at once or in turn. A
/// request stops those that are running: each looks for it before every tile
/// and code-block, and returns `EMUELLA_J2K_STATUS_CANCELLED` without
/// publishing anything. An operation that has passed its last check completes.
/// One that is given a handle already requested decodes or codes nothing.
pub enum EmuellaJ2kCancel {}

type CancelState = AtomicBool;

/// # Safety
/// The caller supplies null or the exact live handle, which nothing destroys
/// during the returned borrow.
pub(crate) unsafe fn stop_flag<'a>(
    cancel: *const EmuellaJ2kCancel,
) -> Result<Option<&'a AtomicBool>, AbiFailure> {
    if cancel.is_null() {
        return Ok(None);
    }
    // SAFETY: The caller keeps the matching non-null handle live for the borrow.
    unsafe { handle_ref::<EmuellaJ2kCancel, CancelState>(cancel, "cancel") }.map(Some)
}

/// # Safety
/// As [`stop_flag`].
unsafe fn store(cancel: *const EmuellaJ2kCancel, requested: bool) -> EmuellaJ2kStatus {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller keeps the matching handle live for this call.
        match unsafe { stop_flag(cancel) } {
            Ok(Some(flag)) => {
                flag.store(requested, Ordering::Release);
                EMUELLA_J2K_STATUS_OK
            }
            _ => EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
        }
    }))
    .unwrap_or(EMUELLA_J2K_STATUS_PANIC)
}

#[unsafe(no_mangle)]
/// Create a cancellation handle, not requested.
///
/// # Safety
/// `output` must provide writable storage for one handle and a non-null
/// `error_output` for one error pointer, correctly aligned and disjoint from
/// each other. The handle belongs to the caller and must be released exactly
/// once with `emuella_j2k_cancel_destroy`.
pub unsafe extern "C" fn emuella_j2k_cancel_create(
    output: *mut *mut EmuellaJ2kCancel,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "cancel_output") }?;
        let cancel = Box::into_raw(Box::new(CancelState::new(false)));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe { checked_write(output, cancel.cast::<EmuellaJ2kCancel>(), "cancel_output") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Ask every operation that has this handle to stop, and return at once.
///
/// Any thread may call it, and so may a source or writer callback of the same
/// operation. It neither waits nor allocates. A null handle is
/// `INVALID_ARGUMENT`.
///
/// # Safety
/// `cancel` must be null or an exact live handle from this library, not
/// destroyed during the call.
pub unsafe extern "C" fn emuella_j2k_cancel_request(
    cancel: *const EmuellaJ2kCancel,
) -> EmuellaJ2kStatus {
    // SAFETY: The export keeps the matching handle live for this call.
    unsafe { store(cancel, true) }
}

#[unsafe(no_mangle)]
/// Withdraw a request, so that the handle may be given to more operations.
///
/// Call it once every operation that was to stop has returned: one that has not
/// seen the request yet may now miss it. A null handle is `INVALID_ARGUMENT`.
///
/// # Safety
/// `cancel` must be null or an exact live handle from this library, not
/// destroyed during the call.
pub unsafe extern "C" fn emuella_j2k_cancel_reset(
    cancel: *const EmuellaJ2kCancel,
) -> EmuellaJ2kStatus {
    // SAFETY: The export keeps the matching handle live for this call.
    unsafe { store(cancel, false) }
}

#[unsafe(no_mangle)]
/// Destroy a cancellation handle.
///
/// # Safety
/// `cancel` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every operation
/// that it was given to and every request on it has returned, and must not be
/// used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_cancel_destroy(cancel: *mut EmuellaJ2kCancel) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kCancel, CancelState>(cancel) }
    }));
}

#[unsafe(no_mangle)]
/// Decode as `emuella_j2k_general_decode` does, until `cancel` is requested.
///
/// A request that is seen returns `EMUELLA_J2K_STATUS_CANCELLED`, clears
/// `output` to null and leaves the decoder ready for more. A read that is
/// waiting in the source callback is not interrupted. A null `cancel` is an
/// operation that cannot be stopped.
///
/// # Safety
/// The obligations of `emuella_j2k_general_decode` apply. `cancel` must be null
/// or an exact live cancellation handle from this library, not destroyed during
/// the call.
pub unsafe extern "C" fn emuella_j2k_general_decode_cancellable(
    decoder: *const EmuellaJ2kGeneralDecoder,
    request: *const EmuellaJ2kGeneralDecodeRequestV0,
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
            handle_ref::<EmuellaJ2kGeneralDecoder, GeneralDecoderState>(decoder, "general_decoder")
        }?;
        // SAFETY: The export supplies a readable request prefix and, after size validation,
        // the complete request.
        let options = unsafe { general_request(request) }?;
        // SAFETY: The export keeps a non-null cancellation handle live for this call.
        let stop = unsafe { stop_flag(cancel) }?;
        #[cfg(test)]
        if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
            panic!("C ABI general panic containment test");
        }
        let image = match stop {
            None => decoder.decode(&options),
            Some(stop) => decoder.decode_with_stop(&options, stop),
        };
        // SAFETY: The export contract supplies exclusive, disjoint output storage for this
        // value.
        unsafe { publish_image(image, output) }
    };
    // SAFETY: The export contract reserves the error slot and keeps any workspace alive
    // through panic recovery. The closure upholds each individual pointer obligation.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// Publish a decoded planar image as a new handle.
///
/// # Safety
/// The caller supplies exclusive writable storage for one handle at `output`.
pub(crate) unsafe fn publish_image(
    image: Result<Image, J2kError>,
    output: *mut *mut EmuellaJ2kImage,
) -> Result<(), AbiFailure> {
    let image = image.map_err(AbiFailure::from)?;
    if !matches!(image.data, ImageData::Planes(_)) {
        return Err(AbiFailure {
            status: EMUELLA_J2K_STATUS_INTERNAL,
            feature: EMUELLA_J2K_FEATURE_NONE,
            message: "decode returned a non-planar image".into(),
        });
    }
    let image = Box::into_raw(Box::new(ImageState { image, work: None }));
    // SAFETY: The caller supplies exclusive, disjoint output storage for the new handle.
    unsafe { checked_write(output, image.cast::<EmuellaJ2kImage>(), "image_output") }
}

#[cfg(test)]
mod tests;
