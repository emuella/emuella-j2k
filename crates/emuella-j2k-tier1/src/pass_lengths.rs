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
//! coding stop there, which ends the segment as its style says.

use super::{ArithmeticEncoder, Vec, mq};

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

/// What to record of the lengths while a code-block is coded.
pub(super) enum PassLengths<'a> {
    None,
    /// The length of each terminated segment.
    Segments(&'a mut Vec<usize>),
    /// Every pass up to the most to code, with the coder's state after each in
    /// the open segment.
    Passes(&'a mut Vec<CodeBlockEncodePass>, &'a mut Marks, u16),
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

    /// How many to code of the `all` passes of a block.
    pub(super) fn passes_to_code(&self, all: u16) -> u16 {
        match self {
            Self::Passes(_, _, most) => all.min(*most),
            Self::None | Self::Segments(_) => all,
        }
    }

    /// Record the end of a pass, before any termination.
    pub(super) fn pass_ends(&mut self, encoder: &ArithmeticEncoder<'_>, raw: bool) {
        if let Self::Passes(_, open, _) = self {
            open.marks[open.len] = encoder.mark(raw);
            open.len += 1;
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
        }
    }
}
