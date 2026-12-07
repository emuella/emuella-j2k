//! Complete HT code-block decoding for the general Part 1 path.
//!
//! This decoder is written from Rec. ITU-T T.814 (06/2019) | ISO/IEC
//! 15444-15: byte-stream recovery (clause 7.1, PDF pages 11–17), the cleanup
//! pass (clause 7.3, pages 18–28), the SigProp and MagRef passes (clauses
//! 7.4 and 7.5, pages 28–30), the sample output values (clause 7.6, pages
//! 30–31) and the HT set rules of Annex B (pages 40–41). The CxtVLC code
//! tables are the crate's existing Annex C lookup tables.
//!
//! It decodes one HT set of a code-block and returns each sample in the
//! doubled half-step form that the classic Tier-1 decoder gives irreversible
//! callers: `2|q| + 2^p` with the sign of the sample, where `q` holds the
//! decoded magnitude bits and `p` is the lowest decoded bit-plane, or 0 for a
//! sample with no decoded magnitude. Magnitudes are bounded by the classic
//! coefficient store, at most 30 bit-planes including any region-of-interest
//! shift.

use alloc::vec::Vec;
use core::fmt;

use crate::{
    HtVlcContext, HtVlcLookupTable, ht_vlc_initial_lookup_table, ht_vlc_noninitial_lookup_table,
};

/// The largest magnitude bit-plane count, including any region-of-interest
/// shift, that [`decode_ht_set`] accepts: the classic coefficient
/// store's bound, so that every doubled half-step value fits `i32`.
pub const HT_SET_MAX_MAGNITUDE_BITPLANES: u8 = 30;

const MAX_CODE_BLOCK_DIMENSION: u16 = 1024;
const MAX_CODE_BLOCK_SAMPLES: usize = 4096;
const MEL_EXPONENTS: [u8; 13] = [0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5];

const SIGNIFICANT: u8 = 1;
const NEGATIVE: u8 = 2;
const REFINED: u8 = 4;
const REFINEMENT_ONE: u8 = 8;

/// Why an HT code-block was not decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtSetDecodeErrorKind {
    /// The code-block bytes or parameters do not conform to Part 15.
    Invalid,
    /// The code-block conforms but exceeds this decoder's bounds.
    Unsupported,
}

/// A refusal from [`decode_ht_set`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtSetDecodeError {
    pub kind: HtSetDecodeErrorKind,
    pub message: &'static str,
}

impl HtSetDecodeError {
    const fn invalid(message: &'static str) -> Self {
        Self {
            kind: HtSetDecodeErrorKind::Invalid,
            message,
        }
    }

    const fn unsupported(message: &'static str) -> Self {
        Self {
            kind: HtSetDecodeErrorKind::Unsupported,
            message,
        }
    }
}

impl fmt::Display for HtSetDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

#[cfg(feature = "std")]
impl std::error::Error for HtSetDecodeError {}

/// One HT set of one code-block.
#[derive(Debug, Clone, Copy)]
pub struct HtSetDecodeRequest<'a> {
    /// Code-block width in samples, 1 to 1024.
    pub width: u16,
    /// Code-block height in samples, 1 to 1024.
    pub height: u16,
    /// The HT cleanup segment of the set; empty when the set has none.
    pub cleanup: &'a [u8],
    /// The HT refinement segment of the set; empty when the set has none.
    pub refinement: &'a [u8],
    /// Coding passes in the set: 1, 2 or 3, or 0 with no bytes.
    pub coding_passes: u16,
    /// `S_blk`: the skipped magnitude bit-planes of the set (Annex B.3).
    pub skipped_bitplanes: u8,
    /// The sub-band's magnitude bit-planes, `Mb` of ISO/IEC 15444-1
    /// equation E-2, plus any Maxshift region-of-interest shift.
    pub magnitude_bitplanes: u8,
    /// Bit 3 of the code-block style: SigProp propagation does not cross
    /// into the next stripe.
    pub vertically_causal: bool,
}

/// Reusable per-sample state for [`decode_ht_set`].
#[derive(Debug, Default)]
pub struct HtSetScratch {
    magnitudes: Vec<u32>,
    flags: Vec<u8>,
}

impl HtSetScratch {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Check the byte-level constraints of clause 7.1.1 (PDF page 12) on an HT
/// refinement segment: fewer than 2047 bytes, no consecutive byte pair above
/// `0xFF8F` read as a big-endian value, and no final `0xFF`. A decoder that
/// skips a refinement segment still refuses one that breaks them.
pub fn validate_ht_refinement_segment(bytes: &[u8]) -> Result<(), HtSetDecodeError> {
    if bytes.len() >= 2047 {
        return Err(HtSetDecodeError::invalid(
            "HT refinement segment length exceeds 2046 bytes",
        ));
    }
    if bytes
        .windows(2)
        .any(|pair| u16::from_be_bytes([pair[0], pair[1]]) > 0xff8f)
    {
        return Err(HtSetDecodeError::invalid(
            "HT refinement segment has a byte pair above 0xFF8F",
        ));
    }
    if bytes.last() == Some(&0xff) {
        return Err(HtSetDecodeError::invalid(
            "HT refinement segment ends in 0xFF",
        ));
    }
    Ok(())
}

/// Decode one HT set into `output`, row-major with stride `width`, in the
/// doubled half-step form described in the module documentation.
pub fn decode_ht_set(
    request: &HtSetDecodeRequest<'_>,
    output: &mut [i32],
    scratch: &mut HtSetScratch,
) -> Result<(), HtSetDecodeError> {
    let width = usize::from(request.width);
    let height = usize::from(request.height);
    if request.width == 0
        || request.height == 0
        || request.width > MAX_CODE_BLOCK_DIMENSION
        || request.height > MAX_CODE_BLOCK_DIMENSION
        || width * height > MAX_CODE_BLOCK_SAMPLES
    {
        return Err(HtSetDecodeError::invalid(
            "HT code-block dimensions are outside the Part 1 code-block bounds",
        ));
    }
    let output = output
        .get_mut(..width * height)
        .ok_or(HtSetDecodeError::invalid(
            "HT code-block output does not cover the code-block",
        ))?;
    validate_ht_refinement_segment(request.refinement)?;
    if request.magnitude_bitplanes > HT_SET_MAX_MAGNITUDE_BITPLANES {
        return Err(HtSetDecodeError::unsupported(
            "HT code-block magnitude bit-planes exceed the coefficient store",
        ));
    }
    output.fill(0);

    // Annex B.3: the number of coding passes the decoder processes.
    let passes = match (request.cleanup.len(), request.refinement.len()) {
        (0, 0) => return Ok(()),
        (0, _) => {
            return Err(HtSetDecodeError::invalid(
                "an HT refinement segment follows an empty HT cleanup segment",
            ));
        }
        (_, 0) if (1..=3).contains(&request.coding_passes) => 1,
        (_, _) if (2..=3).contains(&request.coding_passes) => request.coding_passes,
        _ => {
            return Err(HtSetDecodeError::invalid(
                "the HT set's coding passes do not match its segments",
            ));
        }
    };
    if u16::from(request.skipped_bitplanes) + 1 > u16::from(request.magnitude_bitplanes) {
        return Err(HtSetDecodeError::invalid(
            "HT cleanup pass lies below the sub-band's least significant bit-plane",
        ));
    }
    if passes > 1
        && u16::from(request.skipped_bitplanes) + 2 > u16::from(request.magnitude_bitplanes)
    {
        return Err(HtSetDecodeError::invalid(
            "HT refinement passes lie below the sub-band's least significant bit-plane",
        ));
    }

    let quad_width = width.div_ceil(2);
    let quad_height = height.div_ceil(2);
    let grid = Grid {
        width,
        height,
        stride: quad_width * 2,
    };
    scratch.magnitudes.clear();
    scratch.magnitudes.resize(grid.stride * quad_height * 2, 0);
    scratch.flags.clear();
    scratch.flags.resize(grid.stride * quad_height * 2, 0);
    let state = &mut SampleState {
        grid,
        magnitudes: &mut scratch.magnitudes,
        flags: &mut scratch.flags,
    };

    decode_cleanup(
        request.cleanup,
        request.skipped_bitplanes,
        quad_width,
        quad_height,
        state,
    )?;
    if passes >= 2 {
        decode_sigprop(request.refinement, request.vertically_causal, state)?;
    }
    if passes == 3 {
        decode_magref(request.refinement, state);
    }

    // Clause 7.6: N_b = S_blk + 1 + z, the magnitude bits are those of mu
    // followed by r when z is set; ISO/IEC 15444-1 E.1.1 places them below
    // bit-plane Mb.
    let skipped = u32::from(request.skipped_bitplanes);
    let planes = u32::from(request.magnitude_bitplanes);
    for y in 0..height {
        for x in 0..width {
            let index = grid.index(x, y);
            let mu = u64::from(state.magnitudes[index]);
            let flags = state.flags[index];
            let refined = u32::from(flags & REFINED != 0);
            let mut magnitude = mu << (planes - 1 - skipped);
            if flags & REFINEMENT_ONE != 0 {
                magnitude |= 1 << (planes - 2 - skipped);
            }
            if magnitude == 0 {
                continue;
            }
            let lowest_plane = planes - (skipped + 1 + refined);
            let doubled = (magnitude << 1) + (1 << lowest_plane);
            let doubled = i32::try_from(doubled).map_err(|_| {
                HtSetDecodeError::invalid("HT sample magnitude exceeds its bit-planes")
            })?;
            output[y * width + x] = if flags & NEGATIVE != 0 {
                -doubled
            } else {
                doubled
            };
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Grid {
    width: usize,
    height: usize,
    stride: usize,
}

impl Grid {
    fn index(self, x: usize, y: usize) -> usize {
        y * self.stride + x
    }
}

struct SampleState<'a> {
    grid: Grid,
    magnitudes: &'a mut [u32],
    flags: &'a mut [u8],
}

impl SampleState<'_> {
    fn significant(&self, x: usize, y: usize) -> bool {
        self.flags[self.grid.index(x, y)] & SIGNIFICANT != 0
    }

    /// Table 1: the magnitude exponent of a decoded sample.
    fn exponent(&self, x: usize, y: usize) -> u32 {
        let mu = u64::from(self.magnitudes[self.grid.index(x, y)]);
        if mu == 0 {
            0
        } else {
            64 - (2 * mu - 1).leading_zeros()
        }
    }
}

/// Clause 7.1.1: `modDcup`, the cleanup bytes with the `Scup` locator bits
/// overwritten by ones.
struct Cleanup<'a> {
    bytes: &'a [u8],
    prefix_len: usize,
}

impl Cleanup<'_> {
    fn byte(&self, position: usize) -> u32 {
        let len = self.bytes.len();
        if position == len - 1 {
            0xff
        } else if position == len - 2 {
            u32::from(self.bytes[position] | 0x0f)
        } else {
            u32::from(self.bytes[position])
        }
    }
}

/// Clause 7.1.2.
struct MagSgnReader {
    position: usize,
    bits: u32,
    value: u32,
    last: u32,
}

impl MagSgnReader {
    fn bit(&mut self, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        if self.bits == 0 {
            self.bits = if self.last == 0xff { 7 } else { 8 };
            if self.position < cleanup.prefix_len {
                self.value = cleanup.byte(self.position);
                if self.value & (1 << self.bits) != 0 {
                    return Err(HtSetDecodeError::invalid(
                        "HT MagSgn byte-stream has a set stuffing bit",
                    ));
                }
            } else if self.position == cleanup.prefix_len {
                self.value = 0xff;
            } else {
                return Err(HtSetDecodeError::invalid(
                    "HT MagSgn bits run past the MagSgn byte-stream",
                ));
            }
            self.last = self.value;
            self.position += 1;
        }
        let bit = self.value & 1;
        self.value >>= 1;
        self.bits -= 1;
        Ok(bit)
    }
}

/// Clauses 7.1.3 and 7.3.3: the MEL byte-stream and its run-length symbols.
struct MelDecoder {
    position: usize,
    bits: u32,
    value: u32,
    k: usize,
    run: u32,
    one: bool,
}

impl MelDecoder {
    fn bit(&mut self, cleanup: &Cleanup<'_>) -> u32 {
        if self.bits == 0 {
            self.bits = if self.value == 0xff { 7 } else { 8 };
            if self.position < cleanup.bytes.len() {
                self.value = cleanup.byte(self.position);
                self.position += 1;
            } else {
                self.value = 0xff;
            }
        }
        self.bits -= 1;
        (self.value >> self.bits) & 1
    }

    fn symbol(&mut self, cleanup: &Cleanup<'_>) -> bool {
        if self.run == 0 && !self.one {
            let exponent = MEL_EXPONENTS[self.k];
            if self.bit(cleanup) == 1 {
                self.run = 1 << exponent;
                self.k = (self.k + 1).min(12);
            } else {
                self.run = 0;
                for _ in 0..exponent {
                    self.run = 2 * self.run + self.bit(cleanup);
                }
                self.k = self.k.saturating_sub(1);
                self.one = true;
            }
        }
        if self.run > 0 {
            self.run -= 1;
            false
        } else {
            self.one = false;
            true
        }
    }
}

/// Clause 7.1.4: the VLC byte-stream, read backwards from the end of the
/// cleanup segment.
struct VlcReader {
    /// The next byte to read, plus one; zero once the stream start is passed.
    next: usize,
    bits: u32,
    value: u32,
    last: u32,
}

impl VlcReader {
    fn new(cleanup: &Cleanup<'_>) -> Self {
        let len = cleanup.bytes.len();
        let last = cleanup.byte(len - 2);
        let value = last >> 4;
        Self {
            next: len - 2,
            bits: if value & 7 < 7 { 4 } else { 3 },
            value,
            last,
        }
    }

    fn bit(&mut self, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        if self.bits == 0 {
            if self.next == 0 || self.next - 1 < cleanup.prefix_len {
                return Err(HtSetDecodeError::invalid(
                    "HT VLC bits run past the VLC byte-stream",
                ));
            }
            self.next -= 1;
            self.value = cleanup.byte(self.next);
            self.bits = if self.last > 0x8f && self.value & 0x7f == 0x7f {
                7
            } else {
                8
            };
            self.last = self.value;
        }
        let bit = self.value & 1;
        self.value >>= 1;
        self.bits -= 1;
        Ok(bit)
    }

    fn bits(&mut self, count: u32, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        let mut value = 0;
        for index in 0..count {
            value |= self.bit(cleanup)? << index;
        }
        Ok(value)
    }

    /// Clause 7.3.5 `decodeCxtVLC`: import bits until they match a codeword
    /// of the context's prefix code.
    fn codeword(
        &mut self,
        table: HtVlcLookupTable<'_>,
        context: HtVlcContext,
        cleanup: &Cleanup<'_>,
    ) -> Result<QuadCode, HtSetDecodeError> {
        let mut prefix = 0_u8;
        for len in 1..=7_u8 {
            prefix |= (self.bit(cleanup)? as u8) << (len - 1);
            let entry = table.lookup(context, prefix);
            if entry.consumed_bits() == len {
                return Ok(QuadCode {
                    rho: entry.significance_bits(),
                    u_offset: entry.u_offset(),
                    exponent_reduction: entry.magnitude_exponent_reduction_bits(),
                    known_one: entry.embedded_magnitude_bits(),
                });
            }
        }
        Err(HtSetDecodeError::invalid(
            "HT VLC bits match no CxtVLC codeword",
        ))
    }

    /// Clause 7.3.6 `decodeUPrefix`.
    fn u_prefix(&mut self, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        if self.bit(cleanup)? == 1 {
            return Ok(1);
        }
        if self.bit(cleanup)? == 1 {
            return Ok(2);
        }
        Ok(if self.bit(cleanup)? == 1 { 3 } else { 5 })
    }

    /// Clause 7.3.6 `decodeUSuffix`.
    fn u_suffix(&mut self, prefix: u32, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        match prefix {
            0..=2 => Ok(0),
            3 => self.bit(cleanup),
            _ => self.bits(5, cleanup),
        }
    }

    /// Clause 7.3.6 `decodeUExtension`.
    fn u_extension(&mut self, suffix: u32, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        if suffix < 28 {
            Ok(0)
        } else {
            self.bits(4, cleanup)
        }
    }
}

#[derive(Clone, Copy, Default)]
struct QuadCode {
    rho: u8,
    u_offset: bool,
    exponent_reduction: u8,
    known_one: u8,
}

/// Sample coordinates of quad sample `j` (clause 7.2): top-left, bottom-left,
/// top-right, bottom-right.
fn quad_sample(quad_x: usize, quad_y: usize, j: usize) -> (usize, usize) {
    (2 * quad_x + j / 2, 2 * quad_y + j % 2)
}

/// Clause 7.3: the HT cleanup pass, producing `mu`, sign and significance.
fn decode_cleanup(
    bytes: &[u8],
    skipped_bitplanes: u8,
    quad_width: usize,
    quad_height: usize,
    state: &mut SampleState<'_>,
) -> Result<(), HtSetDecodeError> {
    let len = bytes.len();
    if !(2..65535).contains(&len) {
        return Err(HtSetDecodeError::invalid(
            "HT cleanup segment length is outside 2 to 65534 bytes",
        ));
    }
    let suffix_len = 16 * usize::from(bytes[len - 1]) + usize::from(bytes[len - 2] & 0x0f);
    if suffix_len < 2 || suffix_len > len.min(4079) {
        return Err(HtSetDecodeError::invalid(
            "HT cleanup suffix length Scup is outside its bounds",
        ));
    }
    let prefix_len = len - suffix_len;
    // Clause 7.1.1 (PDF page 12): a non-empty MagSgn prefix does not end in
    // 0xFF, since its byte stream would otherwise continue into the suffix.
    if prefix_len > 0 && bytes[prefix_len - 1] == 0xff {
        return Err(HtSetDecodeError::invalid(
            "HT cleanup MagSgn prefix ends in 0xFF",
        ));
    }
    let cleanup = Cleanup { bytes, prefix_len };
    let mut magsgn = MagSgnReader {
        position: 0,
        bits: 0,
        value: 0,
        last: 0,
    };
    let mut mel = MelDecoder {
        position: cleanup.prefix_len,
        bits: 0,
        value: 0,
        k: 0,
        run: 0,
        one: false,
    };
    let mut vlc = VlcReader::new(&cleanup);
    let magnitude_limit = 1_u64 << (u32::from(skipped_bitplanes) + 1);

    for quad_y in 0..quad_height {
        let initial = quad_y == 0;
        let table = if initial {
            ht_vlc_initial_lookup_table()
        } else {
            ht_vlc_noninitial_lookup_table()
        };
        for pair_x in (0..quad_width).step_by(2) {
            let pair_len = (quad_width - pair_x).min(2);
            let mut codes = [QuadCode::default(); 2];
            for (offset, code) in codes.iter_mut().enumerate().take(pair_len) {
                let quad_x = pair_x + offset;
                let context = quad_context(state, quad_x, quad_y, quad_width);
                // Clause 7.3.5 `decodeSigEMB`: an all-zero context first asks
                // the MEL whether the quad has any significant sample.
                if context != 0 || mel.symbol(&cleanup) {
                    let context = HtVlcContext::new(context)
                        .ok_or(HtSetDecodeError::invalid("HT quad context is out of range"))?;
                    *code = vlc.codeword(table, context, &cleanup)?;
                }
                mark_significance(state, quad_x, quad_y, *code)?;
            }

            // Clause 7.3.6: unsigned residuals, prefixes then suffixes then
            // extensions for the pair.
            let mut prefixes = [0_u32; 2];
            let mut both_offsets_bonus = 0;
            if initial && pair_len == 2 && codes[0].u_offset && codes[1].u_offset {
                if mel.symbol(&cleanup) {
                    both_offsets_bonus = 2;
                    prefixes[0] = vlc.u_prefix(&cleanup)?;
                    prefixes[1] = vlc.u_prefix(&cleanup)?;
                } else {
                    prefixes[0] = vlc.u_prefix(&cleanup)?;
                    prefixes[1] = if prefixes[0] > 2 {
                        vlc.bit(&cleanup)? + 1
                    } else {
                        vlc.u_prefix(&cleanup)?
                    };
                }
            } else {
                for offset in 0..pair_len {
                    if codes[offset].u_offset {
                        prefixes[offset] = vlc.u_prefix(&cleanup)?;
                    }
                }
            }
            let mut suffixes = [0_u32; 2];
            for offset in 0..pair_len {
                suffixes[offset] = vlc.u_suffix(prefixes[offset], &cleanup)?;
            }
            let mut residuals = [0_u32; 2];
            for offset in 0..pair_len {
                if codes[offset].u_offset {
                    let extension = vlc.u_extension(suffixes[offset], &cleanup)?;
                    residuals[offset] =
                        both_offsets_bonus + prefixes[offset] + suffixes[offset] + 4 * extension;
                }
            }

            for offset in 0..pair_len {
                let quad_x = pair_x + offset;
                decode_quad_magsgn(
                    state,
                    &cleanup,
                    &mut magsgn,
                    QuadPosition {
                        quad_x,
                        quad_y,
                        quad_width,
                    },
                    codes[offset],
                    residuals[offset],
                    magnitude_limit,
                )?;
            }
        }
    }
    Ok(())
}

/// Clause 7.3.5, equations (1) and (2): the significance context of a quad.
fn quad_context(state: &SampleState<'_>, quad_x: usize, quad_y: usize, quad_width: usize) -> u8 {
    let left = quad_x > 0;
    let x = 2 * quad_x;
    let y = 2 * quad_y;
    let sig = |x: usize, y: usize| u8::from(state.significant(x, y));
    if quad_y == 0 {
        if !left {
            return 0;
        }
        let first = sig(x - 2, y) | sig(x - 2, y + 1);
        return first + 2 * sig(x - 1, y) + 4 * sig(x - 1, y + 1);
    }
    let north = sig(x, y - 1);
    let north_east = sig(x + 1, y - 1);
    let north_west = if left { sig(x - 1, y - 1) } else { 0 };
    let north_far = if quad_x + 1 < quad_width {
        sig(x + 2, y - 1)
    } else {
        0
    };
    let west = if left {
        sig(x - 1, y) | sig(x - 1, y + 1)
    } else {
        0
    };
    (north_west | north) + 2 * west + 4 * (north_east | north_far)
}

/// Record a quad's significance pattern, refusing significance in the
/// padding that completes edge quads (clause 7.2).
fn mark_significance(
    state: &mut SampleState<'_>,
    quad_x: usize,
    quad_y: usize,
    code: QuadCode,
) -> Result<(), HtSetDecodeError> {
    for j in 0..4 {
        if code.rho & (1 << j) == 0 {
            continue;
        }
        let (x, y) = quad_sample(quad_x, quad_y, j);
        if x >= state.grid.width || y >= state.grid.height {
            return Err(HtSetDecodeError::invalid(
                "HT cleanup marks a padding sample significant",
            ));
        }
        state.flags[state.grid.index(x, y)] |= SIGNIFICANT;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct QuadPosition {
    quad_x: usize,
    quad_y: usize,
    quad_width: usize,
}

/// Clauses 7.3.7 and 7.3.8: the exponent bound of a quad and its MagSgn
/// values.
fn decode_quad_magsgn(
    state: &mut SampleState<'_>,
    cleanup: &Cleanup<'_>,
    magsgn: &mut MagSgnReader,
    position: QuadPosition,
    code: QuadCode,
    residual: u32,
    magnitude_limit: u64,
) -> Result<(), HtSetDecodeError> {
    if code.rho == 0 {
        return Ok(());
    }
    if code.exponent_reduction & !code.rho != 0 || code.known_one & !code.exponent_reduction != 0 {
        return Err(HtSetDecodeError::invalid(
            "HT CxtVLC codeword has inconsistent EMB patterns",
        ));
    }
    let QuadPosition {
        quad_x,
        quad_y,
        quad_width,
    } = position;
    let predictor = if quad_y == 0 || code.rho.count_ones() < 2 {
        1
    } else {
        let x = 2 * quad_x;
        let y = 2 * quad_y - 1;
        let mut largest = state.exponent(x, y).max(state.exponent(x + 1, y));
        if quad_x > 0 {
            largest = largest.max(state.exponent(x - 1, y));
        }
        if quad_x + 1 < quad_width {
            largest = largest.max(state.exponent(x + 2, y));
        }
        largest.saturating_sub(1).max(1)
    };
    let bound = predictor + residual;
    for j in 0..4 {
        if code.rho & (1 << j) == 0 {
            continue;
        }
        let reduction = u32::from((code.exponent_reduction >> j) & 1);
        let bits = bound - reduction;
        if bits > 32 {
            return Err(HtSetDecodeError::invalid(
                "HT MagSgn value exceeds the code-block's magnitude bit-planes",
            ));
        }
        let (x, y) = quad_sample(quad_x, quad_y, j);
        let index = state.grid.index(x, y);
        if bits == 0 {
            continue;
        }
        let mut value = 0_u64;
        for bit in 0..bits {
            value |= u64::from(magsgn.bit(cleanup)?) << bit;
        }
        value |= u64::from((code.known_one >> j) & 1) << bits;
        let mu = (value >> 1) + 1;
        if mu >= magnitude_limit {
            return Err(HtSetDecodeError::invalid(
                "HT cleanup magnitude exceeds the code-block's skipped bit-planes",
            ));
        }
        state.magnitudes[index] = mu as u32;
        if value & 1 != 0 {
            state.flags[index] |= NEGATIVE;
        }
    }
    Ok(())
}

/// Clause 7.1.5.
struct SigPropReader<'a> {
    bytes: &'a [u8],
    position: usize,
    bits: u32,
    value: u32,
    last: u32,
}

impl SigPropReader<'_> {
    fn bit(&mut self) -> Result<u32, HtSetDecodeError> {
        if self.bits == 0 {
            self.bits = if self.last == 0xff { 7 } else { 8 };
            if let Some(byte) = self.bytes.get(self.position) {
                self.value = u32::from(*byte);
                self.position += 1;
                if self.value & (1 << self.bits) != 0 {
                    return Err(HtSetDecodeError::invalid(
                        "HT SigProp byte-stream has a set stuffing bit",
                    ));
                }
            } else {
                self.value = 0;
            }
            self.last = self.value;
        }
        let bit = self.value & 1;
        self.value >>= 1;
        self.bits -= 1;
        Ok(bit)
    }
}

/// Clause 7.4: the HT SigProp pass, over four-line stripes in column groups
/// of four, a magnitude step then a sign step for each group.
fn decode_sigprop(
    bytes: &[u8],
    vertically_causal: bool,
    state: &mut SampleState<'_>,
) -> Result<(), HtSetDecodeError> {
    let mut reader = SigPropReader {
        bytes,
        position: 0,
        bits: 0,
        value: 0,
        last: 0,
    };
    let Grid { width, height, .. } = state.grid;
    for stripe in (0..height).step_by(4) {
        let stripe_end = (stripe + 4).min(height);
        // Bit 3 of the code-block style keeps propagation within the current
        // and earlier stripes.
        let neighbour_end = if vertically_causal {
            stripe_end
        } else {
            height
        };
        for group in (0..width).step_by(4) {
            let group_end = (group + 4).min(width);
            for x in group..group_end {
                for y in stripe..stripe_end {
                    let index = state.grid.index(x, y);
                    if state.flags[index] & SIGNIFICANT != 0 {
                        continue;
                    }
                    // A neighbour later in the scan has no refinement yet, so
                    // the scan-causal refinement test covers the whole
                    // neighbourhood.
                    let mut active = false;
                    for ny in y.saturating_sub(1)..(y + 2).min(neighbour_end) {
                        for nx in x.saturating_sub(1)..(x + 2).min(width) {
                            if (nx, ny) != (x, y)
                                && state.flags[state.grid.index(nx, ny)]
                                    & (SIGNIFICANT | REFINEMENT_ONE)
                                    != 0
                            {
                                active = true;
                            }
                        }
                    }
                    if active {
                        state.flags[index] |= REFINED;
                        if reader.bit()? == 1 {
                            state.flags[index] |= REFINEMENT_ONE;
                        }
                    }
                }
            }
            for x in group..group_end {
                for y in stripe..stripe_end {
                    let index = state.grid.index(x, y);
                    if state.flags[index] & SIGNIFICANT == 0
                        && state.flags[index] & REFINEMENT_ONE != 0
                        && reader.bit()? == 1
                    {
                        state.flags[index] |= NEGATIVE;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Clauses 7.1.6 and 7.5: the HT MagRef pass, reading the refinement
/// segment backwards, over the same stripe scan.
fn decode_magref(bytes: &[u8], state: &mut SampleState<'_>) {
    let mut next = bytes.len();
    let mut bits = 0_u32;
    let mut value = 0_u32;
    let mut last = 0xff_u32;
    let Grid { width, height, .. } = state.grid;
    for stripe in (0..height).step_by(4) {
        let stripe_end = (stripe + 4).min(height);
        for x in 0..width {
            for y in stripe..stripe_end {
                let index = state.grid.index(x, y);
                if state.flags[index] & SIGNIFICANT == 0 {
                    continue;
                }
                if bits == 0 {
                    value = if next > 0 {
                        next -= 1;
                        u32::from(bytes[next])
                    } else {
                        0
                    };
                    bits = if last > 0x8f && value & 0x7f == 0x7f {
                        7
                    } else {
                        8
                    };
                    last = value;
                }
                let bit = value & 1;
                value >>= 1;
                bits -= 1;
                state.flags[index] |= REFINED;
                if bit == 1 {
                    state.flags[index] |= REFINEMENT_ONE;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_ht_cleanup_block;
    use alloc::vec;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    /// Signed sub-band values with magnitudes below `2^planes`, about
    /// `density` in 256 of them non-zero, some at the full width.
    fn coefficients(rng: &mut Rng, count: usize, planes: u8, density: u64) -> Vec<i64> {
        (0..count)
            .map(|_| {
                if rng.below(256) >= density {
                    return 0;
                }
                let width = 1 + rng.below(u64::from(planes)) as u32;
                let width = if rng.below(4) == 0 {
                    u32::from(planes)
                } else {
                    width
                };
                let magnitude = (rng.next() & ((1 << width) - 1)) | (1 << (width - 1));
                let magnitude = magnitude as i64;
                if rng.below(2) == 0 {
                    magnitude
                } else {
                    -magnitude
                }
            })
            .collect()
    }

    /// The doubled half-step value of `value` when its bits down to `plane`
    /// are known.
    fn doubled(value: i64, plane: u32) -> i32 {
        let known = (value.unsigned_abs() >> plane) << plane;
        if known == 0 {
            return 0;
        }
        let doubled = i32::try_from(2 * known + (1 << plane)).unwrap();
        if value < 0 { -doubled } else { doubled }
    }

    /// Pack bits forwards, least significant first, with seven-bit bytes
    /// after `0xFF` (clause 7.1.5).
    fn pack_forward(bits: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let (mut value, mut count, mut capacity) = (0_u32, 0, 8);
        for bit in bits {
            value |= bit << count;
            count += 1;
            if count == capacity {
                bytes.push(value as u8);
                capacity = if value == 0xff { 7 } else { 8 };
                (value, count) = (0, 0);
            }
        }
        if count > 0 {
            bytes.push(value as u8);
        }
        bytes
    }

    /// Pack bits for a backward reader, least significant first, with
    /// seven-bit bytes where clause 7.1.6 skips a stuffing bit. Returns the
    /// bytes in stream order.
    fn pack_backward(bits: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let (mut value, mut count, mut last) = (0_u32, 0, 0xff_u32);
        for bit in bits {
            value |= bit << count;
            count += 1;
            if (count == 7 && last > 0x8f && value == 0x7f) || count == 8 {
                bytes.push(value as u8);
                last = value;
                (value, count) = (0, 0);
            }
        }
        if count > 0 {
            bytes.push(value as u8);
        }
        bytes.reverse();
        bytes
    }

    /// Encode the refinement segment for plane `plane` of `values` after a
    /// cleanup pass that made `significant` samples significant, following
    /// the clause 7.4 and 7.5 scans; returns the segment and which samples it
    /// refines.
    fn refinement(
        values: &[i64],
        significant: &[bool],
        width: usize,
        height: usize,
        plane: u32,
        magref: bool,
        causal: bool,
    ) -> (Vec<u8>, Vec<bool>) {
        let bit = |index: usize| ((values[index].unsigned_abs() >> plane) & 1) as u32;
        let mut refined = vec![false; values.len()];
        let mut one = vec![false; values.len()];
        let mut sigprop = Vec::new();
        for stripe in (0..height).step_by(4) {
            let stripe_end = (stripe + 4).min(height);
            let neighbour_end = if causal { stripe_end } else { height };
            for group in (0..width).step_by(4) {
                let group_end = (group + 4).min(width);
                for x in group..group_end {
                    for y in stripe..stripe_end {
                        let index = y * width + x;
                        if significant[index] {
                            continue;
                        }
                        let mut active = false;
                        for ny in y.saturating_sub(1)..(y + 2).min(neighbour_end) {
                            for nx in x.saturating_sub(1)..(x + 2).min(width) {
                                let neighbour = ny * width + nx;
                                active |= (nx, ny) != (x, y)
                                    && (significant[neighbour] || one[neighbour]);
                            }
                        }
                        if active {
                            refined[index] = true;
                            one[index] = bit(index) == 1;
                            sigprop.push(bit(index));
                        }
                    }
                }
                for x in group..group_end {
                    for y in stripe..stripe_end {
                        let index = y * width + x;
                        if !significant[index] && one[index] {
                            sigprop.push(u32::from(values[index] < 0));
                        }
                    }
                }
            }
        }
        let mut magref_bits = Vec::new();
        if magref {
            for stripe in (0..height).step_by(4) {
                for x in 0..width {
                    for y in stripe..(stripe + 4).min(height) {
                        let index = y * width + x;
                        if significant[index] {
                            refined[index] = true;
                            magref_bits.push(bit(index));
                        }
                    }
                }
            }
        }
        let mut bytes = pack_forward(&sigprop);
        bytes.extend(pack_backward(&magref_bits));
        (bytes, refined)
    }

    struct Case {
        width: u16,
        height: u16,
        planes: u8,
        skipped: u8,
        density: u64,
        passes: u16,
        causal: bool,
    }

    fn run_case(rng: &mut Rng, case: &Case) {
        let (width, height) = (usize::from(case.width), usize::from(case.height));
        let values = coefficients(rng, width * height, case.planes, case.density);
        // The cleanup pass carries the bits at and above `cleanup_plane`.
        let cleanup_plane = u32::from(case.planes - 1 - case.skipped);
        let mu: Vec<i32> = values
            .iter()
            .map(|value| {
                let mu = (value.unsigned_abs() >> cleanup_plane) as i32;
                if *value < 0 { -mu } else { mu }
            })
            .collect();
        let significant: Vec<bool> = mu.iter().map(|mu| *mu != 0).collect();
        // The cleanup bytes code mu alone; the crate encoder's depth sets
        // only the zero bit-plane count it reports, and starts at 2.
        let depth = (case.skipped + 1).max(2);
        let Some(encoded) =
            encode_ht_cleanup_block(&mu, case.width, case.height, width, depth).unwrap()
        else {
            return;
        };
        assert_eq!(encoded.missing_most_significant_bitplanes, depth - 1);
        let (segment, refined) = if case.passes > 1 {
            refinement(
                &values,
                &significant,
                width,
                height,
                cleanup_plane - 1,
                case.passes == 3,
                case.causal,
            )
        } else {
            (Vec::new(), vec![false; values.len()])
        };
        let request = HtSetDecodeRequest {
            width: case.width,
            height: case.height,
            cleanup: &encoded.segment,
            refinement: &segment,
            coding_passes: case.passes,
            skipped_bitplanes: case.skipped,
            magnitude_bitplanes: case.planes,
            vertically_causal: case.causal,
        };
        let mut output = vec![0x5a5a_5a5a; width * height];
        decode_ht_set(&request, &mut output, &mut HtSetScratch::new()).unwrap();
        let refinement_applied = !segment.is_empty();
        for (index, value) in values.iter().enumerate() {
            let plane = if refinement_applied && refined[index] {
                cleanup_plane - 1
            } else {
                cleanup_plane
            };
            assert_eq!(
                output[index],
                doubled(*value, plane),
                "sample {index} of a {}x{} block, planes {}, skipped {}, passes {}",
                case.width,
                case.height,
                case.planes,
                case.skipped,
                case.passes
            );
        }
    }

    #[test]
    fn cleanup_pass_round_trips_the_crate_encoder() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let shapes = [
            (1, 1),
            (2, 2),
            (3, 5),
            (7, 1),
            (1, 9),
            (16, 16),
            (33, 17),
            (64, 64),
            (1024, 4),
            (4, 1024),
        ];
        for (width, height) in shapes {
            for planes in [2_u8, 5, 9, 16, 19, 24, 27, 30] {
                for density in [8, 96, 256] {
                    let skipped = (rng.below(u64::from(planes)) as u8).min(planes - 1);
                    run_case(
                        &mut rng,
                        &Case {
                            width,
                            height,
                            planes,
                            skipped,
                            density,
                            passes: 1,
                            causal: false,
                        },
                    );
                    run_case(
                        &mut rng,
                        &Case {
                            width,
                            height,
                            planes,
                            skipped: planes - 1,
                            density,
                            passes: 1,
                            causal: false,
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn refinement_passes_add_one_bit_plane() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let shapes = [
            (1, 1),
            (4, 4),
            (5, 9),
            (13, 6),
            (32, 32),
            (64, 64),
            (128, 32),
        ];
        for (width, height) in shapes {
            for planes in [3_u8, 8, 17, 23, 30] {
                for density in [16, 128, 256] {
                    for passes in [2, 3] {
                        for causal in [false, true] {
                            let skipped = rng.below(u64::from(planes - 1)) as u8;
                            run_case(
                                &mut rng,
                                &Case {
                                    width,
                                    height,
                                    planes,
                                    skipped,
                                    density,
                                    passes,
                                    causal,
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn causal_mode_stops_propagation_at_the_stripe_boundary() {
        // One significant sample on the first line of the second stripe:
        // the line above it is propagated to only without bit 3.
        let (width, height) = (4_usize, 8_usize);
        let mut mu = vec![0_i32; width * height];
        mu[4 * width + 1] = 1;
        let encoded = encode_ht_cleanup_block(&mu, 4, 8, width, 2)
            .unwrap()
            .unwrap();
        // Ones for every SigProp magnitude bit, then signs.
        let refinement = [0xff_u8, 0x7f, 0x00];
        let decode = |causal| {
            let request = HtSetDecodeRequest {
                width: 4,
                height: 8,
                cleanup: &encoded.segment,
                refinement: &refinement,
                coding_passes: 2,
                skipped_bitplanes: 0,
                magnitude_bitplanes: 2,
                vertically_causal: causal,
            };
            let mut output = vec![0; width * height];
            decode_ht_set(&request, &mut output, &mut HtSetScratch::new()).unwrap();
            output
        };
        assert_ne!(decode(false)[3 * width + 1], 0);
        assert_eq!(decode(true)[3 * width + 1], 0);
        assert_ne!(decode(true)[5 * width + 1], 0);
    }

    fn request<'a>(cleanup: &'a [u8], refinement: &'a [u8]) -> HtSetDecodeRequest<'a> {
        HtSetDecodeRequest {
            width: 4,
            height: 4,
            cleanup,
            refinement,
            coding_passes: if refinement.is_empty() { 1 } else { 2 },
            skipped_bitplanes: 3,
            magnitude_bitplanes: 8,
            vertically_causal: false,
        }
    }

    fn refusal(request: &HtSetDecodeRequest<'_>) -> HtSetDecodeError {
        let mut output = vec![0; 16];
        decode_ht_set(request, &mut output, &mut HtSetScratch::new()).unwrap_err()
    }

    #[test]
    fn refinement_segments_meet_the_byte_constraints() {
        for valid in [&[][..], &[0x12, 0x34], &[0xff, 0x8f, 0x00], &[0; 2046]] {
            validate_ht_refinement_segment(valid).unwrap();
        }
        for (damaged, message) in [
            (&[0x12, 0xff][..], "HT refinement segment ends in 0xFF"),
            (
                &[0xff, 0x90, 0x00],
                "HT refinement segment has a byte pair above 0xFF8F",
            ),
            (
                &[0; 2047],
                "HT refinement segment length exceeds 2046 bytes",
            ),
        ] {
            let error = validate_ht_refinement_segment(damaged).unwrap_err();
            assert_eq!(error.kind, HtSetDecodeErrorKind::Invalid);
            assert_eq!(error.message, message);
        }
    }

    #[test]
    fn empty_sets_decode_to_zero_and_damage_fails_closed() {
        let mut output = vec![7; 16];
        decode_ht_set(&request(&[], &[]), &mut output, &mut HtSetScratch::new()).unwrap();
        assert_eq!(output, vec![0; 16]);

        let mu = [3_i32, -9, 0, 1, 0, 0, 12, 0, 0, 5, 0, 0, 0, 0, 0, 15];
        let encoded = encode_ht_cleanup_block(&mu, 4, 4, 4, 4).unwrap().unwrap();
        let cleanup = encoded.segment.as_slice();
        assert_eq!(
            refusal(&request(&[], &[1])).kind,
            HtSetDecodeErrorKind::Invalid
        );
        assert_eq!(
            refusal(&request(&[0x10], &[])).kind,
            HtSetDecodeErrorKind::Invalid
        );
        let mut bad_suffix = cleanup.to_vec();
        let last = bad_suffix.len() - 1;
        bad_suffix[last] = 0xff;
        assert_eq!(
            refusal(&request(&bad_suffix, &[])).kind,
            HtSetDecodeErrorKind::Invalid
        );
        // Clause 7.1.1: the byte before the MEL/VLC suffix is never 0xFF.
        let len = cleanup.len();
        let prefix_len =
            len - (16 * usize::from(cleanup[len - 1]) + usize::from(cleanup[len - 2] & 0x0f));
        assert!(prefix_len > 0 && cleanup[prefix_len - 1] != 0xff);
        let mut stuffed_prefix = cleanup.to_vec();
        stuffed_prefix[prefix_len - 1] = 0xff;
        let stuffed = refusal(&request(&stuffed_prefix, &[]));
        assert_eq!(stuffed.kind, HtSetDecodeErrorKind::Invalid);
        assert_eq!(stuffed.message, "HT cleanup MagSgn prefix ends in 0xFF");
        let truncated = &cleanup[cleanup.len() - 2..];
        assert_eq!(
            refusal(&request(truncated, &[])).kind,
            HtSetDecodeErrorKind::Invalid
        );

        let mut shallow = request(cleanup, &[]);
        shallow.magnitude_bitplanes = 3;
        assert_eq!(refusal(&shallow).kind, HtSetDecodeErrorKind::Invalid);
        let mut no_refinement_plane = request(cleanup, &[0]);
        no_refinement_plane.magnitude_bitplanes = 4;
        assert_eq!(
            refusal(&no_refinement_plane).kind,
            HtSetDecodeErrorKind::Invalid
        );
        let mut wide = request(cleanup, &[]);
        wide.magnitude_bitplanes = 31;
        assert_eq!(refusal(&wide).kind, HtSetDecodeErrorKind::Unsupported);
        // Fewer skipped bit-planes than the magnitudes need.
        let mut overfull = request(cleanup, &[]);
        overfull.skipped_bitplanes = 2;
        assert_eq!(refusal(&overfull).kind, HtSetDecodeErrorKind::Invalid);
        let mut one_pass = request(cleanup, &[0]);
        one_pass.coding_passes = 1;
        assert_eq!(refusal(&one_pass).kind, HtSetDecodeErrorKind::Invalid);
        assert_eq!(
            refusal(&request(cleanup, &[0; 2047])).kind,
            HtSetDecodeErrorKind::Invalid
        );
    }
}
