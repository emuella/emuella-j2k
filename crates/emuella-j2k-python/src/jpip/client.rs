//! The client: windows from the arguments of a decode, and images of what has
//! come.

use std::ops::RangeInclusive;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use emuella_j2k_core::{
    ComponentSelection, DataBinRebuild, DecodeLimits, J2kError as CodecError, PartialDecodeOptions,
    ResolutionLevel, component_domains_differ, decode_partial_component_info,
};
use emuella_jpip::{EndReason, FrameSize, ImageArea, IndexRange, Query, Reply, Round, StreamKind};
use emuella_jpip_http::{Client, ClientError, ClientLimits, ClientOptions};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};

use super::{
    JpipCacheFullError, JpipChangedError, JpipConnectionError, JpipIncompleteError, JpipLimitError,
    JpipProtocolError, JpipStalledError, JpipStatusError, JpipTimeoutError, Patience, limits,
    locked, wait, with_attribute,
};
use crate::dict::copied;
use crate::encode::CancelFlag;
use crate::general::{CancelledError, codec_error, internal, invalid, partial_options};

/// The bytes that one request may ask for. Fewer may not have room for a message
/// and the end of a response.
const STEPS: RangeInclusive<u64> = 1024..=128 << 20;
const STEP: u64 = 1 << 20;

/// So many requests that bring so few bytes each are the work of a server that
/// never means to end.
const LEAST: (u64, u64) = (1000, 32);

/// A client for one image on a JPIP server.
///
/// `fetch` asks for what a window needs, `image` gives what has come as a file
/// or a codestream, and `decode` decodes that. What has come is kept, and is not
/// sent again. Nothing is sent before the first `fetch`.
///
/// `url` is `http://host:port/name`, with the name encoded as in any URL. There
/// is no encryption, and no check that the server is the one that was meant.
/// `stream` is the form in which data comes, `"jpp"` or `"jpt"`. Limits are
/// keyword arguments with the names that `limits` has, and times in seconds.
#[pyclass(frozen, module = "emuella_j2k")]
pub(super) struct JpipClient {
    url: String,
    limits: ClientLimits,
    /// The process that made it. One that `fork` made of that has a copy of the
    /// connection and of what the server believes to have sent, and may have a
    /// lock that no thread gives back.
    process: u32,
    /// None once it is closed. One call has it at a time.
    held: Arc<Mutex<Option<Held>>>,
    seen: Arc<Mutex<Seen>>,
}

struct Held {
    client: Client,
    /// A codestream without samples, or none if the headers of the tiles are needed
    /// for one. It is there once all headers have come.
    headers: Option<Option<Vec<u8>>>,
}

/// What other threads may ask while a call is under way.
#[derive(Clone, Copy, Default)]
struct Seen {
    size: Option<[u32; 2]>,
    received: u64,
    held: usize,
}

/// Why a call ended without a result.
enum Fault {
    Closed,
    Client(ClientError),
    /// The codec refuses the request for the image that there is.
    Request(CodecError),
    Invalid(&'static str),
    Incomplete,
    /// The server never ends.
    Little,
}

impl From<ClientError> for Fault {
    fn from(error: ClientError) -> Self {
        Self::Client(error)
    }
}

impl Fault {
    fn raise(self, py: Python<'_>) -> PyErr {
        match self {
            Self::Closed => invalid("the client is closed"),
            Self::Client(error) => client_error(py, error),
            Self::Request(error) => codec_error(py, error),
            Self::Invalid(message) => invalid(message),
            Self::Incomplete => {
                JpipIncompleteError::new_err("too little has come to make an image of")
            }
            Self::Little => JpipLimitError::new_err("the server sends too little at a time"),
        }
    }
}

/// Map an error of the crate to its typed exception by variant.
fn client_error(py: Python<'_>, error: ClientError) -> PyErr {
    let message = error.to_string();
    let protocol = |part| {
        with_attribute(
            py,
            JpipProtocolError::new_err(message.clone()),
            "part",
            part,
        )
    };
    match error {
        ClientError::Url | ClientError::Request(_) => invalid(&message),
        ClientError::Io(error) if error.kind() == std::io::ErrorKind::TimedOut => {
            JpipTimeoutError::new_err(message)
        }
        ClientError::Io(_) => JpipConnectionError::new_err(message),
        ClientError::Http(_) => protocol("http"),
        ClientError::Header(_) => protocol("header"),
        ClientError::Message(_) => protocol("message"),
        ClientError::Status(status) => {
            with_attribute(py, JpipStatusError::new_err(message), "status", status)
        }
        ClientError::Changed => JpipChangedError::new_err(message),
        ClientError::CacheFull => JpipCacheFullError::new_err(message),
        ClientError::Stalled(end) => {
            with_attribute(py, JpipStalledError::new_err(message), "end", end_name(end))
        }
        ClientError::Limit(_) => JpipLimitError::new_err(message),
        ClientError::Stopped => CancelledError::new_err(message),
        ClientError::Image(error) => codec_error(py, error),
        // A variant that a later release of the crate adds.
        _ => internal(&message),
    }
}

fn end_name(end: EndReason) -> &'static str {
    match end {
        EndReason::ImageDone => "image_done",
        EndReason::WindowDone => "window_done",
        EndReason::WindowChange => "window_change",
        EndReason::ByteLimit => "byte_limit",
        EndReason::QualityLimit => "quality_limit",
        EndReason::SessionLimit => "session_limit",
        EndReason::ResponseLimit => "response_limit",
        EndReason::Unspecified => "unspecified",
        EndReason::Reserved(_) => "reserved",
    }
}

/// What a `fetch` brought.
struct Answer {
    complete: bool,
    end: EndReason,
    bytes: u64,
    requests: u64,
    window: Option<Window>,
}

/// The window that the server gives, by its own word where it says so.
struct Window {
    frame: Option<[u64; 2]>,
    offset: Option<[u64; 2]>,
    size: Option<[u64; 2]>,
    components: Option<Vec<IndexRange>>,
    layers: Option<u64>,
    as_asked: bool,
}

impl Window {
    fn new(asked: Query, told: Reply) -> Self {
        let frame = asked.fsiz.map(|frame| frame.size);
        // A server need not say what is as it was asked for.
        let as_asked = told.fsiz.is_none_or(|told| Some(told) == frame)
            && told.roff.is_none_or(|told| Some(told) == asked.roff)
            && told.rsiz.is_none_or(|told| Some(told) == asked.rsiz)
            && (told.comps.is_none() || told.comps == asked.comps)
            && told.layers.is_none_or(|told| Some(told) == asked.layers);
        Self {
            frame: told.fsiz.or(frame),
            offset: told.roff.or(asked.roff),
            size: told.rsiz.or(asked.rsiz),
            components: told.comps.or(asked.comps),
            layers: told.layers.or(asked.layers),
            as_asked,
        }
    }

    fn dict<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let pair = |pair: Option<[u64; 2]>| pair.map(|[x, y]| (x, y));
        let ranges = self.components.map(|ranges| {
            let ranges = ranges.into_iter().map(|range| (range.first, range.last));
            ranges.collect::<Vec<_>>()
        });
        let dict = PyDict::new(py);
        dict.set_item("frame_size", pair(self.frame))?;
        dict.set_item("offset", pair(self.offset))?;
        dict.set_item("size", pair(self.size))?;
        dict.set_item("components", ranges)?;
        dict.set_item("max_quality_layers", self.layers)?;
        dict.set_item("as_asked", self.as_asked)?;
        Ok(dict)
    }
}

impl Answer {
    fn dict<'py>(self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let dict = PyDict::new(py);
        dict.set_item("complete", self.complete)?;
        dict.set_item("end", end_name(self.end))?;
        dict.set_item("bytes", self.bytes)?;
        dict.set_item("requests", self.requests)?;
        let window = self.window.map(|window| window.dict(py)).transpose()?;
        dict.set_item("window", window)?;
        Ok(dict)
    }
}

/// Where a series of requests ended.
struct Fetched {
    /// The last answer, if there was one.
    reply: Option<Reply>,
    end: EndReason,
    complete: bool,
}

/// How much a call takes: bytes for each request, and for them all.
#[derive(Clone, Copy)]
struct Take {
    step: u64,
    most: u64,
}

/// The fetches of one call.
struct Work<'a> {
    client: &'a mut Client,
    seen: &'a Mutex<Seen>,
    step: u64,
    left: u64,
    /// Counts at the start of the Python call, before headers or retries.
    received_before: u64,
    sent_before: u64,
}

impl Work<'_> {
    fn note(&self) {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Seen {
            size: self.client.image_size(),
            received: self.client.bytes_received(),
            held: self.client.cache().bytes(),
        };
    }

    /// Fetch until the window is complete or the bytes of the call are used up.
    fn fetch(&mut self, mut query: Query) -> Result<Fetched, Fault> {
        let mut reply = None;
        loop {
            let len = self.left.min(self.step);
            query.len = Some(len);
            let previous = self.client.requests_sent() - self.sent_before;
            let fetched = self.client.fetch(&query);
            self.note();
            let fetched = match fetched {
                Ok(fetched) => fetched,
                // What is left has no room for the next message. If nothing came
                // before that, no such call would ever bring anything.
                Err(ClientError::Stalled(end)) if len < self.step && previous > 0 => {
                    return Ok(Fetched {
                        reply,
                        end,
                        complete: false,
                    });
                }
                Err(error) => return Err(error.into()),
            };
            self.left = self.left.saturating_sub(fetched.bytes);
            let whole = fetched.is_complete();
            if whole || self.left == 0 {
                return Ok(Fetched {
                    reply: Some(fetched.reply),
                    end: fetched.end,
                    complete: whole,
                });
            }
            let sent = self.client.requests_sent() - self.sent_before;
            let (requests, bytes) = LEAST;
            if sent >= requests && self.client.cache().bytes() as u64 / sent < bytes {
                return Err(Fault::Little);
            }
            reply = Some(fetched.reply);
        }
    }

    /// The answer to a call that ended with this. The headers were not asked for
    /// with a window.
    fn answer(&self, fetched: Fetched, asked: Option<Query>) -> Answer {
        Answer {
            complete: fetched.complete,
            end: fetched.end,
            bytes: self.client.bytes_received() - self.received_before,
            requests: self.client.requests_sent() - self.sent_before,
            window: asked
                .zip(fetched.reply)
                .map(|(asked, told)| Window::new(asked, told)),
        }
    }
}

impl Held {
    /// Bring the headers, if they are not all there, and then what `part` needs.
    fn fetch(
        &mut self,
        seen: &Mutex<Seen>,
        part: Option<&PartialDecodeOptions>,
        take: Take,
    ) -> Result<Answer, Fault> {
        let mut work = Work {
            received_before: self.client.bytes_received(),
            sent_before: self.client.requests_sent(),
            client: &mut self.client,
            seen,
            step: take.step,
            left: take.most,
        };
        let result = Self::window(&mut work, &mut self.headers, part);
        if matches!(result, Err(Fault::Client(ClientError::Changed))) {
            self.headers = None;
        }
        work.note();
        result
    }

    fn window(
        work: &mut Work<'_>,
        headers: &mut Option<Option<Vec<u8>>>,
        part: Option<&PartialDecodeOptions>,
    ) -> Result<Answer, Fault> {
        // Another session may have started from nothing.
        if headers.is_none() || work.client.image_area().is_none() || part.is_none() {
            // Without a window come the headers alone.
            let mut fetched = work.fetch(Query::default())?;
            if !fetched.complete {
                return Ok(work.answer(fetched, None));
            }
            if work.client.image_area().is_none() {
                // The server says that this is all.
                return Err(ClientError::Stalled(fetched.end).into());
            }
            if headers.is_none() {
                *headers = Some(match work.client.codestream()? {
                    DataBinRebuild::Rebuilt(image) => Some(image.bytes),
                    // Some images need the header of every tile. A window brings
                    // those of its own.
                    _ => None,
                });
            }
            if part.is_none() || work.left == 0 {
                fetched.complete = part.is_none();
                return Ok(work.answer(fetched, None));
            }
        }
        let Some(part) = part else {
            return Err(Fault::Incomplete);
        };
        let area = work.client.image_area().ok_or(Fault::Incomplete)?;
        let headers = headers.as_ref().and_then(Option::as_deref);
        if let Some(headers) = headers {
            // What a decode of the whole image would refuse too is the matter of
            // that decode. The data can come all the same.
            let whole = PartialDecodeOptions::default().with_limits(part.limits);
            if let Err(error) = decode_partial_component_info(headers, part)
                && decode_partial_component_info(headers, &whole).is_ok()
            {
                return Err(Fault::Request(error));
            }
        }
        let query = window(area, part, headers)?;
        let fetched = work.fetch(query.clone())?;
        Ok(work.answer(fetched, Some(query)))
    }
}

/// The request for what `part` decodes of an image.
fn window(
    area: ImageArea,
    part: &PartialDecodeOptions,
    headers: Option<&[u8]>,
) -> Result<Query, Fault> {
    let reduce = match part.resolution {
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
        _ => 0,
    };
    let scale = 1_u64
        .checked_shl(u32::from(reduce))
        .filter(|scale| *scale <= 1 << 32)
        .ok_or(Fault::Invalid("reduce: no image has so many levels"))?;
    let start = area.start.map(|at| u64::from(at).div_ceil(scale));
    let end = area.end.map(|at| u64::from(at).div_ceil(scale));
    let size = [0, 1].map(|axis| end[axis] - start[axis]);
    if size.contains(&0) {
        return Err(Fault::Invalid("reduce: nothing is left of the image"));
    }
    let mut query = Query::default();
    query.fsiz = Some(FrameSize {
        size,
        round: Round::Down,
    });
    let (mut offset, mut length) = ([0; 2], size);
    if let Some(region) = part.region {
        let sides = [(region.x, region.width), (region.y, region.height)];
        for (axis, (from, count)) in sides.into_iter().enumerate() {
            // A component with fewer samples than the grid may begin before the
            // first sample of the frame that is in the region.
            let from = u64::from(area.start[axis]) + u64::from(from);
            let to = from + u64::from(count);
            offset[axis] = (from / scale).saturating_sub(start[axis]);
            let to = to
                .div_ceil(scale)
                .min(end[axis])
                .saturating_sub(start[axis]);
            length[axis] = to.saturating_sub(offset[axis]);
        }
        if length.contains(&0) {
            return Err(Fault::Invalid("region: it has nothing of the image"));
        }
    }
    (query.roff, query.rsiz) = (Some(offset), Some(length));
    query.layers = part.max_quality_layers.map(u64::from);
    if let ComponentSelection::Indices(wanted) = &part.components {
        let mut wanted = wanted.clone();
        // A component transform may join the first three, and a server need not
        // look at that.
        let joined = || headers.map(|headers| component_domains_differ(headers, &part.components));
        if wanted.iter().any(|component| *component < 3) && !matches!(joined(), Some(Ok(false))) {
            wanted.extend([0, 1, 2]);
        }
        query.comps = Some(ranges(wanted));
    }
    Ok(query)
}

/// Numbers in any order as ranges.
fn ranges(mut numbers: Vec<u16>) -> Vec<IndexRange> {
    numbers.sort_unstable();
    numbers.dedup();
    let mut ranges = Vec::<IndexRange>::new();
    for number in numbers.into_iter().map(u64::from) {
        match ranges.last_mut() {
            Some(range) if range.last == Some(number - 1) => range.last = Some(number),
            _ => ranges.push(IndexRange::one(number)),
        }
    }
    ranges
}

impl JpipClient {
    fn is_ours(&self) -> bool {
        self.process == std::process::id()
    }

    /// Do `work` with the client when no other call has it.
    fn with<T: Send + 'static>(
        &self,
        py: Python<'_>,
        patience: &Patience<'_>,
        work: impl FnOnce(&mut Held, &Mutex<Seen>) -> Result<T, Fault> + Send + 'static,
    ) -> PyResult<T> {
        if !self.is_ours() {
            return Err(invalid("the client belongs to the process that made it"));
        }
        let (held, seen) = (Arc::clone(&self.held), Arc::clone(&self.seen));
        let end = patience.end;
        let result = wait(py, patience, move |stop| {
            let mut held = locked(&held);
            let held = held.as_mut().ok_or(Fault::Closed)?;
            if stop.load(Ordering::SeqCst) {
                // The wait ended while another call had the client.
                return Err(ClientError::Stopped.into());
            }
            held.client.stop_with(Some(Arc::clone(stop)));
            held.client.finish_by(end);
            work(held, &seen)
        })?;
        result.map_err(|fault| fault.raise(py))
    }

    fn fetched<'py>(
        &self,
        py: Python<'py>,
        part: Option<PartialDecodeOptions>,
        take: Take,
        timeout: Option<f64>,
        cancel: Option<&CancelFlag>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let time = timeout
            .map(|timeout| limits::seconds("timeout", timeout))
            .transpose()?;
        let patience = Patience {
            cancel,
            end: time.and_then(|time| Instant::now().checked_add(time)),
        };
        self.with(py, &patience, move |held, seen| {
            held.fetch(seen, part.as_ref(), take)
        })?
        .dict(py)
    }

    fn rebuilt<'py>(&self, py: Python<'py>, codestream: bool) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self.with(py, &Patience::default(), move |held, _| {
            let image = if codestream {
                held.client.codestream()
            } else {
                held.client.picture()
            };
            match image? {
                DataBinRebuild::Rebuilt(image) => Ok(image.bytes),
                _ => Err(Fault::Incomplete),
            }
        })?;
        copied(py, &bytes)
    }

    fn seen(&self) -> Seen {
        if !self.is_ours() {
            // Here too a lock may be one that no thread gives back.
            return self.seen.try_lock().map(|seen| *seen).unwrap_or_default();
        }
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[pymethods]
impl JpipClient {
    #[new]
    #[pyo3(signature = (url, *, stream="jpp", **limits))]
    fn new(
        py: Python<'_>,
        url: String,
        stream: &str,
        limits: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let mut options = ClientOptions::default();
        options.form = match stream {
            "jpp" => StreamKind::Jpp,
            "jpt" => StreamKind::Jpt,
            _ => return Err(invalid("stream must be 'jpp' or 'jpt'")),
        };
        limits::set(limits::client(&mut options.limits), limits)?;
        let limits = options.limits;
        let client = Client::new(&url, options).map_err(|error| client_error(py, error))?;
        let held = Held {
            client,
            headers: None,
        };
        Ok(Self {
            url,
            limits,
            process: std::process::id(),
            held: Arc::new(Mutex::new(Some(held))),
            seen: Arc::default(),
        })
    }

    /// Fetch what a decode with the same `region`, `reduce`, `components` and
    /// `max_quality_layers` needs, and return what came.
    ///
    /// The call ends when the window is complete, or when about `max_bytes` have
    /// come. The same call then goes on from there. One request asks for `step`
    /// bytes. `timeout` is a number of
    /// seconds for the whole call. Without it, only each request has a limit. A
    /// fetch that ends with an exception keeps what had come.
    ///
    /// The result is a dictionary. `complete` is whether all of the window has
    /// come, `end` is the reason that the server gave for the end of its last
    /// answer, `bytes` counts everything that came for this call and `requests`
    /// what was sent. `window` has the `frame_size`, `offset`, `size`,
    /// `components` and `max_quality_layers` that the server gives, and `as_asked`
    /// is false where that is not what was asked for. It is `None` if the headers
    /// left no bytes for it.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, region=None, reduce=0, components=None, max_quality_layers=None,
        max_bytes=None, step=STEP, timeout=None, cancel=None))]
    fn fetch<'py>(
        &self,
        py: Python<'py>,
        region: Option<(u32, u32, u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        max_bytes: Option<u64>,
        step: u64,
        timeout: Option<f64>,
        cancel: Option<&CancelFlag>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let part = partial_options(
            region,
            None,
            reduce,
            components,
            max_quality_layers,
            "image",
            None,
            None,
        )?
        // Only the window matters here, not how large its samples are.
        .with_limits(DecodeLimits::default().with_max_output_samples(u64::MAX));
        if max_bytes == Some(0) {
            return Err(invalid("max_bytes must be above 0"));
        }
        if !STEPS.contains(&step) {
            return Err(invalid("step must be of 1024 to 134217728 bytes"));
        }
        let most = max_bytes.unwrap_or(u64::MAX);
        self.fetched(py, Some(part), Take { step, most }, timeout, cancel)
    }

    /// Fetch the headers alone, without samples, and return what came as `fetch`
    /// does. `image_size` then is known, and `image` gives a file that describes
    /// the image.
    #[pyo3(signature = (*, timeout=None, cancel=None))]
    fn fetch_headers<'py>(
        &self,
        py: Python<'py>,
        timeout: Option<f64>,
        cancel: Option<&CancelFlag>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let take = Take {
            step: STEP,
            most: u64::MAX,
        };
        self.fetched(py, None, take, timeout, cancel)
    }

    /// What has come so far, as `bytes` that every decoder here reads: a file if
    /// the image is one, or its codestream alone. What has not come is as it
    /// would be with fewer quality layers. Each call makes it anew.
    #[pyo3(signature = (*, codestream=false))]
    fn image<'py>(&self, py: Python<'py>, codestream: bool) -> PyResult<Bound<'py, PyBytes>> {
        self.rebuilt(py, codestream)
    }

    /// Decode what has come so far, without asking the server. It takes the
    /// arguments of `Decoder.decode` and returns a `DecodedImage`.
    #[pyo3(signature = (**request))]
    fn decode<'py>(
        &self,
        py: Python<'py>,
        request: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let image = self.rebuilt(py, false)?;
        py.get_type::<crate::general::Decoder>()
            .call1((image,))?
            .call_method("decode", (), request)
    }

    /// The width and height of the whole image, or `None` before its headers have
    /// come.
    #[getter]
    fn image_size(&self) -> Option<(u32, u32)> {
        self.seen().size.map(|[width, height]| (width, height))
    }

    /// Every byte that has come from the server, with the headers of HTTP.
    #[getter]
    fn bytes_received(&self) -> u64 {
        self.seen().received
    }

    /// The bytes of the image that the client holds.
    #[getter]
    fn bytes_held(&self) -> usize {
        self.seen().held
    }

    #[getter]
    fn url(&self) -> &str {
        &self.url
    }

    /// Every limit by name, as a new dictionary. Times are in seconds.
    #[getter]
    fn limits<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let mut limits = self.limits;
        limits::dict(py, limits::client(&mut limits))
    }

    /// Drop all that is held. The next fetch starts from nothing.
    fn forget(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, &Patience::default(), |held, seen| {
            held.client.forget();
            held.headers = None;
            let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
            (seen.size, seen.held) = (None, 0);
            Ok(())
        })
    }

    /// Tell the server that no more is wanted, and drop all that is held. The
    /// client cannot be used again. It takes no longer than `connect_time`, and
    /// nothing is raised if the server cannot be told. It does nothing the second
    /// time. A client that is not closed tells the server nothing, which then ends
    /// its session after a time.
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        if !self.is_ours() {
            // The session is that of the first process.
            return Ok(());
        }
        let (held, seen) = (Arc::clone(&self.held), Arc::clone(&self.seen));
        wait(py, &Patience::default(), move |stop| {
            // Publish the empty cache before another close can return. Other
            // calls need not wait for the server.
            let closed = {
                let mut held = locked(&held);
                seen.lock().unwrap_or_else(PoisonError::into_inner).held = 0;
                held.take()
            };
            if let Some(Held { mut client, .. }) = closed {
                client.stop_with(Some(Arc::clone(stop)));
                client.finish_by(None);
                client.close();
            }
        })
    }

    fn __enter__(this: Py<Self>) -> Py<Self> {
        this
    }

    #[pyo3(signature = (*_exception))]
    fn __exit__(&self, py: Python<'_>, _exception: &Bound<'_, PyTuple>) -> PyResult<()> {
        self.close(py)
    }

    fn __repr__(&self) -> String {
        format!("JpipClient({:?})", self.url)
    }
}
