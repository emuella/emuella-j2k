//! Sessions, their channels, and the order in which requests have their turn.
use crate::{
    ClientProfile, Close, EndReason, Layout, Query, ServerModel, Status, StreamKind, syntax::is_id,
};
use alloc::{collections::BTreeMap, string::String, vec::Vec};

/// How much a server keeps for its clients. Times are in whatever unit the
/// caller counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionLimits {
    pub sessions: usize,
    /// Channels of one session.
    pub channels: usize,
    /// Requests of one channel that wait for their turn.
    pub waiting: usize,
    /// Bins remembered for one target of one session.
    pub bins: usize,
    /// Capabilities remembered for one channel.
    pub capabilities: usize,
    /// A session without requests ends after this.
    pub idle: u64,
    /// Any session ends after this.
    pub lifetime: u64,
}
/// A request that has a place in the queue of its channel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ticket {
    channel: String,
    number: u64,
}
impl Ticket {
    pub fn channel(&self) -> &str {
        &self.channel
    }
}
/// How a request is to be served.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Arrival {
    /// On its own, with a model from [`ServerModel::for_request`].
    Alone,
    /// In a session. `new_channel` says that the channel offered was taken,
    /// which the reply must then name.
    Queued { ticket: Ticket, new_channel: bool },
}
/// Whether a request that has a ticket may start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Turn {
    /// Requests before it are not done. Ask again when one is.
    Wait,
    Start,
    /// A later request has taken its place. The answer is status 202.
    Superseded,
}
/// Why a session cannot take a request. None of them changes any state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionError {
    /// There is no such channel, or no longer.
    Channel,
    /// There is no room for another request on the channel, or for a channel
    /// to another target.
    Full,
    /// The request has a `qid` that has had its turn or is in the queue.
    RequestId,
    /// The channel is to another target.
    Target,
    /// The session sends this target in the other form of stream.
    Type,
    /// The channels to close are not all of one session.
    Close,
    /// More capabilities than are remembered.
    Capabilities,
    /// The channel offered has a name that is in use or that no channel can
    /// have. The caller is at fault, not the client.
    NewChannel,
}
impl SessionError {
    pub fn status(self) -> Status {
        match self {
            Self::Channel | Self::Full | Self::NewChannel => Status::ServiceUnavailable,
            Self::RequestId | Self::Target | Self::Close => Status::BadRequest,
            Self::Type => Status::UnsupportedMediaType,
            Self::Capabilities => Status::NotImplemented,
        }
    }
}

struct Entry {
    number: u64,
    qid: Option<u64>,
    waits: bool,
    /// The channel is there because of this request.
    opens: bool,
}
struct Channel {
    target: String,
    profile: ClientProfile,
    /// The next `qid` to have its turn. None after the largest there is.
    next: Option<u64>,
    /// The request that made the channel had no `qid`, and none has come since.
    unnumbered: bool,
    queue: Vec<Entry>,
    /// Numbers not yet reached whose requests were refused or given up, as
    /// runs, first and last, that do not touch.
    refused: Vec<[u64; 2]>,
    running: Option<u64>,
    /// To close once the running request is done.
    close: Option<Close>,
    closing: bool,
}
impl Channel {
    /// The `qid` that comes next. After an opening request without one that is
    /// 1 if there is such a request, and otherwise 2.
    fn awaited(&self) -> Option<u64> {
        let one = self.queue.iter().any(|entry| entry.qid == Some(1)) || self.is_refused(1);
        if self.unnumbered && one {
            Some(1)
        } else {
            self.next
        }
    }
    fn is_refused(&self, qid: u64) -> bool {
        self.refused
            .iter()
            .any(|[first, last]| (*first..=*last).contains(&qid))
    }
    /// Whether the number has had its turn, is in the queue or was refused.
    fn is_used(&self, qid: u64) -> bool {
        let passed = self.next.is_none_or(|next| qid < next) && !(self.unnumbered && qid == 1);
        passed || self.is_refused(qid) || self.queue.iter().any(|other| other.qid == Some(qid))
    }
    /// Count a number as used. False says that there is no room to.
    fn refuse(&mut self, qid: u64, most: usize) -> bool {
        if self.is_used(qid) {
            return true;
        }
        // Join it to the runs that it touches.
        let mut run = [qid, qid];
        self.refused.retain(|&[first, last]| {
            if last.checked_add(1) == Some(qid) {
                run[0] = first;
            } else if qid.checked_add(1) == Some(first) {
                run[1] = last;
            } else {
                return true;
            }
            false
        });
        self.refused.push(run);
        self.line_up();
        self.refused.len() <= most
    }
    /// The place in the queue of the request that may go now.
    fn line_up(&mut self) -> Option<usize> {
        loop {
            let awaited = self.awaited();
            let run = self.refused.iter().position(|[first, last]| {
                awaited.is_some_and(|awaited| (*first..=*last).contains(&awaited))
            });
            let Some(run) = run else {
                return self
                    .queue
                    .iter()
                    .position(|entry| entry.qid.is_none() || entry.qid == awaited);
            };
            let [_, last] = self.refused.remove(run);
            self.pass(last);
        }
    }
    fn pass(&mut self, qid: u64) {
        self.next = qid.checked_add(1);
        self.unnumbered = false;
    }
    fn overtaken(&mut self) -> bool {
        self.line_up().is_some_and(|at| !self.queue[at].waits)
    }
}
struct Target {
    kind: StreamKind,
    model: ServerModel,
}
struct Session {
    started: u64,
    active: u64,
    channels: BTreeMap<String, Channel>,
    targets: BTreeMap<String, Target>,
}
impl Session {
    fn over(&self, now: u64, limits: &SessionLimits) -> bool {
        now.saturating_sub(self.started) >= limits.lifetime
            || (now.saturating_sub(self.active) >= limits.idle
                && self
                    .channels
                    .values()
                    .all(|channel| channel.running.is_none()))
    }
}

/// All sessions of a server, without any I/O, clock or lock of its own.
///
/// For each request, call [`arrive`](Self::arrive), then
/// [`turn`](Self::turn) until it says to start, then make the response with
/// [`model`](Self::model) while asking [`interruption`](Self::interruption)
/// between messages, and at last [`finish`](Self::finish), whatever happened.
/// A request that is refused must not change what a session knows (D.1.4), so
/// what may fail is best done when [`due`](Self::due) says that the turn is
/// there, and before `turn` takes it.
pub struct Sessions {
    limits: SessionLimits,
    sessions: BTreeMap<u64, Session>,
    channels: BTreeMap<String, u64>,
    next: u64,
}
impl Sessions {
    pub fn new(limits: SessionLimits) -> Self {
        Self {
            limits,
            sessions: BTreeMap::new(),
            channels: BTreeMap::new(),
            next: 0,
        }
    }
    /// Sessions that are open.
    pub fn len(&self) -> usize {
        self.sessions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
    /// The target of a channel and the form in which its session sends it, for
    /// a request that names neither.
    pub fn channel(&self, cid: &str) -> Option<(&str, StreamKind)> {
        let session = self.sessions.get(self.channels.get(cid)?)?;
        let target = &session.channels.get(cid)?.target;
        Some((target, session.targets.get(target)?.kind))
    }
    /// Give a request its place.
    ///
    /// `tid` is the identifier of its target, which must differ between
    /// targets and change with their data. `offer` is the name of a new
    /// channel, for a request with a `cnew` that the server grants. Names must
    /// be hard to guess: whoever knows one can use the channel.
    ///
    /// Without room for the new channel the request is served as if it had not
    /// asked for one, unless it names another target than its channel's. After
    /// an error, give the request to [`refuse`](Self::refuse).
    pub fn arrive(
        &mut self,
        query: &Query,
        tid: &str,
        kind: StreamKind,
        offer: Option<&str>,
        now: u64,
    ) -> Result<Arrival, SessionError> {
        self.expire(now);
        let offer = offer.filter(|_| !query.cnew.is_empty() && query.fits_a_session());
        let home = match &query.cid {
            Some(cid) => Some(self.open_channel(cid)?),
            None => None,
        };
        if let Some(Close::Channels(channels)) = &query.cclose {
            let mut one = home;
            for cid in channels {
                let id = self.open_channel(cid)?;
                if *one.get_or_insert(id) != id {
                    return Err(SessionError::Close);
                }
            }
        }
        let qid = query.qid.filter(|qid| *qid != 0);
        let mut offer = offer;
        if let Some(cid) = offer {
            let home = home.zip(query.cid.as_deref());
            match self.new_channel(cid, home, tid, kind, qid, now) {
                Err(SessionError::Full)
                    if home.is_none_or(|(_, cid)| {
                        self.channel(cid).is_some_and(|(target, _)| target == tid)
                    }) =>
                {
                    offer = None;
                }
                other => other?,
            }
        }
        let (cid, new_channel) = match (offer, &query.cid) {
            (Some(offer), _) => (offer, true),
            (None, Some(cid)) => (cid.as_str(), false),
            (None, None) => {
                if let Some(Close::Channels(channels)) = &query.cclose {
                    for cid in channels {
                        self.close(cid);
                    }
                }
                return Ok(Arrival::Alone);
            }
        };
        let limits = self.limits;
        // A new session has taken a number too.
        let number = self.next;
        let entry = Entry {
            number,
            qid,
            waits: query.wait == Some(true),
            opens: new_channel,
        };
        let id = *self.channels.get(cid).ok_or(SessionError::Channel)?;
        let session = self.sessions.get_mut(&id).ok_or(SessionError::Channel)?;
        let channel = session.channels.get_mut(cid).ok_or(SessionError::Channel)?;
        if channel.target != tid {
            return Err(SessionError::Target);
        }
        if session
            .targets
            .get(tid)
            .is_none_or(|target| target.kind != kind)
        {
            return Err(SessionError::Type);
        }
        place(channel, entry, limits.waiting)?;
        session.active = session.active.max(now);
        self.next += 1;
        Ok(Arrival::Queued {
            ticket: Ticket {
                channel: cid.into(),
                number,
            },
            new_channel,
        })
    }
    fn open_channel(&self, cid: &str) -> Result<u64, SessionError> {
        let id = self.channels.get(cid).ok_or(SessionError::Channel)?;
        let channel = self
            .sessions
            .get(id)
            .and_then(|session| session.channels.get(cid));
        match channel {
            Some(channel) if !channel.closing => Ok(*id),
            _ => Err(SessionError::Channel),
        }
    }
    fn new_channel(
        &mut self,
        cid: &str,
        home: Option<(u64, &str)>,
        tid: &str,
        kind: StreamKind,
        qid: Option<u64>,
        now: u64,
    ) -> Result<(), SessionError> {
        if !is_id(cid) || cid.len() > 255 || self.channels.contains_key(cid) {
            return Err(SessionError::NewChannel);
        }
        if self.limits.channels == 0 || self.limits.waiting == 0 {
            return Err(SessionError::Full);
        }
        let mut profile = ClientProfile::default();
        let id = match home {
            Some((id, earlier)) => {
                let session = self.sessions.get(&id).ok_or(SessionError::Channel)?;
                if session.channels.len() >= self.limits.channels {
                    return Err(SessionError::Full);
                }
                if session
                    .targets
                    .get(tid)
                    .is_some_and(|target| target.kind != kind)
                {
                    return Err(SessionError::Type);
                }
                // The new channel takes over what the client said on this one.
                if let Some(earlier) = session.channels.get(earlier) {
                    profile = earlier.profile.clone();
                }
                id
            }
            None if self.sessions.len() >= self.limits.sessions => return Err(SessionError::Full),
            None => {
                let id = self.next;
                self.next += 1;
                self.sessions.insert(
                    id,
                    Session {
                        started: now,
                        active: now,
                        channels: BTreeMap::new(),
                        targets: BTreeMap::new(),
                    },
                );
                id
            }
        };
        let session = self.sessions.get_mut(&id).ok_or(SessionError::Channel)?;
        session.targets.entry(tid.into()).or_insert_with(|| Target {
            kind,
            model: ServerModel::new(self.limits.bins),
        });
        session.channels.insert(
            cid.into(),
            Channel {
                target: tid.into(),
                profile,
                next: Some(qid.unwrap_or(2)),
                unnumbered: qid.is_none(),
                queue: Vec::new(),
                refused: Vec::new(),
                running: None,
                close: None,
                closing: false,
            },
        );
        self.channels.insert(cid.into(), id);
        Ok(())
    }
    /// Take note of a request that is refused with an error status. When it
    /// has a `qid`, those after it no longer wait for it.
    ///
    /// A channel remembers as many separate runs of such numbers as requests
    /// may wait on it. One with more is closed, so that nothing waits for ever.
    pub fn refuse(&mut self, cid: &str, qid: Option<u64>, now: u64) {
        let Some(qid) = qid.filter(|qid| *qid != 0) else {
            return;
        };
        let most = self.limits.waiting;
        if let Ok(id) = self.open_channel(cid)
            && let Some(session) = self.sessions.get_mut(&id)
            && let Some(channel) = session.channels.get_mut(cid)
        {
            session.active = session.active.max(now);
            if !channel.refuse(qid, most) {
                self.close(cid);
            }
        }
    }
    /// What [`turn`](Self::turn) would say now, without a change to anything
    /// that the session knows of the client.
    ///
    /// An error is final, and the ticket is then of no more use.
    pub fn due(&mut self, ticket: &Ticket, now: u64) -> Result<Turn, SessionError> {
        self.expire(now);
        let (session, cid) = self.find(ticket)?;
        let channel = session.channels.get_mut(cid).ok_or(SessionError::Channel)?;
        if channel.running == Some(ticket.number) {
            return Ok(Turn::Start);
        }
        let mine = |entry: &Entry| entry.number == ticket.number;
        if !channel.queue.iter().any(mine) {
            return Err(SessionError::Channel);
        }
        if channel.running.is_some() {
            return Ok(Turn::Wait);
        }
        let at = match channel.line_up() {
            Some(at) if mine(&channel.queue[at]) => at,
            _ => return Ok(Turn::Wait),
        };
        // Try it, and put everything back.
        let before = (channel.next, channel.unnumbered, channel.refused.clone());
        let entry = channel.queue.remove(at);
        if let Some(qid) = entry.qid {
            channel.pass(qid);
        }
        let overtaken = channel.overtaken();
        channel.queue.insert(at, entry);
        (channel.next, channel.unnumbered, channel.refused) = before;
        Ok(if overtaken {
            Turn::Superseded
        } else {
            Turn::Start
        })
    }
    /// Whether the request may start. When it may, or is superseded, the
    /// session takes in what it says of the client: `cap`, `pref`, `model` and
    /// `tpmodel`, the last two only for the target with its `tid`.
    ///
    /// An error is final, and the ticket is then of no more use.
    pub fn turn(
        &mut self,
        ticket: &Ticket,
        query: &Query,
        layout: &impl Layout,
        now: u64,
    ) -> Result<Turn, SessionError> {
        self.expire(now);
        let most = self.limits.capabilities;
        let (session, cid) = self.find(ticket)?;
        let channel = session.channels.get_mut(cid).ok_or(SessionError::Channel)?;
        if channel.running == Some(ticket.number) {
            return Ok(Turn::Start);
        }
        let mine = |entry: &Entry| entry.number == ticket.number;
        if !channel.queue.iter().any(mine) {
            return Err(SessionError::Channel);
        }
        if channel.running.is_some() {
            return Ok(Turn::Wait);
        }
        let at = match channel.line_up() {
            Some(at) if mine(&channel.queue[at]) => at,
            _ => return Ok(Turn::Wait),
        };
        let entry = channel.queue.remove(at);
        if let Some(qid) = entry.qid {
            channel.pass(qid);
        }
        session.active = session.active.max(now);
        if channel
            .profile
            .update(&query.cap, &query.pref, most)
            .is_err()
        {
            // An error makes no channel.
            if entry.opens {
                self.close(&ticket.channel);
            }
            return Err(SessionError::Capabilities);
        }
        if query.tid.as_ref().is_none_or(|tid| *tid == channel.target)
            && let Some(target) = session.targets.get_mut(&channel.target)
        {
            target.model.update(query, layout);
        }
        channel.close.clone_from(&query.cclose);
        if channel.overtaken() {
            let cid = ticket.channel.clone();
            self.settle(&cid);
            return Ok(Turn::Superseded);
        }
        channel.running = Some(ticket.number);
        Ok(Turn::Start)
    }
    fn find<'a>(&mut self, ticket: &'a Ticket) -> Result<(&mut Session, &'a str), SessionError> {
        let id = self
            .channels
            .get(&ticket.channel)
            .ok_or(SessionError::Channel)?;
        let session = self.sessions.get_mut(id).ok_or(SessionError::Channel)?;
        Ok((session, &ticket.channel))
    }
    /// The model of the client's cache for the target of a request that has
    /// started. None once its session is over.
    pub fn model(&mut self, ticket: &Ticket) -> Option<&mut ServerModel> {
        let (session, cid) = self.find(ticket).ok()?;
        let channel = session.channels.get(cid)?;
        if channel.running != Some(ticket.number) {
            return None;
        }
        session
            .targets
            .get_mut(&channel.target)
            .map(|target| &mut target.model)
    }
    /// What the client has said of itself on the channel.
    pub fn profile(&self, cid: &str) -> Option<&ClientProfile> {
        let session = self.sessions.get(self.channels.get(cid)?)?;
        session.channels.get(cid).map(|channel| &channel.profile)
    }
    /// Why a request that has started should stop at its next message, if it
    /// should: its session is over, or the request after it does not wait.
    pub fn interruption(&mut self, ticket: &Ticket, now: u64) -> Option<EndReason> {
        self.expire(now);
        let Ok((session, cid)) = self.find(ticket) else {
            return Some(EndReason::SessionLimit);
        };
        let channel = session.channels.get_mut(cid)?;
        if channel.running != Some(ticket.number) {
            return Some(EndReason::SessionLimit);
        }
        channel.overtaken().then_some(EndReason::WindowChange)
    }
    /// The request is done with: it was answered, or its client has gone,
    /// before its turn or after. Channels that it closes are now closed, and so
    /// is one that it was to open when its turn has not come.
    pub fn finish(&mut self, ticket: &Ticket, now: u64) {
        let most = self.limits.waiting;
        let Ok((session, cid)) = self.find(ticket) else {
            return;
        };
        session.active = session.active.max(now);
        let Some(channel) = session.channels.get_mut(cid) else {
            return;
        };
        if channel.running == Some(ticket.number) {
            channel.running = None;
            let cid = ticket.channel.clone();
            self.settle(&cid);
        } else if let Some(at) = channel
            .queue
            .iter()
            .position(|entry| entry.number == ticket.number)
        {
            let entry = channel.queue.remove(at);
            // Nobody has been told the name of a channel whose opening request
            // is given up.
            if entry.opens || entry.qid.is_some_and(|qid| !channel.refuse(qid, most)) {
                self.close(&ticket.channel);
            }
        }
    }
    /// Close what the request that has just had its turn wants closed, and the
    /// channel itself when it was waiting for that.
    fn settle(&mut self, cid: &str) {
        let Some(id) = self.channels.get(cid) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let Some(channel) = session.channels.get_mut(cid) else {
            return;
        };
        let mut closing = match channel.close.take() {
            None => Vec::new(),
            Some(Close::Channels(channels)) => channels,
            Some(Close::All) => session.channels.keys().cloned().collect(),
        };
        if session
            .channels
            .get(cid)
            .is_some_and(|channel| channel.closing)
        {
            closing.push(cid.into());
        }
        for cid in closing {
            self.close(&cid);
        }
    }
    /// Close a channel, or have it close when its running request is done.
    /// Requests that wait on it are lost. A session ends with its last channel.
    pub fn close(&mut self, cid: &str) {
        let Some(&id) = self.channels.get(cid) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        if let Some(channel) = session.channels.get_mut(cid)
            && channel.running.is_some()
        {
            channel.closing = true;
            channel.queue.clear();
            return;
        }
        session.channels.remove(cid);
        self.channels.remove(cid);
        // What no channel is about any more is forgotten.
        let channels = &session.channels;
        session
            .targets
            .retain(|tid, _| channels.values().any(|channel| channel.target == *tid));
        if session.channels.is_empty() {
            self.sessions.remove(&id);
        }
    }
    /// End the sessions whose time is up. Every call that takes a time does
    /// this too, so a server need only call it while no requests come.
    pub fn expire(&mut self, now: u64) {
        let limits = self.limits;
        let before = self.sessions.len();
        self.sessions
            .retain(|_, session| !session.over(now, &limits));
        if self.sessions.len() != before {
            let sessions = &self.sessions;
            self.channels.retain(|_, id| sessions.contains_key(id));
        }
    }
}
fn place(channel: &mut Channel, entry: Entry, most: usize) -> Result<(), SessionError> {
    if entry.qid.is_some_and(|qid| channel.is_used(qid)) {
        return Err(SessionError::RequestId);
    }
    if channel.queue.len() >= most {
        return Err(SessionError::Full);
    }
    channel.queue.push(entry);
    Ok(())
}
impl core::fmt::Display for SessionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Channel => "no such JPIP channel",
            Self::Full => "no room for the JPIP request",
            Self::RequestId => "JPIP request identifier used before",
            Self::Target => "JPIP channel of another target",
            Self::Type => "JPIP session of another stream type",
            Self::Close => "JPIP channels of more than one session",
            Self::Capabilities => "too many JPIP capabilities",
            Self::NewChannel => "unusable JPIP channel name",
        })
    }
}
#[cfg(feature = "std")]
impl std::error::Error for SessionError {}
