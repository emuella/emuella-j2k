//! JPX files for Python: what they have, their codestreams, their layers and
//! the pictures that the layers make, and writing them.
//!
//! The facade's description borrows the bytes of the file, which a Python
//! object cannot do. The objects here share a copy of the bytes, and read the
//! boxes again for each request, within the same limits.

mod describe;
mod write;

use std::ffi::CString;
use std::sync::{Arc, Mutex, PoisonError};

use emuella_j2k_core::{
    ComponentLayout, DecodeLimits, DecodeOptions, JpxFile as File, JpxFrameLimits, JpxLimits,
    JpxPausedFrames, Result as CodecResult, compose_jpx_thread, decode_jpx_layer, read_jpx,
    read_jpx_codestream,
};
use pyo3::exceptions::PyUserWarning;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use crate::dict::{copied, kept};
use crate::general::{DecodedImage, codec_error, invalid, rendered_options};

pyo3::create_exception!(
    emuella_j2k,
    JpxDepartureWarning,
    PyUserWarning,
    "A JPX file breaks rules of the standard and is read all the same. \
     `JpxFile.departures` lists them."
);

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<JpxFile>()?;
    module.add_class::<JpxFrames>()?;
    module.add_class::<JpxFrame>()?;
    module.add_class::<write::JpxContents>()?;
    module.add_function(wrap_pyfunction!(write::write_jpx, module)?)?;
    module.add(
        "JpxDepartureWarning",
        module.py().get_type::<JpxDepartureWarning>(),
    )
}

/// The bytes of a file, and the limits that it is read with.
struct Contents {
    bytes: Vec<u8>,
    limits: JpxLimits,
}

impl Contents {
    fn read(&self) -> CodecResult<File<'_>> {
        read_jpx(&self.bytes, &self.limits)
    }
}

/// The options of a decode that renders layers.
fn layer_options(
    max_threads: Option<usize>,
    max_output_samples: Option<u64>,
    any_icc_profile: Option<&str>,
    icc_black_point_compensation: bool,
) -> PyResult<DecodeOptions> {
    let mut limits = DecodeLimits::default();
    if let Some(maximum) = max_threads {
        limits = limits.with_max_threads(maximum);
    }
    if let Some(maximum) = max_output_samples {
        limits = limits.with_max_output_samples(maximum);
    }
    Ok(
        rendered_options(any_icc_profile, icc_black_point_compensation)?
            .with_target_layout(ComponentLayout::Planar)
            .with_limits(limits),
    )
}

/// A JPX file: any file whose File Type box lists `jpx `.
///
/// `JpxFile(data, *, max_boxes=None, max_bytes=None)` copies `data` and reads
/// its boxes. `max_boxes` limits how many are read, and `max_bytes` what is
/// copied or joined from them. Damaged input raises `InvalidInputError`.
///
/// A file can break some rules of the standard and still be read. `departures`
/// lists them, and `JpxDepartureWarning` warns of them once, here. The file is
/// not given as one without them.
///
/// `Decoder` also takes such a file when it is a JP2 or JPH file too, and then
/// gives what a reader of those sees, without this list.
#[pyclass(frozen, module = "emuella_j2k")]
struct JpxFile {
    contents: Arc<Contents>,
}

impl JpxFile {
    /// Give `describe` the description of the file.
    fn describe<'py, T>(
        &self,
        py: Python<'py>,
        describe: impl FnOnce(&File<'_>) -> PyResult<T>,
    ) -> PyResult<T> {
        let file = py
            .detach(|| self.contents.read())
            .map_err(|error| codec_error(py, error))?;
        describe(&file)
    }
}

#[pymethods]
impl JpxFile {
    #[new]
    #[pyo3(signature = (data, *, max_boxes=None, max_bytes=None))]
    fn new(
        py: Python<'_>,
        data: &[u8],
        max_boxes: Option<usize>,
        max_bytes: Option<u64>,
    ) -> PyResult<Self> {
        let mut limits = JpxLimits::default();
        if let Some(maximum) = max_boxes {
            limits = limits.with_max_boxes(maximum);
        }
        if let Some(maximum) = max_bytes {
            limits = limits.with_max_bytes(maximum);
        }
        let one = Self {
            contents: Arc::new(Contents {
                bytes: kept(data).map_err(|error| codec_error(py, error))?,
                limits,
            }),
        };
        let rules = one.describe(py, |file| {
            let rules = file.departures().iter();
            Ok(rules
                .map(|one| format!("{} ({})", one.rule, one.rule.clause()))
                .collect::<Vec<_>>())
        })?;
        if !rules.is_empty() {
            let message = format!("the JPX file breaks rules: {}", rules.join("; "));
            let category = py.get_type::<JpxDepartureWarning>();
            PyErr::warn(py, &category, &CString::new(message)?, 1)?;
        }
        Ok(one)
    }

    /// The rules of the standard that the file breaks, each once, as
    /// dictionaries: `rule`, its `clause`, a `message`, the `offset` of the
    /// first box that breaks it, and in `doubt` that of the first box that
    /// leaves a picture in doubt. When `doubt` is not `None`, no codestream,
    /// layer or picture of the file is given.
    #[getter]
    fn departures<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        self.describe(py, |file| describe::departures(py, file))
    }

    /// What the file has, as a dictionary: its brands, reader requirements,
    /// numbers of codestreams and layers, composition, layer extensions and
    /// data references.
    #[getter]
    fn info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        self.describe(py, |file| describe::file(py, file))
    }

    /// Where codestream `index` is, and the image header, component formats,
    /// palette and component mapping that apply to it.
    fn codestream<'py>(&self, py: Python<'py>, index: usize) -> PyResult<Bound<'py, PyDict>> {
        self.describe(py, |file| describe::codestream(py, file, index))
    }

    /// The codestreams of layer `index`, and the colour specifications, channel
    /// definitions, opacity, registration, resolution and pixel formats that
    /// apply to it.
    fn layer<'py>(&self, py: Python<'py>, index: usize) -> PyResult<Bound<'py, PyDict>> {
        self.describe(py, |file| describe::layer(py, file, index))
    }

    /// The instructions of a set of the composition, or of compositing group
    /// `group` of layer extension `extension`: at most `count` of them, from
    /// `start`.
    #[pyo3(signature = (instruction_set, *, extension=None, group=None, start=0, count=None))]
    fn instructions<'py>(
        &self,
        py: Python<'py>,
        instruction_set: usize,
        extension: Option<usize>,
        group: Option<usize>,
        start: usize,
        count: Option<usize>,
    ) -> PyResult<Bound<'py, PyList>> {
        let owner = match (extension, group) {
            (None, None) => None,
            (Some(extension), Some(group)) => Some((extension, group)),
            _ => return Err(invalid("extension and group are given together")),
        };
        let count = count.unwrap_or(usize::MAX);
        self.describe(py, |file| {
            let set = describe::instruction_set(file, owner, instruction_set)?;
            describe::instructions(py, set, start, count)
        })
    }

    /// The metadata boxes, each before those inside it, as dictionaries of
    /// their `place`, `parent`, `type` and `box`.
    fn metadata<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        self.describe(py, |file| describe::metadata(py, file))
    }

    /// What the number list at `index` of `metadata()` stands for in repetition
    /// `repetition` of the layer extension that it is in. `None` when it is
    /// not a number list or there is no such repetition.
    #[pyo3(signature = (index, repetition=0))]
    fn entities<'py>(
        &self,
        py: Python<'py>,
        index: usize,
        repetition: u32,
    ) -> PyResult<Option<Bound<'py, PyList>>> {
        self.describe(py, |file| {
            file.entities(index, repetition)
                .map(|entities| describe::entities(py, &entities))
                .transpose()
        })
    }

    /// The bytes of codestream `index`, whole, for `Decoder` or `SourceDecoder`.
    fn read_codestream<'py>(&self, py: Python<'py>, index: usize) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = py
            .detach(|| Ok(read_jpx_codestream(&self.contents.read()?, index)?.into_owned()))
            .map_err(|error| codec_error(py, error))?;
        copied(py, &bytes)
    }

    /// Render layer `index`, with its palette, channels, opacity, registration
    /// and colour, as a `DecodedImage`.
    #[pyo3(signature = (index, *, max_threads=None, max_output_samples=None,
        any_icc_profile=None, icc_black_point_compensation=false))]
    fn decode_layer(
        &self,
        py: Python<'_>,
        index: usize,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<DecodedImage> {
        let options = layer_options(
            max_threads,
            max_output_samples,
            any_icc_profile,
            icc_black_point_compensation,
        )?;
        let image = py
            .detach(|| decode_jpx_layer(&self.contents.read()?, index, &options))
            .map_err(|error| codec_error(py, error))?;
        DecodedImage::new(py, image)
    }

    /// The pictures that the layers make together, as an iterator that renders
    /// each `JpxFrame` when it is asked for it.
    ///
    /// `thread` 0 is the composition, and the numbers up to
    /// `info["presentation_threads"]` add what layer extensions have for them.
    /// `max_frame_instructions`, `max_frame_samples` and `max_held_samples`
    /// limit the work and the memory of each picture.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (thread=0, *, max_frame_instructions=None, max_frame_samples=None,
        max_held_samples=None, max_threads=None, max_output_samples=None, any_icc_profile=None,
        icc_black_point_compensation=false))]
    fn compose(
        &self,
        py: Python<'_>,
        thread: usize,
        max_frame_instructions: Option<u64>,
        max_frame_samples: Option<u64>,
        max_held_samples: Option<u64>,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<JpxFrames> {
        let options = layer_options(
            max_threads,
            max_output_samples,
            any_icc_profile,
            icc_black_point_compensation,
        )?;
        let mut limits = JpxFrameLimits::default();
        if let Some(maximum) = max_frame_instructions {
            limits = limits.with_max_frame_instructions(maximum);
        }
        if let Some(maximum) = max_frame_samples {
            limits = limits.with_max_frame_samples(maximum);
        }
        if let Some(maximum) = max_held_samples {
            limits = limits.with_max_held_samples(maximum);
        }
        let paused = py
            .detach(|| {
                let file = self.contents.read()?;
                Ok(compose_jpx_thread(&file, thread, &options, &limits)?.pause())
            })
            .map_err(|error| codec_error(py, error))?;
        Ok(JpxFrames {
            contents: Arc::clone(&self.contents),
            paused: Mutex::new(Some(paused)),
        })
    }
}

/// The pictures of a `JpxFile`, from its `compose`.
///
/// It holds one picture and the layers that a later one uses again. An error
/// ends it. Threads that share it each get pictures of their own, in turn.
#[pyclass(frozen, module = "emuella_j2k")]
struct JpxFrames {
    contents: Arc<Contents>,
    /// `None` once there are no more.
    paused: Mutex<Option<JpxPausedFrames>>,
}

#[pymethods]
impl JpxFrames {
    fn __iter__(this: PyRef<'_, Self>) -> PyRef<'_, Self> {
        this
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<JpxFrame>> {
        let next = || {
            let mut paused = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
            // An error, or a panic, leaves nothing to go on from.
            let Some(before) = paused.take() else {
                return Ok(None);
            };
            let file = self.contents.read()?;
            let mut frames = before.resume(&file)?;
            let frame = frames.next().transpose()?;
            if frame.is_some() {
                *paused = Some(frames.pause());
            }
            Ok(frame)
        };
        let frame = py.detach(next).map_err(|error| codec_error(py, error))?;
        frame
            .map(|frame| {
                Ok(JpxFrame {
                    image: Py::new(py, DecodedImage::new(py, frame.image)?)?,
                    duration: frame.duration,
                    start: frame.start,
                })
            })
            .transpose()
    }
}

/// A picture of a `JpxFile`.
#[pyclass(frozen, module = "emuella_j2k")]
struct JpxFrame {
    image: Py<DecodedImage>,
    duration: Option<u64>,
    start: Option<u64>,
}

#[pymethods]
impl JpxFrame {
    /// The whole picture, a `DecodedImage` of red, green, blue and opacity.
    #[getter]
    fn image(&self, py: Python<'_>) -> Py<DecodedImage> {
        self.image.clone_ref(py)
    }

    /// The milliseconds until the next picture, or `None` to wait for the user.
    #[getter]
    fn duration(&self) -> Option<u64> {
        self.duration
    }

    /// The milliseconds from the start of the first picture to that of this
    /// one, or `None` after a picture that waits for the user.
    #[getter]
    fn start(&self) -> Option<u64> {
        self.start
    }
}
