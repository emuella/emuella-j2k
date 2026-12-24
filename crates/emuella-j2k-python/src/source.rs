//! What Python gives to be read as requests need it, a path or a file object,
//! and the decoder of a raw codestream in one.
//!
//! Every operation calls the facade's `SourceDecoder`. This module owns only
//! the reads: a file object takes one at a time, and what it raises reaches
//! the caller. It adds no codec behaviour.

use std::collections::VecDeque;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use emuella_j2k_codestream::source::FileSource;
use emuella_j2k_core::{
    CodestreamSource, J2kError as CodecError, Part1SourceIndexLimits,
    SourceDecoder as CodecDecoder, SourceError as ReadError, SourceErrorKind,
};
use pyo3::exceptions::{PyException, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::PyDict;

use crate::encode::CancelFlag;
use crate::general::{
    DecodedImage, SourceError, codec_error, description, partial_options, unsupported,
};

/// Register the class on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<SourceDecoder>()
}

/// The most failed reads that wait for the requests that made them. A request
/// has no more than one in each of its threads.
const MAX_FAILURES: usize = 256;

/// Stands between the message of a failed read and its number.
const FAILURE_MARK: char = '\0';

/// `error` with the exception that caused it. A cause that is no `Exception`,
/// such as `KeyboardInterrupt`, is raised itself.
fn caused(py: Python<'_>, error: PyErr, cause: PyErr) -> PyErr {
    if !cause.is_instance_of::<PyException>(py) {
        return cause;
    }
    error.set_cause(py, Some(cause));
    error
}

/// The exception for a source that cannot be opened.
fn unopened(py: Python<'_>, cause: PyErr) -> PyErr {
    let error = SourceError::new_err(format!("the source cannot be opened: {cause}"));
    caused(py, error, cause)
}

/// Why a file object's own method may not read it through a decoder.
const WITHIN: &str = "a file object's methods cannot use the decoder that reads it";

/// The first bytes of a JP2 family file.
const FILE_SIGNATURE: [u8; 12] = *b"\0\0\0\x0cjP  \r\n\x87\n";

/// What the decoder reads, shared with the class that reports its failures.
#[derive(Clone)]
pub(crate) struct Source(Arc<Reader>);

enum Reader {
    File(FileSource),
    Object(FileObject),
}

impl CodestreamSource for Source {
    fn len(&self) -> Result<u64, ReadError> {
        match &*self.0 {
            Reader::File(file) => file.len(),
            Reader::Object(object) => Ok(object.len),
        }
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), ReadError> {
        match &*self.0 {
            Reader::File(file) => file.read_exact_at(offset, destination),
            Reader::Object(object) => object.read_exact_at(offset, destination),
        }
    }
}

impl Source {
    /// Open a path or a binary file object.
    pub(crate) fn open(source: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = source.py();
        Ok(Self(Arc::new(if source.hasattr("read")? {
            Reader::Object(FileObject::new(source).map_err(|cause| unopened(py, cause))?)
        } else {
            let path: PathBuf = source.extract().map_err(|_| {
                PyTypeError::new_err("source must be a path or a binary file object")
            })?;
            let file = py
                .detach(|| File::open(path))
                .map_err(|cause| unopened(py, cause.into()))?;
            Reader::File(
                FileSource::new(file).map_err(|error| SourceError::new_err(error.to_string()))?,
            )
        })))
    }

    /// The exception for a facade error, with what the file object raised as
    /// its cause.
    pub(crate) fn error(&self, py: Python<'_>, mut error: CodecError) -> PyErr {
        let cause = match (&*self.0, &mut error) {
            (Reader::Object(object), CodecError::Source { message, .. }) => object.failure(message),
            _ => None,
        };
        let error = codec_error(py, error);
        match cause {
            Some(cause) => caused(py, error, cause),
            None => error,
        }
    }

    /// Start a request, whose failed reads are forgotten once it has ended.
    pub(crate) fn request(&self) -> Request {
        if let Reader::Object(object) = &*self.0 {
            object.failures().requests += 1;
        }
        Request(self.clone())
    }

    /// Refuse a request from the file object's own method, which would wait for
    /// itself.
    pub(crate) fn check_caller(&self) -> PyResult<()> {
        match &*self.0 {
            Reader::Object(object) if object.turn.is_mine() => Err(SourceError::new_err(WITHIN)),
            _ => Ok(()),
        }
    }

    /// Whether the source starts as a JP2 family file does.
    fn is_file(&self) -> bool {
        let mut start = [0; FILE_SIGNATURE.len()];
        self.read_exact_at(0, &mut start).is_ok() && start == FILE_SIGNATURE
    }
}

/// A request that reads the source, and ends when dropped.
pub(crate) struct Request(Source);

impl Drop for Request {
    fn drop(&mut self) {
        let Reader::Object(object) = &*self.0.0 else {
            return;
        };
        let mut failures = object.failures();
        failures.requests -= 1;
        // What is left may be another request's while there is one.
        let forgotten = if failures.requests == 0 {
            std::mem::take(&mut failures.raised)
        } else {
            VecDeque::new()
        };
        // To free an exception may run Python code, so the lock goes first.
        drop(failures);
        drop(forgotten);
    }
}

/// What a file object raised in the requests that have not ended.
#[derive(Default)]
struct Failures {
    requests: usize,
    /// The number of the next failed read.
    next: u64,
    raised: VecDeque<(u64, PyErr)>,
}

/// A binary file object. Its position is shared, so one thread at a time seeks
/// and reads.
struct FileObject {
    object: Py<PyAny>,
    len: u64,
    turn: Turn,
    failures: Mutex<Failures>,
}

impl FileObject {
    fn new(object: &Bound<'_, PyAny>) -> PyResult<Self> {
        object.call_method1("seek", (0, 2))?;
        Ok(Self {
            object: object.clone().unbind(),
            len: object.call_method0("tell")?.extract()?,
            turn: Turn::default(),
            failures: Mutex::default(),
        })
    }

    /// Fill `destination` from `offset`. A `read` may return fewer bytes than
    /// it was asked for.
    fn read(&self, py: Python<'_>, offset: u64, destination: &mut [u8]) -> PyResult<ReadEnd> {
        let object = self.object.bind(py);
        object.call_method1("seek", (offset,))?;
        let mut filled = 0;
        while filled < destination.len() {
            let wanted = destination.len() - filled;
            let bytes = object.call_method1("read", (wanted,))?;
            let bytes: PyBackedBytes = bytes.extract().map_err(|_| {
                PyTypeError::new_err(format!(
                    "read() must return bytes, not {}; a file must be open in binary mode",
                    bytes
                        .get_type()
                        .name()
                        .map_or_else(|_| "another type".into(), |name| name.to_string())
                ))
            })?;
            if bytes.is_empty() {
                return Ok(ReadEnd::Short(filled as u64));
            }
            destination[filled..]
                .get_mut(..bytes.len())
                .ok_or_else(|| {
                    PyTypeError::new_err(format!("read({wanted}) returned {} bytes", bytes.len()))
                })?
                .copy_from_slice(&bytes);
            filled += bytes.len();
        }
        Ok(ReadEnd::Filled)
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), ReadError> {
        let requested = destination.len() as u64;
        let available = self.len.saturating_sub(offset);
        if requested > available {
            return Err(ReadError::new(
                SourceErrorKind::ShortRead,
                offset,
                requested,
                available,
                "the file object ends before then",
            ));
        }
        // This thread does not hold the interpreter lock while it waits, so the
        // one whose turn it is can take it.
        let Some(_turn) = self.turn.wait() else {
            return Err(ReadError::new(
                SourceErrorKind::Io,
                offset,
                requested,
                available,
                WITHIN,
            ));
        };
        Python::attach(|py| match self.read(py, offset, destination) {
            Ok(ReadEnd::Filled) => Ok(()),
            Ok(ReadEnd::Short(read)) => Err(ReadError::new(
                SourceErrorKind::ShortRead,
                offset,
                requested,
                read,
                "the file object ended early",
            )),
            Err(error) => {
                let mut message = error.to_string();
                message.push(FAILURE_MARK);
                message.push_str(&self.keep_failure(error).to_string());
                Err(ReadError::new(
                    SourceErrorKind::Io,
                    offset,
                    requested,
                    available,
                    message,
                ))
            }
        })
    }

    fn failures(&self) -> MutexGuard<'_, Failures> {
        self.failures.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keep what the object raised for the request that failed, by the number
    /// that this returns.
    fn keep_failure(&self, error: PyErr) -> u64 {
        let mut failures = self.failures();
        let number = failures.next;
        failures.next += 1;
        let forgotten = if failures.raised.len() == MAX_FAILURES {
            failures.raised.pop_front()
        } else {
            None
        };
        failures.raised.push_back((number, error));
        // To free an exception may run Python code, so the lock goes first.
        drop(failures);
        drop(forgotten);
        number
    }

    /// Take what the object raised in the read that failed with `message`, and
    /// the number of that read from the message.
    fn failure(&self, message: &mut String) -> Option<PyErr> {
        let mark = message.rfind(FAILURE_MARK)?;
        let number: u64 = message[mark + FAILURE_MARK.len_utf8()..].parse().ok()?;
        message.truncate(mark);
        let mut failures = self.failures();
        let index = failures
            .raised
            .iter()
            .position(|(kept, _)| *kept == number)?;
        failures.raised.remove(index).map(|(_, error)| error)
    }
}

/// How far a read went.
enum ReadEnd {
    Filled,
    /// The object ended after this many bytes.
    Short(u64),
}

/// Whose turn it is to use a file object. No lock is held during the turn, so
/// a method of the object may find out that it is within one.
#[derive(Default)]
struct Turn {
    thread: Mutex<Option<ThreadId>>,
    free: Condvar,
}

impl Turn {
    /// Wait for a turn. There is none for the thread whose turn it is, which
    /// would wait for itself.
    fn wait(&self) -> Option<TurnGuard<'_>> {
        let own = std::thread::current().id();
        let mut thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(current) = *thread {
            if current == own {
                return None;
            }
            thread = self
                .free
                .wait(thread)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *thread = Some(own);
        Some(TurnGuard(self))
    }

    fn is_mine(&self) -> bool {
        *self.thread.lock().unwrap_or_else(PoisonError::into_inner)
            == Some(std::thread::current().id())
    }
}

/// Ends the turn when dropped.
struct TurnGuard<'a>(&'a Turn);

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        *self.0.thread.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.0.free.notify_one();
    }
}

/// The limits on what opening a codestream keeps.
pub(crate) fn index_limits(
    max_header_bytes: Option<usize>,
    max_markers: Option<usize>,
    max_tile_parts: Option<usize>,
) -> Part1SourceIndexLimits {
    let mut limits = Part1SourceIndexLimits::default();
    if let Some(bytes) = max_header_bytes {
        limits = limits.with_header_bytes(bytes);
    }
    if let Some(markers) = max_markers {
        limits = limits.with_markers(markers);
    }
    if let Some(tile_parts) = max_tile_parts {
        limits = limits.with_tile_parts(tile_parts);
    }
    limits
}

/// A decoder over one raw Part 1 or HTJ2K codestream that it does not hold in
/// memory.
///
/// `source` is a path, or a binary file object with `seek`, `tell` and `read`.
/// Opening reads the headers; each request then reads the packets of the tiles
/// that it needs. The source must not change while the decoder is in use, and
/// nothing else may move or close the file object. Requests take the arguments
/// of `Decoder`, without those for rendering, and run without the interpreter
/// lock except in the methods of a file object, so several threads may share a
/// decoder.
#[pyclass(frozen, module = "emuella_j2k")]
struct SourceDecoder {
    decoder: CodecDecoder<Source>,
    source: Source,
}

#[pymethods]
impl SourceDecoder {
    /// The limits bound what opening keeps: the bytes and number of the marker
    /// segments and the number of tile-parts.
    #[new]
    #[pyo3(signature = (source, *, max_header_bytes=None, max_markers=None, max_tile_parts=None))]
    fn new(
        py: Python<'_>,
        source: &Bound<'_, PyAny>,
        max_header_bytes: Option<usize>,
        max_markers: Option<usize>,
        max_tile_parts: Option<usize>,
    ) -> PyResult<Self> {
        let source = Source::open(source)?;
        let limits = index_limits(max_header_bytes, max_markers, max_tile_parts);
        let _request = source.request();
        let opened = py.detach(|| {
            CodecDecoder::open_with_limits(source.clone(), limits).map_err(|error| {
                let file = matches!(error, CodecError::InvalidInput { .. }) && source.is_file();
                (error, file)
            })
        });
        match opened {
            Ok(decoder) => Ok(Self { decoder, source }),
            Err((_, true)) => Err(unsupported(
                py,
                "input_format",
                "a SourceDecoder reads raw codestreams; a SourceFileDecoder reads JP2 and JPH files"
                    .into(),
            )),
            Err((error, false)) => Err(source.error(py, error)),
        }
    }

    /// Describe the image and components that `decode` with the same arguments
    /// returns, without reading the source.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None))]
    fn describe<'py>(
        &self,
        py: Python<'py>,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let options = partial_options(
            region,
            tile,
            reduce,
            components,
            max_quality_layers,
            component_domain,
            max_threads,
            max_output_samples,
        )?;
        let (image, components) = py
            .detach(|| {
                Ok((
                    self.decoder.info(&options)?,
                    self.decoder.component_info(&options)?,
                ))
            })
            .map_err(|error| self.source.error(py, error))?;
        description(py, &image, &components)
    }

    /// Decode one request into a `DecodedImage` whose planes are numpy arrays.
    /// `cancel` is a `CancelFlag`.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, cancel=None))]
    fn decode(
        &self,
        py: Python<'_>,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        cancel: Option<Bound<'_, CancelFlag>>,
    ) -> PyResult<DecodedImage> {
        self.source.check_caller()?;
        let options = partial_options(
            region,
            tile,
            reduce,
            components,
            max_quality_layers,
            component_domain,
            max_threads,
            max_output_samples,
        )?;
        let cancel = cancel.as_ref().map(Bound::get);
        let _request = self.source.request();
        let image = py
            .detach(|| match cancel {
                Some(cancel) => self.decoder.decode_with_stop(&options, &cancel.stop),
                None => self.decoder.decode(&options),
            })
            .map_err(|error| self.source.error(py, error))?;
        DecodedImage::new(py, image)
    }

    /// The bytes of plans and storage kept for later requests.
    #[getter]
    fn retained_bytes(&self, py: Python<'_>) -> u64 {
        py.detach(|| self.decoder.retained_bytes())
    }

    /// Release what is kept for later requests.
    fn release_retained(&self, py: Python<'_>) {
        py.detach(|| self.decoder.release_retained());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread that codes for one request may take up work of another within
    /// a file object's method, where no check of the caller sees it.
    #[test]
    fn a_thread_has_no_second_turn_within_its_own() {
        let turn = Turn::default();
        let first = turn.wait().unwrap();
        assert!(turn.is_mine());
        assert!(turn.wait().is_none());
        std::thread::scope(|scope| {
            let other = scope.spawn(|| !turn.is_mine() && turn.wait().is_some());
            drop(first);
            assert!(other.join().unwrap());
        });
        assert!(turn.wait().is_some());
    }
}
