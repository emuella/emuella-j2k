//! A client that fetches windows of one image, and what may go wrong with it.

use crate::{
    answer::media_type,
    view::bin_key,
    wire::{Connection, Framing, Incoming, Stop, Url},
};
use emuella_j2k::{
    DataBin, DataBinForm, DataBinRebuild, DataBinRebuildLimits, HeldDataBin, J2kError,
    rebuild_codestream, rebuild_file,
};
use emuella_jpip::{
    Cache, CacheLimits, Close, DataMessage, Decoder, EndReason, Event, Field, FieldError,
    ImageArea, ImageType, NewChannel, Query, Refusal, Reply, Statement, StreamKind,
};
use std::{
    cell::Cell,
    error::Error,
    fmt,
    io::{self, ErrorKind},
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

/// Which form of stream a client asks for, and what it may spend.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ClientOptions {
    /// The default is a JPP-stream, which has data for each precinct.
    pub form: StreamKind,
    pub limits: ClientLimits,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            form: StreamKind::Jpp,
            limits: ClientLimits::default(),
        }
    }
}

/// The most that a server can make a client hold and do.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ClientLimits {
    /// For a connection to one address of the host. Looking the host up is the
    /// system's work, and has the system's limits.
    pub connect_time: Duration,
    /// For the next bytes of a response to come. The connection counts as lost
    /// after that.
    pub read_time: Duration,
    /// For one call of [`Client::fetch`], with every attempt that it makes.
    pub fetch_time: Duration,
    /// How many tries one call has, including failures to connect. A request
    /// refused only because the earlier session it was to end is gone already
    /// does not count.
    pub attempts: u32,
    /// Between two attempts, after a lost connection.
    pub pause: Duration,
    /// Bytes of the status lines and headers before a response.
    pub head_bytes: usize,
    /// Headers of one response.
    pub headers: usize,
    /// Entries of a list in a header.
    pub entries: usize,
    /// Bytes of one response, with its head and framing.
    pub response_bytes: u64,
    /// What the client keeps. A response that needs more ends with
    /// [`ClientError::CacheFull`], and nothing that was held is dropped. The
    /// longest bin is also the longest message.
    pub cache: CacheLimits,
    /// The work and memory for one picture. They are lower than the defaults of
    /// the codec, since a server chooses what there is to rebuild.
    pub rebuild: DataBinRebuildLimits,
}

impl Default for ClientLimits {
    fn default() -> Self {
        Self {
            connect_time: Duration::from_secs(10),
            read_time: Duration::from_secs(30),
            fetch_time: Duration::from_secs(5 * 60),
            attempts: 3,
            pause: Duration::from_millis(200),
            head_bytes: 32 << 10,
            headers: 100,
            entries: 4096,
            response_bytes: 256 << 20,
            cache: CacheLimits {
                bytes: 128 << 20,
                bins: 1 << 16,
                ranges_per_bin: 16,
                max_bin_length: 128 << 20,
            },
            rebuild: DataBinRebuildLimits::default()
                .with_max_bytes(128 << 20)
                .with_max_packets(1 << 22)
                .with_max_packet_state(1 << 30)
                .with_max_boxes(1 << 12),
        }
    }
}

/// What went wrong for a client.
///
/// What had come before an error stays in the client's cache, except after
/// [`Changed`](Self::Changed).
#[derive(Debug)]
#[non_exhaustive]
pub enum ClientError {
    /// The URL is not `http://host:port/path`, without a query. There is no
    /// encryption.
    Url,
    /// The request has a field that only the client itself sets, or one that
    /// cannot be sent.
    Request(FieldError),
    /// No connection, or a lost one, after every attempt. It has the kind
    /// `TimedOut` when time is up.
    Io(io::Error),
    /// The server did not keep to HTTP.
    Http(&'static str),
    /// The server refused the request, or sends the client elsewhere, where it
    /// does not follow.
    Status(u16),
    /// A JPIP header that cannot be read.
    Header(FieldError),
    /// Messages that cannot be read, or contradict what is held. `Truncated` is
    /// for a response that does not say why it ends.
    Message(emuella_jpip::Error),
    /// The image is no longer the one that the client holds data of. That data
    /// is gone, and the next request is for the image that is there now.
    Changed,
    /// The cache has no room for more bytes or data-bins.
    /// [`Client::forget`] empties it.
    CacheFull,
    /// The server ends its responses before the window is complete, and brings
    /// nothing that was not held already.
    ///
    /// The reason is the one that the last response gave. After `Unspecified`
    /// or `ResponseLimit` another try later may help, since a server that is
    /// busy may have had no time for the window. After any of them a window
    /// with fewer data-bins may do.
    Stalled(EndReason),
    /// A limit of [`ClientLimits`] on this was reached.
    Limit(&'static str),
    /// The flag that [`Client::stop_with`] was given is set.
    Stopped,
    /// What the server sent makes no image, or one that is not supported, or
    /// that the client has no storage for ([`J2kError::AllocationFailed`]).
    Image(J2kError),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url => f.write_str("JPIP client: the URL is not http://host:port/path"),
            Self::Request(error) => write!(f, "JPIP client: request: {error}"),
            Self::Io(error) => write!(f, "JPIP client: connection: {error}"),
            Self::Http(what) => write!(f, "JPIP client: HTTP response: {what}"),
            Self::Status(status) => write!(f, "JPIP client: the server answered {status}"),
            Self::Header(error) => write!(f, "JPIP client: response: {error}"),
            Self::Message(error) => write!(f, "JPIP client: response: {error}"),
            Self::Changed => f.write_str("JPIP client: the image on the server has changed"),
            Self::CacheFull => f.write_str("JPIP client: the cache is full"),
            Self::Stalled(reason) => write!(f, "JPIP client: nothing new comes: {reason:?}"),
            Self::Limit(what) => write!(f, "JPIP client: {what} went over the limit"),
            Self::Stopped => f.write_str("JPIP client: the caller stopped it"),
            Self::Image(error) => write!(f, "JPIP client: image: {error}"),
        }
    }
}

impl Error for ClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Request(error) | Self::Header(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Message(error) => Some(error),
            Self::Image(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// How one request was answered.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Fetched {
    /// Where the server served something else than was asked for.
    pub reply: Reply,
    /// Why the response ended.
    pub end: EndReason,
    /// Every byte that came for this request, with headers, framing and what
    /// lost connections had brought.
    pub bytes: u64,
    /// Complete requests sent, including those that [`ClientLimits::attempts`]
    /// does not count. Saturates at [`u32::MAX`].
    pub attempts: u32,
}

impl Fetched {
    /// Whether the client now has all that the server has for the window, or as
    /// much as its `quality` asks for. If not, the same request brings more, or
    /// ends with [`ClientError::Stalled`].
    #[must_use]
    pub fn is_complete(&self) -> bool {
        is_complete(self.end)
    }
}

fn is_complete(end: EndReason) -> bool {
    matches!(
        end,
        EndReason::WindowDone | EndReason::ImageDone | EndReason::QualityLimit
    )
}

/// Whether the calls for one window get anywhere.
#[derive(Debug, Default)]
struct Progress {
    wanted: Option<Query>,
    /// The last call was for the same window.
    again: bool,
    /// This call brought something new.
    grew: bool,
    /// What came since then and was held already, now or before the client had
    /// to start from nothing, with one for each message that had no bytes.
    repeated: usize,
    /// The last response had messages.
    any: bool,
    /// This call had to start from nothing.
    emptied: bool,
    /// The most bytes that were held whenever a call for this window had to
    /// start from nothing. Only what comes beyond them is new, or a server
    /// whose sessions keep ending could send the same for ever.
    most: usize,
}

impl Progress {
    fn start(&mut self, wanted: &Query) {
        if self.wanted.as_ref() != Some(wanted) {
            *self = Self {
                wanted: Some(wanted.clone()),
                ..Self::default()
            };
            return;
        }
        // The last call may have ended with an error after that.
        if self.grew {
            self.repeated = 0;
        }
        (self.again, self.grew, self.emptied) = (true, false, false);
    }

    /// A message with `size` bytes came. `changed` is whether the cache did
    /// not have all of it, and `held` how many bytes there are now.
    fn note(&mut self, size: usize, changed: bool, held: usize) {
        self.any = true;
        if changed && (self.most == 0 || held > self.most) {
            self.grew = true;
        } else {
            self.repeated = self.repeated.saturating_add(size.max(1));
        }
    }
}

/// Whether a request that failed is worth sending once more.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Again {
    No,
    Yes,
    /// It is, and that does not count as an attempt.
    Free,
}

#[derive(Debug)]
struct Channel {
    cid: String,
    /// Where requests on the channel go.
    path: String,
}

/// A blocking JPIP client for one image, over HTTP/1.1 without encryption.
///
/// It keeps what it has received, and opens a session in which the server knows
/// what that is. When the connection or the session is lost, it opens another
/// and says what it holds, so nothing that arrived is sent again. It sends one
/// request at a time.
///
/// Nothing is sent when it is dropped. [`close`](Self::close) tells the server
/// that the session is over.
pub struct Client {
    url: Url,
    form: StreamKind,
    limits: ClientLimits,
    connection: Option<Connection>,
    channel: Option<Channel>,
    /// A channel that the client has given up, and has not told the server of.
    given_up: Option<String>,
    /// The server offers only channels that are of no use here.
    alone: bool,
    cache: Cache,
    sent: u64,
    received: u64,
    progress: Progress,
    /// When all calls must have ended.
    end: Option<Instant>,
    /// Ends all calls while it is set.
    stop: Option<Arc<AtomicBool>>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("url", &self.url)
            .field("form", &self.form)
            .field("bytes_received", &self.received)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client for the image at `url`, such as `http://localhost:8080/map`.
    /// It connects when something is fetched.
    ///
    /// # Errors
    /// `Url` for any other form of URL. The path must be encoded as it is to be
    /// sent.
    pub fn new(url: &str, options: ClientOptions) -> Result<Self, ClientError> {
        let ClientOptions { form, limits } = options;
        Ok(Self {
            url: Url::parse(url).ok_or(ClientError::Url)?,
            form,
            limits,
            connection: None,
            channel: None,
            given_up: None,
            alone: false,
            cache: Cache::for_stream(form, limits.cache),
            sent: 0,
            received: 0,
            progress: Progress::default(),
            end: None,
            stop: None,
        })
    }

    /// Let no call of [`fetch`](Self::fetch) or [`close`](Self::close) from now on
    /// last longer than until `end`, or than the limits alone say without one.
    /// Several calls then have one limit together. One that is over it ends with
    /// an [`Io`](ClientError::Io) of the kind `TimedOut`. The system may take longer
    /// to look up the name of a host, which nothing here can cut short.
    pub fn finish_by(&mut self, end: Option<Instant>) {
        self.end = end;
    }

    /// Let calls of [`fetch`](Self::fetch) and [`close`](Self::close) end soon
    /// after another thread sets `stop`, and at once while it is set. A fetch then
    /// ends with [`Stopped`](ClientError::Stopped), and what had come is kept. It
    /// takes the place of an earlier flag, and `None` takes that away.
    ///
    /// The look-up of a host and the wait for a connection to it are not cut
    /// short. They have the limits of the system and of
    /// [`ClientLimits::connect_time`]. On Windows the sending of a request is not
    /// either, and ends when the time of the call is up.
    pub fn stop_with(&mut self, stop: Option<Arc<AtomicBool>>) {
        self.stop = stop;
    }

    /// `time` from now, or the end of all calls when that is sooner.
    fn deadline(&self, time: Duration) -> Instant {
        let deadline = Instant::now() + time;
        self.end.map_or(deadline, |end| end.min(deadline))
    }

    /// Ask for a window, and take in what comes until the response ends.
    ///
    /// `wanted` may have the fields that say what to send: `fsiz`, `roff`,
    /// `rsiz`, `comps`, `layers`, `quality`, `metareq`, `len`, `align`, `cap`
    /// and `pref`. The rest are the client's own work.
    ///
    /// A server may end a response before the window is complete, and does so
    /// after `len` bytes. The same call then goes on from there. When nothing new
    /// comes any more it is an error, so calls until the window is complete come
    /// to an end. That does not hold for a `len` of 0, which asks for headers
    /// alone: such a call never completes a window, and never is that error.
    ///
    /// An image without an identifier is held for one session only, and the
    /// client starts from nothing when that ends. Calls then come to an end too:
    /// what was held before is new only once.
    ///
    /// # Errors
    /// Every kind but `Url` and `Image`. The client can be used again after any
    /// of them.
    pub fn fetch(&mut self, wanted: &Query) -> Result<Fetched, ClientError> {
        check(wanted).map_err(ClientError::Request)?;
        let deadline = self.deadline(self.limits.fetch_time);
        let (sent, received) = (self.sent, self.received);
        let mut counted = 1;
        self.progress.start(wanted);
        let stop = self.stop.clone();
        let stop = Stop(stop.as_deref());
        loop {
            stop.check()?;
            let (error, again) = match self.attempt(wanted, deadline) {
                Ok((_, end)) if self.is_stalled(end, wanted.len) => {
                    return Err(ClientError::Stalled(end));
                }
                Ok((reply, end)) => {
                    return Ok(Fetched {
                        reply,
                        end,
                        bytes: self.received - received,
                        attempts: u32::try_from(self.sent - sent).unwrap_or(u32::MAX),
                    });
                }
                Err(fault) => fault,
            };
            let left = deadline.saturating_duration_since(Instant::now());
            let free = again == Again::Free;
            if again == Again::No || left.is_zero() || !free && counted >= self.limits.attempts {
                return Err(error);
            }
            if matches!(error, ClientError::Io(_)) {
                stop.sleep(self.limits.pause.min(left))?;
            }
            counted += u32::from(!free);
        }
    }

    /// Whether the same request would bring nothing new after a response that ended
    /// like this.
    fn is_stalled(&mut self, end: EndReason, len: Option<u64>) -> bool {
        let progress = &mut self.progress;
        if is_complete(end) {
            progress.repeated = 0;
            return false;
        }
        if len == Some(0) {
            return false;
        }
        // Without a session or an identifier, each call starts from nothing.
        if progress.emptied && self.channel.is_none() {
            return progress.again && self.cache.bytes() <= progress.most;
        }
        // A server that was not told of everything may send all of it once more.
        let held = self.cache.bytes().max(progress.most) + self.cache.bin_count();
        !progress.grew && (!progress.any || progress.repeated >= held)
    }

    /// The picture in what has come so far, as a file or codestream that every
    /// decode function reads. What has not come is as it would be with fewer
    /// quality layers or resolutions, and more data never contradicts it.
    ///
    /// Each call does the whole work again, so ask when there is a use for the
    /// picture and not whenever data arrives.
    ///
    /// # Errors
    /// `Image`, for data that no image has or that goes over
    /// [`ClientLimits::rebuild`].
    pub fn picture(&self) -> Result<DataBinRebuild, ClientError> {
        let held = |bin| self.held(bin);
        rebuild_file(&held, self.bins(), &self.limits.rebuild).map_err(ClientError::Image)
    }

    /// As [`picture`](Self::picture), but always the codestream alone, also of an
    /// image that is a file on the server. Its colour is not in that.
    ///
    /// # Errors
    /// As for [`picture`](Self::picture).
    pub fn codestream(&self) -> Result<DataBinRebuild, ClientError> {
        let held = |bin| self.held(bin);
        rebuild_codestream(&held, self.bins(), &self.limits.rebuild).map_err(ClientError::Image)
    }

    /// The data-bins that have the packets.
    fn bins(&self) -> DataBinForm {
        match self.form {
            StreamKind::Jpp => DataBinForm::Precincts,
            StreamKind::Jpt => DataBinForm::Tiles,
        }
    }

    fn held(&self, bin: DataBin) -> Option<HeldDataBin<'_>> {
        let (bytes, complete) = self.cache.held(bin_key(bin)?)?;
        Some(HeldDataBin::new(bytes, complete))
    }

    /// The width and height of the whole image, once the cache has enough of
    /// its main header to read the image area. A query without a frame size
    /// requests the headers. Check for `None` even if the server reports that
    /// the window is complete.
    #[must_use]
    pub fn image_size(&self) -> Option<[u32; 2]> {
        let ImageArea { start, end } = self.image_area()?;
        Some([0, 1].map(|axis| end[axis] - start[axis]))
    }

    /// Where the image is on the reference grid, once [`Self::image_size`] is
    /// known. An image that does not start at the origin has frames of other
    /// sizes than its own size alone gives.
    #[must_use]
    pub fn image_area(&self) -> Option<ImageArea> {
        // SOC, and SIZ up to where its tiles are given.
        let header = self.held(DataBin::MainHeader)?.bytes.get(..24)?;
        let number = |at: usize| Some(u32::from_be_bytes(header[at..at + 4].try_into().ok()?));
        if header[..4] != [0xff, 0x4f, 0xff, 0x51] {
            return None;
        }
        let area = ImageArea {
            start: [number(16)?, number(20)?],
            end: [number(8)?, number(12)?],
        };
        [0, 1]
            .into_iter()
            .all(|axis| area.start[axis] < area.end[axis])
            .then_some(area)
    }

    /// What the client holds.
    #[must_use]
    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// Complete HTTP requests written by all calls to [`fetch`](Self::fetch),
    /// including retries and calls that ended with an error. A failed connection
    /// or partial write before a request is complete adds nothing. Like
    /// [`bytes_received`](Self::bytes_received), this saturates at [`u64::MAX`]
    /// and survives [`forget`](Self::forget).
    #[must_use]
    pub fn requests_sent(&self) -> u64 {
        self.sent
    }

    /// Every byte that has come from the server, with headers and framing.
    #[must_use]
    pub fn bytes_received(&self) -> u64 {
        self.received
    }

    /// Drop all that is held. The next request starts a new session.
    pub fn forget(&mut self) {
        self.cache = Cache::for_stream(self.form, self.limits.cache);
        self.progress = Progress::default();
        self.give_up();
    }

    /// Tell the server that the session is over, if there is one. Nothing is
    /// lost when that does not reach it, as it ends the session by itself after
    /// a time.
    pub fn close(mut self) {
        let deadline = self.deadline(self.limits.connect_time);
        if let Some(Channel { cid, path }) = self.channel.take() {
            let mut query = Query::default();
            query.cid = Some(cid);
            query.cclose = Some(Close::All);
            query.len = Some(0);
            if let (Ok(query), Ok(mut connection)) = (query.encode(), self.connect(deadline)) {
                let text = request(&self.url, &path, &query, self.form);
                // Once there is an answer the server has read it, and the answer
                // itself changes nothing.
                let stop = Stop(self.stop.as_deref());
                let _ = connection.send(&text, deadline, stop);
                let _ = Incoming {
                    connection: &mut connection,
                    limits: &self.limits,
                    deadline,
                    stop,
                    received: &mut self.received,
                    ended: &Cell::new(None),
                    budget: self.limits.response_bytes,
                }
                .head();
            }
        }
    }

    /// The channel is not used any more. The server may believe that more has
    /// arrived than has.
    fn give_up(&mut self) {
        if let Some(channel) = self.channel.take() {
            self.given_up = Some(channel.cid);
        }
    }

    /// The connection that there is, or a new one if the server has closed it.
    fn connect(&mut self, deadline: Instant) -> io::Result<Connection> {
        match self.connection.take().filter(Connection::is_ready) {
            Some(connection) => Ok(connection),
            None => Connection::open(&self.url, &self.limits, deadline),
        }
    }

    /// Send the request once.
    fn attempt(
        &mut self,
        wanted: &Query,
        deadline: Instant,
    ) -> Result<(Reply, EndReason), (ClientError, Again)> {
        let text = self.query(wanted).map_err(|error| (error, Again::No))?;
        let connection = match self.connect(deadline) {
            Ok(connection) => connection,
            Err(error) => return Err((error.into(), Again::Yes)),
        };
        let given_up = self.given_up.take();
        let error = match self.exchange(connection, &text, wanted.len, deadline) {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        match error {
            // The session is over, or the channel to close was.
            ClientError::Status(503) => {
                // There is a channel to close only while there is no other, and
                // it is named in one request, so this comes once for each.
                let again = match (&given_up, &self.channel) {
                    (Some(_), _) => Again::Free,
                    (None, Some(_)) => Again::Yes,
                    (None, None) => Again::No,
                };
                self.give_up();
                Err((error, again))
            }
            // A request that is refused changes nothing (D.1.4).
            ClientError::Status(_) => {
                self.given_up = given_up;
                Err((error, Again::No))
            }
            _ => {
                self.give_up();
                let lost = matches!(error, ClientError::Io(_));
                Err((error, if lost { Again::Yes } else { Again::No }))
            }
        }
    }

    /// The fields of the request, with what the server must know of the client.
    fn query(&self, wanted: &Query) -> Result<String, ClientError> {
        let mut query = wanted.clone();
        query.types = vec![ImageType::Stream {
            kind: self.form,
            extended: false,
        }];
        query.tid = Some(self.cache.identity().unwrap_or("0").into());
        if let Some(channel) = &self.channel {
            query.cid = Some(channel.cid.clone());
            return query.encode().map_err(ClientError::Request);
        }
        if !self.alone {
            query.cnew = vec!["http".into()];
        }
        let given_up = self.given_up.clone();
        query.cclose = given_up.map(|cid| Close::Channels(vec![cid]));
        // The headers first, and then the lowest resolutions of a JPP-stream.
        let (data, mut held): (Vec<_>, Vec<_>) =
            (self.cache.model().into_iter()).partition(|(key, _)| [0, 4].contains(&key.class));
        held.extend(data);
        let mut statements = Vec::new();
        for (key, known) in held.into_iter().take(MOST_STATEMENTS) {
            statements.extend(Statement::declare(&[(key, known)].into()));
        }
        loop {
            // What is left out is sent again, and does no harm.
            query.model = (!statements.is_empty()).then(|| statements.clone());
            let text = query.encode().map_err(ClientError::Request)?;
            if text.len() <= MOST_QUERY || statements.is_empty() {
                return Ok(text);
            }
            statements.truncate(statements.len() * 3 / 4);
        }
    }

    /// Send a request, and take in its response.
    fn exchange(
        &mut self,
        mut connection: Connection,
        query: &str,
        len: Option<u64>,
        deadline: Instant,
    ) -> Result<(Reply, EndReason), ClientError> {
        let Self {
            url, form, limits, ..
        } = self;
        let stop = Stop(self.stop.as_deref());
        let path = self.channel.as_ref().map_or(&url.path, |on| &on.path);
        connection.send(&request(url, path, query, *form), deadline, stop)?;
        self.sent = self.sent.saturating_add(1);
        let ended = Cell::new(None);
        let mut incoming = Incoming {
            connection: &mut connection,
            limits,
            deadline,
            stop,
            received: &mut self.received,
            ended: &ended,
            budget: limits.response_bytes,
        };
        let head = incoming.head()?;
        let empty = head.framing == Framing::Length(0);
        if head.status != 200 {
            if empty && !head.close {
                self.connection = Some(connection);
            }
            return Err(ClientError::Status(head.status));
        }
        let headers = head.headers.iter();
        let headers = headers.map(|(name, value)| (name.as_str(), value.as_str()));
        let reply = Reply::parse(headers, limits.entries).map_err(ClientError::Header)?;
        let is_stream = head.header("content-type").is_some_and(|value| {
            let value = value.split(';').next().unwrap_or_default();
            value
                .trim_ascii_end()
                .eq_ignore_ascii_case(media_type(*form))
        });
        if !empty && !is_stream {
            return Err(ClientError::Http("a body that is not the stream asked for"));
        }

        let held = self.cache.bytes();
        if !is_same(
            &mut self.cache,
            reply.tid.as_deref(),
            self.channel.is_some(),
        )
        .map_err(ClientError::Message)?
        {
            self.progress = Progress::default();
            return Err(ClientError::Changed);
        }
        let progress = &mut self.progress;
        progress.any = false;
        if self.cache.bytes() < held {
            progress.emptied = true;
            progress.most = progress.most.max(held);
        }
        if let Some(new) = reply.cnew.as_ref().filter(|_| self.channel.is_none()) {
            self.channel = reachable(new, url);
            self.alone = self.channel.is_none();
        }

        let (cache, mut end) = (&mut self.cache, None);
        let mut decoder = Decoder::for_stream(*form, limits.cache.max_bin_length);
        let result = incoming.body(head.framing, &mut |bytes| {
            let mut why = None;
            let pushed = decoder.push(bytes, |event| {
                match event {
                    Event::Data(_) if Instant::now() >= deadline => {
                        why = Some(io::Error::from(ErrorKind::TimedOut).into());
                    }
                    Event::Data(data) if !has_room(cache, &limits.cache, &data) => {
                        why = Some(ClientError::CacheFull);
                    }
                    Event::Data(data) => {
                        let (key, size) = (data.key, data.bytes.len());
                        let known = |cache: &Cache| {
                            let held = cache.held(key);
                            let held = held.map(|(bytes, whole)| (bytes.len(), whole));
                            (held, cache.bytes())
                        };
                        let before = known(cache);
                        let result = cache.insert(data);
                        progress.note(size, known(cache) != before, cache.bytes());
                        if result == Err(emuella_jpip::Error::Limit) {
                            // There was room, so an empty cache is no help.
                            let what = "the length or the number of pieces of a data-bin";
                            why = Some(ClientError::Limit(what));
                        }
                        return result;
                    }
                    Event::End { reason } => {
                        end = Some(EndReason::from_code(reason));
                        ended.set(Some(Instant::now()));
                        return Ok(());
                    }
                }
                Err(emuella_jpip::Error::Limit)
            });
            pushed.map_err(|error| why.unwrap_or(ClientError::Message(error)))
        });
        // After the last message there is only the framing, whose loss does not
        // matter.
        let whole = result.is_ok();
        match result {
            Err(error @ ClientError::Message(_)) => return Err(error),
            Err(error) if end.is_none() => return Err(error),
            _ => {}
        }
        let end = match end {
            Some(end) => end,
            // Such a request wants the headers alone.
            None if empty && len == Some(0) => EndReason::ByteLimit,
            None => return Err(ClientError::Message(emuella_jpip::Error::Truncated)),
        };
        if whole && !head.close {
            self.connection = Some(connection);
        }
        if end == EndReason::SessionLimit {
            self.channel = None;
        }
        Ok((reply, end))
    }
}

/// Statements on the cache in one request, and bytes of a query. Servers have
/// limits on both, and the text gives none.
const MOST_STATEMENTS: usize = 4096;
const MOST_QUERY: usize = 60 << 10;

/// The whole of a request. A long one goes in a body, as F.2 prefers.
fn request(url: &Url, path: &str, query: &str, form: StreamKind) -> Vec<u8> {
    const MOST_IN_URL: usize = 4 << 10;
    let headers = format!(
        "Host: {}\r\nAccept: {}\r\n",
        url.authority,
        media_type(form)
    );
    if query.len() <= MOST_IN_URL {
        format!("GET {path}?{query} HTTP/1.1\r\n{headers}\r\n")
    } else {
        format!(
            "POST {path} HTTP/1.1\r\n{headers}Content-Type: \
             application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{query}",
            query.len()
        )
    }
    .into_bytes()
}

/// Refuse the fields that the client sets itself, and those that ask for more
/// than one codestream.
fn check(wanted: &Query) -> Result<(), FieldError> {
    let theirs = [
        (Field::Target, wanted.target.is_some()),
        (Field::TargetId, wanted.tid.is_some()),
        (Field::ChannelId, wanted.cid.is_some()),
        (Field::NewChannel, !wanted.cnew.is_empty()),
        (Field::CloseChannel, wanted.cclose.is_some()),
        (Field::RequestId, wanted.qid.is_some()),
        (Field::Codestreams, wanted.stream.is_some()),
        (Field::Wait, wanted.wait.is_some()),
        (Field::TimedWait, wanted.twait.is_some()),
        (Field::Type, !wanted.types.is_empty()),
        (Field::Model, wanted.model.is_some()),
        (Field::TilePartModel, wanted.tpmodel.is_some()),
        (Field::Need, wanted.need.is_some()),
        (Field::TilePartNeed, wanted.tpneed.is_some()),
        (Field::ModelSet, wanted.mset.is_some()),
        (Field::Handled, wanted.handled),
    ];
    match theirs.into_iter().find(|(_, set)| *set) {
        Some((field, _)) => Err(FieldError {
            field: Some(field),
            refusal: Refusal::Unsupported,
        }),
        None => wanted.encode().map(|_| ()),
    }
}

/// Whether a response is about the image that the cache has data of. If not,
/// the cache is empty after this, and has the new identifier.
///
/// A server that gives an image no identifier, or `0`, makes no promise beyond
/// one session, so a cache of that is emptied when another starts.
fn is_same(
    cache: &mut Cache,
    told: Option<&str>,
    on_channel: bool,
) -> Result<bool, emuella_jpip::Error> {
    let known = cache.identity().map(String::from);
    let now = told.or(known.as_deref()).unwrap_or("0").to_string();
    let same = match known.as_deref() {
        None => true,
        Some("0") if !on_channel => true,
        Some(known) => known == now,
    };
    if !same || !on_channel {
        cache.bind_identity(&now)?;
    }
    Ok(same)
}

/// Where the channel is, if that is on the same server and over HTTP. The client
/// goes nowhere else, whatever a server says.
fn reachable(new: &NewChannel, url: &Url) -> Option<Channel> {
    let mut path = url.path.clone();
    for (name, value) in &new.parameters {
        let ours = match name.as_str() {
            "transport" => value == "http",
            "host" => value.eq_ignore_ascii_case(&url.host),
            "port" => value.parse() == Ok(url.port),
            "path" => {
                path = ["/", value.strip_prefix('/').unwrap_or(value)].concat();
                // `Reply::parse` takes nothing here that a URL would not.
                true
            }
            _ => true,
        };
        if !ours {
            return None;
        }
    }
    Some(Channel {
        cid: new.cid.clone(),
        path,
    })
}

/// Whether the cache takes this in without dropping something else. What it has
/// of these bytes already needs no room.
fn has_room(cache: &Cache, limits: &CacheLimits, data: &DataMessage<'_>) -> bool {
    let held = cache.held(data.key);
    let start = held.map_or(0, |(bytes, _)| bytes.len() as u64);
    let again = start.saturating_sub(data.offset);
    let new = (data.bytes.len() as u64).saturating_sub(again);
    let bytes = (cache.bytes() as u64).saturating_add(new);
    bytes <= limits.bytes as u64 && (held.is_some() || cache.bin_count() < limits.bins)
}
