//! Motion JPEG 2000 files for Python: their tracks, samples and pictures, and
//! writing them.
//!
//! The facade's description borrows the bytes of the file, which a Python
//! object cannot do. A movie here has the bytes, and reads the boxes again for
//! each request.

mod describe;
mod write;

use emuella_j2k_core::{
    CodestreamSource, J2kError as CodecError, Mj2Movie as Movie, Mj2Picture, Mj2Sample,
    Mj2Track as Track, Result as CodecResult, SourceError as ReadError,
};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBytes, PyDict};

use crate::encode::parameters::choice;
use crate::general::{
    DecodedImage, Request, codec_error, invalid, partial_options, rendered_options, request,
};
use crate::source::Source;

/// The most bytes that are read from a path or file object when the caller does
/// not say.
const DEFAULT_MAX_FILE_BYTES: u64 = 256 << 20;

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Mj2Movie>()?;
    module.add_class::<write::Mj2Writer>()
}

/// The bytes of a file: the caller's, or those that were read.
enum Contents {
    Given(PyBackedBytes),
    Read(Vec<u8>),
}

impl Contents {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Given(bytes) => bytes,
            Self::Read(bytes) => bytes,
        }
    }
}

fn over_limit(requested: u64, maximum: u64) -> CodecError {
    CodecError::LimitExceeded {
        limit: "max_file_bytes",
        requested,
        maximum,
    }
}

fn read_error(error: ReadError) -> CodecError {
    CodecError::Source {
        offset: error.offset,
        requested: error.requested,
        available: error.available,
        message: error.message,
    }
}

/// Read a whole file, once its length is known to be within `maximum`.
fn contents(source: &Source, maximum: u64) -> CodecResult<Vec<u8>> {
    let length = source.len().map_err(read_error)?;
    if length > maximum {
        return Err(over_limit(length, maximum));
    }
    let mut bytes = Vec::new();
    usize::try_from(length)
        .ok()
        .and_then(|length| bytes.try_reserve_exact(length).ok().map(|()| length))
        .map(|length| bytes.resize(length, 0))
        .ok_or_else(|| over_limit(length, isize::MAX as u64))?;
    source.read_exact_at(0, &mut bytes).map_err(read_error)?;
    Ok(bytes)
}

/// The refusal of a track that the movie does not have, or of a frame or sample
/// that the track does not.
fn missing(what: &'static str) -> CodecError {
    let (parameter, message) = match what {
        "track" => ("track", "the movie has no track of this number"),
        "frame" => ("index", "the track has no frame of this number"),
        _ => ("index", "the track has no sample of this number"),
    };
    CodecError::InvalidParameter { parameter, message }
}

/// How many bytes samples have together. Samples of a file may share their bytes,
/// so a small file can say that it has more of them than fit in storage.
fn length_within<'a>(
    mut samples: impl Iterator<Item = Mj2Sample<'a>>,
    maximum: usize,
) -> CodecResult<usize> {
    samples.try_fold(0, |length: usize, sample| {
        let length = length.saturating_add(sample.data.len());
        if length > maximum {
            return Err(CodecError::LimitExceeded {
                limit: "mj2_sample_bytes",
                requested: length as u64,
                maximum: maximum as u64,
            });
        }
        Ok(length)
    })
}

/// A Motion JPEG 2000 file: any file whose File Type box lists `mjp2`.
///
/// `source` is the `bytes` of a file, a path, or a binary file object with
/// `seek`, `tell` and `read`. The movie keeps the bytes, or reads the whole file
/// once and closes the path. `max_file_bytes` limits its length, by default to
/// 256 MiB for a path or file object. Opening reads the boxes that describe the
/// movie, and no frame. Requests run without the interpreter lock, so several
/// threads may share a movie.
#[pyclass(frozen, module = "emuella_j2k")]
struct Mj2Movie {
    contents: Contents,
}

impl Mj2Movie {
    /// Call `read` with the description of the file, without the interpreter
    /// lock.
    fn read<T: Send>(
        &self,
        py: Python<'_>,
        read: impl FnOnce(&Movie<'_>) -> CodecResult<T> + Send,
    ) -> PyResult<T> {
        py.detach(|| read(&Movie::read(self.contents.bytes())?))
            .map_err(|error| codec_error(py, error))
    }

    /// Call `read` with a track of the file, without the interpreter lock.
    fn read_track<T: Send>(
        &self,
        py: Python<'_>,
        track: u32,
        read: impl FnOnce(&Track<'_>) -> CodecResult<T> + Send,
    ) -> PyResult<T> {
        self.read(py, |movie| {
            read(movie.track(track).ok_or_else(|| missing("track"))?)
        })
    }

    /// Give `describe` the description of the file.
    fn describe<T>(
        &self,
        py: Python<'_>,
        describe: impl FnOnce(&Movie<'_>) -> PyResult<T>,
    ) -> PyResult<T> {
        let movie = py
            .detach(|| Movie::read(self.contents.bytes()))
            .map_err(|error| codec_error(py, error))?;
        describe(&movie)
    }
}

#[pymethods]
impl Mj2Movie {
    #[new]
    #[pyo3(signature = (source, *, max_file_bytes=None))]
    fn new(
        py: Python<'_>,
        source: &Bound<'_, PyAny>,
        max_file_bytes: Option<u64>,
    ) -> PyResult<Self> {
        let contents = if let Ok(bytes) = source.extract::<PyBackedBytes>() {
            let length = bytes.len() as u64;
            match max_file_bytes {
                Some(maximum) if length > maximum => {
                    return Err(codec_error(py, over_limit(length, maximum)));
                }
                _ => Contents::Given(bytes),
            }
        } else {
            let source = Source::open(source)?;
            let _request = source.request();
            let maximum = max_file_bytes.unwrap_or(DEFAULT_MAX_FILE_BYTES);
            let bytes = py
                .detach(|| contents(&source, maximum))
                .map_err(|error| source.error(py, error))?;
            Contents::Read(bytes)
        };
        let movie = Self { contents };
        movie.read(py, |_| Ok(()))?;
        Ok(movie)
    }

    /// What the file says of the whole movie, as a dictionary with the numbers
    /// of its `tracks`.
    #[getter]
    fn info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        self.describe(py, |movie| describe::movie(py, movie))
    }

    /// The track of number `track`, which is not zero: its place in the movie,
    /// its `edits`, the `descriptions` of its samples and how many it has.
    fn track<'py>(&self, py: Python<'py>, track: u32) -> PyResult<Bound<'py, PyDict>> {
        self.describe(py, |movie| {
            let track = movie.track(track).ok_or_else(|| missing("track"));
            describe::track(py, track.map_err(|error| codec_error(py, error))?)
        })
    }

    /// Where sample `index` of a track is in the file, how many bytes it has and
    /// when it is decoded and shown. Samples count from zero in decoding order.
    fn sample<'py>(&self, py: Python<'py>, track: u32, index: u32) -> PyResult<Bound<'py, PyDict>> {
        self.describe(py, |movie| {
            let sample = movie
                .track(track)
                .ok_or_else(|| missing("track"))
                .and_then(|track| track.sample(index)?.ok_or_else(|| missing("sample")))
                .map_err(|error| codec_error(py, error))?;
            describe::sample(py, &sample)
        })
    }

    /// The bytes of `count` samples of a track from sample `first` on, one after
    /// another: values of audio, or the boxes of a frame. Samples that have more
    /// bytes together than the file, which share some, are refused.
    #[pyo3(signature = (track, first, count=1))]
    fn sample_data<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        first: u32,
        count: u32,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.describe(py, |movie| {
            let refused = |error| codec_error(py, error);
            let track = movie
                .track(track)
                .ok_or_else(|| refused(missing("track")))?;
            let samples = track.samples_from(first).map_err(refused)?;
            let length = track.sample_count().unwrap_or(0);
            if length.checked_sub(first).is_none_or(|left| count > left) {
                return Err(invalid(&format!(
                    "{count} samples from {first} are not in a track of {length}"
                )));
            }
            let samples = samples.take(count as usize);
            let maximum = self.contents.bytes().len();
            let bytes = py
                .detach(|| length_within(samples.clone(), maximum))
                .map_err(refused)?;
            PyBytes::new_with(py, bytes, |mut rest| {
                for sample in samples {
                    let (start, end) = rest.split_at_mut(sample.data.len());
                    start.copy_from_slice(sample.data);
                    rest = end;
                }
                Ok(())
            })
        })
    }

    /// The sample that a track shows `time / timescale` seconds after the movie
    /// starts, through the track's edits: a dictionary of the `sample`, the
    /// `media_time` that is reached within it and the number of the `edit` that
    /// shows it. `None` where the track shows nothing.
    fn sample_at<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        time: u64,
        timescale: u32,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        self.describe(py, |movie| {
            movie
                .track(track)
                .ok_or_else(|| missing("track"))
                .and_then(|track| track.sample_at(time, timescale))
                .map_err(|error| codec_error(py, error))?
                .map(|presented| describe::presented(py, &presented))
                .transpose()
        })
    }

    /// Decode frame `index` of a track into a `DecodedImage` whose planes are
    /// numpy arrays.
    ///
    /// `picture` is `"frame"`, or one of its two fields: `"first_field"` and
    /// `"second_field"` in the order of the file, `"top_field"` and
    /// `"bottom_field"` by their lines. The other arguments are those of
    /// `Decoder.decode`.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (track, index, *, picture="frame", mode="components", region=None,
        tile=None, reduce=0, components=None, max_quality_layers=None, component_domain="image",
        max_threads=None, max_output_samples=None, any_icc_profile=None,
        icc_black_point_compensation=false))]
    fn decode(
        &self,
        py: Python<'_>,
        track: u32,
        index: u32,
        picture: &str,
        mode: &str,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<DecodedImage> {
        let picture = choice(
            "picture",
            picture,
            &[
                ("frame", Mj2Picture::Frame),
                ("first_field", Mj2Picture::FirstField),
                ("second_field", Mj2Picture::SecondField),
                ("top_field", Mj2Picture::TopField),
                ("bottom_field", Mj2Picture::BottomField),
            ],
        )?;
        let request = request(
            mode,
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let image = self.read_track(py, track, |track| {
            let frame = track.frame(index)?.ok_or_else(|| missing("frame"))?;
            match &request {
                Request::Components(options) => frame.decode_partial(picture, options),
                Request::Rendered(options) => frame.decode(picture, options),
                Request::RenderedPartial(options) => {
                    frame.decode_rendered_partial(picture, options)
                }
            }
        })?;
        DecodedImage::new(py, image)
    }
}
