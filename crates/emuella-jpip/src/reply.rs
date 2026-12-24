//! The header fields of a response.
use crate::{
    Capability, Field, FieldError, ImageType, IndexRange, MetadataRequest, Preferred, Query,
    Refusal, SampledRange, Treatment, Window,
    client::parse_preferences,
    query::fault,
    syntax::{id, is_id, is_token, join, list, pair, uint, yes_no},
};
use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

/// The channel that a server gives.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewChannel {
    pub cid: String,
    /// What the server says of reaching the channel, by name: `transport`, and
    /// `host`, `path` and `port` where they differ from those of the request.
    /// A client must decide for itself whether to follow it to another host.
    pub parameters: Vec<(String, String)>,
}

/// What a server says of its response, each in a header named `JPIP-` and the
/// name of the request field.
///
/// All but `qid` tell how what is served differs from what was asked for, and
/// a field that is absent says that it does not.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct Reply {
    pub tid: Option<String>,
    pub cnew: Option<NewChannel>,
    pub qid: Option<u64>,
    pub fsiz: Option<[u64; 2]>,
    pub rsiz: Option<[u64; 2]>,
    pub roff: Option<[u64; 2]>,
    pub comps: Option<Vec<IndexRange>>,
    pub stream: Option<Vec<SampledRange>>,
    /// The server knows no region by the name that the request gave.
    pub no_roi: bool,
    pub layers: Option<u64>,
    pub metareq: Option<MetadataRequest>,
    /// A length that has room for something, when the one asked for has not.
    pub len: Option<u64>,
    /// 0 to 100, or -1 when the server did not use the quality asked for.
    pub quality: Option<i8>,
    pub image_type: Option<ImageType>,
    pub mset: Option<Vec<SampledRange>>,
    pub cap: Vec<Capability>,
    /// Required preferences that the server does not have.
    pub pref: Vec<Preferred>,
    pub align: Option<bool>,
    /// Fields that the server handles, or `field=option` for a part of one.
    pub handled: Option<Vec<String>>,
}

fn only_first(ranges: &[SampledRange]) -> bool {
    ranges.iter().all(|sampled| {
        sampled.range.first == 0 && sampled.range.last.is_some_and(|last| last < sampled.step)
    })
}
impl Reply {
    /// The parts of a reply that follow from the request alone. `tid` is the
    /// target's identifier, and `transports` those that new channels may use.
    ///
    /// A request for a quality is answered with -1. A server that uses the
    /// quality puts its own value there.
    pub fn to(query: &Query, tid: &str, transports: &[&str]) -> Self {
        let first = SampledRange {
            range: IndexRange::one(0),
            step: 1,
        };
        let differs = |asked: &Option<Vec<SampledRange>>| {
            asked.as_ref().is_some_and(|asked| !only_first(asked))
        };
        Self {
            tid: (query.tid.as_deref() != Some(tid)).then(|| tid.to_string()),
            qid: query.qid,
            stream: differs(&query.stream).then(|| vec![first]),
            mset: differs(&query.mset).then(|| vec![first]),
            no_roi: query.ignored.contains(&Field::RegionOfInterest),
            quality: query.quality.map(|_| -1),
            handled: query.handled.then(|| {
                let mut handled = Vec::new();
                for &field in Field::ALL {
                    match field {
                        Field::NewChannel => handled.extend(
                            transports
                                .iter()
                                .map(|transport| [field.name(), transport].join("=")),
                        ),
                        _ if field.treatment() == Treatment::Used => {
                            handled.push(field.name().into());
                        }
                        _ => {}
                    }
                }
                handled
            }),
            ..Self::default()
        }
    }
    /// Say where the window that is served differs from the one asked for.
    pub fn set_window(&mut self, query: &Query, window: &Window) {
        let Some(frame) = query.fsiz else { return };
        let roff = query.roff.unwrap_or_default();
        let rsiz = query
            .rsiz
            .unwrap_or([0, 1].map(|axis| frame.size[axis].saturating_sub(roff[axis])));
        self.fsiz = (frame.size != window.frame).then_some(window.frame);
        self.roff = (roff != window.offset).then_some(window.offset);
        self.rsiz = (rsiz != window.size).then_some(window.size);
    }
    /// The headers to send. A value that `parse` would refuse is an error, so
    /// none can hold a line break.
    pub fn headers(&self) -> Result<Vec<(String, String)>, FieldError> {
        fn all<T: core::fmt::Display>(entries: &[T]) -> Option<String> {
            (!entries.is_empty()).then(|| join(entries, ','))
        }
        let two = |pair: Option<[u64; 2]>| pair.map(|pair| join(&pair, ','));
        let values = [
            (Field::TargetId, self.tid.clone()),
            (
                Field::NewChannel,
                self.cnew.as_ref().map(|channel| {
                    let mut text = String::from("cid=");
                    text.push_str(&channel.cid);
                    for (name, value) in &channel.parameters {
                        text.push(',');
                        text.push_str(name);
                        text.push('=');
                        text.push_str(value);
                    }
                    text
                }),
            ),
            (Field::RequestId, self.qid.map(|qid| qid.to_string())),
            (Field::FrameSize, two(self.fsiz)),
            (Field::RegionSize, two(self.rsiz)),
            (Field::Offset, two(self.roff)),
            (
                Field::Components,
                self.comps.as_deref().map(|list| join(list, ',')),
            ),
            (
                Field::Codestreams,
                self.stream.as_deref().map(|list| join(list, ',')),
            ),
            (Field::RegionOfInterest, self.no_roi.then(|| NO_ROI.into())),
            (Field::Layers, self.layers.map(|layers| layers.to_string())),
            (
                Field::Metadata,
                self.metareq.as_ref().map(ToString::to_string),
            ),
            (Field::Length, self.len.map(|len| len.to_string())),
            (
                Field::Quality,
                self.quality.map(|quality| quality.to_string()),
            ),
            (
                Field::Type,
                self.image_type.as_ref().map(ToString::to_string),
            ),
            (
                Field::ModelSet,
                self.mset.as_deref().map(|list| join(list, ',')),
            ),
            (Field::Capabilities, all(&self.cap)),
            (Field::Preferences, all(&self.pref)),
            (
                Field::Align,
                self.align
                    .map(|align| if align { "yes" } else { "no" }.into()),
            ),
            (
                Field::Handled,
                self.handled.as_deref().map(|list| join(list, ',')),
            ),
        ];
        let headers: Vec<(String, String)> = values
            .into_iter()
            .filter_map(|(field, value)| {
                value.map(|value| (["JPIP-", field.name()].concat(), value))
            })
            .collect();
        let read = Self::parse(
            headers
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
            usize::MAX,
        )?;
        if read != *self {
            return Err(FieldError {
                field: None,
                refusal: Refusal::Malformed,
            });
        }
        Ok(headers)
    }
    /// Read the headers of a response, of which those that are not JPIP's, or
    /// answer a field that [`Query`] never sends, are passed over. No list may
    /// have more than `most` entries.
    ///
    /// The headers for data of any number of dimensions, `JPIP-fvsiz`,
    /// `JPIP-rvsiz` and `JPIP-rvoff`, are the same as the plain ones when they
    /// have two.
    pub fn parse<'a>(
        headers: impl IntoIterator<Item = (&'a str, &'a str)>,
        most: usize,
    ) -> Result<Self, FieldError> {
        let mut reply = Self::default();
        let mut seen = alloc::collections::BTreeSet::new();
        for (name, value) in headers {
            let Some(field) = name
                .get(..5)
                .filter(|prefix| prefix.eq_ignore_ascii_case("JPIP-"))
                .and_then(|_| {
                    Field::ALL
                        .iter()
                        .find(|field| field.name().eq_ignore_ascii_case(&name[5..]))
                })
            else {
                continue;
            };
            let field = match field {
                Field::VariableFrameSize => Field::FrameSize,
                Field::VariableRegionSize => Field::RegionSize,
                Field::VariableOffset => Field::Offset,
                field => *field,
            };
            if !seen.insert(field) {
                return Err(fault(field, Refusal::Malformed));
            }
            reply
                .read(field, value.trim_matches([' ', '\t']), most)
                .map_err(|refusal| fault(field, refusal))?;
        }
        Ok(reply)
    }
    fn read(&mut self, field: Field, value: &str, most: usize) -> Result<(), Refusal> {
        match field {
            Field::TargetId => self.tid = Some(id(value)?),
            Field::NewChannel => {
                let mut entries = list(value, ',', most, |entry| {
                    let (name, value) = entry.split_once('=').ok_or(Refusal::Malformed)?;
                    let fits = is_token(name)
                        && !value.is_empty()
                        && value
                            .split(['=', '/', '\\'])
                            .all(|part| part.is_empty() || is_id(part));
                    if !fits {
                        return Err(Refusal::Malformed);
                    }
                    Ok((name.to_string(), value.to_string()))
                })?;
                let (name, cid) = entries.remove(0);
                if name != "cid" {
                    return Err(Refusal::Malformed);
                }
                self.cnew = Some(NewChannel {
                    cid: id(&cid)?,
                    parameters: entries,
                });
            }
            Field::RequestId => self.qid = Some(uint(value)?),
            Field::FrameSize => self.fsiz = Some(pair(value)?),
            Field::RegionSize => self.rsiz = Some(pair(value)?),
            Field::Offset => self.roff = Some(pair(value)?),
            Field::Components => self.comps = Some(list(value, ',', most, IndexRange::parse)?),
            Field::Codestreams => {
                self.stream = Some(list(value, ',', most, SampledRange::parse)?);
            }
            Field::RegionOfInterest => self.no_roi = value == NO_ROI,
            Field::Layers => self.layers = Some(uint(value)?),
            Field::Metadata => self.metareq = Some(MetadataRequest::parse(value, most)?),
            Field::Length => self.len = Some(uint(value)?),
            Field::Quality => {
                self.quality = Some(match value {
                    "-1" => -1,
                    _ => i8::try_from(uint(value)?)
                        .ok()
                        .filter(|quality| *quality <= 100)
                        .ok_or(Refusal::Malformed)?,
                });
            }
            Field::Type => self.image_type = Some(ImageType::parse(value)?),
            Field::ModelSet => self.mset = Some(list(value, ',', most, SampledRange::parse)?),
            Field::Capabilities => self.cap = list(value, ',', most, Capability::parse)?,
            Field::Preferences => self.pref = parse_preferences(value, most)?,
            Field::Align => self.align = Some(yes_no(value)?),
            Field::Handled => {
                self.handled = Some(list(value, ',', most, |entry| {
                    let (field, option) = entry.split_once('=').unwrap_or((entry, "yes"));
                    (is_token(field) && is_token(option))
                        .then(|| entry.to_string())
                        .ok_or(Refusal::Malformed)
                })?);
            }
            _ => {}
        }
        Ok(())
    }
}
const NO_ROI: &str = "roi=no-roi";
