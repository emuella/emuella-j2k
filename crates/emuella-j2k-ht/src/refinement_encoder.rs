//! Encoding of an HT refinement segment: the HT SigProp and MagRef passes
//! that follow a cleanup pass.
//!
//! Written from Rec. ITU-T T.814 (06/2019) | ISO/IEC 15444-15: the passes
//! invert clauses 7.4 and 7.5 (PDF pages 28–30), and the byte-streams are
//! packed for the readers of clauses 7.1.5 and 7.1.6 (pages 15–17) and joined
//! as the informative clause F.4 (pages 77–79) describes, within the segment
//! constraints of clause 7.1.1 (page 12).

#[cfg(test)]
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

const MAX_BLOCK_DIMENSION: usize = 1024;
const MAX_BLOCK_SAMPLES: usize = 4096;

/// The coefficients of a code-block and the refinement passes to code.
///
/// Bit 0 of each magnitude is the bit-plane that the passes code. The cleanup
/// pass before them is that of the coefficients halved towards zero.
#[derive(Debug, Clone, Copy)]
pub struct HtRefinementEncodeRequest<'a> {
    /// Signed coefficients, row by row.
    pub coefficients: &'a [i32],
    /// Code-block width in samples, 1 to 1024.
    pub width: u16,
    /// Code-block height in samples, 1 to 1024, and at most 4096 samples with
    /// the width.
    pub height: u16,
    /// Samples from the start of one row to the next.
    pub stride: usize,
    /// Whether an HT MagRef pass follows the HT SigProp pass.
    pub magnitude_refinement: bool,
    /// Bit 3 of the code-block style: significance does not propagate from
    /// the next stripe.
    pub vertically_causal: bool,
}

/// The HT refinement segment of a code-block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtRefinementEncodedSegment {
    /// The segment's bytes: at most 2046, and none where the passes code no
    /// bit or the HT SigProp pass alone codes only zeros.
    pub segment: Vec<u8>,
    /// Whether a decoder gives every coefficient back: none is among
    /// [`unreached`](Self::unreached), and bit 0 of the larger ones is known,
    /// which takes the HT MagRef pass.
    pub exact: bool,
    /// How many of the first bytes the HT SigProp pass needs, if the segment
    /// is cut after it. They do not end in `0xFF`.
    pub sigprop_len: usize,
    /// The samples of magnitude 1 that the HT SigProp pass leaves at zero, as
    /// their places in the code-block row by row, in the order of the pass. It
    /// reaches only samples with a significant neighbour.
    pub unreached: Vec<u16>,
}

/// Why refinement passes were not encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HtRefinementEncodeError {
    /// The system refused the requested storage.
    AllocationFailed { bytes: usize },
    /// The code-block is empty or larger than Part 1 allows.
    InvalidDimensions,
    /// The stride is shorter than a row.
    InvalidStride,
    /// The coefficients do not cover the code-block.
    CoefficientBufferTooSmall,
}

impl fmt::Display for HtRefinementEncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed { .. } => "could not allocate storage for HT refinement",
            Self::InvalidDimensions => {
                "HT code-block dimensions are outside the Part 1 code-block bounds"
            }
            Self::InvalidStride => "HT code-block stride is shorter than a row",
            Self::CoefficientBufferTooSmall => {
                "HT code-block coefficients do not cover the code-block"
            }
        })
    }
}

#[cfg(feature = "std")]
impl std::error::Error for HtRefinementEncodeError {}

fn reserve<T>(values: &mut Vec<T>, count: usize) -> Result<(), HtRefinementEncodeError> {
    values
        .try_reserve(count)
        .map_err(|_| HtRefinementEncodeError::AllocationFailed {
            bytes: (values.len() + count) * core::mem::size_of::<T>(),
        })
}

/// Encode the HT SigProp pass, and the HT MagRef pass if asked for, that
/// refine a cleanup pass by one bit-plane.
pub fn encode_ht_refinement_segment(
    request: &HtRefinementEncodeRequest<'_>,
) -> Result<HtRefinementEncodedSegment, HtRefinementEncodeError> {
    let width = usize::from(request.width);
    let height = usize::from(request.height);
    if width == 0
        || height == 0
        || width > MAX_BLOCK_DIMENSION
        || height > MAX_BLOCK_DIMENSION
        || width * height > MAX_BLOCK_SAMPLES
    {
        return Err(HtRefinementEncodeError::InvalidDimensions);
    }
    if request.stride < width {
        return Err(HtRefinementEncodeError::InvalidStride);
    }
    let covered = (height - 1)
        .checked_mul(request.stride)
        .and_then(|offset| offset.checked_add(width))
        .is_some_and(|needed| request.coefficients.len() >= needed);
    if !covered {
        return Err(HtRefinementEncodeError::CoefficientBufferTooSmall);
    }

    let mut block = Block::new(request, width, height)?;
    let mut unreached = Vec::new();
    let mut sigprop = SigPropWriter::new();
    // Each sample contributes at most two bits across the two passes.
    // Each full byte takes at least seven bits. Leave room for the last
    // byte of each stream, including a possible stuffed byte.
    let samples = width * height;
    reserve(&mut sigprop.bytes, 2 * samples / 7 + 2)?;
    block.propagate_significance(request.vertically_causal, &mut sigprop, &mut unreached)?;
    let mut exact = unreached.is_empty();
    let (segment, sigprop_len) = if request.magnitude_refinement {
        let mut magref = MagRefWriter::new();
        reserve(&mut magref.bytes, samples / 7 + 1)?;
        block.refine_magnitudes(&mut magref);
        // Its unfinished byte, if any, is below `0x80` after `join`.
        let sigprop_len = sigprop.bytes.len() + usize::from(sigprop.mask() != 0);
        (join(sigprop, magref), sigprop_len)
    } else {
        exact &= !block.holds_larger_than_one();
        let segment = sigprop.finish();
        let sigprop_len = segment.len();
        (segment, sigprop_len)
    };
    // Each sample has at most two bits in the segment, and stuffing takes at
    // most one bit in eight, so 4096 samples fill under 1200 bytes.
    debug_assert!(segment.len() < 2047 && segment.last() != Some(&0xff));
    Ok(HtRefinementEncodedSegment {
        segment,
        exact,
        sigprop_len,
        unreached,
    })
}

/// A code-block with the significance of each sample as the passes build it.
struct Block<'a> {
    rows: &'a [i32],
    width: usize,
    height: usize,
    stride: usize,
    /// Samples that are significant from the cleanup pass, or from a set bit
    /// already coded in the HT SigProp pass, in rows of `width + 2` within a
    /// border of one insignificant sample.
    significant: Vec<bool>,
}

impl<'a> Block<'a> {
    fn new(
        request: &HtRefinementEncodeRequest<'a>,
        width: usize,
        height: usize,
    ) -> Result<Self, HtRefinementEncodeError> {
        let mut significant = Vec::new();
        let padded = (width + 2) * (height + 2);
        reserve(&mut significant, padded)?;
        significant.resize(padded, false);
        let mut block = Self {
            rows: request.coefficients,
            width,
            height,
            stride: request.stride,
            significant,
        };
        for y in 0..height {
            for x in 0..width {
                if block.cleaned_up(x, y) {
                    let index = block.index(x, y);
                    block.significant[index] = true;
                }
            }
        }
        Ok(block)
    }

    fn coefficient(&self, x: usize, y: usize) -> i32 {
        self.rows[y * self.stride + x]
    }

    fn holds_larger_than_one(&self) -> bool {
        self.rows
            .chunks(self.stride)
            .take(self.height)
            .flat_map(|row| &row[..self.width])
            .any(|value| value.unsigned_abs() > 1)
    }

    /// Whether the sample is significant from the cleanup pass.
    fn cleaned_up(&self, x: usize, y: usize) -> bool {
        self.coefficient(x, y).unsigned_abs() > 1
    }

    fn index(&self, x: usize, y: usize) -> usize {
        (y + 1) * (self.width + 2) + x + 1
    }

    /// Whether any of the eight neighbours of a sample is significant, but
    /// for those of the row below where `last_row` ends propagation. A
    /// neighbour later in the scan has no bit coded yet, which leaves the
    /// scan-causal neighbourhood that clause 7.4 defines.
    fn is_reached(&self, x: usize, y: usize, last_row: bool) -> bool {
        let index = self.index(x, y);
        let pitch = self.width + 2;
        let any = |centre: usize| {
            self.significant[centre - 1..=centre + 1]
                .iter()
                .any(|significant| *significant)
        };
        // The sample itself is not significant.
        any(index - pitch) || any(index) || !last_row && any(index + pitch)
    }

    /// Clause 7.4: over stripes of four lines in groups of four columns, a
    /// magnitude bit for each sample that significance reaches, and then the
    /// sign of each that became significant.
    fn propagate_significance(
        &mut self,
        vertically_causal: bool,
        bits: &mut SigPropWriter,
        unreached: &mut Vec<u16>,
    ) -> Result<(), HtRefinementEncodeError> {
        for top in (0..self.height).step_by(4) {
            let stripe = top..(top + 4).min(self.height);
            for left in (0..self.width).step_by(4) {
                let mut signs = [false; 16];
                let mut count = 0;
                for x in left..(left + 4).min(self.width) {
                    for y in stripe.clone() {
                        if self.cleaned_up(x, y) {
                            continue;
                        }
                        let value = self.coefficient(x, y);
                        if !self.is_reached(x, y, vertically_causal && y + 1 == stripe.end) {
                            if value != 0 {
                                // Under 4096.
                                reserve(unreached, 1)?;
                                unreached.push((y * self.width + x) as u16);
                            }
                            continue;
                        }
                        bits.put(value != 0);
                        if value != 0 {
                            let index = self.index(x, y);
                            self.significant[index] = true;
                            signs[count] = value < 0;
                            count += 1;
                        }
                    }
                }
                for negative in &signs[..count] {
                    bits.put(*negative);
                }
            }
        }
        Ok(())
    }

    /// Clause 7.5: over stripes of four lines, column by column, a bit for
    /// each sample that is significant from the cleanup pass.
    fn refine_magnitudes(&self, bits: &mut MagRefWriter) {
        for top in (0..self.height).step_by(4) {
            for x in 0..self.width {
                for y in top..(top + 4).min(self.height) {
                    if self.cleaned_up(x, y) {
                        bits.put(self.coefficient(x, y) & 1 != 0);
                    }
                }
            }
        }
    }
}

/// The SigProp byte-stream: bits from the least significant end, seven to a
/// byte after `0xFF`.
struct SigPropWriter {
    bytes: Vec<u8>,
    byte: u8,
    used: u8,
    capacity: u8,
}

impl SigPropWriter {
    const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            byte: 0,
            used: 0,
            capacity: 8,
        }
    }

    fn put(&mut self, bit: bool) {
        self.byte |= u8::from(bit) << self.used;
        self.used += 1;
        if self.used == self.capacity {
            self.push();
        }
    }

    fn push(&mut self) {
        self.bytes.push(self.byte);
        self.capacity = if self.byte == 0xff { 7 } else { 8 };
        self.byte = 0;
        self.used = 0;
    }

    /// The segment without a MagRef byte-stream. The decoder reads zeros past
    /// its end, so zeros in an unfinished byte are left out, but it may not
    /// end in `0xFF`.
    fn finish(mut self) -> Vec<u8> {
        if self.byte != 0 {
            self.push();
        }
        if self.capacity == 7 {
            self.bytes.push(0);
        }
        self.bytes
    }

    /// The bits of the unfinished byte that its reader looks at: those in use
    /// and, after `0xFF`, the stuffing bit.
    const fn mask(&self) -> u8 {
        low_bits(self.used) | if self.capacity == 7 { 0x80 } else { 0 }
    }
}

/// The MagRef byte-stream, which is read from the segment's end: bits from
/// the least significant end, seven to a byte where all seven are ones and
/// the byte before it in the stream is above `0x8F`.
struct MagRefWriter {
    /// Finished bytes, the segment's last one first.
    bytes: Vec<u8>,
    byte: u8,
    used: u8,
    last: u8,
}

impl MagRefWriter {
    const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            byte: 0,
            used: 0,
            last: 0xff,
        }
    }

    fn put(&mut self, bit: bool) {
        self.byte |= u8::from(bit) << self.used;
        self.used += 1;
        if self.used == 8 || self.used == 7 && self.last > 0x8f && self.byte == 0x7f {
            self.push();
        }
    }

    fn push(&mut self) {
        self.bytes.push(self.byte);
        self.last = self.byte;
        self.byte = 0;
        self.used = 0;
    }
}

const fn low_bits(count: u8) -> u8 {
    ((1_u16 << count) - 1) as u8
}

/// Put the MagRef byte-stream, reversed, after the SigProp byte-stream. One
/// byte serves as the unfinished end of both where their bits agree. Such a
/// byte and the unfinished byte of either stream are below `0x80`, so neither
/// makes a pair above `0xFF8F` nor ends the segment in `0xFF`.
fn join(sigprop: SigPropWriter, mut magref: MagRefWriter) -> Vec<u8> {
    let sigprop_mask = sigprop.mask();
    let magref_mask = low_bits(magref.used);
    let mut segment = sigprop.bytes;
    if sigprop_mask | magref_mask != 0 {
        let shared = sigprop.byte | magref.byte;
        if (shared ^ sigprop.byte) & sigprop_mask == 0 && (shared ^ magref.byte) & magref_mask == 0
        {
            segment.push(shared);
        } else {
            segment.push(sigprop.byte);
            magref.push();
        }
    }
    segment.extend(magref.bytes.iter().rev());
    segment
}

#[cfg(test)]
mod tests;
