//! Dictionaries and lists of what the facade describes.

use pyo3::prelude::*;
use pyo3::types::PyList;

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

pub(crate) use dict;
