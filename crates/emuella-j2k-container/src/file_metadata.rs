//! The boxes of a JP2 or JPH file that say something of the image beyond how
//! to show it: XML, UUID, UUID Info and Intellectual Property (ISO/IEC
//! 15444-1:2024 I.6 and I.7, PDF pages 181 to 183, retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`). Their payloads are carried as
//! given, borrowed when read, and never interpreted.

use crate::{
    BoxRecord, ContainerError, FourCc, boxes, checked_slice, invalid, parse_box_header,
    parse_structure, read_u16, read_u32,
};
use alloc::vec::Vec;

/// The most boxes that [`file_metadata_size`] admits, and that
/// [`FileMetadataLimits`] admits by default.
const MAX_BOXES: usize = 65_536;
/// The most bytes of contents that they admit, over all the boxes.
const MAX_BYTES: u64 = 256 << 20;

/// `VERS` and `FLAG` of a Data Entry URL box (Table I.25, PDF page 183).
const URL_VERSION_AND_FLAGS: u32 = 0;

/// One box of metadata in a JP2 or JPH file.
///
/// A payload is carried byte for byte. Nothing parses it or says that it is
/// valid, and no image needs it to be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileMetadata<'a> {
    /// An XML box (`xml `, I.7.1), which should hold a well-formed XML
    /// document.
    Xml(&'a [u8]),
    /// A UUID box (`uuid`, I.7.2).
    Uuid {
        /// The UUID that says what `data` is.
        id: [u8; 16],
        /// Information in the form that `id` stands for.
        data: &'a [u8],
    },
    /// A UUID Info box (`uinf`, I.7.3): where to learn more of some UUIDs.
    UuidInfo {
        /// At most 65535 UUIDs. They need not be of boxes in the file.
        ids: &'a [[u8; 16]],
        /// The URL, absolute or relative to the file, in ASCII without a NUL.
        url: &'a str,
    },
    /// An Intellectual Property box (`jp2i`, I.6). ISO/IEC 15444-1 reserves
    /// the format of its contents. At the top level it is of the whole file.
    IntellectualProperty(&'a [u8]),
}

/// Where in a file a metadata box is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileMetadataPlace {
    /// At the top level of the file.
    File,
    /// In the JP2 Header box.
    Jp2Header,
}

/// A metadata box that [`read_file_metadata`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileMetadataBox<'a> {
    /// Where the box is.
    pub place: FileMetadataPlace,
    /// What it holds, borrowed from the file.
    pub metadata: FileMetadata<'a>,
}

/// What a reading of metadata boxes may return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileMetadataLimits {
    /// The most metadata boxes. Defaults to 65536.
    pub max_boxes: usize,
    /// The most bytes in the contents of those boxes together. Defaults to
    /// 256 MiB.
    pub max_bytes: u64,
}

impl FileMetadataLimits {
    /// Returns these limits with `max_boxes` replaced.
    #[must_use]
    pub const fn with_max_boxes(mut self, max_boxes: usize) -> Self {
        self.max_boxes = max_boxes;
        self
    }

    /// Returns these limits with `max_bytes` replaced.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }
}

impl Default for FileMetadataLimits {
    fn default() -> Self {
        Self {
            max_boxes: MAX_BOXES,
            max_bytes: MAX_BYTES,
        }
    }
}

/// Why [`read_file_metadata`] returned nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileMetadataError {
    /// The boxes of the file, or the contents of one, are malformed.
    Container(ContainerError),
    /// The file has more than the limits admit.
    LimitExceeded {
        /// The field of [`FileMetadataLimits`].
        limit: &'static str,
        /// What the file had reached.
        requested: u64,
        /// The limit's value.
        maximum: u64,
    },
}

impl From<ContainerError> for FileMetadataError {
    fn from(error: ContainerError) -> Self {
        Self::Container(error)
    }
}

/// Read the metadata boxes at the top level and in the JP2 Header box of a JP2
/// or JPH file, in file order.
///
/// The limits hold before anything is stored, and no payload is copied. The
/// boxes of the file must be as [`crate::parse`] requires.
pub fn read_file_metadata<'a>(
    input: &'a [u8],
    limits: &FileMetadataLimits,
) -> Result<Vec<FileMetadataBox<'a>>, FileMetadataError> {
    let mut found = Found {
        input,
        limits,
        bytes: 0,
        boxes: Vec::new(),
    };
    let mut file_type = false;
    let mut offset = 0;
    while offset < input.len() {
        let record = parse_box_header(input, offset, input.len())?;
        offset += record.total_len;
        match record.box_type {
            boxes::FILE_TYPE => file_type = true,
            boxes::JP2_HEADER => {
                let end = record.end_offset()?;
                let mut child_offset = record.data_offset;
                while child_offset < end {
                    let child = parse_box_header(input, child_offset, end)?;
                    child_offset += child.total_len;
                    found.take(&child, FileMetadataPlace::Jp2Header, file_type)?;
                }
            }
            _ => found.take(&record, FileMetadataPlace::File, file_type)?,
        }
    }
    parse_structure(input, false)?;
    Ok(found.boxes)
}

/// The metadata boxes read so far, and what bounds them.
struct Found<'a, 'l> {
    input: &'a [u8],
    limits: &'l FileMetadataLimits,
    bytes: u64,
    boxes: Vec<FileMetadataBox<'a>>,
}

impl Found<'_, '_> {
    /// Take the box of `record` if it is one of metadata.
    fn take(
        &mut self,
        record: &BoxRecord,
        place: FileMetadataPlace,
        file_type: bool,
    ) -> Result<(), FileMetadataError> {
        if !matches!(
            record.box_type,
            boxes::XML | boxes::UUID | boxes::UUID_INFO | boxes::INTELLECTUAL_PROPERTY
        ) {
            return Ok(());
        }
        let refuse = |message| Err(invalid_box(record, message).into());
        if !file_type {
            return refuse("a metadata box must not come before the file type box");
        }
        if record.box_type == boxes::UUID_INFO && place != FileMetadataPlace::File {
            return refuse("a UUID Info box must be at the top level of the file");
        }
        check_limit(
            "max_boxes",
            self.boxes.len() as u64 + 1,
            self.limits.max_boxes as u64,
        )?;
        self.bytes = self.bytes.saturating_add(record.data_len as u64);
        check_limit("max_bytes", self.bytes, self.limits.max_bytes)?;
        let contents = checked_slice(self.input, record.data_offset, record.data_len)?;
        let metadata = match record.box_type {
            boxes::XML => FileMetadata::Xml(contents),
            boxes::INTELLECTUAL_PROPERTY => FileMetadata::IntellectualProperty(contents),
            boxes::UUID => {
                let Some((id, data)) = contents.split_first_chunk() else {
                    return refuse("a UUID box must hold a UUID of 16 bytes");
                };
                FileMetadata::Uuid { id: *id, data }
            }
            _ => parse_uuid_info(self.input, record)?,
        };
        self.boxes.push(FileMetadataBox { place, metadata });
        Ok(())
    }
}

pub(crate) fn check_limit(
    limit: &'static str,
    requested: u64,
    maximum: u64,
) -> Result<(), FileMetadataError> {
    if requested <= maximum {
        return Ok(());
    }
    Err(FileMetadataError::LimitExceeded {
        limit,
        requested,
        maximum,
    })
}

fn invalid_box(record: &BoxRecord, message: &'static str) -> ContainerError {
    invalid(Some(record.header_offset), Some(record.box_type), message)
}

/// Read a UUID Info box: a UUID List box and then a Data Entry URL box
/// (Figure I.20, PDF page 182). Boxes of other types are skipped, as I.8 (PDF
/// page 184) asks of any box that a reader does not know.
fn parse_uuid_info<'a>(input: &'a [u8], record: &BoxRecord) -> crate::Result<FileMetadata<'a>> {
    let end = record.end_offset()?;
    let mut offset = record.data_offset;
    let mut ids = None;
    let mut url = None;
    while offset < end {
        let child = parse_box_header(input, offset, end)?;
        offset += child.total_len;
        match child.box_type {
            boxes::UUID_LIST if ids.is_none() => ids = Some(parse_uuid_list(input, &child)?),
            boxes::DATA_ENTRY_URL if ids.is_some() && url.is_none() => {
                url = Some(parse_url(input, &child)?);
            }
            boxes::UUID_LIST | boxes::DATA_ENTRY_URL => {
                return Err(invalid_box(
                    &child,
                    "a UUID Info box must hold one UUID List box and then one Data Entry URL box",
                ));
            }
            _ => {}
        }
    }
    match (ids, url) {
        (Some(ids), Some(url)) => Ok(FileMetadata::UuidInfo { ids, url }),
        _ => Err(invalid_box(
            record,
            "a UUID Info box must hold a UUID List box and a Data Entry URL box",
        )),
    }
}

/// Read `NU` and as many UUIDs (I.7.3.1, PDF page 183).
fn parse_uuid_list<'a>(input: &'a [u8], record: &BoxRecord) -> crate::Result<&'a [[u8; 16]]> {
    let contents = checked_slice(input, record.data_offset, record.data_len)?;
    let malformed = || invalid_box(record, "a UUID List box must hold as many UUIDs as it says");
    let count = if contents.len() < 2 {
        return Err(malformed());
    } else {
        usize::from(read_u16(input, record.data_offset)?)
    };
    match contents[2..].as_chunks() {
        (ids, []) if ids.len() == count => Ok(ids),
        _ => Err(malformed()),
    }
}

/// Read `VERS`, `FLAG` and `LOC` (I.7.3.2, PDF page 183).
pub(crate) fn parse_url<'a>(input: &'a [u8], record: &BoxRecord) -> crate::Result<&'a str> {
    let contents = checked_slice(input, record.data_offset, record.data_len)?;
    if contents.len() < 4 || read_u32(input, record.data_offset)? != URL_VERSION_AND_FLAGS {
        return Err(invalid_box(
            record,
            "the version and flags of a Data Entry URL box must be zero",
        ));
    }
    contents[4..]
        .split_last()
        .filter(|(end, _)| **end == 0)
        .and_then(|(_, url)| core::str::from_utf8(url).ok())
        .filter(|url| is_url_text(url))
        .ok_or_else(|| {
            invalid_box(
                record,
                "the location of a Data Entry URL box must be ASCII, and end at its first NUL",
            )
        })
}

/// Whether `LOC` can hold `url`: ISO/IEC 646 characters, ended by a NUL.
fn is_url_text(url: &str) -> bool {
    url.bytes().all(|byte| (1..0x80).contains(&byte))
}

impl FileMetadata<'_> {
    /// The bytes of the box's contents, or why no box can hold them.
    fn contents_len(&self) -> Result<u64, &'static str> {
        match self {
            Self::Xml(data) | Self::IntellectualProperty(data) => Ok(data.len() as u64),
            Self::Uuid { data, .. } => Ok(16 + data.len() as u64),
            Self::UuidInfo { ids, url } => {
                if ids.len() > usize::from(u16::MAX) {
                    return Err("a UUID Info box lists at most 65535 UUIDs");
                }
                if !is_url_text(url) {
                    return Err("a URL must be ASCII without a NUL, percent-encoded if need be");
                }
                Ok((8 + uuid_list_len(ids) + 8) as u64 + 5 + url.len() as u64)
            }
        }
    }

    fn box_type(&self) -> FourCc {
        match self {
            Self::Xml(_) => boxes::XML,
            Self::Uuid { .. } => boxes::UUID,
            Self::UuidInfo { .. } => boxes::UUID_INFO,
            Self::IntellectualProperty(_) => boxes::INTELLECTUAL_PROPERTY,
        }
    }
}

/// The contents of a UUID List box of these.
fn uuid_list_len(ids: &[[u8; 16]]) -> usize {
    2 + 16 * ids.len()
}

/// The bytes that [`write_file_metadata`] appends for these boxes, or why it
/// must not be asked to: a box that cannot hold what it is given, more than
/// 65536 boxes, or more than 256 MiB in their contents together.
pub fn file_metadata_size(metadata: &[FileMetadata<'_>]) -> Result<usize, &'static str> {
    if metadata.len() > MAX_BOXES {
        return Err("a file is given at most 65536 metadata boxes");
    }
    let mut contents = 0_u64;
    for each in metadata {
        contents = contents.saturating_add(each.contents_len()?);
        if contents > MAX_BYTES {
            return Err("metadata boxes are given at most 256 MiB of contents together");
        }
    }
    // Both terms are far below 2^32, so LBox holds every length.
    Ok(contents as usize + 8 * metadata.len())
}

/// Append metadata boxes that [`file_metadata_size`] has admitted, in the
/// order given.
pub fn write_file_metadata(output: &mut Vec<u8>, metadata: &[FileMetadata<'_>]) {
    for each in metadata {
        let contents = each.contents_len().unwrap_or(0) as usize;
        write_header(output, each.box_type(), contents);
        match each {
            FileMetadata::Xml(data) | FileMetadata::IntellectualProperty(data) => {
                output.extend_from_slice(data);
            }
            FileMetadata::Uuid { id, data } => {
                output.extend_from_slice(id);
                output.extend_from_slice(data);
            }
            FileMetadata::UuidInfo { ids, url } => {
                write_header(output, boxes::UUID_LIST, uuid_list_len(ids));
                output.extend_from_slice(&(ids.len() as u16).to_be_bytes());
                output.extend_from_slice(ids.as_flattened());
                write_header(output, boxes::DATA_ENTRY_URL, 5 + url.len());
                output.extend_from_slice(&URL_VERSION_AND_FLAGS.to_be_bytes());
                output.extend_from_slice(url.as_bytes());
                output.push(0);
            }
        }
    }
}

/// Append the header of a box with `contents` bytes, fewer than 2^32 - 8.
fn write_header(output: &mut Vec<u8>, box_type: FourCc, contents: usize) {
    output.extend_from_slice(&(contents as u32 + 8).to_be_bytes());
    output.extend_from_slice(&box_type.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// The least that is refused and the most that is admitted, of what is
    /// counted over all the boxes. Both boxes borrow one half.
    #[test]
    fn the_boxes_of_a_file_are_bounded_together() {
        let half = vec![0; (MAX_BYTES / 2) as usize];
        let boxes = [
            FileMetadata::Xml(&half),
            FileMetadata::Uuid {
                id: [0; 16],
                data: &half[16..],
            },
        ];
        assert_eq!(file_metadata_size(&boxes), Ok(MAX_BYTES as usize + 16));
        let boxes = [boxes[0], boxes[1], FileMetadata::IntellectualProperty(&[0])];
        assert!(file_metadata_size(&boxes).is_err());

        let boxes = vec![FileMetadata::Xml(&[]); MAX_BOXES + 1];
        assert_eq!(file_metadata_size(&boxes[1..]), Ok(8 * MAX_BOXES));
        assert!(file_metadata_size(&boxes).is_err());
    }

    /// What is written has the size given.
    #[test]
    fn a_size_is_that_of_what_is_written() {
        let ids = [[1; 16], [2; 16], [3; 16]];
        let boxes = [
            FileMetadata::UuidInfo { ids: &[], url: "" },
            FileMetadata::UuidInfo {
                ids: &ids,
                url: "a/b",
            },
            FileMetadata::Uuid {
                id: [4; 16],
                data: &[5],
            },
            FileMetadata::IntellectualProperty(&[6, 7]),
        ];
        for count in 0..=boxes.len() {
            let mut output = Vec::new();
            write_file_metadata(&mut output, &boxes[..count]);
            assert_eq!(file_metadata_size(&boxes[..count]), Ok(output.len()));
        }
    }
}
