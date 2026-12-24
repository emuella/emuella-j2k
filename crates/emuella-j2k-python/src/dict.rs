//! Dictionaries and lists of what the facade describes, and copies of bytes.

use emuella_j2k_core::J2kError as CodecError;
use pyo3::exceptions::PyMemoryError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyList};

use crate::general::codec_error;

/// A dictionary of these keys and values.
macro_rules! dict {
    ($py:expr, { $($key:literal: $value:expr),* $(,)? }) => {{
        let dict = PyDict::new($py);
        $(dict.set_item($key, $value)?;)*
        dict
    }};
}

/// Each of `items` as `describe` has it.
pub(crate) fn list<'py, T>(
    py: Python<'py>,
    items: impl IntoIterator<Item = T>,
    describe: impl Fn(T) -> PyResult<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for item in items {
        list.append(describe(item)?)?;
    }
    Ok(list)
}

/// `bytes` of `length`, zeros until `fill` writes them. `AllocationFailedError` is
/// for those that Python has no storage for.
pub(crate) fn filled(
    py: Python<'_>,
    length: usize,
    fill: impl FnOnce(&mut [u8]),
) -> PyResult<Bound<'_, PyBytes>> {
    let made = PyBytes::new_with(py, length, |bytes| {
        fill(bytes);
        Ok(())
    });
    made.map_err(|error| {
        if error.is_instance_of::<PyMemoryError>(py) {
            codec_error(py, no_storage(length))
        } else {
            error
        }
    })
}

/// A copy of `bytes` for Python, as [`filled`] makes it.
pub(crate) fn copied<'py>(py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyBytes>> {
    filled(py, bytes.len(), |copy| copy.copy_from_slice(bytes))
}

/// A copy of the caller's `bytes` to keep.
pub(crate) fn kept(bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .map_err(|_| no_storage(bytes.len()))?;
    copy.extend_from_slice(bytes);
    Ok(copy)
}

/// The failure to have storage for `length` bytes.
pub(crate) fn no_storage(length: usize) -> CodecError {
    CodecError::AllocationFailed {
        bytes: Some(length as u64),
    }
}

pub(crate) use dict;
