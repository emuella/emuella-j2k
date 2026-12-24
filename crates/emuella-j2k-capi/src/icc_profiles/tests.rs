//! The ICC profiles of a file, through the C ABI. The expected bytes are those
//! that the test puts into the file.

use super::*;
use crate::files::tests::*;
use crate::tests::{
    colored_file, described_icc_profile, general_source, source_descriptor, take_refusal,
};
use emuella_j2k::{FileColor, FileFormat, FileMetadataLimits, read_file_icc_profiles};

/// A profile as C sees it: its box, its kind and its bytes.
type Seen = (u32, u8, Vec<u8>);

/// Read every profile of a file, or say why not.
fn read(bytes: &[u8], limits: Option<&EmuellaJ2kBoxLimitsV0>) -> Result<Vec<Seen>, Refusal> {
    let mut source = general_source(bytes);
    let descriptor = source_descriptor(&mut source);
    let mut profiles = ptr::dangling_mut();
    let mut error = ptr::null_mut();
    // SAFETY: The source is live for the call, after which nothing needs it.
    let status = unsafe {
        emuella_j2k_file_icc_profiles_read(
            &descriptor,
            limits.map_or(ptr::null(), ptr::from_ref),
            &mut profiles,
            &mut error,
        )
    };
    if status != EMUELLA_J2K_STATUS_OK {
        assert!(profiles.is_null());
        // SAFETY: A failed call publishes one live error handle.
        return Err(unsafe { take_refusal(error) });
    }
    drop(source);
    let none = ptr::null_mut();
    let invalid = EMUELLA_J2K_STATUS_INVALID_ARGUMENT;
    let mut seen = Vec::new();
    // SAFETY: The handle is live until it is destroyed, and the outputs are local storage of the
    // sizes that are stated.
    unsafe {
        let mut count = 0;
        assert_eq!(
            emuella_j2k_file_icc_profiles_count(profiles, &mut count, none),
            EMUELLA_J2K_STATUS_OK
        );
        let mut info = EmuellaJ2kFileIccProfileInfoV0::default();
        for index in 0..count {
            assert_eq!(
                emuella_j2k_file_icc_profiles_info(profiles, index, &mut info, none),
                EMUELLA_J2K_STATUS_OK
            );
            assert_eq!(
                info.struct_size,
                size_of::<EmuellaJ2kFileIccProfileInfoV0>()
            );
            let needed = info.data_bytes;
            let mut data = vec![0xa5; needed + 1];
            let mut copy = |capacity| {
                let to = data.as_mut_ptr();
                emuella_j2k_file_icc_profiles_copy_data(profiles, index, to, capacity, none)
            };
            if needed > 0 {
                assert_eq!(copy(needed - 1), invalid);
            }
            assert_eq!(copy(needed + 1), EMUELLA_J2K_STATUS_OK);
            assert_eq!(data.pop(), Some(0xa5));
            seen.push((info.specification, info.color, data));
        }
        // What is past the end, and what has no handle or no output.
        assert_eq!(
            emuella_j2k_file_icc_profiles_info(profiles, count, &mut info, none),
            invalid
        );
        let mut byte = 0;
        assert_eq!(
            emuella_j2k_file_icc_profiles_copy_data(profiles, count, &mut byte, 1, none),
            invalid
        );
        assert_eq!(
            emuella_j2k_file_icc_profiles_count(ptr::null(), &mut count, none),
            invalid
        );
        assert_eq!(
            emuella_j2k_file_icc_profiles_count(profiles, ptr::null_mut(), none),
            invalid
        );
        emuella_j2k_file_icc_profiles_destroy(profiles);
        emuella_j2k_file_icc_profiles_destroy(ptr::null_mut());
    }
    Ok(seen)
}

#[test]
fn the_bytes_of_a_file_come_back() {
    let profile = described_icc_profile();
    let any = colored_file(FileFormat::Jph, FileColor::AnyIccProfile(&profile));
    assert_eq!(
        read(&any, None),
        Ok(vec![(0, EMUELLA_J2K_FILE_COLOR_ANY_ICC, profile.clone())])
    );
    let restricted = colored_file(FileFormat::Jp2, FileColor::RestrictedIccProfile(&profile));
    assert_eq!(
        read(&restricted, None),
        Ok(vec![(
            0,
            EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC,
            profile.clone()
        )])
    );
    // A file of an enumerated colour has none. With a second Colour Specification
    // box it has that one's, whatever its bytes are.
    let mut file = colored_file(FileFormat::Jp2, FileColor::Srgb);
    assert_eq!(read(&file, None), Ok(vec![]));
    let header = file.windows(4).position(|kind| kind == b"jp2h").unwrap() - 4;
    let length = u32::from_be_bytes(file[header..header + 4].try_into().unwrap());
    file[header..header + 4].copy_from_slice(&(length + 13).to_be_bytes());
    let end = header + length as usize;
    file.splice(end..end, *b"\0\0\0\x0dcolr\x02\0\0\x09\x08");
    assert_eq!(
        read(&file, None),
        Ok(vec![(1, EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC, vec![9, 8])])
    );
}

#[test]
fn a_reading_is_bounded_and_damage_is_refused() {
    let profile = described_icc_profile();
    let file = colored_file(FileFormat::Jph, FileColor::AnyIccProfile(&profile));
    let count = |limits: &EmuellaJ2kBoxLimitsV0| read(&file, Some(limits)).map(|read| read.len());
    let limited = Err([EMUELLA_J2K_STATUS_RESOURCE_LIMIT as u8, 0]);
    // The boxes that opening the same file counts, and the contents of the
    // signature, File Type and JP2 Header boxes: 4, 12, 8 + 14, and 8 + 3 before
    // the profile.
    let bytes = 4 + 12 + 22 + 11 + profile.len() as u64;
    assert_eq!(count(&box_limits_of(bytes, LEAST_BOXES)), Ok(1));
    assert_eq!(count(&box_limits_of(bytes - 1, LEAST_BOXES)), limited);
    assert_eq!(count(&box_limits_of(bytes, LEAST_BOXES - 1)), limited);
    let wrong = EmuellaJ2kBoxLimitsV0 {
        reserved: 1,
        ..box_limits_of(0, 0)
    };
    assert_eq!(
        count(&wrong),
        Err([EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0])
    );
    for length in 0..=file.len() {
        let expected = read_file_icc_profiles(&file[..length], &FileMetadataLimits::default())
            .map(|found| found.len())
            .map_err(|error| {
                let failure = AbiFailure::from(error);
                [failure.status as u8, failure.feature]
            });
        let found = read(&file[..length], None).map(|read| read.len());
        assert_eq!(found, expected, "{length} bytes");
    }
    // A raw codestream has no boxes.
    let start = file.windows(4).position(|kind| kind == b"jp2c").unwrap() + 4;
    assert_eq!(
        read(&file[start..], None),
        Err([
            EMUELLA_J2K_STATUS_UNSUPPORTED as u8,
            EMUELLA_J2K_FEATURE_INPUT_FORMAT
        ])
    );

    let mut source = general_source(&file);
    source.fail_reads = true;
    let descriptor = source_descriptor(&mut source);
    let mut profiles = ptr::dangling_mut();
    // SAFETY: The source is live for the call; the output is local storage.
    let status = unsafe {
        emuella_j2k_file_icc_profiles_read(&descriptor, ptr::null(), &mut profiles, ptr::null_mut())
    };
    assert_eq!(status, EMUELLA_J2K_STATUS_SOURCE_IO);
    assert!(profiles.is_null());
}
