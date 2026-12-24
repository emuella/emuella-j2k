//! The bytes of the ICC profiles that a JP2 or JPH file holds. The contract is
//! `docs/c-abi-safety-contract.md`, under "ICC profiles of files".

use super::*;
use emuella_j2k::{FileIccProfile, read_source_file_icc_profiles};

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// One ICC profile of a file.
pub struct EmuellaJ2kFileIccProfileInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes that `emuella_j2k_file_icc_profiles_copy_data` gives. A box may hold
    /// none.
    pub data_bytes: usize,
    /// Which Colour Specification box of the JP2 Header box holds the profile,
    /// from zero, counting those without one. The first says what the colour of
    /// the file is, and a reader of Part 1 ignores the others.
    pub specification: u32,
    /// `EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC` or
    /// `EMUELLA_J2K_FILE_COLOR_ANY_ICC`, as the file says and not as the profile
    /// is.
    pub color: u8,
    pub reserved_bytes: [u8; 3],
}

/// The ICC profiles of a file, immutable and owned by the library.
pub enum EmuellaJ2kFileIccProfiles {}

struct ProfileEntry {
    specification: u32,
    color: u8,
    data: Vec<u8>,
}

struct FileIccProfilesState {
    profiles: Vec<ProfileEntry>,
}

impl ProfileEntry {
    fn new(found: &FileIccProfile<'_>) -> Result<Self, AbiFailure> {
        Ok(Self {
            // `max_boxes` of 32 bits counts every such box of the file.
            specification: u32::try_from(found.specification)
                .map_err(|_| AbiFailure::invalid("too many colour specification boxes"))?,
            color: if found.restricted {
                EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC
            } else {
                EMUELLA_J2K_FILE_COLOR_ANY_ICC
            },
            data: owned(found.profile)?,
        })
    }
}

impl FileIccProfilesState {
    fn entry(&self, index: usize) -> Result<&ProfileEntry, AbiFailure> {
        self.profiles.get(index).ok_or_else(|| {
            AbiFailure::invalid(format!(
                "index {index} is not one of {} ICC profiles",
                self.profiles.len()
            ))
        })
    }
}

#[unsafe(no_mangle)]
/// Read the ICC profiles in the Colour Specification boxes of a JP2 or JPH file,
/// in file order, as the file has them.
///
/// It gives every such profile or fails, and does not judge the codestream, whose
/// contents it never reads. The library does not parse the profiles, so one that
/// is damaged, or that no rendering takes, is given too. A file without a profile
/// gives a handle to none, and a raw codestream fails with `UNSUPPORTED`.
///
/// `limits` bounds the boxes and brands that its `max_boxes` counts, and the bytes
/// of the signature, File Type and JP2 Header boxes; past either, the reading
/// fails with `RESOURCE_LIMIT`. It may be null for the defaults. The handle keeps a
/// copy of the profiles, so this call can briefly hold about twice `max_bytes`,
/// besides what `max_boxes` allows for each box and brand.
///
/// `emuella_j2k_jpx_file_copy_color` gives the profiles of a JPX file.
///
/// # Safety
/// The obligations of `emuella_j2k_decoder_create` for `source`, `output` and
/// `error_output` apply for the duration of this call only: the handle retains
/// no source, context or callback. A non-null `limits` must provide a readable,
/// initialised size/version prefix and, when it advertises the full size, the
/// complete initialised structure, for this call and disjoint from writable
/// outputs. The handle belongs to the caller and must be released exactly once
/// with `emuella_j2k_file_icc_profiles_destroy`.
pub unsafe extern "C" fn emuella_j2k_file_icc_profiles_read(
    source: *const EmuellaJ2kSourceV0,
    limits: *const EmuellaJ2kBoxLimitsV0,
    output: *mut *mut EmuellaJ2kFileIccProfiles,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "file_icc_profiles_output") }?;
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        // SAFETY: The export supplies the box limits of a non-null pointer.
        let limits = unsafe { box_limits(limits) }?;
        let read = read_source_file_icc_profiles(&source, &limits)?;
        let found = read.profiles()?;
        let mut profiles = Vec::new();
        profiles
            .try_reserve_exact(found.len())
            .map_err(|_| AbiFailure::allocation("ICC profile allocation failed"))?;
        for found in &found {
            profiles.push(ProfileEntry::new(found)?);
        }
        let profiles = Box::into_raw(Box::new(FileIccProfilesState { profiles }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                profiles.cast::<EmuellaJ2kFileIccProfiles>(),
                "file_icc_profiles_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// Call `read` with a handle to profiles, for an export that has one.
///
/// # Safety
/// The caller supplies null or an exact live handle to profiles, and a valid
/// optional error slot; `read` upholds its own pointer obligations.
unsafe fn read_file_icc_profiles_handle(
    profiles: *const EmuellaJ2kFileIccProfiles,
    error_output: *mut *mut EmuellaJ2kError,
    read: impl FnOnce(&FileIccProfilesState) -> Result<(), AbiFailure>,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
        read(unsafe {
            handle_ref::<EmuellaJ2kFileIccProfiles, FileIccProfilesState>(
                profiles,
                "file_icc_profiles",
            )
        }?)
    };
    // SAFETY: The caller reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Read how many ICC profiles a handle has.
///
/// # Safety
/// `profiles` must be null or an exact live handle from this library, kept alive
/// for the call. `output` must provide writable storage for one value and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_file_icc_profiles_count(
    profiles: *const EmuellaJ2kFileIccProfiles,
    output: *mut usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive, disjoint output storage.
    let read = |state: &FileIccProfilesState| unsafe {
        checked_write(output, state.profiles.len(), "count_output")
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_icc_profiles_handle(profiles, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe the ICC profile at `index`, from zero.
///
/// # Safety
/// `profiles` must be null or an exact live handle from this library, kept alive
/// for the call. `output` must provide writable storage for one structure and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_file_icc_profiles_info(
    profiles: *const EmuellaJ2kFileIccProfiles,
    index: usize,
    output: *mut EmuellaJ2kFileIccProfileInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |state: &FileIccProfilesState| {
        let entry = state.entry(index)?;
        let info = EmuellaJ2kFileIccProfileInfoV0 {
            struct_size: size_of::<EmuellaJ2kFileIccProfileInfoV0>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            data_bytes: entry.data.len(),
            specification: entry.specification,
            color: entry.color,
            reserved_bytes: [0; 3],
        };
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, info, "file_icc_profile_info_output") }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_icc_profiles_handle(profiles, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the ICC profile at `index` to caller-owned memory.
///
/// A `capacity` below its `data_bytes` fails with `INVALID_ARGUMENT` before a
/// byte is written. Bytes beyond them are left as they are.
///
/// # Safety
/// `profiles` must be null or an exact live handle from this library, kept alive
/// for the call. `destination` must provide `capacity` writable bytes,
/// exclusively accessible during the call and disjoint from the handle. A
/// non-null `error_output` must provide writable, disjoint storage for one error
/// pointer.
pub unsafe extern "C" fn emuella_j2k_file_icc_profiles_copy_data(
    profiles: *const EmuellaJ2kFileIccProfiles,
    index: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive writable storage of the capacity.
    let read = |state: &FileIccProfilesState| unsafe {
        copy_whole(destination, capacity, &state.entry(index)?.data)
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_file_icc_profiles_handle(profiles, error_output, read) }
}

#[unsafe(no_mangle)]
/// Destroy a handle to ICC profiles.
///
/// # Safety
/// `profiles` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call
/// using it has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_file_icc_profiles_destroy(
    profiles: *mut EmuellaJ2kFileIccProfiles,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kFileIccProfiles, FileIccProfilesState>(profiles) }
    }));
}

#[cfg(test)]
mod tests;
