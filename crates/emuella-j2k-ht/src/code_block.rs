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
//!
//! With `std`, the cleanup pass of a set is first tried through the crate's
//! native cleanup kernel (`openjph_fast_cleanup.rs` and the `emuella-j2k-accel`
//! backends that R7, R8 and R14 use), under the checks that the `native`
//! module describes. Where that kernel's result is not certainly this
//! decoder's, the project-authored cleanup pass below decodes the set
//! instead, so every output and refusal is this decoder's. The SigProp and
//! MagRef passes are always the project-authored ones.

use alloc::vec::Vec;
use core::fmt;

use crate::{
    HtVlcContext, HtVlcLookupTable, ht_vlc_initial_lookup_table, ht_vlc_noninitial_lookup_table,
};

#[cfg(feature = "std")]
mod direct;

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

/// A refusal from [`decode_ht_set`]. Check [`Self::is_allocation_failure`]
/// before interpreting the kind as a property of the block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtSetDecodeError {
    pub kind: HtSetDecodeErrorKind,
    pub message: &'static str,
}

impl HtSetDecodeError {
    // Keep the exhaustive kind and the public fields. All unsupported
    // blocks have a reason, so an empty reason is reserved for storage.
    const fn allocation_failed() -> Self {
        Self::unsupported("")
    }

    /// Whether the system refused storage for an HT code-block.
    #[must_use]
    pub const fn is_allocation_failure(&self) -> bool {
        matches!(self.kind, HtSetDecodeErrorKind::Unsupported) && self.message.is_empty()
    }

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
        if self.is_allocation_failure() {
            return f.write_str("could not allocate storage for an HT code-block");
        }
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
    #[cfg(feature = "std")]
    native: native::NativeCleanupScratch,
}

impl HtSetScratch {
    pub fn new() -> Self {
        Self::default()
    }

    fn reserve_samples(&mut self, samples: usize) -> Result<(), HtSetDecodeError> {
        self.magnitudes.clear();
        self.flags.clear();
        self.magnitudes
            .try_reserve(samples)
            .map_err(|_| HtSetDecodeError::allocation_failed())?;
        self.flags
            .try_reserve(samples)
            .map_err(|_| HtSetDecodeError::allocation_failed())
    }

    /// Capacity-based heap bytes this scratch keeps between sets: the
    /// project-authored pass's magnitudes and flags, and with `std` the
    /// native kernel's copy of the MagSgn prefix. Storage the native kernel
    /// prepares for one set is released after that set, so it is not kept.
    pub fn retained_heap_bytes(&self) -> u64 {
        let bytes = self
            .magnitudes
            .capacity()
            .saturating_mul(core::mem::size_of::<u32>())
            .saturating_add(self.flags.capacity());
        #[cfg(feature = "std")]
        let bytes = bytes.saturating_add(self.native.retained_heap_bytes());
        u64::try_from(bytes).unwrap_or(u64::MAX)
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
    decode_ht_set_as(request, output, scratch, HtSetForm::default()).map(|_| ())
}

/// How [`decode_ht_set_as`] gives a set's samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HtSetForm {
    /// Halve each sample toward zero, as a reversible path takes the
    /// doubled half-step form to coefficients.
    pub halved: bool,
    /// Return the largest magnitude among the samples written.
    pub peak: bool,
}

/// Decode one HT set into `output` as [`decode_ht_set`] does, in `form`.
/// With [`HtSetForm::peak`], return the largest magnitude among the
/// `width * height` samples written.
pub fn decode_ht_set_as(
    request: &HtSetDecodeRequest<'_>,
    output: &mut [i32],
    scratch: &mut HtSetScratch,
    form: HtSetForm,
) -> Result<Option<u32>, HtSetDecodeError> {
    let decoder = CleanupDecoder::for_build();
    #[cfg(feature = "test-support")]
    let decoded = if audit::active() {
        audit::decode(request, output, scratch, decoder, form)
    } else {
        decode_ht_set_with(request, output, scratch, decoder, form).map(|(_, peak)| peak)
    };
    #[cfg(not(feature = "test-support"))]
    let decoded = decode_ht_set_with(request, output, scratch, decoder, form).map(|(_, peak)| peak);
    decoded.map(|peak| form.peak.then_some(peak))
}

/// Which decoder [`decode_ht_set_with`] tries first for a cleanup pass.
#[derive(Debug, Clone, Copy)]
enum CleanupDecoder {
    /// The project-authored cleanup pass of this module alone.
    ProjectAuthored,
    /// The native cleanup kernel, with this prepared MagSgn backend or, for
    /// `None`, the kernel's own reader, and the project-authored pass where
    /// the kernel's result is not accepted.
    #[cfg(feature = "std")]
    Native(Option<emuella_j2k_accel::HtCleanupDispatch>),
}

impl CleanupDecoder {
    /// The native kernel under `std` with the process's HT cleanup backend,
    /// which R8 also uses, and otherwise the project-authored pass. An
    /// `EMUELLA_J2K_HT_BACKEND` value that does not resolve leaves the
    /// project-authored pass.
    fn for_build() -> Self {
        #[cfg(feature = "std")]
        if let Ok(dispatch) = crate::fast_cleanup::prepared_acceleration_dispatch() {
            return Self::Native(dispatch);
        }
        Self::ProjectAuthored
    }
}

/// The decoder that produced a set's cleanup pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CleanupRoute {
    /// The set has no cleanup pass to decode.
    Empty,
    /// The native cleanup kernel.
    #[cfg(feature = "std")]
    Native,
    /// The project-authored cleanup pass.
    ProjectAuthored,
}

fn decode_ht_set_with(
    request: &HtSetDecodeRequest<'_>,
    output: &mut [i32],
    scratch: &mut HtSetScratch,
    decoder: CleanupDecoder,
    form: HtSetForm,
) -> Result<(CleanupRoute, u32), HtSetDecodeError> {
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
    // Every sample that a decode does not write is zero. The native kernel,
    // where its result is accepted, writes every sample, so the output is
    // cleared on every other path.
    let refuse = |output: &mut [i32], message| {
        output.fill(0);
        Err(HtSetDecodeError::invalid(message))
    };

    // Annex B.3: the number of coding passes the decoder processes.
    let passes = match (request.cleanup.len(), request.refinement.len()) {
        (0, 0) => {
            output.fill(0);
            return Ok((CleanupRoute::Empty, 0));
        }
        (0, _) => {
            return refuse(
                output,
                "an HT refinement segment follows an empty HT cleanup segment",
            );
        }
        (_, 0) if (1..=3).contains(&request.coding_passes) => 1,
        (_, _) if (2..=3).contains(&request.coding_passes) => request.coding_passes,
        _ => {
            return refuse(
                output,
                "the HT set's coding passes do not match its segments",
            );
        }
    };
    if u16::from(request.skipped_bitplanes) + 1 > u16::from(request.magnitude_bitplanes) {
        return refuse(
            output,
            "HT cleanup pass lies below the sub-band's least significant bit-plane",
        );
    }
    if passes > 1
        && u16::from(request.skipped_bitplanes) + 2 > u16::from(request.magnitude_bitplanes)
    {
        return refuse(
            output,
            "HT refinement passes lie below the sub-band's least significant bit-plane",
        );
    }

    let quad_width = width.div_ceil(2);
    let quad_height = height.div_ceil(2);
    let grid = Grid {
        width,
        height,
        stride: quad_width * 2,
    };
    // The sample state's storage is reserved first, as resizing it would
    // reserve it, so the scratch retains the same bytes on every path.
    let samples = grid.stride * quad_height * 2;
    scratch.reserve_samples(samples)?;
    let prefix_len = cleanup_prefix_len(request.cleanup).inspect_err(|_| output.fill(0))?;
    #[cfg(feature = "std")]
    if matches!(decoder, CleanupDecoder::Native(_)) {
        scratch.native.reserve_prefix(prefix_len)?;
    }
    // A cleanup pass alone that the native kernel decodes needs no sample
    // state. It can write the final coefficients directly or convert the
    // native coefficients in place. On any decline, decode again with
    // the project-authored pass so it determines the output and refusal.
    #[cfg(feature = "std")]
    let decoder = match decoder {
        CleanupDecoder::Native(dispatch) if passes == 1 => {
            if let Some(peak) = native::try_decode_cleanup_only(
                request,
                prefix_len,
                dispatch,
                output,
                &mut scratch.native,
                form,
            )? {
                return Ok((CleanupRoute::Native, peak));
            }
            CleanupDecoder::ProjectAuthored
        }
        decoder => decoder,
    };
    scratch.magnitudes.resize(samples, 0);
    scratch.flags.resize(samples, 0);
    let state = &mut SampleState {
        grid,
        magnitudes: &mut scratch.magnitudes,
        flags: &mut scratch.flags,
    };

    let route = match decoder {
        #[cfg(feature = "std")]
        CleanupDecoder::Native(dispatch)
            if native::try_decode_cleanup(
                request,
                prefix_len,
                dispatch,
                output,
                &mut scratch.native,
                state,
            )? =>
        {
            CleanupRoute::Native
        }
        _ => {
            output.fill(0);
            decode_cleanup(
                request.cleanup,
                prefix_len,
                Some(request.skipped_bitplanes),
                quad_width,
                quad_height,
                state,
                &mut Untraced,
            )?;
            CleanupRoute::ProjectAuthored
        }
    };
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
    let mut peak = 0_u32;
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
            let sample = if form.halved { doubled / 2 } else { doubled };
            peak = peak.max(sample.unsigned_abs());
            output[y * width + x] = if flags & NEGATIVE != 0 {
                -sample
            } else {
                sample
            };
        }
    }
    Ok((route, peak))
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
    /// Read as a workload trace does (see [`trace_ht_cleanup`]): a set
    /// stuffing bit is skipped, and the byte-stream continues past its end
    /// as `0xFF` bytes.
    tolerant: bool,
}

impl MagSgnReader {
    fn bit(&mut self, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        if self.bits == 0 {
            self.bits = if self.last == 0xff { 7 } else { 8 };
            if self.position < cleanup.prefix_len {
                self.value = cleanup.byte(self.position);
                if self.value & (1 << self.bits) != 0 && !self.tolerant {
                    return Err(HtSetDecodeError::invalid(
                        "HT MagSgn byte-stream has a set stuffing bit",
                    ));
                }
            } else if self.position == cleanup.prefix_len || self.tolerant {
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
    /// Read as a workload trace does (see [`trace_ht_cleanup`]): the
    /// byte-stream ends before the segment's last byte and reads the one
    /// before it with its `Scup` nibble set, and a byte above `0x8F` after
    /// `0xFF` is refused.
    tolerant: bool,
}

impl MelDecoder {
    fn bit(&mut self, cleanup: &Cleanup<'_>) -> Result<u32, HtSetDecodeError> {
        if self.bits == 0 {
            let stuffed = self.value == 0xff;
            self.bits = if stuffed { 7 } else { 8 };
            let len = cleanup.bytes.len() - usize::from(self.tolerant);
            if self.position < len {
                self.value = cleanup.byte(self.position);
                if self.tolerant {
                    if self.position + 1 == len {
                        self.value |= 0x0f;
                    }
                    if stuffed && self.value > 0x8f {
                        return Err(HtSetDecodeError::invalid(
                            "HT MEL byte-stream has a byte above 0x8F after 0xFF",
                        ));
                    }
                }
                self.position += 1;
            } else {
                self.value = 0xff;
            }
        }
        self.bits -= 1;
        Ok((self.value >> self.bits) & 1)
    }

    fn symbol(&mut self, cleanup: &Cleanup<'_>) -> Result<bool, HtSetDecodeError> {
        if self.run == 0 && !self.one {
            let exponent = MEL_EXPONENTS[self.k];
            if self.bit(cleanup)? == 1 {
                self.run = 1 << exponent;
                self.k = (self.k + 1).min(12);
            } else {
                self.run = 0;
                for _ in 0..exponent {
                    self.run = 2 * self.run + self.bit(cleanup)?;
                }
                self.k = self.k.saturating_sub(1);
                self.one = true;
            }
        }
        if self.run > 0 {
            self.run -= 1;
            Ok(false)
        } else {
            self.one = false;
            Ok(true)
        }
    }
}

/// Clause 7.1.4: the VLC byte-stream, read backwards from the end of the
/// cleanup segment.
#[derive(Clone, Copy)]
struct VlcReader {
    /// The next byte to read, plus one; zero once the stream start is passed.
    next: usize,
    bits: u32,
    value: u32,
    last: u32,
    /// Read as a workload trace does (see [`trace_ht_cleanup`]): `0xFF`
    /// after a byte above `0x8F` is refused.
    tolerant: bool,
}

impl VlcReader {
    fn new(cleanup: &Cleanup<'_>, tolerant: bool) -> Self {
        let len = cleanup.bytes.len();
        let last = cleanup.byte(len - 2);
        let value = last >> 4;
        Self {
            next: len - 2,
            bits: if value & 7 < 7 { 4 } else { 3 },
            value,
            last,
            tolerant,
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
            if self.tolerant && self.last > 0x8f && self.value == 0xff {
                return Err(HtSetDecodeError::invalid(
                    "HT VLC byte-stream has 0xFF after a byte above 0x8F",
                ));
            }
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
        if self.tolerant {
            self.check_lookahead(cleanup)?;
        }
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

    /// Refuse `0xFF` after a byte above `0x8F` among the next seven bits,
    /// those a workload trace looks a codeword up with, as far as the
    /// byte-stream goes.
    fn check_lookahead(&self, cleanup: &Cleanup<'_>) -> Result<(), HtSetDecodeError> {
        let mut lookahead = *self;
        for _ in 0..7 {
            if lookahead.bits == 0
                && (lookahead.next == 0 || lookahead.next - 1 < cleanup.prefix_len)
            {
                break;
            }
            lookahead.bit(cleanup)?;
        }
        Ok(())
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

/// Clause 7.1.1: check the cleanup segment's length, its `Scup` locator and
/// the end of its MagSgn prefix, and return `Pcup`, the prefix length.
fn cleanup_prefix_len(bytes: &[u8]) -> Result<usize, HtSetDecodeError> {
    let prefix_len = cleanup_prefix_len_unchecked(bytes)?;
    // Clause 7.1.1 (PDF page 12): a non-empty MagSgn prefix does not end in
    // 0xFF, since its byte stream would otherwise continue into the suffix.
    if prefix_len > 0 && bytes[prefix_len - 1] == 0xff {
        return Err(HtSetDecodeError::invalid(
            "HT cleanup MagSgn prefix ends in 0xFF",
        ));
    }
    Ok(prefix_len)
}

/// [`cleanup_prefix_len`] without the check of the prefix's last byte.
fn cleanup_prefix_len_unchecked(bytes: &[u8]) -> Result<usize, HtSetDecodeError> {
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
    Ok(len - suffix_len)
}

/// Clause 7.3: the HT cleanup pass, producing `mu`, sign and significance,
/// from a segment that [`cleanup_prefix_len`] has checked.
/// Magnitudes are bounded by `skipped_bitplanes`, `S_blk`, where it is
/// given; `trace` sees every sample until it stops.
fn decode_cleanup<T: CleanupTrace>(
    bytes: &[u8],
    prefix_len: usize,
    skipped_bitplanes: Option<u8>,
    quad_width: usize,
    quad_height: usize,
    state: &mut SampleState<'_>,
    trace: &mut T,
) -> Result<(), HtSetDecodeError> {
    let cleanup = Cleanup { bytes, prefix_len };
    let mut magsgn = MagSgnReader {
        position: 0,
        bits: 0,
        value: 0,
        last: 0,
        tolerant: T::ACTIVE,
    };
    let mut mel = MelDecoder {
        position: cleanup.prefix_len,
        bits: 0,
        value: 0,
        k: 0,
        run: 0,
        one: false,
        tolerant: T::ACTIVE,
    };
    let mut vlc = VlcReader::new(&cleanup, T::ACTIVE);
    let magnitude_limit =
        skipped_bitplanes.map_or(u64::MAX, |skipped| 1_u64 << (u32::from(skipped) + 1));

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
            let mut padding = [false; 2];
            for (offset, code) in codes.iter_mut().enumerate().take(pair_len) {
                let quad_x = pair_x + offset;
                let context = quad_context(state, quad_x, quad_y, quad_width);
                // Clause 7.3.5 `decodeSigEMB`: an all-zero context first asks
                // the MEL whether the quad has any significant sample.
                if context != 0 || mel.symbol(&cleanup)? {
                    let context = HtVlcContext::new(context)
                        .ok_or(HtSetDecodeError::invalid("HT quad context is out of range"))?;
                    *code = vlc.codeword(table, context, &cleanup)?;
                }
                padding[offset] = mark_significance(state, quad_x, quad_y, *code, T::ACTIVE)?;
            }

            // Clause 7.3.6: unsigned residuals, prefixes then suffixes then
            // extensions for the pair.
            let mut prefixes = [0_u32; 2];
            let mut both_offsets_bonus = 0;
            if initial && pair_len == 2 && codes[0].u_offset && codes[1].u_offset {
                if mel.symbol(&cleanup)? {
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
                if padding[offset] {
                    trace.stop(HtCleanupTraceEnd::PaddingSignificant);
                }
                if trace.stopped() {
                    return Ok(());
                }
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
                    trace,
                )?;
                if trace.stopped() {
                    return Ok(());
                }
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
/// padding that completes edge quads (clause 7.2), or, for a `tolerant`
/// trace, recording it too and returning whether there was any.
fn mark_significance(
    state: &mut SampleState<'_>,
    quad_x: usize,
    quad_y: usize,
    code: QuadCode,
    tolerant: bool,
) -> Result<bool, HtSetDecodeError> {
    let mut padding = false;
    for j in 0..4 {
        if code.rho & (1 << j) == 0 {
            continue;
        }
        let (x, y) = quad_sample(quad_x, quad_y, j);
        if x >= state.grid.width || y >= state.grid.height {
            if !tolerant {
                return Err(HtSetDecodeError::invalid(
                    "HT cleanup marks a padding sample significant",
                ));
            }
            padding = true;
        }
        state.flags[state.grid.index(x, y)] |= SIGNIFICANT;
    }
    Ok(padding)
}

#[derive(Clone, Copy)]
struct QuadPosition {
    quad_x: usize,
    quad_y: usize,
    quad_width: usize,
}

/// Clauses 7.3.7 and 7.3.8: the exponent bound of a quad and its MagSgn
/// values.
#[allow(clippy::too_many_arguments)]
fn decode_quad_magsgn<T: CleanupTrace>(
    state: &mut SampleState<'_>,
    cleanup: &Cleanup<'_>,
    magsgn: &mut MagSgnReader,
    position: QuadPosition,
    code: QuadCode,
    residual: u32,
    magnitude_limit: u64,
    trace: &mut T,
) -> Result<(), HtSetDecodeError> {
    if code.rho == 0 {
        if T::ACTIVE {
            for j in 0..4 {
                trace_sample(trace, state, position, code, j, 0, 0);
            }
        }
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
            if T::ACTIVE {
                trace_sample(trace, state, position, code, j, 0, 0);
            }
            continue;
        }
        let reduction = u32::from((code.exponent_reduction >> j) & 1);
        let bits = bound - reduction;
        if T::ACTIVE && bits > u32::from(HT_CLEANUP_TRACE_MAX_MAGNITUDE_SIGN_BITS) {
            trace.stop(HtCleanupTraceEnd::WideMagnitudeSign);
            return Ok(());
        }
        if bits > 32 {
            return Err(HtSetDecodeError::invalid(
                "HT MagSgn value exceeds the code-block's magnitude bit-planes",
            ));
        }
        let (x, y) = quad_sample(quad_x, quad_y, j);
        let index = state.grid.index(x, y);
        if bits == 0 {
            if T::ACTIVE {
                trace_sample(trace, state, position, code, j, 0, 0);
            }
            continue;
        }
        let mut value = 0_u64;
        for bit in 0..bits {
            value |= u64::from(magsgn.bit(cleanup)?) << bit;
        }
        if T::ACTIVE {
            trace_sample(trace, state, position, code, j, bits, value);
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

/// What [`decode_cleanup`] reports of each sample of a cleanup pass.
trait CleanupTrace {
    /// Whether the trace observes samples at all; a decode's does not.
    const ACTIVE: bool;
    fn sample(&mut self, sample: HtCleanupSample);
    /// The trace reaches a sample that it cannot report, and reports no
    /// further samples; the first such `end` is kept.
    fn stop(&mut self, end: HtCleanupTraceEnd);
    /// Whether the trace has stopped.
    fn stopped(&self) -> bool;
}

/// The trace of a decode, which observes nothing.
struct Untraced;

impl CleanupTrace for Untraced {
    const ACTIVE: bool = false;
    fn sample(&mut self, _: HtCleanupSample) {}
    fn stop(&mut self, _: HtCleanupTraceEnd) {}
    fn stopped(&self) -> bool {
        false
    }
}

/// The trace of [`trace_ht_cleanup`]: its caller's sample sink, and how the
/// trace ends.
#[cfg(feature = "std")]
struct Tracer<F> {
    sink: F,
    end: HtCleanupTraceEnd,
}

#[cfg(feature = "std")]
impl<F: FnMut(HtCleanupSample)> CleanupTrace for Tracer<F> {
    const ACTIVE: bool = true;
    fn sample(&mut self, sample: HtCleanupSample) {
        (self.sink)(sample);
    }
    fn stop(&mut self, end: HtCleanupTraceEnd) {
        if self.end == HtCleanupTraceEnd::Complete {
            self.end = end;
        }
    }
    fn stopped(&self) -> bool {
        self.end != HtCleanupTraceEnd::Complete
    }
}

/// Report sample `j` of a quad to `trace`, unless it is padding: `bits`
/// MagSgn bits holding `value`.
fn trace_sample<T: CleanupTrace>(
    trace: &mut T,
    state: &SampleState<'_>,
    position: QuadPosition,
    code: QuadCode,
    j: usize,
    bits: u32,
    value: u64,
) {
    let (x, y) = quad_sample(position.quad_x, position.quad_y, j);
    if x >= state.grid.width || y >= state.grid.height {
        return;
    }
    // Every sample of a code-block lies within 1024 samples, and a traced
    // sample reads at most 16 MagSgn bits.
    trace.sample(HtCleanupSample {
        x: x as u16,
        y: y as u16,
        significant: code.rho & (1 << j) != 0,
        magnitude_sign_bits: bits as u8,
        magnitude_sign: value as u16,
        known_one: (code.known_one >> j) & 1 != 0,
        exponent_reduction: (code.exponent_reduction >> j) & 1 != 0,
    });
}

/// The most MagSgn bits that a sample which [`trace_ht_cleanup`] reports
/// reads.
pub const HT_CLEANUP_TRACE_MAX_MAGNITUDE_SIGN_BITS: u8 = 16;

/// How a [`trace_ht_cleanup`] trace ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtCleanupTraceEnd {
    /// The trace reported every sample of the pass.
    Complete,
    /// The pass marks a padding sample significant; the trace reported the
    /// samples of the quads before its quad.
    PaddingSignificant,
    /// A sample reads more than [`HT_CLEANUP_TRACE_MAX_MAGNITUDE_SIGN_BITS`]
    /// MagSgn bits; the trace reported the samples before it.
    WideMagnitudeSign,
}

/// One sample of an HT cleanup pass, as [`trace_ht_cleanup`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HtCleanupSample {
    /// Column of the sample in its code-block.
    pub x: u16,
    /// Row of the sample in its code-block.
    pub y: u16,
    /// Whether the cleanup pass makes the sample significant.
    pub significant: bool,
    /// The MagSgn bits that the sample reads, `m_n` of clause 7.3.7: zero
    /// where it is not significant.
    pub magnitude_sign_bits: u8,
    /// Those bits, the first read least significant, which is the sign.
    pub magnitude_sign: u16,
    /// The sample's EMB bit `i_n` (clause 7.3.5): its magnitude's bit above
    /// those it reads is known to be one.
    pub known_one: bool,
    /// The sample's EMB bit `k_n` (clause 7.3.5): its exponent is one below
    /// its quad's bound.
    pub exponent_reduction: bool,
}

/// Decode the cleanup segment `cleanup` of a `width` by `height` code-block
/// with the project-authored cleanup pass and report each of its samples to
/// `sample`, quad by quad in decode order, for workload profiles.
///
/// The pass is that of [`decode_ht_set`] for a set of `skipped_bitplanes`
/// skipped bit-planes, with the answers that the workload profile of
/// `emuella-j2k-codestream` gave when a native cleanup pass of its own
/// traced it, so that a damaged segment keeps its verdict: magnitudes are
/// not bounded by the sub-band, which a trace does not know; the MagSgn
/// prefix may end in `0xFF`; a MagSgn stuffing bit is skipped unchecked and
/// the MagSgn byte-stream continues past its end as `0xFF` bytes; the MEL
/// byte-stream ends before the segment's last byte, reading the one before
/// it with its `Scup` nibble set, and refuses a byte above `0x8F` after
/// `0xFF`; and the VLC byte-stream refuses `0xFF` after a byte above `0x8F`,
/// among the seven bits that a codeword is looked up with even where it is
/// shorter.
/// `skipped_bitplanes` must be below 30, that pass's cleanup bit-plane
/// bound. Samples are reported until a refusal, which is returned.
///
/// The trace stops at the first quad that marks a padding sample
/// significant or the first sample that reads more than
/// [`HT_CLEANUP_TRACE_MAX_MAGNITUDE_SIGN_BITS`] MagSgn bits, and returns
/// that end. It decodes no further VLC, MEL or MagSgn symbols, so a refusal
/// later in the segment is not reported.
#[cfg(feature = "std")]
pub fn trace_ht_cleanup(
    width: u16,
    height: u16,
    cleanup: &[u8],
    skipped_bitplanes: u8,
    scratch: &mut HtSetScratch,
    sample: impl FnMut(HtCleanupSample),
) -> Result<HtCleanupTraceEnd, HtSetDecodeError> {
    let width = usize::from(width);
    let height = usize::from(height);
    if width == 0
        || height == 0
        || width > usize::from(MAX_CODE_BLOCK_DIMENSION)
        || height > usize::from(MAX_CODE_BLOCK_DIMENSION)
        || width * height > MAX_CODE_BLOCK_SAMPLES
    {
        return Err(HtSetDecodeError::invalid(
            "HT code-block dimensions are outside the Part 1 code-block bounds",
        ));
    }
    crate::cleanup_bitplane_from_missing_msbs(skipped_bitplanes).map_err(|_| {
        HtSetDecodeError::unsupported("HT cleanup skipped bit-planes exceed the native bound")
    })?;
    let prefix_len = cleanup_prefix_len_unchecked(cleanup)?;
    let quad_width = width.div_ceil(2);
    let quad_height = height.div_ceil(2);
    let grid = Grid {
        width,
        height,
        stride: quad_width * 2,
    };
    let samples = grid.stride * quad_height * 2;
    scratch.reserve_samples(samples)?;
    scratch.magnitudes.resize(samples, 0);
    scratch.flags.resize(samples, 0);
    let state = &mut SampleState {
        grid,
        magnitudes: &mut scratch.magnitudes,
        flags: &mut scratch.flags,
    };
    let mut tracer = Tracer {
        sink: sample,
        end: HtCleanupTraceEnd::Complete,
    };
    decode_cleanup(
        cleanup,
        prefix_len,
        None,
        quad_width,
        quad_height,
        state,
        &mut tracer,
    )?;
    Ok(tracer.end)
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

/// The native cleanup kernel as a first try at a set's cleanup pass.
///
/// The kernel decodes every conforming cleanup pass as [`decode_cleanup`]
/// does, but it was written for the tuned routes, which accept some damaged
/// segments that this decoder refuses, so its result is accepted only where
/// it is certainly the project-authored pass's own:
///
/// - the segment has passed [`cleanup_prefix_len`];
/// - no MagSgn prefix byte after `0xFF` has its stuffing bit set, which the
///   kernel masks and clause 7.1.2 makes this decoder refuse;
/// - the MagSgn reads end within the prefix and the one `0xFF` byte that this
///   decoder reads after it, for the kernel pads the prefix with `0xFF`
///   without end. The kernel reads a copy of the prefix with that byte
///   appended, and its result is accepted only when at least one bit of the
///   appended byte is left unread;
/// - no cleanup magnitude reaches `2^(S_blk + 1)`, the bound past which this
///   decoder refuses it: the kernel refuses such a magnitude on its per-quad
///   path, its checked full-octet path refuses a quad whose bits could carry
///   one, and the one magnitude that path can still wrap, which a
///   coefficient of `1 << (29 - S_blk)` shows, is refused here. The direct
///   cleanup-only path checks the peak before scaling instead.
///
/// Every other difference is a refusal or `None` from the kernel, such as
/// significance in a padding sample, a MEL byte after `0xFF` above `0x8F` or
/// more explicit MagSgn bits than its octet kernels take, and the
/// project-authored pass then decodes the set. The VLC tables are shared,
/// and the tests check exhaustively that the kernel's single 7-bit lookup
/// finds each codeword that the bitwise search of [`VlcReader::codeword`]
/// finds, and that no codeword gives a significant sample no MagSgn bits.
#[cfg(feature = "std")]
mod native {
    use super::{
        HtSetDecodeError, HtSetDecodeRequest, HtSetForm, NEGATIVE, SIGNIFICANT, SampleState,
    };
    use crate::fast_cleanup::{PreparedHtCleanupBlock, PreparedMagSgnStorage};
    use crate::{HtBlockLayout, HtCleanupPassSegmentViews, HtCodeBlockDimensions};
    use alloc::vec::Vec;
    use emuella_j2k_accel::HtCleanupDispatch;

    /// Storage the native kernel reuses from set to set. The prepared MagSgn
    /// backends' de-stuffed copy is not kept: where a backend makes one, the
    /// general path allocates it for each set and releases it after that
    /// set, so everything kept here is counted by
    /// [`NativeCleanupScratch::retained_heap_bytes`].
    #[derive(Debug, Default)]
    pub(super) struct NativeCleanupScratch {
        /// The MagSgn prefix and one `0xFF` byte of fill, packed without
        /// stuffing bits when reconstructing cleanup-only rows directly.
        magnitude_sign: Vec<u8>,
    }

    impl NativeCleanupScratch {
        // The prefix excludes the suffix of at least two bytes. One
        // appended byte still fits within the segment length.
        pub(super) fn reserve_prefix(&mut self, len: usize) -> Result<(), super::HtSetDecodeError> {
            self.magnitude_sign.clear();
            self.magnitude_sign
                .try_reserve(len + 1)
                .map_err(|_| super::HtSetDecodeError::allocation_failed())
        }

        pub(super) fn retained_heap_bytes(&self) -> usize {
            self.magnitude_sign.capacity()
        }
    }

    /// Decode `request`'s cleanup pass, whose MagSgn prefix is `prefix_len`
    /// bytes, with the native kernel into `state`, and return whether its
    /// result was accepted. `state` is unchanged where it was not, and
    /// `output`, the kernel's own output, is left zero either way.
    /// Storage refusal precedes the kernel and leaves `output` untouched.
    pub(super) fn try_decode_cleanup(
        request: &HtSetDecodeRequest<'_>,
        prefix_len: usize,
        dispatch: Option<HtCleanupDispatch>,
        output: &mut [i32],
        scratch: &mut NativeCleanupScratch,
        state: &mut SampleState<'_>,
    ) -> Result<bool, HtSetDecodeError> {
        let accepted = decode(request, prefix_len, dispatch, output, scratch)?.is_some()
            && store(output, request.skipped_bitplanes, state);
        output.fill(0);
        Ok(accepted)
    }

    /// Decode a set of `request`'s cleanup pass alone with the native
    /// kernel straight into `output` in the doubled form that
    /// [`super::decode_ht_set_with`] writes, `±(2 mu + 1) << (M_b - 1 -
    /// S_blk)`, in `form`, and return the largest magnitude written, or zero
    /// without [`HtSetForm::peak`]. Return `None`, with `output` zero, where
    /// [`try_decode_cleanup`] would not accept the kernel's result or where
    /// a sample exceeds `i32`, which the project-authored pass refuses.
    pub(super) fn try_decode_cleanup_only(
        request: &HtSetDecodeRequest<'_>,
        prefix_len: usize,
        dispatch: Option<HtCleanupDispatch>,
        output: &mut [i32],
        scratch: &mut NativeCleanupScratch,
        form: HtSetForm,
    ) -> Result<Option<u32>, HtSetDecodeError> {
        let samples = usize::from(request.width) * usize::from(request.height);
        let converted = if dispatch.is_none()
            && let Some(method) = super::direct::Method::select(request)
        {
            method.reconstruct(
                request,
                prefix_len,
                &mut output[..samples],
                &mut scratch.magnitude_sign,
                form,
            )
        } else {
            decode(request, prefix_len, dispatch, output, scratch)?.and_then(|()| {
                let output = &mut output[..samples];
                if form.peak {
                    convert::<true>(request, output, form.halved)
                } else {
                    convert::<false>(request, output, form.halved)
                }
            })
        };
        if converted.is_none() {
            output.fill(0);
        }
        Ok(converted)
    }

    /// Convert the native kernel's `output` to the doubled form, halved
    /// toward zero with `halve`, and return its largest magnitude with
    /// `PEAK`, or else zero; `None` where [`store`] would refuse a sample or
    /// a sample exceeds `i32`.
    fn convert<const PEAK: bool>(
        request: &HtSetDecodeRequest<'_>,
        output: &mut [i32],
        halve: bool,
    ) -> Option<u32> {
        let shift = 29 - u32::from(request.skipped_bitplanes);
        let lowest_plane =
            u32::from(request.magnitude_bitplanes) - 1 - u32::from(request.skipped_bitplanes);
        let wrapped = 1_u32 << shift;
        // `mu` is `(magnitude >> shift) >> 1`, so `2 mu + 1` is
        // `(magnitude >> shift) | 1`; where no magnitude can carry that past
        // `i32`, the samples convert without a check of each.
        let largest_odd = (u64::from(1_u32 << 31) >> shift) | 1;
        if largest_odd << lowest_plane > i32::MAX as u64 {
            let mut wrap = false;
            for coefficient in output.iter_mut() {
                if *coefficient == 0 {
                    continue;
                }
                let magnitude = coefficient.unsigned_abs();
                wrap |= magnitude == wrapped;
                let odd = u64::from((magnitude >> shift) | 1);
                let sample = i32::try_from(odd << lowest_plane).ok()? >> u32::from(halve);
                *coefficient = if *coefficient < 0 { -sample } else { sample };
            }
            return (!wrap).then(|| if PEAK { largest_magnitude(output) } else { 0 });
        }
        // Each sample is its magnitude's, given the sign of `sign`, all ones
        // for a negative value: `(sample ^ sign) - sign`.
        let (mut wraps, mut peak) = (0_u32, 0_i32);
        if halve && lowest_plane == 0 {
            // Halved toward zero, `2 mu + 1` is `mu`, and zero stays zero.
            for coefficient in output.iter_mut() {
                let sign = *coefficient >> 31;
                let magnitude = (*coefficient ^ sign).wrapping_sub(sign) as u32;
                wraps |= 0_u32.wrapping_sub(u32::from(magnitude == wrapped));
                let sample = (magnitude >> (shift + 1)) as i32;
                if PEAK {
                    peak = peak.max(sample);
                }
                *coefficient = (sample ^ sign).wrapping_sub(sign);
            }
        } else {
            let halving = u32::from(halve);
            for coefficient in output.iter_mut() {
                let sign = *coefficient >> 31;
                let magnitude = (*coefficient ^ sign).wrapping_sub(sign) as u32;
                wraps |= 0_u32.wrapping_sub(u32::from(magnitude == wrapped));
                let sample = ((((magnitude >> shift) | 1) << lowest_plane) >> halving) as i32;
                let sample = if magnitude == 0 { 0 } else { sample };
                if PEAK {
                    peak = peak.max(sample);
                }
                *coefficient = (sample ^ sign).wrapping_sub(sign);
            }
        }
        (wraps == 0).then_some(peak.unsigned_abs())
    }

    /// The largest magnitude among `samples`.
    fn largest_magnitude(samples: &[i32]) -> u32 {
        samples
            .iter()
            .map(|sample| sample.unsigned_abs())
            .max()
            .unwrap_or(0)
    }

    /// Whether a MagSgn prefix byte after `0xFF` has its stuffing bit set.
    fn stuffing_bit_after_ff(prefix: &[u8]) -> bool {
        let next = prefix.get(1..).unwrap_or_default();
        let mut found = 0_u8;
        for (&byte, &following) in prefix.iter().zip(next) {
            found |= u8::from(byte == 0xff) & (following >> 7);
        }
        found != 0
    }

    fn decode(
        request: &HtSetDecodeRequest<'_>,
        prefix_len: usize,
        dispatch: Option<HtCleanupDispatch>,
        output: &mut [i32],
        scratch: &mut NativeCleanupScratch,
    ) -> Result<Option<()>, HtSetDecodeError> {
        let (prefix, mel_vlc) = request.cleanup.split_at(prefix_len);
        if stuffing_bit_after_ff(prefix) {
            return Ok(None);
        }
        scratch.magnitude_sign.extend_from_slice(prefix);
        scratch.magnitude_sign.push(0xff);
        let views = HtCleanupPassSegmentViews {
            magnitude_sign: &scratch.magnitude_sign,
            mel_vlc,
        };
        let Ok(dimensions) = HtCodeBlockDimensions::new(request.width, request.height) else {
            return Ok(None);
        };
        let layout = HtBlockLayout::new(dimensions);
        let required = dimensions.coefficient_count();
        let prepared = if let Some(dispatch) = dispatch {
            // Fresh prepared MagSgn storage for this set alone, filled only by
            // a de-stuffing backend; it is dropped with `prepared` and never
            // handed back for the next set.
            PreparedHtCleanupBlock::new_for_block_with_magsgn_storage(
                views,
                required,
                PreparedMagSgnStorage::default(),
                dispatch,
            )
            .map_err(|(error, _)| error)
        } else {
            PreparedHtCleanupBlock::new_for_block(views, required)
        };
        let mut prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) if error.is_allocation_failure() => {
                return Err(HtSetDecodeError::allocation_failed());
            }
            Err(_) => return Ok(None),
        };
        let decoded = layout.try_decode_vlc_cleanup_segment_groups_direct_scalar_checked(
            &mut prepared,
            request.skipped_bitplanes,
            output,
        );
        let Ok(Some((progress, _))) = decoded else {
            return Ok(None);
        };
        Ok(
            (progress.consumed_bits.magnitude_sign < scratch.magnitude_sign.len() * 8)
                .then_some(()),
        )
    }

    /// Move the kernel's coefficients, `±(2 mu + 1) << (29 - S_blk)`, into
    /// `state` as `mu`, sign and significance, unless one is the wrapped
    /// magnitude described above.
    fn store(output: &[i32], skipped_bitplanes: u8, state: &mut SampleState<'_>) -> bool {
        let shift = 29 - u32::from(skipped_bitplanes);
        let (width, height) = (state.grid.width, state.grid.height);
        let output = &output[..width * height];
        if output
            .iter()
            .any(|coefficient| coefficient.unsigned_abs() == 1 << shift)
        {
            return false;
        }
        for (y, row) in output.chunks_exact(width).enumerate() {
            for (x, &coefficient) in row.iter().enumerate() {
                if coefficient == 0 {
                    continue;
                }
                let odd = coefficient.unsigned_abs() >> shift;
                debug_assert!(odd & 1 == 1 && odd << shift == coefficient.unsigned_abs());
                let index = state.grid.index(x, y);
                state.magnitudes[index] = odd >> 1;
                state.flags[index] = if coefficient < 0 {
                    SIGNIFICANT | NEGATIVE
                } else {
                    SIGNIFICANT
                };
            }
        }
        true
    }
}

/// A check, for tests, that the native cleanup kernel changes no set's
/// output or refusal, built with the `test-support` feature. See
/// [`audit_ht_cleanup`].
#[cfg(feature = "test-support")]
mod audit {
    use super::{
        CleanupDecoder, CleanupRoute, HtSetDecodeError, HtSetDecodeRequest, HtSetForm,
        HtSetScratch, decode_ht_set_with,
    };
    use alloc::vec;
    use core::cell::Cell;

    /// What [`audit_ht_cleanup`] observed of the HT sets that
    /// [`super::decode_ht_set`] decoded on its thread.
    #[doc(hidden)]
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct HtCleanupAudit {
        /// Sets with a cleanup pass.
        pub sets: usize,
        /// Sets whose cleanup pass the native kernel decoded.
        pub native: usize,
        /// Sets whose cleanup pass the project-authored pass decoded.
        pub project_authored: usize,
        /// Sets whose output or refusal differed from the project-authored
        /// decoder's alone.
        pub mismatches: usize,
    }

    std::thread_local! {
        static AUDIT: Cell<Option<HtCleanupAudit>> = const { Cell::new(None) };
    }

    pub(super) fn active() -> bool {
        AUDIT.with(|audit| audit.get().is_some())
    }

    /// Run `f`, and decode every HT set that [`super::decode_ht_set`]
    /// decodes on this thread meanwhile a second time with the
    /// project-authored decoder alone, counting the sets and where the two
    /// differ. Decoded outputs and refusals are those of an unaudited
    /// decode. Sets that other threads decode are not seen.
    #[doc(hidden)]
    pub fn audit_ht_cleanup<R>(f: impl FnOnce() -> R) -> (R, HtCleanupAudit) {
        let outer = AUDIT.with(|audit| audit.replace(Some(HtCleanupAudit::default())));
        let result = f();
        let audit = AUDIT.with(|audit| audit.replace(outer)).unwrap_or_default();
        (result, audit)
    }

    pub(super) fn decode(
        request: &HtSetDecodeRequest<'_>,
        output: &mut [i32],
        scratch: &mut HtSetScratch,
        decoder: CleanupDecoder,
        form: HtSetForm,
    ) -> Result<u32, HtSetDecodeError> {
        let result = decode_ht_set_with(request, output, scratch, decoder, form);
        let mut expected = vec![0; output.len()];
        let reference = decode_ht_set_with(
            request,
            &mut expected,
            &mut HtSetScratch::default(),
            CleanupDecoder::ProjectAuthored,
            form,
        );
        let matches = match (&result, &reference) {
            (Ok((_, peak)), Ok((_, expected_peak))) => {
                let samples = usize::from(request.width) * usize::from(request.height);
                output[..samples] == expected[..samples] && (!form.peak || peak == expected_peak)
            }
            (Err(error), Err(expected)) => error == expected,
            _ => false,
        };
        AUDIT.with(|audit| {
            let mut counts = audit.get().unwrap_or_default();
            match result {
                Ok((CleanupRoute::Native, _)) => counts.native += 1,
                Ok((CleanupRoute::ProjectAuthored, _)) | Err(_) => counts.project_authored += 1,
                Ok((CleanupRoute::Empty, _)) => {}
            }
            if !matches!(result, Ok((CleanupRoute::Empty, _))) {
                counts.sets += 1;
            }
            counts.mismatches += usize::from(!matches);
            audit.set(Some(counts));
        });
        result.map(|(_, peak)| peak)
    }
}

#[cfg(feature = "test-support")]
pub use audit::{HtCleanupAudit, audit_ht_cleanup};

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

    /// The native cleanup kernel against the project-authored cleanup pass.
    #[cfg(feature = "std")]
    mod native_kernel {
        use super::*;
        use emuella_j2k_accel::{HtCleanupBackend, ht_cleanup_dispatch_for_backend};

        /// The native kernel with its own MagSgn reader and with each
        /// prepared MagSgn backend this machine runs.
        fn native_decoders() -> Vec<CleanupDecoder> {
            let mut decoders = vec![CleanupDecoder::Native(None)];
            for backend in [
                HtCleanupBackend::Avx2,
                HtCleanupBackend::Avx2Bmi2,
                HtCleanupBackend::Neon,
            ] {
                if let Ok(dispatch) = ht_cleanup_dispatch_for_backend(backend) {
                    decoders.push(CleanupDecoder::Native(Some(dispatch)));
                }
            }
            decoders
        }

        #[derive(Debug, Default)]
        struct Tally {
            decodes: usize,
            /// Decodes that the project-authored pass completes.
            decoded: usize,
            native: usize,
        }

        impl Tally {
            fn add(&mut self, other: &Self) {
                self.decodes += other.decodes;
                self.decoded += other.decoded;
                self.native += other.native;
            }
        }

        /// Decode `request` with every native decoder and assert that each
        /// gives the project-authored decoder's output and refusal.
        /// Halved, the outputs are also each the doubled output halved
        /// toward zero, and each decode's peak, where it is asked for, is its
        /// output's largest magnitude.
        fn assert_identical(request: &HtSetDecodeRequest<'_>, scratch: &mut HtSetScratch) -> Tally {
            let samples = usize::from(request.width) * usize::from(request.height);
            let mut tally = Tally::default();
            let mut doubled: Option<Vec<i32>> = None;
            for (halved, peak) in [(false, true), (true, true), (true, false)] {
                let form = HtSetForm { halved, peak };
                let mut expected = vec![0x5a5a_5a5a; samples];
                let reference = decode_ht_set_with(
                    request,
                    &mut expected,
                    &mut HtSetScratch::new(),
                    CleanupDecoder::ProjectAuthored,
                    form,
                );
                match (&reference, &doubled) {
                    (Ok(_), Some(doubled)) => assert_eq!(
                        expected,
                        doubled
                            .iter()
                            .map(|sample| sample / 2)
                            .collect::<Vec<i32>>()
                    ),
                    _ => doubled = reference.is_ok().then(|| expected.clone()),
                }
                for decoder in native_decoders() {
                    let mut output = vec![0x5a5a_5a5a; samples];
                    let result = decode_ht_set_with(request, &mut output, scratch, decoder, form);
                    let context = || {
                        std::format!(
                            "{decoder:?}, {form:?}, {}x{}, S_blk {}, segment {:02x?}",
                            request.width,
                            request.height,
                            request.skipped_bitplanes,
                            request.cleanup
                        )
                    };
                    match (&reference, &result) {
                        (Ok((_, expected_peak)), Ok((route, peak))) => {
                            if form.peak {
                                let largest = output.iter().map(|sample| sample.unsigned_abs());
                                assert_eq!(*peak, largest.max().unwrap_or(0), "{}", context());
                                assert_eq!(peak, expected_peak, "{}", context());
                            }
                            tally.decoded += 1;
                            tally.native += usize::from(*route == CleanupRoute::Native);
                        }
                        (Err(expected), Err(error)) => {
                            assert_eq!(error, expected, "{}", context());
                        }
                        _ => panic!("{reference:?} became {result:?}: {}", context()),
                    }
                    assert_eq!(output, expected, "{}", context());
                    tally.decodes += 1;
                }
            }
            tally
        }

        /// A random block shape, half of them in whole octets of quads.
        fn shape(rng: &mut Rng) -> (u16, u16) {
            match rng.below(8) {
                0 => [(1024, 4), (4, 1024), (128, 32), (64, 64), (1, 1)][rng.below(5) as usize],
                1..=4 => (
                    4 * (1 + rng.below(16) as u16),
                    2 * (1 + rng.below(32) as u16),
                ),
                _ => (1 + rng.below(64) as u16, 1 + rng.below(64) as u16),
            }
        }

        /// A cleanup segment of random magnitudes below `2^planes` from the
        /// crate encoder, or `None` where the encoder codes nothing.
        fn segment(
            rng: &mut Rng,
            width: u16,
            height: u16,
            planes: u8,
        ) -> Option<(Vec<i32>, Vec<u8>)> {
            let count = usize::from(width) * usize::from(height);
            let density = [4, 32, 128, 256][rng.below(4) as usize];
            let mu: Vec<i32> = coefficients(rng, count, planes, density)
                .into_iter()
                .map(|value| value as i32)
                .collect();
            let encoded =
                encode_ht_cleanup_block(&mu, width, height, usize::from(width), planes.max(2))
                    .unwrap()?;
            Some((mu, encoded.segment))
        }

        fn cleanup_request(
            cleanup: &[u8],
            width: u16,
            height: u16,
            skipped: u8,
        ) -> HtSetDecodeRequest<'_> {
            HtSetDecodeRequest {
                width,
                height,
                cleanup,
                refinement: &[],
                coding_passes: 1,
                skipped_bitplanes: skipped,
                magnitude_bitplanes: HT_SET_MAX_MAGNITUDE_BITPLANES,
                vertically_causal: false,
            }
        }

        /// One random change to a conforming segment: a bit, a byte, a
        /// MagSgn stuffing violation, a removed or added byte, a changed
        /// `Scup`, or bytes of no structure at all.
        fn damage(rng: &mut Rng, segment: &[u8]) -> Vec<u8> {
            let mut damaged = segment.to_vec();
            let len = damaged.len();
            let prefix_len = len.saturating_sub(
                16 * usize::from(segment[len - 1]) + usize::from(segment[len - 2] & 0x0f),
            );
            let at = rng.below(len as u64) as usize;
            match rng.below(7) {
                0 => damaged[at] ^= 1 << rng.below(8),
                1 => damaged[at] = 0xff,
                2 if prefix_len >= 2 => {
                    let at = rng.below(prefix_len as u64 - 1) as usize;
                    damaged[at] = 0xff;
                    damaged[at + 1] |= 0x80;
                }
                3 if len > 2 => {
                    damaged.remove(at.min(len - 3));
                }
                4 => damaged.insert(prefix_len, rng.next() as u8),
                5 => {
                    damaged[len - 1 - rng.below(2) as usize] = rng.next() as u8;
                }
                _ => {
                    let len = 2 + rng.below(96) as usize;
                    damaged = (0..len).map(|_| rng.next() as u8).collect();
                }
            }
            damaged
        }

        #[test]
        fn cleanup_lookup_finds_the_bitwise_search_codeword() {
            for table in [
                ht_vlc_initial_lookup_table(),
                ht_vlc_noninitial_lookup_table(),
            ] {
                for context in 0..=HtVlcContext::MAX {
                    let context = HtVlcContext::new(context).unwrap();
                    for prefix in 0..128_u8 {
                        let entry = table.lookup(context, prefix);
                        let found = (1..=7_u8).find(|&len| {
                            table
                                .lookup(context, prefix & ((1 << len) - 1))
                                .consumed_bits()
                                == len
                        });
                        assert_eq!(
                            found,
                            Some(entry.consumed_bits()),
                            "{context:?} {prefix:#x}"
                        );
                        assert_eq!(
                            table.lookup(context, prefix & ((1 << entry.consumed_bits()) - 1)),
                            entry
                        );
                        // A sample significant without an exponent offset
                        // would have no MagSgn bits; no codeword makes one.
                        if !entry.u_offset() {
                            assert_eq!(entry.magnitude_exponent_reduction_bits(), 0);
                        }
                        let significance = entry.significance_bits();
                        assert_eq!(entry.embedded_magnitude_bits() & !significance, 0);
                        assert_eq!(entry.magnitude_exponent_reduction_bits() & !significance, 0);
                        assert_eq!(
                            entry.embedded_magnitude_bits()
                                & !entry.magnitude_exponent_reduction_bits(),
                            0
                        );
                    }
                }
            }
        }

        /// Compare the decoders on `sets` random conforming segments, each
        /// with several `S_blk` values and damaged copies, and return the
        /// tally of conforming segments with `S_blk` below 18: deeper
        /// magnitudes are past the kernel's per-quad bound, and it leaves
        /// most of them to the project-authored pass.
        fn differential(seed: u64, sets: usize) -> Tally {
            let mut rng = Rng(seed);
            let mut scratch = HtSetScratch::new();
            let (mut shallow, mut damaged) = (Tally::default(), Tally::default());
            for _ in 0..sets {
                let (width, height) = shape(&mut rng);
                let planes = [1_u8, 2, 5, 9, 14, 17, 19, 24, 30][rng.below(9) as usize];
                let Some((_, cleanup)) = segment(&mut rng, width, height, planes) else {
                    continue;
                };
                let deeper = planes - 1 + rng.below(u64::from(31 - planes)) as u8;
                for skipped in [planes - 1, planes.saturating_sub(2), deeper.min(29)] {
                    let tally = assert_identical(
                        &cleanup_request(&cleanup, width, height, skipped),
                        &mut scratch,
                    );
                    if skipped < 18 {
                        shallow.add(&tally);
                    }
                }
                for _ in 0..6 {
                    let damaged_segment = damage(&mut rng, &cleanup);
                    let skipped = (planes - 1 + rng.below(3) as u8).min(29);
                    damaged.add(&assert_identical(
                        &cleanup_request(&damaged_segment, width, height, skipped),
                        &mut scratch,
                    ));
                }
            }
            std::eprintln!("shallow conforming {shallow:?}, damaged {damaged:?}");
            assert!(
                damaged.native > 0,
                "no damaged segment reached the native kernel"
            );
            assert!(
                shallow.native * 10 >= shallow.decoded * 9,
                "the native kernel decoded too few conforming sets: {shallow:?}"
            );
            shallow
        }

        #[test]
        fn native_cleanup_matches_the_project_authored_pass() {
            differential(0x6a09_e667_f3bc_c908, 400);
        }

        #[test]
        fn direct_rows_match_the_general_pass_in_each_coefficient_form() {
            let mut rng = Rng(0x4f81_eb4d_f2a0_7a39);
            let mut scratch = HtSetScratch::new();
            let mut exhausted_fill = false;
            for planes in 1..=15 {
                for (width, height, density) in [(4, 2, 256), (64, 16, 8), (64, 64, 256)] {
                    let count = usize::from(width) * usize::from(height);
                    let mut mu: Vec<_> = coefficients(&mut rng, count, planes, density)
                        .into_iter()
                        .map(|value| value as i32)
                        .collect();
                    mu[count - 1] = 1 - (1 << planes);
                    let cleanup = encode_ht_cleanup_block(
                        &mu,
                        width,
                        height,
                        usize::from(width),
                        planes.max(2),
                    )
                    .unwrap()
                    .unwrap()
                    .segment;
                    let prefix = cleanup_prefix_len(&cleanup).unwrap();
                    let mut request = cleanup_request(&cleanup, width, height, planes - 1);
                    assert!(direct::eligible(&request));
                    // An encoder may omit the final 0xff. Count the bits
                    // independently to identify the exact end of that fill,
                    // where only the general pass may accept the result.
                    let mut read = 0;
                    let end = trace_ht_cleanup(
                        width,
                        height,
                        &cleanup,
                        planes - 1,
                        &mut scratch,
                        |sample| read += usize::from(sample.magnitude_sign_bits),
                    )
                    .unwrap();
                    assert_eq!(end, HtCleanupTraceEnd::Complete);
                    let limit = 8 * (prefix + 1)
                        - cleanup[..prefix]
                            .iter()
                            .filter(|&&byte| byte == 0xff)
                            .count();
                    assert!(read <= limit);
                    exhausted_fill |= read == limit;
                    let mut packed = Vec::with_capacity(prefix + 1);
                    for magnitude_bitplanes in [planes, 30] {
                        request.magnitude_bitplanes = magnitude_bitplanes;
                        for halved in [true, false] {
                            let mut expected = vec![0; count];
                            let (_, peak) = decode_ht_set_with(
                                &request,
                                &mut expected,
                                &mut scratch,
                                CleanupDecoder::ProjectAuthored,
                                HtSetForm { halved, peak: true },
                            )
                            .unwrap();
                            for want_peak in [true, false] {
                                let mut actual = vec![i32::MIN; count];
                                packed.clear();
                                let form = HtSetForm {
                                    halved,
                                    peak: want_peak,
                                };
                                let result = direct::decode(
                                    &request,
                                    prefix,
                                    &mut actual,
                                    &mut packed,
                                    form,
                                );
                                assert_eq!(
                                    result,
                                    (read < limit).then_some(if want_peak { peak } else { 0 }),
                                    "{width}x{height}, planes {planes}, density {density}"
                                );
                                if read == limit {
                                    let (route, _) = decode_ht_set_with(
                                        &request,
                                        &mut actual,
                                        &mut scratch,
                                        CleanupDecoder::Native(None),
                                        form,
                                    )
                                    .unwrap();
                                    assert_eq!(route, CleanupRoute::ProjectAuthored);
                                }
                                assert_eq!(actual, expected);
                            }
                        }
                    }
                }
            }
            assert!(exhausted_fill);
        }

        #[cfg(target_arch = "x86_64")]
        #[test]
        fn vector_rows_match_the_general_pass_at_every_depth() {
            if emuella_j2k_accel::ht_rows::Kernel::automatic().is_none() {
                return;
            }
            let mut rng = Rng(0x36e7_9ab8_819b_43ce);
            let mut scratch = HtSetScratch::new();
            for planes in 1..=30 {
                for (height, density) in [(2, 256), (10, 16), (32, 256)] {
                    let count = 64 * usize::from(height);
                    let mut mu: Vec<_> = coefficients(&mut rng, count, planes, density)
                        .into_iter()
                        .map(|v| v as i32)
                        .collect();
                    mu[95] = 1 - (1 << planes);
                    mu[96] = (1 << planes) - 1;
                    let mut cleanup = encode_ht_cleanup_block(&mu, 64, height, 64, planes.max(2))
                        .unwrap()
                        .unwrap()
                        .segment;
                    let prefix = cleanup_prefix_len(&cleanup).unwrap();
                    // Materialise any implicit fill and leave seven more
                    // data bits after stuffing so the read stays native.
                    cleanup.splice(prefix..prefix, [0xff, 0x7f]);
                    let mut request = cleanup_request(&cleanup, 64, height, planes - 1);
                    assert!(matches!(
                        direct::Method::select(&request),
                        Some(direct::Method::Vector(_))
                    ));
                    scratch.reserve_samples(count).unwrap();
                    scratch.native.reserve_prefix(prefix + 2).unwrap();
                    let retained = scratch.retained_heap_bytes();
                    for magnitude_bitplanes in [planes, 30] {
                        request.magnitude_bitplanes = magnitude_bitplanes;
                        for halved in [false, true] {
                            let mut expected = vec![0; count];
                            let (_, peak) = decode_ht_set_with(
                                &request,
                                &mut expected,
                                &mut scratch,
                                CleanupDecoder::ProjectAuthored,
                                HtSetForm { halved, peak: true },
                            )
                            .unwrap();
                            for want_peak in [false, true] {
                                let mut actual = vec![i32::MIN; count + 1];
                                let result = decode_ht_set_with(
                                    &request,
                                    &mut actual,
                                    &mut scratch,
                                    CleanupDecoder::for_build(),
                                    HtSetForm {
                                        halved,
                                        peak: want_peak,
                                    },
                                );
                                assert_eq!(
                                    result,
                                    Ok((CleanupRoute::Native, if want_peak { peak } else { 0 })),
                                    "planes {planes}, height {height}, density {density}"
                                );
                                assert_eq!(actual[..count], expected);
                                assert_eq!(actual[count], i32::MIN);
                                assert_eq!(scratch.retained_heap_bytes(), retained);
                            }
                        }
                    }
                    let mut broken = cleanup.clone();
                    broken[prefix + 1] |= 0x80;
                    let invalid = cleanup_request(&broken, 64, height, planes - 1);
                    assert_identical(&invalid, &mut scratch);
                    let changed = damage(&mut rng, &cleanup);
                    assert_identical(
                        &cleanup_request(&changed, 64, height, planes - 1),
                        &mut scratch,
                    );
                }
            }
        }

        #[cfg(target_arch = "x86_64")]
        #[test]
        fn vector_rows_leave_other_shapes_to_existing_readers() {
            for (width, height) in [
                (1, 1),
                (4, 2),
                (32, 64),
                (63, 2),
                (64, 3),
                (65, 4),
                (128, 32),
            ] {
                for skipped in [0, 14, 15, 29] {
                    let request = cleanup_request(&[], width, height, skipped);
                    assert_eq!(
                        matches!(
                            direct::Method::select(&request),
                            Some(direct::Method::Scalar)
                        ),
                        direct::eligible(&request)
                    );
                    assert!(!matches!(
                        direct::Method::select(&request),
                        Some(direct::Method::Vector(_))
                    ));
                }
            }
        }

        #[test]
        fn wide_magsgn_between_narrow_octets_stays_native() {
            let mut scratch = HtSetScratch::new();
            for skipped in [15, 16] {
                // The sparse left neighbour gives the next quad a slot
                // without exponent reduction, reading 17 then 18 bits.
                let mut samples = [3; 24];
                samples[4] = 0;
                samples[5] = 0;
                samples[16] = 0;
                samples[6] = 1 - (1 << (skipped + 1));
                let encoded = encode_ht_cleanup_block(&samples, 12, 2, 12, skipped + 1)
                    .unwrap()
                    .unwrap();
                let request = cleanup_request(&encoded.segment, 12, 2, skipped);
                assert_eq!(
                    trace_ht_cleanup(12, 2, request.cleanup, skipped, &mut scratch, |_| {})
                        .unwrap(),
                    HtCleanupTraceEnd::WideMagnitudeSign,
                    "S_blk {skipped}",
                );
                let tally = assert_identical(&request, &mut scratch);
                assert_eq!(tally.native, tally.decodes);
            }
        }

        /// The full-octet kernels wrap a magnitude that overflows `i32`; the
        /// set is refused as the project-authored pass refuses it.
        #[test]
        fn cleanup_magnitudes_past_the_coefficient_store_are_refused() {
            let mut scratch = HtSetScratch::new();
            for (width, height) in [(8, 4), (64, 64), (5, 3)] {
                for skipped in [0_u8, 3, 13, 14, 15, 28, 29] {
                    let count = usize::from(width) * usize::from(height);
                    for (index, magnitude) in [
                        1_i64 << (skipped + 1),
                        -(1_i64 << (skipped + 1)),
                        (1 << (skipped + 1)) + 1,
                        -((1 << (skipped + 2)) - 1),
                        (1 << (skipped + 1)) - 1,
                        -((1 << (skipped + 1)) - 1),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let mut mu = vec![0_i32; count];
                        let Ok(magnitude) = i32::try_from(magnitude) else {
                            continue;
                        };
                        mu[count - 1] = 1;
                        mu[(7 * index) % count] = magnitude;
                        let planes = (32 - magnitude.unsigned_abs().leading_zeros()) as u8;
                        let Some(encoded) = encode_ht_cleanup_block(
                            &mu,
                            width,
                            height,
                            usize::from(width),
                            planes.max(2),
                        )
                        .unwrap() else {
                            continue;
                        };
                        let request = cleanup_request(&encoded.segment, width, height, skipped);
                        assert_identical(&request, &mut scratch);
                        let mut output = vec![0; count];
                        let result = decode_ht_set(&request, &mut output, &mut scratch);
                        assert_eq!(
                            result.is_ok(),
                            i64::from(magnitude).abs() < 1 << (skipped + 1),
                            "{width}x{height} S_blk {skipped} mu {magnitude}"
                        );
                    }
                }
            }
        }

        /// The scratch counts what it keeps between sets, the native kernel's
        /// copy of the MagSgn prefix included, and keeps nothing else that
        /// grows with the segment.
        #[test]
        fn kept_scratch_is_counted() {
            let count = 64 * 64;
            let mu: Vec<i32> = (0..count)
                .map(|index| {
                    let magnitude = (1 << 20) - 1 - i32::try_from(index).unwrap();
                    if index % 3 == 0 {
                        -magnitude
                    } else {
                        magnitude
                    }
                })
                .collect();
            let encoded = encode_ht_cleanup_block(&mu, 64, 64, 64, 21)
                .unwrap()
                .unwrap();
            let prefix_len = cleanup_prefix_len(&encoded.segment).unwrap();
            assert!(prefix_len > 8 * 1024, "{prefix_len}");
            let request = cleanup_request(&encoded.segment, 64, 64, 20);
            for decoder in native_decoders() {
                let mut scratch = HtSetScratch::new();
                assert_eq!(scratch.retained_heap_bytes(), 0);
                let mut output = vec![0; count];
                decode_ht_set_with(
                    &request,
                    &mut output,
                    &mut scratch,
                    decoder,
                    HtSetForm::default(),
                )
                .unwrap();
                let kept = scratch.retained_heap_bytes();
                let expected = scratch.magnitudes.capacity() * 4
                    + scratch.flags.capacity()
                    + scratch.native.retained_heap_bytes();
                assert_eq!(kept, u64::try_from(expected).unwrap());
                assert!(scratch.native.retained_heap_bytes() > prefix_len);
            }
        }

        /// A MagSgn prefix byte after `0xFF` with its stuffing bit set is
        /// refused, though the native kernel masks that bit.
        #[test]
        fn magsgn_stuffing_violations_are_refused() {
            let mut scratch = HtSetScratch::new();
            let mut refused = 0;
            for (width, height) in [(4, 4), (16, 8), (7, 5)] {
                let count = usize::from(width) * usize::from(height);
                let mu: Vec<i32> = (0..count)
                    .map(|index| (index as i32 * 37 % 255) - 127)
                    .collect();
                let encoded = encode_ht_cleanup_block(&mu, width, height, usize::from(width), 8)
                    .unwrap()
                    .unwrap();
                let segment = encoded.segment;
                let len = segment.len();
                let prefix_len = len
                    - (16 * usize::from(segment[len - 1]) + usize::from(segment[len - 2] & 0x0f));
                for at in 0..prefix_len.saturating_sub(1) {
                    let mut damaged = segment.clone();
                    damaged[at] = 0xff;
                    damaged[at + 1] |= 0x80;
                    let request = cleanup_request(&damaged, width, height, 7);
                    assert_identical(&request, &mut scratch);
                    let mut output = vec![0; count];
                    if let Err(error) = decode_ht_set(&request, &mut output, &mut scratch) {
                        refused += usize::from(
                            error.message == "HT MagSgn byte-stream has a set stuffing bit",
                        );
                    }
                }
            }
            assert!(refused > 0);
        }

        /// The project-authored pass reads one `0xFF` byte past the MagSgn
        /// prefix and refuses to read further; the native kernel pads
        /// without end.
        #[test]
        fn magsgn_reads_past_the_prefix_are_refused() {
            let mut scratch = HtSetScratch::new();
            let mu: Vec<i32> = (0..64)
                .map(|index| if index % 3 == 0 { 200 + index } else { 0 })
                .collect();
            for (width, height) in [(8_u16, 8_u16), (7, 9)] {
                let count = usize::from(width) * usize::from(height);
                let encoded =
                    encode_ht_cleanup_block(&mu[..count], width, height, usize::from(width), 9)
                        .unwrap()
                        .unwrap();
                let segment = encoded.segment;
                let len = segment.len();
                let prefix_len = len
                    - (16 * usize::from(segment[len - 1]) + usize::from(segment[len - 2] & 0x0f));
                let mut overruns = 0;
                for kept in 0..prefix_len {
                    let mut short = segment[..kept].to_vec();
                    short.extend_from_slice(&segment[prefix_len..]);
                    // Deep enough that the kernel's `0xFF` padding leaves
                    // every magnitude in range.
                    let request = cleanup_request(&short, width, height, 12);
                    assert_identical(&request, &mut scratch);
                    let mut output = vec![0; count];
                    if let Err(error) = decode_ht_set(&request, &mut output, &mut scratch) {
                        overruns += usize::from(
                            error.message == "HT MagSgn bits run past the MagSgn byte-stream",
                        );
                    }
                }
                assert!(overruns > 0);
            }
        }

        #[cfg(feature = "test-support")]
        #[test]
        fn the_audit_counts_native_sets_and_finds_no_mismatch() {
            let mu = [3_i32, -9, 0, 1, 0, 0, 12, 0, 0, 5, 0, 0, 0, 0, 0, 15];
            let encoded = encode_ht_cleanup_block(&mu, 4, 4, 4, 4).unwrap().unwrap();
            let mut scratch = HtSetScratch::new();
            let (results, audit) = audit_ht_cleanup(|| {
                let mut output = vec![0; 16];
                [
                    decode_ht_set(
                        &cleanup_request(&encoded.segment, 4, 4, 3),
                        &mut output,
                        &mut scratch,
                    ),
                    decode_ht_set(
                        &cleanup_request(&encoded.segment, 4, 4, 2),
                        &mut output,
                        &mut scratch,
                    ),
                    decode_ht_set(&cleanup_request(&[], 4, 4, 3), &mut output, &mut scratch),
                ]
            });
            assert!(results[0].is_ok() && results[1].is_err() && results[2].is_ok());
            assert_eq!(audit.sets, 2);
            assert_eq!(audit.mismatches, 0);
            assert_eq!(audit.native + audit.project_authored, 2);
            assert_eq!(
                audit.native,
                usize::from(matches!(
                    CleanupDecoder::for_build(),
                    CleanupDecoder::Native(_)
                ))
            );
            assert!(!audit::active());
        }

        /// The kernel's own MagSgn reader is used for a whole decode only
        /// when the process's HT backend is not a prepared one, so the
        /// differential test runs again in child processes with the scalar
        /// and reference backends.
        #[test]
        fn native_cleanup_matches_under_the_scalar_and_reference_backends() {
            let test = module_path!()
                .split_once("::")
                .map(|(_, module)| std::format!("{module}::differential_under_the_process_backend"))
                .unwrap();
            for backend in ["scalar", "reference"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([test.as_str(), "--exact", "--ignored", "--test-threads=1"])
                    .env("EMUELLA_J2K_HT_BACKEND", backend)
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("1 passed"),
                    "{backend}: {}\n{stdout}\n{}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }

        #[test]
        #[ignore = "run with a chosen HT backend by the test above"]
        fn differential_under_the_process_backend() {
            #[cfg(target_arch = "x86_64")]
            assert!(emuella_j2k_accel::ht_rows::Kernel::automatic().is_none());
            assert!(matches!(
                CleanupDecoder::for_build(),
                CleanupDecoder::Native(None)
            ));
            differential(0xbb67_ae85_84ca_a73b, 150);
        }
    }
}
