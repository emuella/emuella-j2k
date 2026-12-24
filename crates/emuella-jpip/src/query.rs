//! The fields of a request.
use crate::{
    Capability, ImageType, IndexRange, MetadataRequest, Preference, Preferred, SampledRange,
    Statement, StreamKind, TilePartStatement,
    client::parse_preferences,
    statements::{parse_statements, parse_tile_parts},
    syntax::{id, is_token, join, list, pair, percent_decode, percent_encode, uint, yes_no},
};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

/// Why a request, or a field of one, is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// It breaks the syntax or a rule of the text, or no text defines it.
    Malformed,
    /// The text defines it and this version does not serve it.
    Unsupported,
    /// It is larger than the limits given.
    Limit,
}
/// A refused request or reply and the field at fault, where one is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldError {
    pub field: Option<Field>,
    pub refusal: Refusal,
}
impl FieldError {
    /// The status that answers it.
    pub fn status(&self) -> Status {
        match self.refusal {
            Refusal::Malformed => Status::BadRequest,
            Refusal::Unsupported | Refusal::Limit => Status::NotImplemented,
        }
    }
}
impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.refusal {
            Refusal::Malformed => "malformed",
            Refusal::Unsupported => "not supported",
            Refusal::Limit => "over the limit",
        };
        match self.field {
            Some(field) => write!(f, "JPIP field {} is {what}", field.name()),
            None => write!(f, "JPIP request is {what}"),
        }
    }
}
#[cfg(feature = "std")]
impl std::error::Error for FieldError {}

/// The status codes that the text gives a meaning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok,
    /// A later request took over before this one was served.
    Accepted,
    BadRequest,
    NotFound,
    UnsupportedMediaType,
    NotImplemented,
    /// Also the answer to a channel that does not exist.
    ServiceUnavailable,
}
impl Status {
    pub fn code(self) -> u16 {
        match self {
            Self::Ok => 200,
            Self::Accepted => 202,
            Self::BadRequest => 400,
            Self::NotFound => 404,
            Self::UnsupportedMediaType => 415,
            Self::NotImplemented => 501,
            Self::ServiceUnavailable => 503,
        }
    }
}

macro_rules! fields {
    ($($(#[$note:meta])* $variant:ident = $name:literal $use:ident,)*) => {
        /// Every request field that the text defines.
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub enum Field { $($(#[$note])* $variant,)* }
        impl Field {
            /// All of them, in the order of the text.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }
            /// What this version does with the field.
            pub fn treatment(self) -> Treatment {
                match self { $(Self::$variant => Treatment::$use,)* }
            }
            fn find(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$variant),)* _ => None }
            }
        }
    };
}
/// What this version does with a request field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Treatment {
    /// Read, and a part of [`Query`].
    Used,
    /// Passed over, which the text requires or allows. [`Query::ignored`]
    /// names it.
    Ignored,
    /// Refused with [`Refusal::Unsupported`].
    Refused,
}
fields! {
    Target = "target" Used,
    Subtarget = "subtarget" Refused,
    TargetId = "tid" Used,
    ChannelId = "cid" Used,
    NewChannel = "cnew" Used,
    CloseChannel = "cclose" Used,
    RequestId = "qid" Used,
    FrameSize = "fsiz" Used,
    Offset = "roff" Used,
    RegionSize = "rsiz" Used,
    VariableFrameSize = "fvsiz" Refused,
    VariableOffset = "rvoff" Refused,
    VariableRegionSize = "rvsiz" Refused,
    Components = "comps" Used,
    Codestreams = "stream" Used,
    Context = "context" Refused,
    /// Needs a target whose codestreams have times.
    SamplingRate = "srate" Ignored,
    /// Answered with `JPIP-roi: roi=no-roi`, and `roff` and `rsiz` are used.
    RegionOfInterest = "roi" Ignored,
    Layers = "layers" Used,
    ComponentTransformResolution = "mctres" Refused,
    Metadata = "metareq" Used,
    Length = "len" Used,
    Quality = "quality" Used,
    Align = "align" Used,
    Wait = "wait" Used,
    Type = "type" Used,
    /// Needs a target whose codestreams have times.
    DeliveryRate = "drate" Ignored,
    /// For channels over UDP alone.
    SendTo = "sendto" Ignored,
    /// For channels over UDP alone.
    Abandon = "abandon" Ignored,
    /// Has no meaning without `abandon`.
    Barrier = "barrier" Ignored,
    TimedWait = "twait" Used,
    Model = "model" Used,
    TilePartModel = "tpmodel" Used,
    Need = "need" Used,
    TilePartNeed = "tpneed" Used,
    ModelSet = "mset" Used,
    Upload = "upload" Refused,
    Capabilities = "cap" Used,
    Preferences = "pref" Used,
    /// Advice on the order of data that a server need not take.
    ContrastSensitivity = "csf" Ignored,
    Handled = "handled" Used,
}

/// What a request may cost to read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueryLimits {
    /// Bytes of the query, still encoded.
    pub bytes: usize,
    /// Entries of any one list.
    pub entries: usize,
}
impl Default for QueryLimits {
    /// 64 KiB, and lists of 4096 entries.
    fn default() -> Self {
        Self {
            bytes: 1 << 16,
            entries: 4096,
        }
    }
}

/// The size at which the whole image is wanted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameSize {
    pub size: [u64; 2],
    pub round: Round,
}
/// Which resolution to take when none has the size asked for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Round {
    /// The largest that is no larger, or the smallest that there is.
    #[default]
    Down,
    /// The smallest that is no smaller, or the largest that there is.
    Up,
    /// The nearest in area, and the larger of two that are as near.
    Closest,
}
/// The channels that a request closes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Close {
    /// All channels of the session of the request's own.
    All,
    Channels(Vec<String>),
}

/// The request fields that this version reads. A field that is absent is None
/// or empty. Start from `Query::default()` to make one.
///
/// ```
/// use emuella_jpip::{FrameSize, Query, QueryLimits, Round};
/// let mut query = Query::default();
/// query.target = Some("map".into());
/// query.fsiz = Some(FrameSize { size: [640, 480], round: Round::Up });
/// query.rsiz = Some([320, 200]);
/// let text = query.encode()?;
/// assert_eq!(text, "target=map&fsiz=640,480,round-up&rsiz=320,200");
/// assert_eq!(Query::parse(&text, &QueryLimits::default())?, query);
/// # Ok::<(), emuella_jpip::FieldError>(())
/// ```
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct Query {
    /// A name for the server to look up. It is not a path in any file system.
    pub target: Option<String>,
    /// The server's identifier of the target, or `0` to ask for it.
    pub tid: Option<String>,
    pub cid: Option<String>,
    /// The transports that a new channel may use, by name.
    pub cnew: Vec<String>,
    pub cclose: Option<Close>,
    pub qid: Option<u64>,
    pub fsiz: Option<FrameSize>,
    pub roff: Option<[u64; 2]>,
    pub rsiz: Option<[u64; 2]>,
    pub comps: Option<Vec<IndexRange>>,
    pub stream: Option<Vec<SampledRange>>,
    pub layers: Option<u64>,
    pub metareq: Option<MetadataRequest>,
    pub len: Option<u64>,
    /// 0 to 100.
    pub quality: Option<u8>,
    pub align: Option<bool>,
    pub wait: Option<bool>,
    /// Microseconds.
    pub twait: Option<u64>,
    pub types: Vec<ImageType>,
    pub model: Option<Vec<Statement>>,
    pub tpmodel: Option<Vec<TilePartStatement>>,
    pub need: Option<Vec<Statement>>,
    pub tpneed: Option<Vec<TilePartStatement>>,
    pub mset: Option<Vec<SampledRange>>,
    pub cap: Vec<Capability>,
    pub pref: Vec<Preferred>,
    /// The client asks which fields the server handles.
    pub handled: bool,
    /// Fields that were there and were passed over. `encode` leaves them out.
    pub ignored: Vec<Field>,
}

pub(crate) fn fault(field: Field, refusal: Refusal) -> FieldError {
    FieldError {
        field: Some(field),
        refusal,
    }
}
/// Each field of a query with its value, both decoded.
fn split(text: &str) -> impl Iterator<Item = Result<(Option<Field>, String, bool), FieldError>> {
    text.split('&').map(|part| {
        let (name, value) = match part.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (part, None),
        };
        let whole = |refusal| FieldError {
            field: None,
            refusal,
        };
        let field = Field::find(&percent_decode(name).map_err(whole)?);
        let decoded = percent_decode(value.unwrap_or_default())
            .map_err(|refusal| FieldError { field, refusal })?;
        Ok((field, decoded, value.is_some()))
    })
}

impl Query {
    /// Read the part of a URL after `?`, or the body of a form that was posted.
    ///
    /// Each field may be there once. A name that the text does not define is
    /// refused, as the text advises.
    pub fn parse(text: &str, limits: &QueryLimits) -> Result<Self, FieldError> {
        if text.len() > limits.bytes {
            return Err(FieldError {
                field: None,
                refusal: Refusal::Limit,
            });
        }
        let mut query = Self::default();
        let mut seen = alloc::collections::BTreeSet::new();
        if text.is_empty() {
            return Ok(query);
        }
        for part in split(text) {
            let (field, value, has_value) = part?;
            let field = field.ok_or(FieldError {
                field: None,
                refusal: Refusal::Malformed,
            })?;
            if !seen.insert(field) || has_value == (field == Field::Handled) {
                return Err(fault(field, Refusal::Malformed));
            }
            match field.treatment() {
                Treatment::Used => query
                    .read(field, &value, limits.entries)
                    .map_err(|refusal| fault(field, refusal))?,
                Treatment::Ignored => query.ignored.push(field),
                Treatment::Refused => return Err(fault(field, Refusal::Unsupported)),
            }
        }
        query.check()?;
        Ok(query)
    }
    fn read(&mut self, field: Field, value: &str, most: usize) -> Result<(), Refusal> {
        match field {
            Field::Target => self.target = Some(target(value)?),
            Field::TargetId => self.tid = Some(id(value)?),
            Field::ChannelId => self.cid = Some(id(value)?),
            Field::NewChannel => {
                self.cnew = list(value, ',', most, |name| {
                    is_token(name)
                        .then(|| name.to_string())
                        .ok_or(Refusal::Malformed)
                })?;
            }
            Field::CloseChannel => {
                self.cclose = Some(match value {
                    "*" => Close::All,
                    _ => Close::Channels(list(value, ',', most, id)?),
                });
            }
            Field::RequestId => self.qid = Some(uint(value)?),
            Field::FrameSize => {
                // The rounding has a comma before it as well.
                let mut parts = value.splitn(3, ',');
                let mut size = [0; 2];
                for side in &mut size {
                    *side = uint(parts.next().unwrap_or_default())?;
                }
                let round = match parts.next() {
                    None | Some("round-down") => Round::Down,
                    Some("round-up") => Round::Up,
                    Some("closest") => Round::Closest,
                    Some(_) => return Err(Refusal::Malformed),
                };
                self.fsiz = Some(FrameSize { size, round });
            }
            Field::Offset => self.roff = Some(pair(value)?),
            Field::RegionSize => self.rsiz = Some(pair(value)?),
            Field::Components => self.comps = Some(list(value, ',', most, IndexRange::parse)?),
            Field::Codestreams => {
                self.stream = Some(list(value, ',', most, SampledRange::parse)?);
            }
            Field::Layers => self.layers = Some(uint(value)?),
            Field::Metadata => self.metareq = Some(MetadataRequest::parse(value, most)?),
            Field::Length => self.len = Some(uint(value)?),
            Field::Quality => {
                let quality = u8::try_from(uint(value)?).map_err(|_| Refusal::Malformed)?;
                if quality > 100 || (value.len() > 2 && value != "100") {
                    return Err(Refusal::Malformed);
                }
                self.quality = Some(quality);
            }
            Field::Align => self.align = Some(yes_no(value)?),
            Field::Wait => self.wait = Some(yes_no(value)?),
            Field::TimedWait => self.twait = Some(uint(value)?),
            Field::Type => self.types = list(value, ',', most, ImageType::parse)?,
            Field::Model => self.model = Some(parse_statements(value, most, true)?),
            Field::TilePartModel => self.tpmodel = Some(parse_tile_parts(value, most, true)?),
            Field::Need => self.need = Some(parse_statements(value, most, false)?),
            Field::TilePartNeed => self.tpneed = Some(parse_tile_parts(value, most, false)?),
            Field::ModelSet => self.mset = Some(list(value, ',', most, SampledRange::parse)?),
            Field::Capabilities => self.cap = list(value, ',', most, Capability::parse)?,
            Field::Preferences => self.pref = parse_preferences(value, most)?,
            Field::Handled => self.handled = true,
            _ => return Err(Refusal::Unsupported),
        }
        Ok(())
    }
    /// The rules of the text on fields together, and the one rule of this
    /// version: a target has a single codestream, whose index is 0.
    fn check(&self) -> Result<(), FieldError> {
        let need = [
            (Field::Need, self.need.is_some()),
            (Field::TilePartNeed, self.tpneed.is_some()),
        ];
        let model = self.model.is_some() || self.tpmodel.is_some();
        let in_session = self.cid.is_some();
        let malformed = [
            (Field::Offset, self.roff.is_some() && self.fsiz.is_none()),
            (
                Field::RegionSize,
                self.rsiz.is_some() && self.fsiz.is_none(),
            ),
            (
                Field::TimedWait,
                self.twait.is_some() && self.wait.is_some(),
            ),
            (
                Field::CloseChannel,
                self.cclose == Some(Close::All) && !in_session,
            ),
            (need[0].0, need[0].1 && (in_session || model)),
            (need[1].0, need[1].1 && (in_session || model)),
            (Field::Model, in_session && self.models_many_bins()),
        ];
        for (field, broken) in malformed {
            if broken {
                return Err(fault(field, Refusal::Malformed));
            }
        }
        if !self.wants_codestream(0) {
            return Err(fault(Field::Codestreams, Refusal::Unsupported));
        }
        Ok(())
    }
    fn models_many_bins(&self) -> bool {
        self.model.iter().flatten().any(Statement::needs_no_session)
    }
    /// Whether the request can stand at the start of a session. What it says
    /// of its cache may have a form that only a request on its own can have,
    /// and a server then answers it as one and gives no channel.
    pub fn fits_a_session(&self) -> bool {
        self.need.is_none() && self.tpneed.is_none() && !self.models_many_bins()
    }
    /// Whether the codestream is one of those that the request is for.
    pub fn wants_codestream(&self, index: u64) -> bool {
        match &self.stream {
            Some(ranges) => ranges.iter().any(|range| range.contains(index)),
            None => index == 0,
        }
    }
    /// The codestream that statements without a qualifier are about.
    pub fn default_codestream(&self) -> u64 {
        self.stream
            .as_ref()
            .and_then(|ranges| ranges.first())
            .map_or(0, |range| range.range.first)
    }
    /// Whether the component is one of those that the request is for.
    pub fn wants_component(&self, index: u64) -> bool {
        self.comps
            .as_ref()
            .is_none_or(|ranges| ranges.iter().any(|range| range.contains(index)))
    }
    /// The first form of stream that the client takes and the server has.
    pub fn stream_type(&self, serves: impl Fn(StreamKind) -> bool) -> Option<(StreamKind, bool)> {
        self.types.iter().find_map(|image_type| match image_type {
            ImageType::Stream { kind, extended } if serves(*kind) => Some((*kind, *extended)),
            _ => None,
        })
    }
    /// The preferences that the request requires and `supports` does not have.
    /// When there are any, the answer is status 501 with a `JPIP-pref` header
    /// that holds them.
    pub fn unmet_preferences(&self, supports: impl Fn(&Preference) -> bool) -> Vec<Preferred> {
        self.pref
            .iter()
            .filter(|preferred| preferred.required && !supports(&preferred.preference))
            .cloned()
            .collect()
    }
    /// The channel and request identifier of a query that `parse` refuses, as
    /// far as they can be read. The request still has its turn in the queue of
    /// its channel: see [`Sessions::refuse`](crate::Sessions::refuse).
    pub fn sender(text: &str, limits: &QueryLimits) -> (Option<String>, Option<u64>) {
        let (mut cid, mut qid) = (None, None);
        if text.len() <= limits.bytes {
            for (field, value, _) in split(text).flatten() {
                match field {
                    Some(Field::ChannelId) if cid.is_none() => cid = id(&value).ok(),
                    Some(Field::RequestId) if qid.is_none() => qid = uint(&value).ok(),
                    _ => {}
                }
            }
        }
        (cid, qid)
    }
    /// The request as the part of a URL after `?`. A request that `parse`
    /// would refuse gives the error that it would give.
    pub fn encode(&self) -> Result<String, FieldError> {
        let mut out = String::new();
        let mut put = |field: Field, value: Option<String>| {
            if let Some(value) = value {
                if !out.is_empty() {
                    out.push('&');
                }
                out.push_str(field.name());
                out.push('=');
                percent_encode(&value, &mut out);
            }
        };
        fn entries<T: fmt::Display>(entries: &[T]) -> Option<String> {
            (!entries.is_empty()).then(|| join(entries, ','))
        }
        fn pair(pair: [u64; 2]) -> String {
            join(&pair, ',')
        }
        let yes_no = |value: bool| if value { "yes" } else { "no" }.to_string();
        put(Field::Target, self.target.clone());
        put(Field::TargetId, self.tid.clone());
        put(Field::ChannelId, self.cid.clone());
        put(Field::NewChannel, entries(&self.cnew));
        put(
            Field::CloseChannel,
            self.cclose.as_ref().map(|close| match close {
                Close::All => "*".into(),
                Close::Channels(channels) => join(channels, ','),
            }),
        );
        put(Field::RequestId, self.qid.map(|qid| qid.to_string()));
        put(
            Field::FrameSize,
            self.fsiz.map(|frame| {
                let mut text = pair(frame.size);
                text.push_str(match frame.round {
                    Round::Down => "",
                    Round::Up => ",round-up",
                    Round::Closest => ",closest",
                });
                text
            }),
        );
        put(Field::Offset, self.roff.map(pair));
        put(Field::RegionSize, self.rsiz.map(pair));
        put(
            Field::Components,
            self.comps.as_deref().map(|list| join(list, ',')),
        );
        put(
            Field::Codestreams,
            self.stream.as_deref().map(|list| join(list, ',')),
        );
        put(Field::Layers, self.layers.map(|layers| layers.to_string()));
        put(
            Field::Metadata,
            self.metareq.as_ref().map(ToString::to_string),
        );
        put(Field::Length, self.len.map(|len| len.to_string()));
        put(
            Field::Quality,
            self.quality.map(|quality| quality.to_string()),
        );
        put(Field::Align, self.align.map(yes_no));
        put(Field::Wait, self.wait.map(yes_no));
        put(Field::TimedWait, self.twait.map(|twait| twait.to_string()));
        put(Field::Type, entries(&self.types));
        put(
            Field::Model,
            self.model.as_deref().map(|list| join(list, ',')),
        );
        put(
            Field::TilePartModel,
            self.tpmodel.as_deref().map(|list| join(list, ',')),
        );
        put(
            Field::Need,
            self.need.as_deref().map(|list| join(list, ',')),
        );
        put(
            Field::TilePartNeed,
            self.tpneed.as_deref().map(|list| join(list, ',')),
        );
        put(
            Field::ModelSet,
            self.mset.as_deref().map(|list| join(list, ',')),
        );
        put(Field::Capabilities, entries(&self.cap));
        put(Field::Preferences, entries(&self.pref));
        if self.handled {
            if !out.is_empty() {
                out.push('&');
            }
            out.push_str(Field::Handled.name());
        }
        // What was written must read back as what was meant.
        let mut meant = self.clone();
        meant.ignored.clear();
        let limits = QueryLimits {
            bytes: usize::MAX,
            entries: usize::MAX,
        };
        if Self::parse(&out, &limits)? != meant {
            return Err(FieldError {
                field: None,
                refusal: Refusal::Malformed,
            });
        }
        Ok(out)
    }
}
fn target(value: &str) -> Result<String, Refusal> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(Refusal::Malformed);
    }
    Ok(value.into())
}
