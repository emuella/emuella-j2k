//! ICC profiles for Python: what a profile's header says, and the conversion of
//! device values to sRGB, linear sRGB or XYZ.
//!
//! Every number comes from `emuella-j2k-icc`. This module checks the shape,
//! type and range of the values that it passes on, and works through an array in
//! parts, without the interpreter's lock, so that a signal can end a long one.

use emuella_j2k_icc::{
    ColourSpace, DeviceClass, Error, Pcs, PcsColour, Profile, RenderingIntent, Transform,
};
use numpy::{IntoPyArray, PyArray1, PyArrayMethods, PyUntypedArray, PyUntypedArrayMethods};
use pyo3::exceptions::{PyMemoryError, PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

use crate::dict::{dict, kept, no_storage};
use crate::encode::parameters::{choice, refused};
use crate::general::{codec_error, internal, malformed, unsupported};

/// The grid points that one part of an array may read: evaluating a lookup table
/// reads up to two to the power of its channels for each colour.
const PART: usize = 1 << 20;

/// Register the profile class on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<IccProfile>()
}

type Convert = fn(PcsColour) -> [f64; 3];

const OUTPUTS: [(&str, Convert); 3] = [
    ("srgb", PcsColour::to_srgb),
    ("linear_srgb", PcsColour::to_linear_srgb),
    ("xyz", PcsColour::to_xyz),
];

const INTENTS: [(&str, RenderingIntent); 4] = [
    ("perceptual", RenderingIntent::Perceptual),
    (
        "media_relative_colorimetric",
        RenderingIntent::MediaRelativeColorimetric,
    ),
    ("saturation", RenderingIntent::Saturation),
    (
        "icc_absolute_colorimetric",
        RenderingIntent::IccAbsoluteColorimetric,
    ),
];

/// An ICC profile of version 2 or 4, given as `bytes`, which converts colours of
/// its device to sRGB, linear sRGB or XYZ.
///
/// The header and the table of tags are checked here, and the tags that a
/// conversion needs when it is asked for. `InvalidInputError` is for a damaged
/// profile and one that lacks a tag, and `UnsupportedError` for one that is not
/// converted. Threads may share a profile.
#[pyclass(frozen, module = "emuella_j2k")]
struct IccProfile {
    bytes: Vec<u8>,
}

#[pymethods]
impl IccProfile {
    #[new]
    fn new(py: Python<'_>, data: &[u8]) -> PyResult<Self> {
        let bytes = kept(data).map_err(|error| codec_error(py, error))?;
        Profile::parse(&bytes).map_err(|error| icc_error(py, error))?;
        Ok(Self { bytes })
    }

    /// What the header says, as a dictionary:
    ///
    /// - `version`: a tuple of the major and minor versions and the bug fix;
    /// - `device_class`: `"input"`, `"display"`, `"output"` or `"color_space"`;
    /// - `color_space`: that of the device, such as `"rgb"`, `"grayscale"` or
    ///   `"cmyk"`; `"n_color"` is one named by its number of channels alone;
    /// - `channels`: the numbers in each of its colours, 1 to 15;
    /// - `pcs`: the space in which the profile gives colours, `"xyz"` or `"lab"`;
    /// - `rendering_intent`: the intent that the profile names, which `convert`
    ///   does not use unless it is asked to.
    #[getter]
    fn info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let header = *self.profile(py)?.header();
        let version = header.version;
        let intent = INTENTS
            .iter()
            .find(|(_, intent)| *intent == header.rendering_intent)
            .map(|(name, _)| *name);
        Ok(dict!(py, {
            "version": (version.major, version.minor, version.bug_fix),
            "device_class": class_name(header.class),
            "color_space": space_name(header.colour_space),
            "channels": header.colour_space.channels(),
            "pcs": match header.pcs {
                Pcs::Xyz => "xyz",
                Pcs::Lab => "lab",
            },
            "rendering_intent": intent,
        }))
    }

    /// Convert one colour or an array of them.
    ///
    /// `colors` is one colour as a list or tuple of numbers, which gives a tuple
    /// of three, or a numpy array of float16, float32 or float64 whose last
    /// dimension is the channels, which gives a float64 array of the same shape
    /// but for a last dimension of 3. Each number is 0 to 1, in the order of the
    /// device's channels, and another is refused rather than clipped.
    ///
    /// - `output`: `"srgb"` (default), whose red, green and blue are clipped to 0
    ///   to 1 and encoded; `"linear_srgb"`, which is neither; or `"xyz"`, relative
    ///   to D50 with a Y of 1 for white, which is not clipped either.
    /// - `intent`: `"perceptual"` (default), `"media_relative_colorimetric"`,
    ///   `"saturation"` or `"icc_absolute_colorimetric"`.
    /// - `black_point_compensation`: whether to map the profile's black to that of
    ///   the output.
    ///
    /// The colours are copied first, and converted without the interpreter's
    /// lock. A signal, such as an interrupt from the keyboard, ends the work.
    #[pyo3(signature = (colors, output="srgb", *, intent="perceptual",
        black_point_compensation=false))]
    fn convert<'py>(
        &self,
        py: Python<'py>,
        colors: &Bound<'py, PyAny>,
        output: &str,
        intent: &str,
        black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let output = choice("output", output, &OUTPUTS)?;
        let intent = choice("intent", intent, &INTENTS)?;
        let profile = self.profile(py)?;
        let transform = py
            .detach(|| {
                if black_point_compensation {
                    profile.transform_with_black_point_compensation(intent)
                } else {
                    profile.transform(intent)
                }
            })
            .map_err(|error| icc_error(py, error))?;
        match one_color(colors)? {
            Some(device) => {
                let channels = transform.inputs();
                if device.len() != channels {
                    return Err(refused(
                        "colors",
                        &format!("a color of this profile has {channels} numbers"),
                    ));
                }
                let converted = converted(py, &transform, output, &device, &[channels])?;
                Ok(PyTuple::new(py, converted)?.into_any())
            }
            None => array(py, &transform, output, colors),
        }
    }
}

impl IccProfile {
    /// The profile, whose bytes `new` has parsed before.
    fn profile(&self, py: Python<'_>) -> PyResult<Profile<'_>> {
        Profile::parse(&self.bytes).map_err(|error| icc_error(py, error))
    }
}

/// The numbers of a list or tuple, or `None` for anything else.
fn one_color(colors: &Bound<'_, PyAny>) -> PyResult<Option<Vec<f64>>> {
    let items = if let Ok(list) = colors.cast::<PyList>() {
        list.to_tuple()
    } else if let Ok(tuple) = colors.cast::<PyTuple>() {
        tuple.clone()
    } else {
        return Ok(None);
    };
    // More than any profile has is refused by its number, not read.
    let items = items.iter().take(16).enumerate();
    items
        .map(|(channel, item)| {
            item.extract::<f64>().map_err(|error| {
                let py = item.py();
                if error.is_instance_of::<PyTypeError>(py)
                    || error.is_instance_of::<PyValueError>(py)
                    || error.is_instance_of::<PyOverflowError>(py)
                {
                    refused("colors", &format!("channel {channel} is not a number"))
                } else {
                    error
                }
            })
        })
        .collect::<PyResult<_>>()
        .map(Some)
}

/// Convert the colours of a numpy array.
fn array<'py>(
    py: Python<'py>,
    transform: &Transform<'_>,
    output: Convert,
    colors: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    // Raises here, where the type check would panic, if there is no numpy.
    let numpy = py.import("numpy")?;
    let Ok(given) = colors.cast::<PyUntypedArray>() else {
        return Err(refused(
            "colors",
            "it is neither a list or tuple of numbers nor a numpy array",
        ));
    };
    let dtype = given.dtype();
    let kind: char = dtype.getattr("kind")?.extract()?;
    let size: usize = dtype.getattr("itemsize")?.extract()?;
    if kind != 'f' || size > size_of::<f64>() {
        return Err(refused(
            "colors",
            &format!(
                "an array of {dtype}; it takes float16, float32 and float64 of 0 to 1, so divide \
                 integer samples by the greatest that they can be"
            ),
        ));
    }
    // Checked here so that a wrong shape costs nothing, and again below, since
    // another thread may change the shape of the array before it is copied.
    // numpy frees the old shape then, so nothing may borrow it for longer.
    let dimensions = given.shape().to_vec();
    let shape = result_shape(py, transform, &dimensions)?;
    if dimensions.contains(&0) {
        // There is nothing to copy, and numpy before 1.23 has no storage for
        // a copy whose other dimensions are large.
        return in_shape(py, Vec::new(), shape);
    }
    // A copy that no other thread can write to, in order and in this
    // processor's byte order.
    let options = dict!(py, {"dtype": "float64", "order": "C", "copy": true});
    let copy = numpy
        .call_method("array", (colors,), Some(&options))
        .map_err(|error| {
            if error.is_instance_of::<PyMemoryError>(py) {
                codec_error(py, no_storage(given.len().saturating_mul(size_of::<f64>())))
            } else {
                error
            }
        })?;
    let dimensions = copy.cast::<PyUntypedArray>()?.shape().to_vec();
    let shape = result_shape(py, transform, &dimensions)?;
    let copy = copy
        .call_method0("ravel")?
        .cast_into::<PyArray1<f64>>()?
        .readonly();
    let converted = converted(py, transform, output, copy.as_slice()?, &dimensions)?;
    in_shape(py, converted, shape)
}

/// An array of the shape `shape` with `numbers` in it.
fn in_shape(py: Python<'_>, numbers: Vec<f64>, shape: Vec<usize>) -> PyResult<Bound<'_, PyAny>> {
    numbers
        .into_pyarray(py)
        .call_method1("reshape", (PyTuple::new(py, shape)?,))
}

/// The shape of the result for colours of the shape `dimensions`, if they have
/// the channels of the profile, and if numpy can have an array of the size of
/// the copy and of the result.
fn result_shape(
    py: Python<'_>,
    transform: &Transform<'_>,
    dimensions: &[usize],
) -> PyResult<Vec<usize>> {
    let channels = transform.inputs();
    let mut shape = dimensions.to_vec();
    match shape.last_mut() {
        Some(last) if *last == channels => *last = 3,
        _ => {
            return Err(refused(
                "colors",
                &format!(
                    "the last dimension of the array must be the {channels} channels of the \
                     profile, and its shape is {}",
                    PyTuple::new(py, dimensions)?
                ),
            ));
        }
    }
    // numpy leaves out the dimensions of 0 when it limits the size.
    let bytes = dimensions[..dimensions.len() - 1]
        .iter()
        .filter(|&&length| length > 0)
        .fold(channels.max(3) * size_of::<f64>(), |bytes, &length| {
            bytes.saturating_mul(length)
        });
    if isize::try_from(bytes).is_err() {
        return Err(codec_error(py, no_storage(bytes)));
    }
    Ok(shape)
}

/// Three numbers for each colour of `device`, an array of the shape
/// `dimensions`.
fn converted(
    py: Python<'_>,
    transform: &Transform<'_>,
    output: Convert,
    device: &[f64],
    dimensions: &[usize],
) -> PyResult<Vec<f64>> {
    let channels = transform.inputs();
    let outside = py.detach(|| device.iter().position(|value| !(0.0..=1.0).contains(value)));
    if let Some(position) = outside {
        return Err(refused(
            "colors",
            &format!(
                "the number at {} is {}, and must be 0 to 1",
                index(position, dimensions),
                device[position]
            ),
        ));
    }
    let numbers = (device.len() / channels).saturating_mul(3);
    let mut converted = Vec::new();
    converted
        .try_reserve_exact(numbers)
        .map_err(|_| codec_error(py, no_storage(numbers.saturating_mul(size_of::<f64>()))))?;
    let part = (PART >> channels).max(1) * channels;
    for device in device.chunks(part) {
        py.detach(|| {
            for color in device.chunks_exact(channels) {
                converted.extend(output(transform.evaluate(color)?));
            }
            Some(())
        })
        .ok_or_else(|| internal("a color has another number of channels than its profile"))?;
        py.check_signals()?;
    }
    Ok(converted)
}

/// Where `position` is in an array of the shape `dimensions`, as Python writes
/// an index.
fn index(mut position: usize, dimensions: &[usize]) -> String {
    let mut index: Vec<_> = dimensions
        .iter()
        .rev()
        .map(|&length| {
            let place = position % length;
            position /= length;
            place.to_string()
        })
        .collect();
    index.reverse();
    format!("[{}]", index.join(", "))
}

/// The typed exception for what the profile is refused for.
fn icc_error(py: Python<'_>, error: Error) -> PyErr {
    match error {
        Error::Truncated { .. } | Error::Malformed { .. } | Error::MissingTag { .. } => {
            malformed(&error.to_string())
        }
        Error::OutOfMemory => codec_error(
            py,
            emuella_j2k_core::J2kError::AllocationFailed { bytes: None },
        ),
        // `Unsupported`, and any variant that a later release adds.
        _ => unsupported(py, "color_model", error.to_string()),
    }
}

fn class_name(class: DeviceClass) -> &'static str {
    match class {
        DeviceClass::Input => "input",
        DeviceClass::Display => "display",
        DeviceClass::Output => "output",
        DeviceClass::ColourSpace => "color_space",
        _ => "other",
    }
}

fn space_name(space: ColourSpace) -> &'static str {
    match space {
        ColourSpace::Xyz => "xyz",
        ColourSpace::Lab => "lab",
        ColourSpace::Luv => "luv",
        ColourSpace::YCbCr => "ycbcr",
        ColourSpace::Yxy => "yxy",
        ColourSpace::Rgb => "rgb",
        ColourSpace::Grey => "grayscale",
        ColourSpace::Hsv => "hsv",
        ColourSpace::Hls => "hls",
        ColourSpace::Cmyk => "cmyk",
        ColourSpace::Cmy => "cmy",
        ColourSpace::Colours(_) => "n_color",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::index;

    #[test]
    fn a_position_has_an_index_in_each_dimension() {
        assert_eq!(index(0, &[3]), "[0]");
        assert_eq!(index(23, &[2, 3, 4]), "[1, 2, 3]");
        assert_eq!(index(13, &[2, 3, 4]), "[1, 0, 1]");
    }
}
