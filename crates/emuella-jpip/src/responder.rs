//! From an ordered plan of data-bins to the messages of one response.
use crate::{Amount, BinKey, EndReason, Error, Layout, ServerModel, framing::HeaderWriter};
use alloc::vec::Vec;

/// What a responder must know of the data-bins. None of it reads their data.
pub trait Bins: Layout {
    /// None when the target has no such bin.
    fn length(&self, key: BinKey) -> Option<u64>;
    /// The last natural boundary of the bin at or before `position`: the end
    /// of a packet of a precinct, of a tile-part, or of a box at the top of a
    /// metadata bin. The ends of the bin are always boundaries.
    fn boundary(&self, key: BinKey, position: u64) -> u64;
    /// The auxiliary value of an extended message that ends at `end`, as
    /// [`DataMessage`](crate::DataMessage) describes it. Asked for precincts
    /// and tiles alone.
    fn auxiliary(&self, key: BinKey, end: u64) -> u64;
}
/// One thing to deliver. The same bin may come again with a larger amount.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    pub key: BinKey,
    pub amount: Amount,
}
/// Where a response stops. The first four are the server's own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResponseLimits {
    /// The body of one message. More are used for a longer run of bytes.
    pub message_bytes: u64,
    pub messages: u64,
    /// All messages together, with their headers.
    pub bytes: u64,
    /// Steps of the plan, delivered or already held.
    pub steps: u64,
    /// The request's `len`.
    pub len: Option<u64>,
}
impl Default for ResponseLimits {
    /// Bodies of 64 KiB, 2^20 messages, 2^32 bytes and 2^20 steps.
    fn default() -> Self {
        Self {
            message_bytes: 1 << 16,
            messages: 1 << 20,
            bytes: 1 << 32,
            steps: 1 << 20,
            len: None,
        }
    }
}
/// A message to send: the header, and then the bytes of the bin from `start`
/// up to `end`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Piece {
    pub header: Vec<u8>,
    pub key: BinKey,
    pub start: u64,
    pub end: u64,
    pub final_bin: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Next {
    Message(Piece),
    /// No more messages. Send [`encode_end`](crate::encode_end) with the code.
    End(EndReason),
}

/// Makes one response, a message at a time, and does no I/O.
///
/// Each message is put in the model before it is returned, so that another
/// channel of the session does not send the same bytes. When a message cannot
/// be sent after all, give its range to [`ServerModel::unsent`].
#[derive(Clone, Debug)]
pub struct Responder<I> {
    plan: I,
    limits: ResponseLimits,
    align: bool,
    extended: bool,
    done: EndReason,
    step: Option<Step>,
    /// How far the bin of the step has been looked at.
    from: u64,
    writer: HeaderWriter,
    sent: u64,
    messages: u64,
    steps: u64,
    ended: Option<EndReason>,
    /// It was the plan that ended the response.
    finished: bool,
    suggested: Option<u64>,
}
impl<I: Iterator<Item = Step>> Responder<I> {
    /// `done` is the reason to give once the plan is worked through: that the
    /// window is done, or the whole image, or that a quality is reached.
    pub fn new(plan: I, limits: ResponseLimits, done: EndReason) -> Self {
        Self {
            plan,
            limits,
            align: false,
            extended: false,
            done,
            step: None,
            from: 0,
            writer: HeaderWriter::new(),
            sent: 0,
            messages: 0,
            steps: 0,
            ended: None,
            finished: false,
            suggested: None,
        }
    }
    /// End every message that crosses a natural boundary at one.
    #[must_use]
    pub fn aligned(mut self, align: bool) -> Self {
        self.align = align;
        self
    }
    /// Give the auxiliary value with precincts and tiles.
    #[must_use]
    pub fn extended(mut self, extended: bool) -> Self {
        self.extended = extended;
        self
    }
    /// End the response at the message boundary that it has reached.
    pub fn stop(&mut self, reason: EndReason) {
        self.ended.get_or_insert(reason);
    }
    /// The plan, to have it give more. A plan that is made a part at a time ends
    /// after each part, and so does the response. It then goes on as if it had
    /// not, with the same limits. A response that ended for another reason
    /// stays at its end.
    pub fn resume(&mut self) -> &mut I {
        if self.finished {
            (self.finished, self.ended) = (false, None);
        }
        &mut self.plan
    }
    /// The bytes of all messages so far, with their headers.
    pub fn bytes(&self) -> u64 {
        self.sent
    }
    /// The least `len` with room for a message, when the request's had none.
    /// It is known once the first call of `next` has ended the response.
    pub fn suggested_len(&self) -> Option<u64> {
        self.suggested
    }
    /// The next message. An error is that of a plan with a bin that does not
    /// exist, and ends the response.
    pub fn next(&mut self, bins: &impl Bins, model: &mut ServerModel) -> Result<Next, Error> {
        loop {
            if let Some(reason) = self.ended {
                return Ok(Next::End(reason));
            }
            let Some(step) = self.step.or_else(|| self.plan.next()) else {
                self.stop(self.done);
                self.finished = true;
                continue;
            };
            if self.step.is_none() {
                self.from = 0;
                self.steps += 1;
                if self.steps > self.limits.steps {
                    self.stop(EndReason::ResponseLimit);
                    continue;
                }
                self.step = Some(step);
            }
            let Some(length) = bins.length(step.key) else {
                self.stop(EndReason::Unspecified);
                return Err(Error::Source);
            };
            let reach = match step.amount {
                Amount::Whole => length,
                Amount::Bytes(bytes) => bytes.min(length),
                Amount::Layers(layers) => bins
                    .layer_end(step.key.id, layers)
                    .unwrap_or(length)
                    .min(length),
            };
            let Some((start, gap_end)) = model.gap(step.key, self.from, bins) else {
                self.step = None;
                continue;
            };
            // A client may say that it holds more than there is. It still has
            // to learn where the bin ends.
            let start = start.min(length);
            if start >= reach && reach < length {
                self.step = None;
                continue;
            }
            match self.message(step.key, start, gap_end.min(reach), length, bins) {
                Ok((piece, writer)) => {
                    self.writer = writer;
                    self.messages += 1;
                    self.sent += piece.header.len() as u64 + (piece.end - piece.start);
                    let known = if piece.final_bin { u64::MAX } else { piece.end };
                    model.sent(step.key, start, known, bins);
                    self.from = known;
                    return Ok(Next::Message(piece));
                }
                Err(reason) => self.stop(reason),
            }
        }
    }
    fn message(
        &mut self,
        key: BinKey,
        start: u64,
        end: u64,
        length: u64,
        bins: &impl Bins,
    ) -> Result<(Piece, HeaderWriter), EndReason> {
        if self.messages >= self.limits.messages {
            return Err(EndReason::ResponseLimit);
        }
        let own = self.limits.bytes.saturating_sub(self.sent);
        let asked = self
            .limits
            .len
            .map_or(u64::MAX, |len| len.saturating_sub(self.sent));
        let room = own.min(asked);
        let most = self.limits.message_bytes.clamp(1, room.max(1));
        let mut end = end.min(start.saturating_add(most));
        loop {
            if self.align {
                let boundary = bins.boundary(key, end);
                if boundary > start && boundary < end {
                    end = boundary;
                }
            }
            let final_bin = end == length;
            let auxiliary =
                (self.extended && matches!(key.class, 0 | 4)).then(|| bins.auxiliary(key, end));
            let (header, writer) =
                self.writer
                    .header(key, start, end - start, final_bin, auxiliary);
            let total = header.len() as u64 + (end - start);
            if total <= room {
                let piece = Piece {
                    header,
                    key,
                    start,
                    end,
                    final_bin,
                };
                return Ok((piece, writer));
            }
            // An empty message is of use only as the last of a bin.
            let shorter = end.saturating_sub(total - room);
            if shorter > start {
                end = shorter;
            } else if end > start + 1 {
                end = start + 1;
            } else if asked <= own {
                if self.messages == 0 && asked > 0 {
                    self.suggested = Some(total);
                }
                return Err(EndReason::ByteLimit);
            } else {
                return Err(EndReason::ResponseLimit);
            }
        }
    }
}
