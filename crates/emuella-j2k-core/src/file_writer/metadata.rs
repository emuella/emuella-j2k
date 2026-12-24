//! Reading back the metadata boxes and ICC profiles that the writer writes.

use crate::*;
use alloc::vec::Vec;

/// Read the XML, UUID, UUID Info and Intellectual Property boxes of a JP2 or
/// JPH file, in the order that the file has them.
///
/// Those at the top level and in the JP2 Header box are returned, before and
/// after the codestream, and [`FileMetadataBox::place`] says which they are.
/// Every payload borrows from `input`, and none is parsed. No codestream is.
///
/// ```
/// use emuella_j2k_core::{
///     FileColor, FileFormat, FileMetadata, FileMetadataLimits, FileWriteOptions,
///     GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode_general,
///     read_file_metadata, wrap_codestream,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// let metadata = [FileMetadata::Xml(b"<note>Four samples</note>")];
/// let options =
///     FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale).with_metadata(&metadata);
/// let file = wrap_codestream(&codestream, &options)?;
///
/// let read = read_file_metadata(&file, &FileMetadataLimits::default())?;
/// assert_eq!(read[0].metadata, metadata[0]);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::LimitExceeded`], naming the field of [`FileMetadataLimits`],
/// before more is stored than that admits. [`J2kError::Unsupported`] for a raw
/// codestream, which has no boxes, and for a file of the JPEG 2000 family whose
/// File Type box names neither JP2 nor JPH. [`J2kError::TruncatedInput`] or
/// [`J2kError::InvalidInput`] for a file whose boxes [`inspect`] would refuse,
/// for a metadata box before the File Type box, for a UUID box without a whole
/// UUID, and for a UUID Info box that is in the JP2 Header box or malformed. One
/// such box refuses the whole reading.
///
/// Input that has no boxes and is not a raw codestream is not told from a
/// damaged file. It is [`J2kError::TruncatedInput`] where it is shorter than a
/// box header, or than the box length that its first bytes read as, and
/// [`J2kError::InvalidInput`] otherwise. A sound first box makes no difference
/// where what follows it is cut short: that is [`J2kError::TruncatedInput`] too,
/// whatever the boxes before it lack.
pub fn read_file_metadata<'a>(
    input: &'a [u8],
    limits: &FileMetadataLimits,
) -> Result<Vec<FileMetadataBox<'a>>> {
    require_boxes(input, "a raw codestream has no boxes to read metadata from")?;
    container::read_file_metadata(input, limits).map_err(refusal)
}

/// Read the ICC profiles in the Colour Specification boxes of a JP2 or JPH file,
/// in the order that the file has them.
///
/// Every profile borrows from `input`, as the file has it. None is parsed, so one
/// that is damaged, or that no rendering takes, is returned too. The list is empty
/// for a file whose colour is not given by a profile. [`FileMetadataLimits`] bounds
/// the boxes that have a profile, and the bytes of their contents. The first Colour
/// Specification box says what the colour is, and is the one that
/// [`inspect_file_color`] describes.
///
/// ```
/// use emuella_j2k_core::{FileMetadataLimits, read_file_icc_profiles};
///
/// # let component = emuella_j2k_core::GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// # let image =
/// #     emuella_j2k_core::GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// # let codestream = emuella_j2k_core::encode_general(&image, &Default::default())?;
/// # let grey = emuella_j2k_core::FileWriteOptions::new(
/// #     emuella_j2k_core::FileFormat::Jp2,
/// #     emuella_j2k_core::FileColor::Grayscale,
/// # );
/// # let file = emuella_j2k_core::wrap_codestream(&codestream, &grey)?;
/// for found in read_file_icc_profiles(&file, &FileMetadataLimits::default())? {
///     println!("box {}: {} bytes", found.specification, found.profile.len());
/// }
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// [`J2kError::LimitExceeded`], naming the field of [`FileMetadataLimits`],
/// before more is stored than that admits. [`J2kError::Unsupported`] for a raw
/// codestream, which has no boxes, and for a file of the JPEG 2000 family whose
/// File Type box names neither JP2 nor JPH: [`read_jpx`] gives the profiles of a
/// JPX file. [`J2kError::TruncatedInput`] or [`J2kError::InvalidInput`] for a file
/// whose boxes [`inspect`] would refuse, as [`read_file_metadata`] tells them apart.
pub fn read_file_icc_profiles<'a>(
    input: &'a [u8],
    limits: &FileMetadataLimits,
) -> Result<Vec<FileIccProfile<'a>>> {
    require_boxes(
        input,
        "a raw codestream has no boxes to read ICC profiles from",
    )?;
    container::read_file_icc_profiles(input, limits).map_err(refusal)
}

fn require_boxes(input: &[u8], message: &'static str) -> Result<()> {
    if input.starts_with(&[0xff, 0x4f]) {
        return Err(unsupported(UnsupportedFeature::InputFormat, message));
    }
    Ok(())
}

fn refusal(error: container::FileMetadataError) -> J2kError {
    match error {
        container::FileMetadataError::LimitExceeded {
            limit,
            requested,
            maximum,
        } => J2kError::LimitExceeded {
            limit,
            requested,
            maximum,
        },
        container::FileMetadataError::Container(error) => map_container_error(error),
        _ => J2kError::InternalInvariant {
            message: "an unknown error of reading the boxes of a file".into(),
        },
    }
}
