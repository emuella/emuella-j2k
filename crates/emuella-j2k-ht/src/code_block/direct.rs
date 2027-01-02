//! Cleanup-only reconstruction for complete rows of octets.
//!
//! Decode a pair of rows of VLC data before reading its MagSgn values. The
//! previous predictors can then be overwritten in place. The scalar path
//! uses one lookup per quad. The vector path derives 16 quad layouts
//! together from the VLC flags and UVLC values. The resulting centred
//! magnitudes give both the output and the block bound, without a second
//! pass over an intermediate coefficient representation.

use super::{HtSetDecodeRequest, HtSetForm};
use crate::fast_cleanup::{FastMelReader, FastVlcReader};
use crate::{HtVlcContext, HtVlcContextProgression, HtVlcQuadCodeword, decode_cleanup_pair};
use alloc::vec::Vec;

const ROW_WIDTH: usize = 64;

pub(super) fn eligible(request: &HtSetDecodeRequest<'_>) -> bool {
    usize::from(request.width) <= ROW_WIDTH
        && request.width.is_multiple_of(4)
        && request.height.is_multiple_of(2)
        && request.skipped_bitplanes <= 14
}

pub(super) enum Method {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Vector(emuella_j2k_accel::ht_rows::Kernel),
}

impl Method {
    pub(super) fn select(request: &HtSetDecodeRequest<'_>) -> Option<Self> {
        #[cfg(target_arch = "x86_64")]
        if usize::from(request.width) == ROW_WIDTH
            && request.height.is_multiple_of(2)
            && let Some(kernel) = emuella_j2k_accel::ht_rows::Kernel::automatic()
        {
            return Some(Self::Vector(kernel));
        }
        eligible(request).then_some(Self::Scalar)
    }

    pub(super) fn reconstruct(
        self,
        request: &HtSetDecodeRequest<'_>,
        prefix_len: usize,
        output: &mut [i32],
        packed: &mut Vec<u8>,
        form: HtSetForm,
    ) -> Option<u32> {
        match self {
            Self::Scalar => decode(request, prefix_len, output, packed, form),
            #[cfg(target_arch = "x86_64")]
            Self::Vector(kernel) => decode_rows(kernel, request, prefix_len, output, packed, form),
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(never)]
fn decode_rows(
    kernel: emuella_j2k_accel::ht_rows::Kernel,
    request: &HtSetDecodeRequest<'_>,
    prefix_len: usize,
    output: &mut [i32],
    packed: &mut Vec<u8>,
    form: HtSetForm,
) -> Option<u32> {
    let (prefix, suffix) = request.cleanup.split_at(prefix_len);
    let limit = pack_prefix(prefix, packed)?;
    let mut decoder = kernel.start(
        packed,
        limit,
        request.skipped_bitplanes,
        request.magnitude_bitplanes,
        form.halved,
    )?;
    let mut vlc = FastVlcReader::new(suffix).ok()?;
    let mut mel = FastMelReader::new_cleanup_segment(suffix);
    let mut plans = [0; ROW_WIDTH / 2];
    for (line, rows) in output.as_chunks_mut::<128>().0.iter_mut().enumerate() {
        let mut progression = if line == 0 {
            HtVlcContextProgression::initial()
        } else {
            HtVlcContextProgression::non_initial(HtVlcContext(0))
        };
        let south = decoder.contexts().as_chunks::<2>().0;
        for (plan, &[first, second]) in plans.as_chunks_mut::<2>().0.iter_mut().zip(south) {
            if (first | second | progression.next_context().get()) == 0
                && mel.take_two_pending_zeros()
            {
                *plan = [1 << 16; 2];
                continue;
            }
            let (a, b, u) = crate::read_cleanup_pair::<true>(
                &mut vlc,
                &mut mel,
                &mut progression,
                first,
                second,
            )
            .ok()?;
            *plan = [
                u32::from(a.raw()) | (u32::from(u.first) << 16),
                u32::from(b.raw()) | (u32::from(u.second) << 16),
            ];
        }
        decoder.reconstruct(&plans, rows)?;
    }
    let peak = decoder.finish()?;
    Some(if form.peak { peak } else { 0 })
}

/// The prefix passed its length and final-byte checks. Reuse its reserved
/// storage for the significant bits followed by one byte of fill. Return
/// the bit length including that byte, or decline a set stuffing bit.
fn pack_prefix(prefix: &[u8], packed: &mut Vec<u8>) -> Option<usize> {
    debug_assert!(packed.is_empty() && packed.capacity() > prefix.len());
    let mut rest = prefix;
    let mut pending = 0_u16;
    let mut shift = 0;
    let mut stuffed = false;
    while let Some((&byte, after)) = rest.split_first() {
        if !stuffed
            && let Some(word) = rest.first_chunk::<8>()
            && !word.contains(&0xff)
        {
            let bits = u64::from_le_bytes(*word);
            packed.extend_from_slice(&((bits << shift) | u64::from(pending)).to_le_bytes());
            // Discard a whole word when aligned, avoiding a shift by 64.
            pending = ((bits >> 1) >> (63 - shift)) as u16;
            rest = &rest[8..];
            continue;
        }
        if stuffed && byte >= 128 {
            return None;
        }
        pending |= u16::from(byte) << shift;
        shift += 8 - usize::from(stuffed);
        if shift >= 8 {
            packed.push(pending as u8);
            pending >>= 8;
            shift -= 8;
        }
        stuffed = byte == 0xff;
        rest = after;
    }
    debug_assert!(!stuffed);
    packed.push((pending | (0xff << shift)) as u8);
    let bits = 8 * packed.len() + shift;
    if shift != 0 {
        packed.push((1 << shift) - 1);
    }
    Some(bits)
}

#[derive(Clone, Copy)]
struct Quad {
    starts: [u8; 3],
    bits: u8,
    masks: [u16; 4],
    known: [u16; 4],
}

impl Quad {
    // Each slot is absent, unreduced, reduced, or reduced with an embedded
    // one. The high nibble marks reductions. In those slots the low nibble
    // gives the embedded bit, and elsewhere it gives significance.
    const fn new(pattern: usize, u: u8) -> Self {
        let mut quad = Self {
            starts: [0; 3],
            bits: 0,
            masks: [0; 4],
            known: [0; 4],
        };
        let mut slot = 0;
        while slot < 4 {
            if slot != 0 {
                quad.starts[slot - 1] = quad.bits;
            }
            let flags = pattern >> slot;
            if flags & 0x11 != 0 {
                let width = u - ((flags >> 4) & 1) as u8;
                quad.bits += width;
                quad.masks[slot] = ((1_u32 << width) - 1) as u16;
                quad.known[slot] = if flags & 0x11 == 0x11 {
                    1 | (1 << width)
                } else {
                    1
                };
            }
            slot += 1;
        }
        quad
    }

    #[inline(always)]
    fn lookup(code: HtVlcQuadCodeword, u: u16) -> &'static Self {
        // Every embedded one has a reduction and each reduction belongs to
        // a significant slot. A reduction requires a UVLC offset, hence
        // U >= 2 even on damaged input. The table tests cover every prefix.
        let reductions = code.magnitude_exponent_reduction_bits();
        debug_assert!(u >= 2 || reductions == 0);
        let low = code.significance_bits() ^ reductions ^ code.embedded_magnitude_bits();
        &QUADS[usize::from(u - 1)][usize::from((reductions << 4) | low)]
    }

    #[inline(always)]
    fn read(&self, packed: &[u8], offset: usize) -> Option<u64> {
        let bytes = packed.get(offset / 8..)?;
        let shift = offset % 8;
        let mut word = if let Some(bytes) = bytes.first_chunk::<8>() {
            u64::from_le_bytes(*bytes)
        } else {
            let mut tail = [0; 8];
            tail[..bytes.len()].copy_from_slice(bytes);
            u64::from_le_bytes(tail)
        } >> shift;
        if usize::from(self.bits) + shift > 64 {
            word |= u64::from(*bytes.get(8)?) << (64 - shift);
        }
        Some(word)
    }

    #[inline(always)]
    fn reconstruct(&self, word: u64, scale: Scale, peak: &mut [u32; 4]) -> ([i32; 4], [u32; 2]) {
        let [b, c, d] = self.starts;
        let bits = [word, word >> b, word >> c, word >> d];
        let mut coefficients = [0; 4];
        let mut predictors = [0; 4];
        for slot in 0..4 {
            let raw = u32::from(bits[slot] as u16 & self.masks[slot]);
            // A significant slot has predictor 2 mu - 1. Adding two centres
            // its magnitude. An absent slot has no sign and stays zero.
            let p = raw | u32::from(self.known[slot]);
            let centred = p + 2 * (p & 1);
            peak[slot] = peak[slot].max(centred);
            predictors[slot] = p;
            let sign = 0_u32.wrapping_sub(raw & 1);
            coefficients[slot] = (scale.apply(centred) ^ sign).wrapping_sub(sign) as i32;
        }
        (coefficients, [predictors[1], predictors[3]])
    }
}

static QUADS: [[Quad; 256]; 16] = {
    let mut table = [[Quad::new(0, 1); 256]; 16];
    let mut u = 0;
    while u < 16 {
        let mut pattern = 0;
        while pattern < 256 {
            table[u][pattern] = Quad::new(pattern, u as u8 + 1);
            pattern += 1;
        }
        u += 1;
    }
    table
};

#[derive(Clone, Copy)]
struct Scale {
    plane: u8,
    halve: bool,
}

impl Scale {
    #[inline(always)]
    fn apply(self, centred: u32) -> u32 {
        (centred << self.plane) >> u32::from(self.halve)
    }
}

/// The caller has already checked storage, dimensions and plane numbers.
/// On any decline the caller clears the block and runs the general pass.
pub(super) fn decode(
    request: &HtSetDecodeRequest<'_>,
    prefix_len: usize,
    output: &mut [i32],
    packed: &mut Vec<u8>,
    form: HtSetForm,
) -> Option<u32> {
    debug_assert!(eligible(request));
    let (prefix, suffix) = request.cleanup.split_at(prefix_len);
    let bit_limit = pack_prefix(prefix, packed)?;
    let mut vlc = FastVlcReader::new(suffix).ok()?;
    let mut mel = FastMelReader::new_cleanup_segment(suffix);
    let scale = Scale {
        plane: request.magnitude_bitplanes - 1 - request.skipped_bitplanes,
        halve: form.halved,
    };
    let max_u = u16::from(request.skipped_bitplanes) + 2;
    let width = usize::from(request.width);
    let mut south = [0; ROW_WIDTH / 2 + 1];
    let mut plans = [[&QUADS[0][0]; 2]; ROW_WIDTH / 4];
    let plans = &mut plans[..width / 4];
    let mut offset = 0;
    let mut peak = [0; 4];
    for (line, rows) in output.chunks_exact_mut(2 * width).enumerate() {
        let mut progression = if line == 0 {
            HtVlcContextProgression::initial()
        } else {
            HtVlcContextProgression::non_initial(HtVlcContext(0))
        };
        for (i, plan) in plans.iter_mut().enumerate() {
            let x = 2 * i;
            let predictors = [south[x], south[x + 1], south[x + 2]];
            // With no significant neighbours, two pending zero events
            // suppress both codewords and leave the west context at zero.
            if predictors[0]
                | predictors[1]
                | predictors[2]
                | u32::from(progression.next_context().get())
                == 0
                && mel.take_two_pending_zeros()
            {
                *plan = [&QUADS[0][0]; 2];
                continue;
            }
            let (a, b, u) =
                decode_cleanup_pair::<true>(&mut vlc, &mut mel, &mut progression, predictors)
                    .ok()?;
            if u.first.max(u.second) > max_u {
                return None;
            }
            *plan = [Quad::lookup(a, u.first), Quad::lookup(b, u.second)];
        }

        let (top, bottom) = rows.split_at_mut(width);
        let mut left = 0;
        for (i, ((top, bottom), &[a, b])) in top
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(bottom.as_chunks_mut::<4>().0.iter_mut())
            .zip(plans.iter())
            .enumerate()
        {
            let x = 2 * i;
            // By the lookup invariant every significant slot reads a sign.
            if a.bits | b.bits == 0 {
                *top = [0; 4];
                *bottom = [0; 4];
                south[x] = left;
                south[x + 1] = 0;
                left = 0;
                continue;
            }
            let first = a.read(packed, offset)?;
            offset += usize::from(a.bits);
            let second = b.read(packed, offset)?;
            offset += usize::from(b.bits);
            let (p, [p1, p3]) = a.reconstruct(first, scale, &mut peak);
            let (q, [q1, q3]) = b.reconstruct(second, scale, &mut peak);
            *top = [p[0], p[2], q[0], q[2]];
            *bottom = [p[1], p[3], q[1], q[3]];
            south[x] = left | p1;
            south[x + 1] = p3 | q1;
            left = q3;
        }
        south[width / 2] = left;
    }
    // At least one fill bit must remain. Check the peak *before* scaling:
    // mu < 2^(S_blk + 1) also proves the doubled output fits i32 for every
    // admitted M_b, including 30. Discard any provisional wrapped values.
    let peak = peak.into_iter().max()?;
    if offset >= bit_limit || peak >= 1 << max_u {
        return None;
    }
    Some(if form.peak { scale.apply(peak) } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ht_vlc_initial_lookup_table, ht_vlc_noninitial_lookup_table};

    #[test]
    fn prefix_words_match_bit_reads_through_stuffing_and_fill() {
        let mut packed = Vec::with_capacity(128);
        let capacity = packed.capacity();
        for start in 0..16 {
            for count in 0..=9 {
                let mut prefix = vec![0x5a; start];
                for i in 0..count {
                    prefix.extend([0xff, 0x7f - i]);
                }
                prefix.extend([0x96; 17]);
                for len in start..=prefix.len() {
                    let bytes = &prefix[..len];
                    if bytes.last() == Some(&0xff) {
                        continue;
                    }
                    packed.clear();
                    let bits = pack_prefix(bytes, &mut packed).unwrap();
                    let mut index = 0;
                    let mut width = 8;
                    for byte in bytes.iter().copied().chain([0xff]) {
                        for bit in 0..width {
                            assert_eq!((packed[index / 8] >> (index % 8)) & 1, (byte >> bit) & 1);
                            index += 1;
                        }
                        width = if byte == 0xff { 7 } else { 8 };
                    }
                    assert_eq!(bits, index);
                    assert_eq!(packed.len(), index.div_ceil(8));
                }
                if count != 0 {
                    prefix[start + 1] |= 0x80;
                    packed.clear();
                    assert_eq!(pack_prefix(&prefix, &mut packed), None);
                }
            }
        }
        assert_eq!(packed.capacity(), capacity);
    }

    #[test]
    fn quad_layouts_match_individual_reads_at_every_alignment() {
        let source = 0x7902_0a5d_f701_0bc3_9d76_8d2e_12fb_ed35_u128;
        for table in [
            ht_vlc_initial_lookup_table(),
            ht_vlc_noninitial_lookup_table(),
        ] {
            for context in 0..=7 {
                for prefix in 0..128 {
                    let code = table.lookup(HtVlcContext(context), prefix);
                    for u in (1 + u16::from(code.u_offset()))..=16 {
                        let quad = Quad::lookup(code, u);
                        assert_eq!(quad.bits == 0, code.significance_bits() == 0);
                        for offset in 0..8 {
                            let scale = Scale {
                                plane: 8,
                                halve: offset % 2 != 0,
                            };
                            let mut expected = [0; 4];
                            let mut predictors = [0; 4];
                            let mut cursor = offset;
                            for slot in 0..4 {
                                let mask = 1 << slot;
                                if code.significance_bits() & mask == 0 {
                                    continue;
                                }
                                let width = u - u16::from(
                                    code.magnitude_exponent_reduction_bits() & mask != 0,
                                );
                                assert!(width > 0);
                                let mut value = (source >> cursor) as u32 & ((1 << width) - 1);
                                cursor += usize::from(width);
                                if code.embedded_magnitude_bits() & mask != 0 {
                                    value |= 1 << width;
                                }
                                let mu = (value >> 1) + 1;
                                predictors[slot] = 2 * mu - 1;
                                let magnitude = ((2 * mu + 1) << 8) as i32;
                                let signed = if value & 1 != 0 {
                                    -magnitude
                                } else {
                                    magnitude
                                };
                                expected[slot] = if scale.halve { signed / 2 } else { signed };
                            }
                            assert_eq!(cursor - offset, usize::from(quad.bits));
                            let mut peak = [0; 4];
                            let word = quad
                                .read(&source.to_le_bytes()[..cursor.div_ceil(8)], offset)
                                .unwrap();
                            let actual = quad.reconstruct(word, scale, &mut peak);
                            assert_eq!(actual, (expected, [predictors[1], predictors[3]]));
                            assert_eq!(
                                peak.map(|value| scale.apply(value)),
                                expected.map(i32::unsigned_abs)
                            );
                        }
                    }
                }
            }
        }
    }
}
