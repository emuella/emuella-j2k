//! One request and its response.

use crate::{
    catalogue::Catalogue,
    http::{self, Body, Head},
    limits::ServerLimits,
    names::channel_name,
    plan::{Parts, Wanted},
    server::LOOK,
    store::{Failure, Planned, Store},
    view::{Answers, Survey, View},
};
use emuella_j2k::DataBinTiles;
use emuella_jpip::{
    Arrival, BinKey, EndReason, NewChannel, Next, Piece, PlaceholderChoice, Preference, Query,
    Reply, Responder, ResponseLimits, ServerModel, SessionError, Sessions, Status, StreamKind,
    Ticket, Turn, encode_end,
};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    net::TcpStream,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// What all requests share.
pub(crate) struct Shared<'a> {
    pub catalogue: &'a Catalogue,
    pub tiles: Vec<DataBinTiles<'a>>,
    pub limits: ServerLimits,
    pub hosts: Vec<String>,
    pub store: Store,
    sessions: Mutex<Sessions>,
    /// Some channel may be free for its next request.
    turns: Condvar,
    started: Instant,
    pub stopping: &'a std::sync::atomic::AtomicBool,
}

impl<'a> Shared<'a> {
    pub fn new(
        catalogue: &'a Catalogue,
        tiles: Vec<DataBinTiles<'a>>,
        limits: ServerLimits,
        hosts: Vec<String>,
        stopping: &'a std::sync::atomic::AtomicBool,
    ) -> Self {
        Self {
            catalogue,
            tiles,
            limits,
            hosts,
            store: Store::new(limits.index_bytes, limits.indexing),
            sessions: Mutex::new(Sessions::new(limits.sessions)),
            turns: Condvar::new(),
            started: Instant::now(),
            stopping,
        }
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// No request waits any longer.
    pub fn stop_waiting(&self) {
        drop(self.sessions());
        self.turns.notify_all();
        self.store.stop();
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> u64 {
        self.started
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// A request that gets no place is refused, and those after it go on.
    fn refuse(&self, cid: Option<&str>, qid: Option<u64>) {
        if let Some(cid) = cid {
            self.sessions().refuse(cid, qid, self.now());
            self.turns.notify_all();
        }
    }
}

/// The way back to the client.
pub(crate) struct Outlet<'a> {
    pub stream: &'a TcpStream,
    pub write_time: Duration,
    /// For a client that knows HTTP/1.0 alone.
    pub old: bool,
    /// The connection ends with this response.
    pub close: bool,
}

impl Outlet<'_> {
    /// All of `bytes` within the time for one part.
    pub fn write(&self, mut bytes: &[u8]) -> io::Result<()> {
        let deadline = Instant::now() + self.write_time;
        while !bytes.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match self.some(bytes, left) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => bytes = &bytes[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Some of `bytes` within `time`.
    fn some(&self, bytes: &[u8], time: Duration) -> io::Result<usize> {
        let mut stream = self.stream;
        if !cfg!(windows) {
            stream.set_write_timeout(Some(time))?;
            return stream.write(bytes);
        }
        // Another thread may shut the connection, which does not wake this one
        // there.
        let start = Instant::now();
        stream.set_nonblocking(true)?;
        let written = loop {
            match stream.write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let left = time.saturating_sub(start.elapsed());
                    if left.is_zero() {
                        break Err(error);
                    }
                    std::thread::sleep(left.min(LOOK / 10));
                }
                written => break written,
            }
        };
        stream.set_nonblocking(false)?;
        written
    }

    /// A response without a body.
    pub fn empty(&self, status: u16, headers: &[(String, String)]) -> io::Result<()> {
        self.write(&http::response_head(
            status,
            headers,
            Body::None,
            self.close,
        ))
    }

    fn body(&self) -> Body {
        if self.old {
            Body::ToTheEnd
        } else {
            Body::Chunks
        }
    }

    /// A part of a body, with the head before the first and an end after the
    /// last.
    fn part(&self, head: Option<Vec<u8>>, bytes: &[u8], last: bool) -> io::Result<()> {
        let mut text = head.unwrap_or_default();
        if self.old {
            text.extend_from_slice(bytes);
            return self.write(&text);
        }
        if !bytes.is_empty() {
            text.extend_from_slice(format!("{:x}\r\n", bytes.len()).as_bytes());
            text.extend_from_slice(bytes);
            text.extend_from_slice(b"\r\n");
        }
        if last {
            text.extend_from_slice(b"0\r\n\r\n");
        }
        self.write(&text)
    }
}

/// Why a request gets no data.
enum Stop {
    Refused(u16, Box<Reply>),
    /// The client is gone, or does not take its response.
    Io(io::Error),
}

impl Stop {
    fn status(status: impl Into<u16>) -> Self {
        Self::Refused(status.into(), Box::default())
    }
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Self::status(match failure {
            Failure::Busy => 503_u16,
            Failure::Broken => 500,
        })
    }
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Answer the request that has `head` and the fields in `text`.
pub(crate) fn answer(
    shared: &Shared<'_>,
    head: &Head,
    text: &str,
    out: &Outlet<'_>,
) -> io::Result<()> {
    let (qid, result) = match Query::parse(text, &shared.limits.query) {
        Ok(query) => (query.qid, serve(shared, head, &query, out)),
        Err(error) => {
            let (cid, qid) = Query::sender(text, &shared.limits.query);
            shared.refuse(cid.as_deref(), qid);
            (qid, Err(Stop::status(error.status().code())))
        }
    };
    match result {
        Ok(()) => Ok(()),
        Err(Stop::Io(error)) => Err(error),
        Err(Stop::Refused(status, mut reply)) => {
            reply.qid = qid;
            out.empty(status, &reply.headers().unwrap_or_default())
        }
    }
}

/// Which target a request is for, and in which form its channel sends it.
fn find_target(
    shared: &Shared<'_>,
    head: &Head,
    query: &Query,
) -> Result<(usize, Option<StreamKind>), Status> {
    let mut sessions = shared.sessions();
    sessions.expire(shared.now());
    let channel = match &query.cid {
        Some(cid) => {
            let (id, kind) = sessions.channel(cid).ok_or(Status::ServiceUnavailable)?;
            Some((shared.catalogue.by_id(id).ok_or(Status::NotFound)?, kind))
        }
        None => None,
    };
    let number = match (&query.target, channel) {
        (Some(name), _) => shared.catalogue.by_name(name),
        (None, Some((number, _))) => Some(number),
        (None, None) if !head.path.is_empty() => shared.catalogue.by_name(&head.path),
        (None, None) => query
            .tid
            .as_deref()
            .and_then(|id| shared.catalogue.by_id(id)),
    };
    let number = number.ok_or(Status::NotFound)?;
    let kind = channel.filter(|(target, _)| *target == number);
    Ok((number, kind.map(|(_, kind)| kind)))
}

/// The form of the response, and whether its messages have the longer headers.
fn stream_type(
    head: &Head,
    query: &Query,
    of_channel: Option<StreamKind>,
) -> Option<(StreamKind, bool)> {
    if !query.types.is_empty() {
        return query.stream_type(|kind| of_channel.is_none_or(|ours| ours == kind));
    }
    let accepts = |kind| {
        head.accept
            .iter()
            .any(|accepted| accepted == media_type(kind))
    };
    let tiles = accepts(StreamKind::Jpt) && !accepts(StreamKind::Jpp);
    let free = if tiles {
        StreamKind::Jpt
    } else {
        StreamKind::Jpp
    };
    Some((of_channel.unwrap_or(free), false))
}

pub(crate) fn media_type(kind: StreamKind) -> &'static str {
    match kind {
        StreamKind::Jpp => "image/jpp-stream",
        StreamKind::Jpt => "image/jpt-stream",
    }
}

fn supports(preference: &Preference) -> bool {
    match preference {
        // A response is a prefix of the whole window, in order of quality.
        Preference::Window(_) => true,
        Preference::Placeholder(choice) => *choice == PlaceholderChoice::Incremental,
        // Nothing comes that the window does not need.
        Preference::Excess(_) => true,
        _ => false,
    }
}

/// The place of a request on its channel, which it gives up in every case.
struct Place<'a, 't> {
    shared: &'a Shared<'t>,
    ticket: Ticket,
    /// A channel that the client does not know of yet.
    untold: bool,
    /// The turn has changed nothing that outlives such a channel.
    fresh: bool,
}

impl Drop for Place<'_, '_> {
    fn drop(&mut self) {
        let mut sessions = self.shared.sessions();
        if self.untold {
            sessions.close(self.ticket.channel());
        }
        sessions.finish(&self.ticket, self.shared.now());
        drop(sessions);
        self.shared.turns.notify_all();
    }
}

impl<'a> Place<'a, '_> {
    /// Wait for the turn of the request, make its plan and only then take the
    /// turn: a request that is refused changes nothing of what the session knows
    /// (D.1.4). None when a later one has taken over.
    fn wait(
        &self,
        query: &Query,
        answers: &Answers<'_, '_>,
        plan: impl FnOnce() -> Result<Planned<'a>, Failure>,
    ) -> Result<Option<Planned<'a>>, Stop> {
        // A session may end without a word to those that wait in it.
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        let shared = self.shared;
        let deadline = Instant::now() + shared.limits.queue_time;
        let refused = |error: SessionError| Stop::status(error.status().code());
        let (mut plan, mut planned) = (Some(plan), None);
        let mut sessions = shared.sessions();
        loop {
            let turn = sessions.due(&self.ticket, shared.now()).map_err(refused)?;
            if turn == Turn::Start
                && let Some(plan) = plan.take()
            {
                // Others go on while it is made, and may take over.
                drop(sessions);
                planned = Some(plan()?);
                sessions = shared.sessions();
                continue;
            }
            if turn != Turn::Wait {
                let turn = sessions.turn(&self.ticket, query, answers, shared.now());
                return Ok(match turn.map_err(refused)? {
                    Turn::Start => planned,
                    _ => None,
                });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || shared.is_stopping() {
                return Err(Failure::Busy.into());
            }
            let waited = shared.turns.wait_timeout(sessions, left.min(LOOK_AGAIN));
            sessions = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Where the server keeps what the client has.
enum Knowledge<'a, 't> {
    /// The request says it all.
    Own {
        model: ServerModel,
        /// It has closed channels.
        closed: bool,
    },
    Session(Place<'a, 't>),
}

impl Knowledge<'_, '_> {
    /// Use the model, or give a reason to end the response.
    fn with<T>(&mut self, act: impl FnOnce(&mut ServerModel) -> T) -> Result<T, EndReason> {
        match self {
            Self::Own { model, .. } => Ok(act(model)),
            Self::Session(place) => {
                let mut sessions = place.shared.sessions();
                if let Some(reason) = sessions.interruption(&place.ticket, place.shared.now()) {
                    return Err(reason);
                }
                let model = sessions.model(&place.ticket);
                model.map(act).ok_or(EndReason::SessionLimit)
            }
        }
    }

    /// Whether the request can still be refused. One that has closed channels, or
    /// had its turn in a session, has changed what the server knows, and a refusal
    /// must not (D.1.4).
    fn can_be_refused(&self) -> bool {
        match self {
            Self::Own { closed, .. } => !closed,
            Self::Session(place) => place.fresh,
        }
    }

    /// The client has the name of its new channel, and may go on with it
    /// whatever becomes of this response.
    fn is_told(&mut self) {
        if let Self::Session(place) = self {
            place.untold = false;
        }
    }

    /// These did not go out.
    fn unsent(&mut self, sent: impl Iterator<Item = (BinKey, u64)>, view: &View<'_>) {
        let act = |model: &mut ServerModel| {
            for (key, start) in sent {
                model.unsent(key, start, view);
            }
        };
        match self {
            Self::Own { model, .. } => act(model),
            // Whether the response goes on does not matter to this.
            Self::Session(place) => {
                if let Some(model) = place.shared.sessions().model(&place.ticket) {
                    act(model);
                }
            }
        }
    }
}

fn serve(shared: &Shared<'_>, head: &Head, query: &Query, out: &Outlet<'_>) -> Result<(), Stop> {
    let deadline = Instant::now() + shared.limits.response_time;
    let refused = |stop: Stop| {
        shared.refuse(query.cid.as_deref(), query.qid);
        stop
    };
    let (number, of_channel) =
        find_target(shared, head, query).map_err(|status| refused(Stop::status(status.code())))?;
    let target = &shared.catalogue.targets[number];
    let unmet = query.unmet_preferences(supports);
    if !unmet.is_empty() {
        let mut reply = Reply::default();
        reply.pref = unmet;
        return Err(refused(Stop::Refused(501, Box::new(reply))));
    }
    let (kind, extended) =
        stream_type(head, query, of_channel).ok_or_else(|| refused(Stop::status(415_u16)))?;
    let wanted = Wanted::new(target, query).ok_or_else(|| refused(Stop::status(501_u16)))?;

    let survey = Survey::new(
        (number, target),
        &shared.tiles[number],
        &shared.store,
        deadline,
    );
    // The transports are names of the client's choice, in any order.
    let offer = query
        .cnew
        .iter()
        .any(|transport| transport == "http")
        .then(channel_name);
    let make_plan = || {
        shared
            .store
            .plan(deadline, || shared.tiles[number].plan(&wanted.region))
    };
    let alone = || {
        let same = query.tid.as_ref().is_none_or(|tid| *tid == target.id);
        let most = shared.limits.sessions.bins;
        let model = ServerModel::for_request(query, &survey, same, most);
        survey.finish()?;
        let model = model.map_err(|_| Stop::status(501_u16))?;
        let closed = query.cclose.is_some();
        Ok::<_, Stop>((Knowledge::Own { model, closed }, make_plan()?))
    };
    // The channels that a request on its own closes are gone when it arrives, so
    // it must not be refused after that (D.1.4). What fails later ends a response.
    let prepared = match query {
        Query {
            cid: None,
            cclose: Some(_),
            ..
        } => Some(alone()?),
        _ => None,
    };
    let arrival = shared
        .sessions()
        .arrive(query, &target.id, kind, offer.as_deref(), shared.now());
    let mut reply = Reply::to(query, &target.id, &["http"]);
    let (mut knowledge, plan) = match arrival {
        Err(error) => return Err(refused(Stop::status(error.status().code()))),
        Ok(Arrival::Alone) => {
            // Channels may have closed.
            shared.turns.notify_all();
            match prepared {
                Some(prepared) => prepared,
                None => alone()?,
            }
        }
        Ok(Arrival::Queued {
            ticket,
            new_channel,
        }) => {
            if new_channel {
                reply.cnew = Some(NewChannel {
                    cid: ticket.channel().into(),
                    parameters: vec![("transport".into(), "http".into())],
                });
            }
            let place = Place {
                shared,
                ticket,
                untold: new_channel,
                fresh: new_channel && query.cid.is_none() && query.cclose.is_none(),
            };
            let answers = Answers::new(&survey, |answers| {
                ServerModel::new(1).update(query, answers);
            })?;
            let Some(plan) = place.wait(query, &answers, make_plan)? else {
                let headers = reply.headers().unwrap_or_default();
                return Ok(out.empty(202, &headers)?);
            };
            (Knowledge::Session(place), plan)
        }
    };

    if let Some(window) = &wanted.window {
        reply.set_window(query, window);
        reply.comps = wanted.fewer_components.clone();
        let layers = u64::from(plan.plan.layers());
        if !plan.plan.tiles().is_empty() && query.layers.is_some_and(|asked| asked > layers) {
            reply.layers = Some(layers);
        }
    }
    let head = |reply: &Reply, body| {
        let mut headers = reply.headers().map_err(|_| Stop::status(500_u16))?;
        let longer = match (extended, kind) {
            (false, _) => "",
            (true, StreamKind::Jpp) => ";ptype=ext",
            (true, StreamKind::Jpt) => ";ttype=ext",
        };
        headers.push(("Content-Type".into(), [media_type(kind), longer].concat()));
        Ok::<_, Stop>(http::response_head(200, &headers, body, out.close))
    };
    if query.len == Some(0) {
        out.write(&head(&reply, Body::None)?)?;
    } else {
        let parts = Parts::new(
            target,
            &wanted.region,
            wanted.items(target, &plan.plan, kind),
        );
        let limits = ResponseLimits {
            message_bytes: shared.limits.message_bytes,
            messages: u64::MAX,
            bytes: shared.limits.response_bytes,
            steps: shared.limits.response_steps,
            len: query.len,
        };
        let responder = Responder::new(parts, limits, EndReason::WindowDone)
            .aligned(query.align == Some(true))
            .extended(extended);
        let mut head = |len| {
            reply.len = len;
            head(&reply, out.body())
        };
        respond(&survey, responder, &mut knowledge, &mut head, out)?;
    }
    knowledge.is_told();
    Ok(())
}

/// Send the messages of a response. `head` makes its head, with the length to
/// suggest to the client.
fn respond(
    survey: &Survey<'_, '_>,
    mut responder: Responder<Parts<'_>>,
    knowledge: &mut Knowledge<'_, '_>,
    head: &mut dyn FnMut(Option<u64>) -> Result<Vec<u8>, Stop>,
    out: &Outlet<'_>,
) -> Result<(), Stop> {
    /// Enough to go out.
    const PART: usize = 32 << 10;
    let (mut started, mut goes_on) = (false, false);
    let mut bytes = Vec::new();
    // Where this response starts in each bin that it has. How much the system
    // still had to send when a connection breaks is not known, so all of it
    // counts as lost then.
    let mut sent = BTreeMap::new();
    loop {
        // The packets of one tile are at hand while messages are made and their
        // data is read, and never while the client takes them in.
        let mut end = None;
        let parts = responder.resume();
        let tile = if goes_on {
            parts.tile()
        } else {
            parts.needs().flatten()
        };
        let bins = match tile.map(|tile| survey.bins(tile)).transpose() {
            Ok(bins) => bins.flatten(),
            Err(failure) if !started && bytes.is_empty() && knowledge.can_be_refused() => {
                return Err(failure.into());
            }
            Err(failure) => {
                end = Some(match failure {
                    Failure::Busy => EndReason::ResponseLimit,
                    Failure::Broken => EndReason::Unspecified,
                });
                None
            }
        };
        if Instant::now() >= survey.deadline {
            end = Some(EndReason::ResponseLimit);
        }
        let view = View {
            target: survey.target,
            bins,
        };
        if end.is_none() {
            parts.go_on(tile, view.bins.clone());
            let mut pieces = Vec::new();
            let mut size = bytes.len();
            let made = knowledge.with(|model| {
                while size < PART {
                    match responder.next(&view, model) {
                        Ok(Next::Message(piece)) => {
                            size += piece.header.len() + (piece.end - piece.start) as usize;
                            pieces.push(piece);
                        }
                        Ok(Next::End(reason)) => return Some(reason),
                        Err(_) => return Some(EndReason::Unspecified),
                    }
                }
                None
            });
            goes_on = matches!(made, Ok(None));
            end = made.unwrap_or_else(Some);
            let all = pieces.len();
            let read = pieces
                .iter()
                .take_while(|piece| append(&view, piece, &mut bytes));
            let read = read.count();
            let mut starts = pieces.iter().map(|piece| (piece.key, piece.start));
            for (key, start) in starts.by_ref().take(read) {
                sent.entry(key).or_insert(start);
            }
            if read < all {
                knowledge.unsent(starts, &view);
                if !started && bytes.is_empty() && knowledge.can_be_refused() {
                    return Err(Failure::Broken.into());
                }
                end = Some(EndReason::Unspecified);
            }
            let parts = responder.resume();
            if end == Some(EndReason::WindowDone) && parts.needs().is_some() {
                end = None;
            }
            parts.pause();
        }
        drop(view);
        if end.is_none() && bytes.len() < PART {
            continue;
        }
        if let Some(reason) = end {
            bytes.extend_from_slice(&encode_end(reason.code()));
        }
        let first = if started {
            None
        } else {
            Some(head(responder.suggested_len())?)
        };
        started = true;
        if let Err(error) = out.part(first, &bytes, end.is_some()) {
            let view = View {
                target: survey.target,
                bins: None,
            };
            knowledge.unsent(sent.into_iter(), &view);
            return Err(error.into());
        }
        if end.is_some() {
            return Ok(());
        }
        knowledge.is_told();
        bytes.clear();
    }
}

/// Put a message after the others. False, with nothing put there, when its data
/// cannot be read.
fn append(view: &View<'_>, piece: &Piece, bytes: &mut Vec<u8>) -> bool {
    let before = bytes.len();
    bytes.extend_from_slice(&piece.header);
    let data = bytes.len();
    bytes.resize(data + (piece.end - piece.start) as usize, 0);
    let read = view.read(piece.key, piece.start, &mut bytes[data..]);
    if read.is_err() {
        bytes.truncate(before);
    }
    read.is_ok()
}
