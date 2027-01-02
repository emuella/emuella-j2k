//! Checked reconstruction of complete 64-column HT cleanup rows.
//!
//! One descriptor per quad carries the VLC flags in its low half and the
//! unadjusted UVLC value in its high half. Predictors from the preceding
//! row pair supply the remaining contribution to the magnitude bound.
//! All positions are in the caller's de-stuffed, LSB-first prefix.

use core::arch::x86_64::*;

/// Proof that the processor and the process-wide HT selection allow this path.
#[derive(Clone, Copy)]
pub struct Kernel(());

impl Kernel {
    pub fn automatic() -> Option<Self> {
        (super::cleanup_selection().automatic
            && std::is_x86_feature_detected!("avx512f")
            && std::is_x86_feature_detected!("avx512bw")
            && std::is_x86_feature_detected!("avx512cd")
            && std::is_x86_feature_detected!("avx512vpopcntdq")
            && std::is_x86_feature_detected!("avx512vbmi2"))
        .then_some(Self(()))
    }

    /// Start a block. The limit includes the byte of fill. One bit of
    /// that fill must remain, even when it is in a partial final byte.
    pub fn start(
        self,
        packed: &[u8],
        limit: usize,
        skipped: u8,
        planes: u8,
        halve: bool,
    ) -> Option<Rows<'_>> {
        if skipped >= planes
            || planes > 30
            || limit == 0
            || limit > u16::MAX as usize * 8
            || limit.div_ceil(8) != packed.len()
        {
            return None;
        }
        Some(Rows {
            packed,
            limit,
            offset: 0,
            max_u: skipped + 2,
            plane: planes - 1 - skipped,
            halve,
            contexts: [0; 32],
            kappa: [[0; 16]; 2],
            peak: [0; 16],
        })
    }
}

/// Provisional coefficients become usable only after all rows and the
/// final magnitude check succeed. Discard the block on any decline.
pub struct Rows<'a> {
    packed: &'a [u8],
    limit: usize,
    offset: usize,
    max_u: u8,
    plane: u8,
    halve: bool,
    contexts: [u8; 32],
    kappa: [[u32; 16]; 2],
    peak: [u32; 16],
}

impl Rows<'_> {
    /// The two significance bits needed from the preceding row per quad.
    #[inline]
    pub fn contexts(&self) -> &[u8; 32] {
        &self.contexts
    }

    /// Consume one row of 32 quads and write its two rows of coefficients.
    pub fn reconstruct(&mut self, plans: &[u32; 32], output: &mut [i32; 128]) -> Option<()> {
        // SAFETY: only Kernel::start constructs this state, following
        // Kernel::automatic's complete feature check.
        unsafe { row(self, plans, output) }
    }

    /// Reject out-of-range magnitudes before scaling or halving can hide
    /// an overflow. For accepted blocks max_u + plane is at most 31.
    pub fn finish(&self) -> Option<u32> {
        let peak = self.peak.into_iter().max()?;
        (peak < 1 << self.max_u).then(|| (peak << self.plane) >> u32::from(self.halve))
    }
}

// All four samples of each quad have successive byte lanes. Expand the
// four bits of a nibble to the low bits of those bytes.
const EXPAND: [u32; 16] = {
    let mut table = [0; 16];
    let mut i = 0;
    while i < 16 {
        let n = i as u32;
        table[i] = (n & 1) | ((n & 2) << 7) | ((n & 4) << 14) | ((n & 8) << 21);
        i += 1;
    }
    table
};

#[inline]
#[target_feature(enable = "avx512f")]
fn load(values: &[u32; 16]) -> __m512i {
    // SAFETY: the array covers one complete register. No alignment required.
    unsafe { _mm512_loadu_si512(values.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "avx512f")]
fn store(values: &mut [i32; 16], data: __m512i) {
    // SAFETY: the destination is an exclusive complete register.
    unsafe { _mm512_storeu_si512(values.as_mut_ptr().cast(), data) }
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw")]
fn window(bytes: &[u8]) -> (__m512i, __m512i) {
    // SAFETY: full loads have 64 bytes each. For a short last chunk only
    // the low bytes.len() mask bits are set. No extra sentinel is required.
    unsafe {
        let Some((lo, rest)) = bytes.split_first_chunk::<64>() else {
            let mask = (1_u64 << bytes.len()) - 1;
            return (
                _mm512_maskz_loadu_epi8(mask, bytes.as_ptr().cast()),
                _mm512_setzero_si512(),
            );
        };
        let high = if let Some(hi) = rest.first_chunk::<64>() {
            _mm512_loadu_si512(hi.as_ptr().cast())
        } else {
            let mask = (1_u64 << rest.len()) - 1;
            _mm512_maskz_loadu_epi8(mask, rest.as_ptr().cast())
        };
        (_mm512_loadu_si512(lo.as_ptr().cast()), high)
    }
}

struct Plan {
    widths: __m512i,
    within: __m512i,
    embedded: u64,
    starts: __m512i,
}

// Return the inclusive bit count through each quad.
#[inline]
#[target_feature(enable = "avx512f")]
fn scan(mut x: __m512i) -> __m512i {
    let zero = _mm512_setzero_si512();
    x = _mm512_add_epi32(x, _mm512_alignr_epi32::<15>(x, zero));
    x = _mm512_add_epi32(x, _mm512_alignr_epi32::<14>(x, zero));
    x = _mm512_add_epi32(x, _mm512_alignr_epi32::<12>(x, zero));
    _mm512_add_epi32(x, _mm512_alignr_epi32::<8>(x, zero))
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vpopcntdq")]
fn plan(
    descriptors: __m512i,
    kappa: __m512i,
    offset: usize,
    max_u: u8,
) -> Option<(Plan, usize, usize)> {
    let one = _mm512_set1_epi32(1);
    let nibble = _mm512_set1_epi32(15);
    let significant = _mm512_and_si512(_mm512_srli_epi32::<4>(descriptors), nibble);
    let embedded = _mm512_and_si512(_mm512_srli_epi32::<8>(descriptors), nibble);
    let reduced = _mm512_and_si512(_mm512_srli_epi32::<12>(descriptors), nibble);
    let base = _mm512_srli_epi32::<16>(descriptors);
    let multiple = _mm512_cmpgt_epi32_mask(_mm512_popcnt_epi32(significant), one);
    let u = _mm512_mask_add_epi32(base, multiple, base, kappa);

    // Refuse an absent or excessive bound, inconsistent flags and any
    // reduction leaving a significant slot without a sign.
    if _mm512_cmpgt_epi32_mask(u, _mm512_set1_epi32(i32::from(max_u)))
        | _mm512_cmpeq_epi32_mask(base, _mm512_setzero_si512())
        | _mm512_test_epi32_mask(reduced, _mm512_andnot_si512(significant, nibble))
        | _mm512_test_epi32_mask(embedded, _mm512_andnot_si512(reduced, nibble))
        | (_mm512_cmpeq_epi32_mask(u, one) & _mm512_test_epi32_mask(reduced, nibble))
        != 0
    {
        return None;
    }
    let expand = load(&EXPAND);
    let widths = _mm512_sub_epi32(
        _mm512_mullo_epi32(u, _mm512_permutexvar_epi32(significant, expand)),
        _mm512_permutexvar_epi32(reduced, expand),
    );
    let embedded = _mm512_movepi8_mask(_mm512_slli_epi32::<7>(_mm512_permutexvar_epi32(
        embedded, expand,
    )));
    // The four widths sum to at most 124. Multiplication therefore
    // computes their inclusive prefix sums without carrying between bytes.
    let ends = _mm512_mullo_epi32(widths, _mm512_set1_epi32(0x0101_0101));
    let within = _mm512_slli_epi32::<8>(ends);
    let totals = scan(_mm512_srli_epi32::<24>(ends));
    let starts = _mm512_alignr_epi32::<15>(totals, _mm512_setzero_si512());
    let mid = _mm_extract_epi32::<3>(_mm512_extracti32x4_epi32::<1>(totals)) as usize;
    let end = _mm_extract_epi32::<3>(_mm512_extracti32x4_epi32::<3>(totals)) as usize;
    Some((
        Plan {
            widths,
            within,
            embedded,
            starts: _mm512_add_epi32(starts, _mm512_set1_epi32(offset as i32)),
        },
        offset + mid,
        offset + end,
    ))
}

struct Scale {
    plane: __m128i,
    halve: __m128i,
}

// Extract four quads from one of the two halves of a 32-sample window.
// I selects 16 widths and offsets from the 64 packed sample descriptors.
#[inline]
#[target_feature(enable = "avx512f,avx512vbmi2")]
fn samples<const I: i32>(
    plan: &Plan,
    source: (__m512i, __m512i),
    origin: __m512i,
    scale: &Scale,
    peak: &mut __m512i,
) -> (__m512i, __m512i) {
    let widths = _mm512_cvtepu8_epi32(_mm512_extracti32x4_epi32::<I>(plan.widths));
    let within = _mm512_cvtepu8_epi32(_mm512_extracti32x4_epi32::<I>(plan.within));
    let quads = _mm512_add_epi32(
        _mm512_set1_epi32(4 * I),
        _mm512_setr_epi32(0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3),
    );
    let starts = _mm512_permutexvar_epi32(quads, plan.starts);
    let bits = _mm512_add_epi32(_mm512_sub_epi32(starts, origin), within);
    let words = _mm512_srli_epi32::<5>(bits);
    let one = _mm512_set1_epi32(1);
    let low = _mm512_permutex2var_epi32(source.0, words, source.1);
    let high = _mm512_permutex2var_epi32(source.0, _mm512_add_epi32(words, one), source.1);
    // Each lane takes at most 31 bits. The double shift takes the low
    // five bits of its count, including the case of a word-aligned start.
    let extracted = _mm512_shrdv_epi32(low, high, bits);
    let above = _mm512_sllv_epi32(one, widths);
    let negative = _mm512_test_epi32_mask(extracted, one);
    let present = _mm512_cmpneq_epi32_mask(widths, _mm512_setzero_si512());
    let embedded = (plan.embedded >> (I * 16)) as u16;
    // Force the predictor's low bit before applying the field mask.
    // An absent slot has a zero mask, so its prediction and output stay
    // zero regardless of the bit at the start of the following field.
    let explicit = _mm512_and_si512(
        _mm512_or_si512(extracted, one),
        _mm512_sub_epi32(above, one),
    );
    let predictor = _mm512_mask_or_epi32(explicit, embedded, explicit, above);
    let centred = _mm512_mask_add_epi32(predictor, present, predictor, _mm512_set1_epi32(2));
    *peak = _mm512_max_epu32(*peak, centred);
    let magnitude = _mm512_srl_epi32(_mm512_sll_epi32(centred, scale.plane), scale.halve);
    let signed = _mm512_mask_sub_epi32(magnitude, negative, _mm512_setzero_si512(), magnitude);
    (signed, predictor)
}

#[inline]
#[target_feature(enable = "avx512f")]
fn even() -> __m512i {
    _mm512_setr_epi32(0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30)
}

#[inline]
#[target_feature(enable = "avx512f")]
fn odd() -> __m512i {
    _mm512_setr_epi32(1, 3, 5, 7, 9, 11, 13, 15, 17, 19, 21, 23, 25, 27, 29, 31)
}

#[inline]
#[target_feature(enable = "avx512f,avx512bw,avx512vbmi2")]
fn columns<const A: i32, const B: i32>(
    plan: &Plan,
    packed: &[u8],
    range: core::ops::Range<usize>,
    scale: &Scale,
    peak: &mut __m512i,
    top: &mut [i32; 16],
    bottom: &mut [i32; 16],
) -> __m512i {
    if range.is_empty() {
        *top = [0; 16];
        *bottom = [0; 16];
        return _mm512_setzero_si512();
    }
    // A window starts at the byte containing its first bit and needs
    // at most 7 + 32 * 31 bits, which fit in two registers.
    let byte = range.start / 8;
    let source = window(&packed[byte..]);
    let origin = _mm512_set1_epi32((byte * 8) as i32);
    let (a, left) = samples::<A>(plan, source, origin, scale, peak);
    let (b, right) = samples::<B>(plan, source, origin, scale, peak);
    store(top, _mm512_permutex2var_epi32(a, even(), b));
    store(bottom, _mm512_permutex2var_epi32(a, odd(), b));
    _mm512_permutex2var_epi32(left, odd(), right)
}

#[inline]
#[target_feature(enable = "avx512f,avx512cd")]
fn predictors(west: __m512i, east: __m512i, kappa: &mut [u32; 16], contexts: &mut [u8; 16]) {
    let zero = _mm512_setzero_si512();
    let low = _mm512_maskz_set1_epi32(_mm512_cmpneq_epi32_mask(west, zero), 1);
    let high = _mm512_maskz_set1_epi32(_mm512_cmpneq_epi32_mask(east, zero), 4);
    let context = _mm512_cvtepi32_epi8(_mm512_or_si512(low, high));
    // Store the amount to add for quads with at least two significant slots.
    let neighbours = _mm512_or_si512(_mm512_or_si512(west, east), _mm512_set1_epi32(2));
    let adjustment = _mm512_sub_epi32(_mm512_set1_epi32(30), _mm512_lzcnt_epi32(neighbours));
    // SAFETY: both output arrays cover the entire unaligned stores.
    unsafe {
        _mm_storeu_si128(contexts.as_mut_ptr().cast(), context);
        _mm512_storeu_si512(kappa.as_mut_ptr().cast(), adjustment);
    }
}

#[target_feature(enable = "avx512f,avx512bw,avx512cd,avx512vpopcntdq,avx512vbmi2")]
fn row(state: &mut Rows<'_>, plans: &[u32; 32], output: &mut [i32; 128]) -> Option<()> {
    kernel_hit!("ht_rows_avx512");
    let scale = Scale {
        plane: _mm_cvtsi32_si128(i32::from(state.plane)),
        halve: _mm_cvtsi32_si128(i32::from(state.halve)),
    };
    let zero = _mm512_setzero_si512();
    let mut peak = load(&state.peak);
    let (top, bottom) = output.split_at_mut(64);
    let top = top.as_chunks_mut::<16>().0;
    let bottom = bottom.as_chunks_mut::<16>().0;
    let mut sides = [(zero, zero); 2];
    for (i, descriptors) in plans.as_chunks::<16>().0.iter().enumerate() {
        let descriptors = load(descriptors);
        // A run of suppressed events has no fields or predictor state.
        // Skip both windows, including all bound and offset arithmetic.
        if _mm512_cmpeq_epi32_mask(descriptors, _mm512_set1_epi32(1 << 16)) == u16::MAX {
            top[2 * i..2 * i + 2].fill([0; 16]);
            bottom[2 * i..2 * i + 2].fill([0; 16]);
            continue;
        }
        let offset = state.offset;
        let (plan, mid, end) = plan(descriptors, load(&state.kappa[i]), offset, state.max_u)?;
        if end >= state.limit {
            return None;
        }
        let left = columns::<0, 1>(
            &plan,
            state.packed,
            offset..mid,
            &scale,
            &mut peak,
            &mut top[2 * i],
            &mut bottom[2 * i],
        );
        let right = columns::<2, 3>(
            &plan,
            state.packed,
            mid..end,
            &scale,
            &mut peak,
            &mut top[2 * i + 1],
            &mut bottom[2 * i + 1],
        );
        state.offset = end;
        sides[i] = (
            _mm512_permutex2var_epi32(left, even(), right),
            _mm512_permutex2var_epi32(left, odd(), right),
        );
    }
    let [(l0, r0), (l1, r1)] = sides;
    // Each quad straddles two boundaries. A boundary joins the right
    // predictor of its left quad to the left predictor of its right quad.
    let west = _mm512_or_si512(l0, _mm512_alignr_epi32::<15>(r0, zero));
    let middle = _mm512_or_si512(l1, _mm512_alignr_epi32::<15>(r1, r0));
    let east = _mm512_or_si512(r1, _mm512_alignr_epi32::<1>(zero, l1));
    let [c0, c1] = state.contexts.as_chunks_mut::<16>().0 else {
        unreachable!()
    };
    predictors(
        west,
        _mm512_alignr_epi32::<1>(middle, west),
        &mut state.kappa[0],
        c0,
    );
    predictors(middle, east, &mut state.kappa[1], c1);
    // SAFETY: the peak array holds all 16 lanes.
    unsafe { _mm512_storeu_si512(state.peak.as_mut_ptr().cast(), peak) };
    Some(())
}

#[cfg(test)]
mod tests;
