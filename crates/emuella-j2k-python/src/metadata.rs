//! The metadata boxes and ICC profiles of a file for Python, whose bytes are given or read as
//! they are needed.
//!
//! The facade finds the boxes and checks them; this module owns only their
//! spelling, which is the one that `FileOptions` takes.

use emuella_j2k_core::{
    FileIccProfile, FileMetadata, FileMetadataBox, FileMetadataLimits, FileMetadataPlace,
    read_file_icc_profiles as read_profiles, read_file_metadata as read,
    read_source_file_icc_profiles as read_source_profiles,
    read_source_file_metadata as read_source,
};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use crate::dict::copied;
use crate::general::{codec_error, internal};
use crate::source::Source;

/// Register the metadata functions on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(read_file_metadata, module)?)?;
    module.add_function(wrap_pyfunction!(read_source_file_metadata, module)?)?;
    module.add_function(wrap_pyfunction!(read_file_icc_profiles, module)?)?;
    module.add_function(wrap_pyfunction!(read_source_file_icc_profiles, module)?)
}

/// The limits on the number of boxes and the bytes of their contents.
pub(crate) fn box_limits(max_boxes: Option<usize>, max_bytes: Option<u64>) -> FileMetadataLimits {
    let mut limits = FileMetadataLimits::default();
    if let Some(boxes) = max_boxes {
        limits = limits.with_max_boxes(boxes);
    }
    if let Some(bytes) = max_bytes {
        limits = limits.with_max_bytes(bytes);
    }
    limits
}

/// Read the XML, UUID, UUID Info and Intellectual Property boxes of a JP2 or
/// JPH file, in the file's order, without its codestream.
///
/// Each is a dictionary. `place` is `"file"`, or `"jp2_header"` for a box in
/// the JP2 Header box. `box` is a tuple as the `metadata` of `FileOptions`
/// takes it, with contents and UUIDs as `bytes`.
#[pyfunction]
#[pyo3(signature = (data, *, max_boxes=None, max_bytes=None))]
fn read_file_metadata<'py>(
    py: Python<'py>,
    data: &[u8],
    max_boxes: Option<usize>,
    max_bytes: Option<u64>,
) -> PyResult<Bound<'py, PyList>> {
    let limits = box_limits(max_boxes, max_bytes);
    let boxes = py
        .detach(|| read(data, &limits))
        .map_err(|error| codec_error(py, error))?;
    metadata_list(py, &boxes)
}

/// `read_file_metadata` of a file that is a path, or a binary file object with
/// `seek`, `tell` and `read`, without reading its codestream or any other box
/// that is not needed. `max_boxes` counts the file's boxes, those in its JP2
/// Header box and its compatible brands, whether or not they are returned.
#[pyfunction]
#[pyo3(signature = (source, *, max_boxes=None, max_bytes=None))]
fn read_source_file_metadata<'py>(
    py: Python<'py>,
    source: &Bound<'py, PyAny>,
    max_boxes: Option<usize>,
    max_bytes: Option<u64>,
) -> PyResult<Bound<'py, PyList>> {
    let limits = box_limits(max_boxes, max_bytes);
    let source = Source::open(source)?;
    let _request = source.request();
    let metadata = py
        .detach(|| read_source(&source, &limits))
        .map_err(|error| source.error(py, error))?;
    let boxes = py
        .detach(|| metadata.boxes())
        .map_err(|error| codec_error(py, error))?;
    metadata_list(py, &boxes)
}

fn metadata_list<'py>(
    py: Python<'py>,
    boxes: &[FileMetadataBox<'_>],
) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for found in boxes {
        list.append(metadata_box(py, found)?)?;
    }
    Ok(list)
}

fn metadata_box<'py>(py: Python<'py>, found: &FileMetadataBox<'_>) -> PyResult<Bound<'py, PyDict>> {
    let place = match found.place {
        FileMetadataPlace::File => "file",
        FileMetadataPlace::Jp2Header => "jp2_header",
        _ => return Err(internal("the facade found metadata in an unknown place")),
    };
    let contents = |bytes: &[u8]| copied(py, bytes);
    let metadata = match found.metadata {
        FileMetadata::Xml(document) => ("xml", contents(document)?).into_pyobject(py)?.into_any(),
        FileMetadata::Uuid { id, data } => ("uuid", contents(&id)?, contents(data)?)
            .into_pyobject(py)?
            .into_any(),
        FileMetadata::UuidInfo { ids, url } => {
            let ids: Vec<_> = ids.iter().map(|id| contents(id)).collect::<PyResult<_>>()?;
            ("uuid_info", ids, url).into_pyobject(py)?.into_any()
        }
        FileMetadata::IntellectualProperty(data) => ("intellectual_property", contents(data)?)
            .into_pyobject(py)?
            .into_any(),
        _ => return Err(internal("the facade found metadata of an unknown kind")),
    };
    let dict = PyDict::new(py);
    dict.set_item("place", place)?;
    dict.set_item("box", metadata)?;
    Ok(dict)
}

/// Read the ICC profiles in the Colour Specification boxes of a JP2 or JPH
/// file, in the file's order, without its codestream.
///
/// Each is a dictionary. `profile` is the profile's `bytes` as the file has
/// them, which nothing here parses, and `method` is `"restricted_icc"` or
/// `"any_icc"`, as the file says: the two are a `color` that `FileOptions`
/// takes. `specification` is the box among the Colour Specification boxes, from
/// zero, counting those without a profile. The first says what the colour of the
/// file is, and a reader of Part 1 ignores the others.
#[pyfunction]
#[pyo3(signature = (data, *, max_boxes=None, max_bytes=None))]
fn read_file_icc_profiles<'py>(
    py: Python<'py>,
    data: &[u8],
    max_boxes: Option<usize>,
    max_bytes: Option<u64>,
) -> PyResult<Bound<'py, PyList>> {
    let limits = box_limits(max_boxes, max_bytes);
    let profiles = py
        .detach(|| read_profiles(data, &limits))
        .map_err(|error| codec_error(py, error))?;
    profile_list(py, &profiles)
}

/// `read_file_icc_profiles` of a file that is a path, or a binary file object
/// with `seek`, `tell` and `read`, without reading its codestream or any other
/// box that is not needed. `max_boxes` counts what `read_source_file_metadata`
/// counts, and `max_bytes` the bytes of the signature, File Type and JP2 Header
/// boxes.
#[pyfunction]
#[pyo3(signature = (source, *, max_boxes=None, max_bytes=None))]
fn read_source_file_icc_profiles<'py>(
    py: Python<'py>,
    source: &Bound<'py, PyAny>,
    max_boxes: Option<usize>,
    max_bytes: Option<u64>,
) -> PyResult<Bound<'py, PyList>> {
    let limits = box_limits(max_boxes, max_bytes);
    let source = Source::open(source)?;
    let _request = source.request();
    let read = py
        .detach(|| read_source_profiles(&source, &limits))
        .map_err(|error| source.error(py, error))?;
    let profiles = py
        .detach(|| read.profiles())
        .map_err(|error| codec_error(py, error))?;
    profile_list(py, &profiles)
}

fn profile_list<'py>(
    py: Python<'py>,
    profiles: &[FileIccProfile<'_>],
) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for found in profiles {
        let method = if found.restricted {
            "restricted_icc"
        } else {
            "any_icc"
        };
        let dict = PyDict::new(py);
        dict.set_item("specification", found.specification)?;
        dict.set_item("method", method)?;
        dict.set_item("profile", copied(py, found.profile)?)?;
        list.append(dict)?;
    }
    Ok(list)
}
