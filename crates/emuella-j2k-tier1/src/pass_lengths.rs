//! Where the code of an unfinished codeword segment may be cut.
//!
//! A quality layer may end after any coding pass, whether or not the pass ends
//! a codeword segment. ISO/IEC 15444-1:2024 D.4.3 leaves the length of such a
//! contribution to the encoder: it must hold bytes enough for a decoder, which
//! reads 0xFF past the end (D.4.1), to decode every pass up to the cut.
//!
//! The rules here follow from Annexes C and D.6:
//!
//! - *Arithmetic coding.* The coder's interval after the pass has the top
//!   `C + A`. Every code value in the interval decodes the passes so far, and
//!   intervals only shrink, so the finished segment lies in this one. Cutting
//!   it and reading ones instead gives the largest value that starts with the
//!   kept bytes. The cut is therefore good exactly when the kept bytes differ
//!   from the leading bytes of `C + A`, so the length ends with the first byte
//!   that differs. That byte is smaller than its counterpart, so it is never
//!   0xFF, as B.10.7 requires.
//! - *Raw coding.* The bits of the pass end in a byte that the next pass may
//!   share. The length ends with that byte, or with the next one after 0xFF.
//!
//! Such a cut serves only a contribution that a later one continues. D.4.2 and
//! D.6 say how a segment ends under predictable termination, and a cut segment
//! does not end so. A caller that wants no more than some passes of a block has
//! coding stop there, which ends the segment as its style says. One that finds
//! only after coding how many it wants keeps a [`CodeBlockEncodeCut`] for each
//! pass and has [`end_code_block_after_cut`] end the block there.

use super::{ArithmeticEncoder, Result, Tier1Error, Vec, mq};

/// The most coding passes of a code-block: one for the first magnitude
/// bit-plane and three for each of the other 31 that `i32` allows.
const MOST_PASSES: usize = 94;

/// One coding pass of an encoded code-block, as a possible cut.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodeBlockEncodePass {
    /// Bytes from the start of the code-block's code that decode every pass up
    /// to and including this one. It never decreases from pass to pass, and
    /// the byte before the cut is never 0xFF.
    pub byte_len: usize,
    /// Whether the pass ends a codeword segment. `byte_len` is then where the
    /// segment ends.
    pub terminated: bool,
}

/// One coding pass of an encoded code-block, with what ending the block there
/// takes: the bytes that termination adds, and the coder's state that settles
/// how much of a longer segment the pass needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeBlockEncodeCut {
    /// Bytes of the block's code that neither a carry nor termination changes.
    settled: u32,
    /// C + A for an arithmetic pass; see [`mq::PassMark`].
    top: u32,
    pending: Option<u8>,
    /// CT for an arithmetic pass. For a raw one, 1 if the byte after the
    /// settled ones holds a bit of it, and 0 otherwise.
    countdown: u8,
    raw: bool,
    terminated: bool,
    /// The bytes that follow the settled ones if the code ends here.
    tail: [u8; MOST_TAIL],
    tail_len: u8,
}

/// The most bytes that termination adds to settled ones: the pending one, and
/// two from a register of 28 bits.
const MOST_TAIL: usize = 3;

impl CodeBlockEncodeCut {
    /// The most bytes past the end of a block's whole code that ending it
    /// after one of its passes may write.
    pub const MAX_TAIL_BYTES: usize = MOST_TAIL;

    /// The length of the block's code when it ends with this pass, its last
    /// segment terminated as the code-block style says.
    pub fn ended_len(&self) -> usize {
        self.settled as usize + usize::from(self.tail_len)
    }

    /// Whether the pass ends a codeword segment however many follow it.
    pub fn is_terminated(&self) -> bool {
        self.terminated
    }

    /// The state after the pass, whose segment starts at `start`.
    fn mark(&self, start: usize) -> mq::PassMark {
        let settled = self.settled as usize - start;
        if self.raw {
            mq::PassMark::Raw(settled + usize::from(self.countdown))
        } else {
            mq::PassMark::Arithmetic {
                settled,
                pending: self.pending,
                top: self.top,
                countdown: self.countdown.into(),
            }
        }
    }
}

/// End a code-block's code after the last of `cuts`, which are its first
/// passes in order, and give each of them to `pass` as it then is.
///
/// `code` starts with the bytes that encoding the whole block gave and has
/// room for [`CodeBlockEncodeCut::MAX_TAIL_BYTES`] more. Afterwards it starts
/// with the bytes that encoding no more than these passes gives, whose length
/// is [`CodeBlockEncodeCut::ended_len`] of the last. Only the last
/// [`CodeBlockEncodeCut::MAX_TAIL_BYTES`] of these may have changed. The same
/// block can be ended again after fewer passes, and after more once the bytes
/// that changed are as they were.
///
/// # Errors
/// [`Tier1Error::MalformedBitstream`] if `code` is too short for the cuts.
pub fn end_code_block_after_cut(
    code: &mut [u8],
    cuts: &[CodeBlockEncodeCut],
    mut pass: impl FnMut(CodeBlockEncodePass),
) -> Result<()> {
    let Some(last) = cuts.last() else {
        return Ok(());
    };
    let tail = &last.tail[..usize::from(last.tail_len)];
    code.get_mut(last.settled as usize..last.ended_len())
        .ok_or(Tier1Error::MalformedBitstream {
            reason: "a code-block's code is shorter than its passes",
        })?
        .copy_from_slice(tail);
    let mut start = 0;
    for segment in cuts.chunk_by(|cut, _| !cut.terminated) {
        let end = segment.last().map_or(start, CodeBlockEncodeCut::ended_len);
        let bytes = code.get(start..end).ok_or(Tier1Error::MalformedBitstream {
            reason: "a code-block's passes are out of order",
        })?;
        for (cut, left) in segment.iter().zip((0..segment.len()).rev()) {
            pass(CodeBlockEncodePass {
                byte_len: if left == 0 {
                    end
                } else {
                    start + cut.mark(start).sufficient_len(bytes)
                },
                terminated: left == 0,
            });
        }
        start = end;
    }
    Ok(())
}

/// What to record of the lengths while a code-block is coded.
pub(super) enum PassLengths<'a> {
    None,
    /// The length of each terminated segment.
    Segments(&'a mut Vec<usize>),
    /// Every pass up to the most to code, with the coder's state after each in
    /// the open segment.
    Passes(&'a mut Vec<CodeBlockEncodePass>, &'a mut Marks, u16),
    /// Every pass, as somewhere to end the block.
    Cuts(Cuts<'a>),
}

/// Collects cuts while a code-block is coded.
pub(super) struct Cuts<'a> {
    cuts: &'a mut Vec<CodeBlockEncodeCut>,
    /// Bytes of the output before the block's.
    start: usize,
    predictable: bool,
    tail: Vec<u8>,
}

/// The passes of the open segment. Their lengths are settled when the segment
/// ends, since a later carry or the termination decides its last bytes.
pub(super) struct Marks {
    marks: [mq::PassMark; MOST_PASSES],
    len: usize,
    /// Bytes of the segments before the open one.
    start: usize,
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            marks: [mq::PassMark::Raw(0); MOST_PASSES],
            len: 0,
            start: 0,
        }
    }
}

impl<'a> PassLengths<'a> {
    pub(super) fn passes(
        passes: &'a mut Vec<CodeBlockEncodePass>,
        marks: &'a mut Marks,
        most: u16,
    ) -> Self {
        passes.clear();
        Self::Passes(passes, marks, most)
    }

    /// Collect the cuts of a block that `output` bytes come before.
    pub(super) fn cuts(
        cuts: &'a mut Vec<CodeBlockEncodeCut>,
        output: usize,
        predictable: bool,
    ) -> Self {
        cuts.clear();
        Self::Cuts(Cuts {
            cuts,
            start: output,
            predictable,
            tail: Vec::new(),
        })
    }

    /// How many to code of the `all` passes of a block.
    pub(super) fn passes_to_code(&self, all: u16) -> u16 {
        match self {
            Self::Passes(_, _, most) => all.min(*most),
            Self::None | Self::Segments(_) | Self::Cuts(_) => all,
        }
    }

    /// One entry per pass at most. Termination of a copy also looks
    /// back at the preceding byte.
    pub(super) fn prepare(&mut self, count: u16, style: super::CodeBlockStyle) -> Result<()> {
        let count = usize::from(count);
        match self {
            Self::None => Ok(()),
            Self::Segments(lengths) => {
                let multiple =
                    style.terminates_each_pass() || style.uses_selective_arithmetic_bypass();
                super::reserve(lengths, if multiple { count } else { 1 })
            }
            Self::Passes(passes, _, _) => super::reserve(passes, count),
            Self::Cuts(cuts) => {
                super::reserve(cuts.cuts, count)?;
                super::reserve(&mut cuts.tail, 1 + MOST_TAIL)
            }
        }
    }

    /// Record the end of a pass, before any termination.
    pub(super) fn pass_ends(&mut self, encoder: &ArithmeticEncoder<'_>, raw: bool) {
        match self {
            Self::None | Self::Segments(_) => {}
            Self::Passes(_, open, _) => {
                open.marks[open.len] = encoder.mark(raw);
                open.len += 1;
            }
            Self::Cuts(cuts) => cuts.push(encoder, raw),
        }
    }

    /// Record the end of a segment, after its termination.
    pub(super) fn segment_ends(&mut self, encoder: &ArithmeticEncoder<'_>) {
        match self {
            Self::None => {}
            Self::Segments(lengths) => lengths.push(encoder.current_segment_len()),
            Self::Passes(passes, open, _) => {
                let segment = encoder.current_segment();
                let end = open.len.saturating_sub(1);
                for mark in &open.marks[..end] {
                    passes.push(CodeBlockEncodePass {
                        byte_len: open.start + mark.sufficient_len(segment),
                        terminated: false,
                    });
                }
                open.start += segment.len();
                open.len = 0;
                passes.push(CodeBlockEncodePass {
                    byte_len: open.start,
                    terminated: true,
                });
            }
            Self::Cuts(cuts) => {
                if let Some(last) = cuts.cuts.last_mut() {
                    last.terminated = true;
                    debug_assert_eq!(last.ended_len(), encoder.len() - cuts.start);
                }
            }
        }
    }
}

impl Cuts<'_> {
    fn push(&mut self, encoder: &ArithmeticEncoder<'_>, raw: bool) {
        // A block has at most 4096 coefficients, so its code has far fewer
        // than 2^32 bytes.
        let settled = encoder.len() - self.start;
        let (top, pending, countdown) = match encoder.mark(raw) {
            mq::PassMark::Arithmetic {
                pending,
                top,
                countdown,
                ..
            } => (top, pending, countdown as u8),
            mq::PassMark::Raw(length) => (0, None, (length - encoder.current_segment_len()) as u8),
        };
        encoder.ending(raw, self.predictable, &mut self.tail);
        let mut tail = [0; MOST_TAIL];
        tail[..self.tail.len()].copy_from_slice(&self.tail);
        self.cuts.push(CodeBlockEncodeCut {
            settled: settled as u32,
            top,
            pending,
            countdown,
            raw,
            terminated: false,
            tail,
            tail_len: self.tail.len() as u8,
        });
    }
}
