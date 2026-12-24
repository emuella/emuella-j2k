//! The ICC profiles in the Colour Specification boxes of a JP2 or JPH file
//! (ISO/IEC 15444-1:2024 I.5.3.3, and ISO/IEC 15444-15:2019 D.4 for one that
//! is not restricted), borrowed as the file has them and never interpreted.

use crate::file_metadata::check_limit;
use crate::{
    ColorSpecificationMethod, FileMetadataError, FileMetadataLimits, boxes, checked_slice,
    parse_box_header, parse_color_specification, parse_structure,
};
use alloc::vec::Vec;

/// The bytes of a Colour Specification box before its profile: `METH`, `PREC`
/// and `APPROX`.
const FIELDS: usize = 3;

/// The ICC profile of one Colour Specification box in the JP2 Header box of a
/// JP2 or JPH file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileIccProfile<'a> {
    /// Which Colour Specification box of the JP2 Header box holds it, from 0,
    /// counting those without a profile. A reader of Part 1 uses the first and
    /// ignores the others.
    pub specification: usize,
    /// Whether the file says that this is a restricted ICC profile. Otherwise
    /// it is any ICC profile, which a JPH file may hold. Nothing checks which
    /// it is.
    pub restricted: bool,
    /// The contents of the box after its method, precedence and approximation,
    /// borrowed from the file. Nothing checks that they are a profile, and they
    /// may be empty.
    pub profile: &'a [u8],
}

/// Read the ICC profiles of a JP2 or JPH file, in file order.
///
/// `max_boxes` counts the boxes that have a profile, and `max_bytes` their
/// contents. The limits hold before anything is stored, and no profile is
/// copied. The boxes of the file must be as [`crate::parse`] requires.
pub fn read_file_icc_profiles<'a>(
    input: &'a [u8],
    limits: &FileMetadataLimits,
) -> Result<Vec<FileIccProfile<'a>>, FileMetadataError> {
    let mut found = Vec::new();
    let mut bytes = 0_u64;
    let mut specification = 0;
    let mut offset = 0;
    while offset < input.len() {
        let record = parse_box_header(input, offset, input.len())?;
        offset += record.total_len;
        if record.box_type != boxes::JP2_HEADER {
            continue;
        }
        let end = record.end_offset()?;
        let mut child_offset = record.data_offset;
        while child_offset < end {
            let child = parse_box_header(input, child_offset, end)?;
            child_offset += child.total_len;
            if child.box_type != boxes::COLOR_SPECIFICATION {
                continue;
            }
            let restricted = match parse_color_specification(input, &child)?.method {
                ColorSpecificationMethod::RestrictedIccProfile => Some(true),
                ColorSpecificationMethod::AnyIccProfile => Some(false),
                _ => None,
            };
            if let Some(restricted) = restricted {
                check_limit("max_boxes", found.len() as u64 + 1, limits.max_boxes as u64)?;
                bytes = bytes.saturating_add(child.data_len as u64);
                check_limit("max_bytes", bytes, limits.max_bytes)?;
                let contents = checked_slice(input, child.data_offset, child.data_len)?;
                found.push(FileIccProfile {
                    specification,
                    restricted,
                    profile: &contents[FIELDS..],
                });
            }
            specification += 1;
        }
    }
    parse_structure(input, false)?;
    Ok(found)
}
