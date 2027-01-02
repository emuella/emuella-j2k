//! Runtime-selected inverse 9/7 synthesis for complete low-first pairs.
//!
//! Horizontal synthesis consumes separate low and high bands and writes a
//! different row. Vertical synthesis expects those rows in spatial order.
//! Both work in groups of 16 samples without reading beyond an active row.

use core::arch::x86_64::*;

/// Scaling and lifting coefficients supplied by the transform crate.
#[derive(Clone, Copy)]
pub struct Lifting97 {
    pub scale_low: f32,
    pub scale_high: f32,
    pub delta: f32,
    pub gamma: f32,
    pub beta: f32,
    pub alpha: f32,
}

/// Proof of AVX-512F availability and the geometry shared by both passes.
#[derive(Clone, Copy)]
pub struct Synthesis {
    width: usize,
    stride: usize,
    required: usize,
}

impl Synthesis {
    /// Both bands need whole vectors across and at least two rows down.
    pub fn select(width: usize, height: usize, stride: usize) -> Option<Self> {
        if width == 0
            || !width.is_multiple_of(32)
            || stride < width
            || height < 4
            || !height.is_multiple_of(2)
            || !std::is_x86_feature_detected!("avx512f")
        {
            return None;
        }
        let required = (height - 1).checked_mul(stride)?.checked_add(width)?;
        Some(Self {
            width,
            stride,
            required,
        })
    }

    /// Returns `None` on short storage, without writing any samples.
    pub fn row97(self, input: &[f32], output: &mut [f32], factors: Lifting97) -> Option<()> {
        let input = input.get(..self.width)?;
        let output = output.get_mut(..self.width)?;
        // SAFETY: select checked AVX-512F. Both disjoint slices have
        // two non-empty, equal bands of whole vectors.
        unsafe { row97(input, output, factors) };
        Some(())
    }

    /// Returns whether all output samples are finite. Short storage returns
    /// `None` without writing any samples.
    pub fn columns97(self, plane: &mut [f32], factors: Lifting97) -> Option<bool> {
        let plane = plane.get_mut(..self.required)?;
        // SAFETY: select checked AVX-512F and the complete strided extent.
        Some(unsafe { columns97(self, plane, factors) })
    }
}

#[inline]
#[target_feature(enable = "avx512f")]
fn lift(value: __m512, factor: f32, left: __m512, right: __m512) -> __m512 {
    // Keep every rounding point of the scalar expression.
    let delta = _mm512_mul_ps(_mm512_set1_ps(-factor), _mm512_add_ps(left, right));
    _mm512_add_ps(value, delta)
}

#[inline]
#[target_feature(enable = "avx512f")]
fn before(previous: __m512, current: __m512) -> __m512 {
    _mm512_castsi512_ps(_mm512_alignr_epi32::<15>(
        _mm512_castps_si512(current),
        _mm512_castps_si512(previous),
    ))
}

#[inline]
#[target_feature(enable = "avx512f")]
fn after(current: __m512, next: __m512) -> __m512 {
    _mm512_castsi512_ps(_mm512_alignr_epi32::<1>(
        _mm512_castps_si512(next),
        _mm512_castps_si512(current),
    ))
}

#[inline]
#[target_feature(enable = "avx512f")]
fn finish97(dst: &mut [f32; 32], low: __m512, high: __m512, next: __m512, alpha: f32) {
    let high = lift(high, alpha, low, after(low, next));
    let head = _mm512_setr_epi32(0, 16, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 7, 23);
    let tail = _mm512_add_epi32(head, _mm512_set1_epi32(8));
    // SAFETY: each store covers one half of the destination array.
    unsafe {
        _mm512_storeu_ps(dst.as_mut_ptr(), _mm512_permutex2var_ps(low, head, high));
        _mm512_storeu_ps(
            dst.as_mut_ptr().add(16),
            _mm512_permutex2var_ps(low, tail, high),
        );
    }
}

#[inline]
#[target_feature(enable = "avx512f")]
fn scaled(src: &[f32; 16], scale: f32) -> __m512 {
    // SAFETY: the entire unaligned vector is in this array.
    _mm512_mul_ps(
        unsafe { _mm512_loadu_ps(src.as_ptr()) },
        _mm512_set1_ps(scale),
    )
}

#[target_feature(enable = "avx512f")]
fn row97(input: &[f32], output: &mut [f32], f: Lifting97) {
    let (low, high) = input.split_at(input.len() / 2);
    let (low, _) = low.as_chunks::<16>();
    let (high, _) = high.as_chunks::<16>();
    let (out, _) = output.as_chunks_mut::<32>();
    let mut h = scaled(&high[0], f.scale_high);
    let left = before(_mm512_permutexvar_ps(_mm512_setzero_si512(), h), h);
    let mut l = lift(scaled(&low[0], f.scale_low), f.delta, left, h);
    let mut previous_l = _mm512_setzero_ps();
    let mut previous_h = _mm512_setzero_ps();
    // The gamma lift needs the next delta result, and the alpha lift needs
    // the next beta result. Delay each by one vector instead of writing
    // intermediate bands and reading them back.
    for i in 0..low.len() {
        let (next_l, next_h) = if i + 1 == low.len() {
            (_mm512_permutexvar_ps(_mm512_set1_epi32(15), l), h)
        } else {
            let next_h = scaled(&high[i + 1], f.scale_high);
            (
                lift(
                    scaled(&low[i + 1], f.scale_low),
                    f.delta,
                    before(h, next_h),
                    next_h,
                ),
                next_h,
            )
        };
        let high = lift(h, f.gamma, l, after(l, next_l));
        if i == 0 {
            previous_h = _mm512_permutexvar_ps(_mm512_setzero_si512(), high);
        }
        let low = lift(l, f.beta, before(previous_h, high), high);
        if i != 0 {
            finish97(&mut out[i - 1], previous_l, previous_h, low, f.alpha);
        }
        (previous_l, previous_h) = (low, high);
        (l, h) = (next_l, next_h);
    }
    let right = _mm512_permutexvar_ps(_mm512_set1_epi32(15), previous_l);
    finish97(
        &mut out[low.len() - 1],
        previous_l,
        previous_h,
        right,
        f.alpha,
    );
}

#[inline]
#[target_feature(enable = "avx512f")]
fn read_float(src: &[f32; 16]) -> __m512 {
    // SAFETY: this array holds one unaligned vector.
    unsafe { _mm512_loadu_ps(src.as_ptr()) }
}

#[inline]
#[target_feature(enable = "avx512f")]
fn write_float(dst: &mut [f32; 16], value: __m512) {
    // SAFETY: this array holds one unaligned vector.
    unsafe { _mm512_storeu_ps(dst.as_mut_ptr(), value) };
}

#[inline]
#[target_feature(enable = "avx512f")]
fn non_finite(value: __m512) -> u16 {
    let exponent = _mm512_set1_epi32(0x7f80_0000);
    _mm512_cmpeq_epi32_mask(
        _mm512_and_si512(_mm512_castps_si512(value), exponent),
        exponent,
    )
}

// Four rows in spatial order. The older pair has completed the beta and
// gamma lifts, and the newer pair the delta lift and high scaling.
#[derive(Clone, Copy)]
struct Pending {
    beta: __m512,
    gamma: __m512,
    delta: __m512,
    high: __m512,
}

impl Pending {
    #[inline]
    #[target_feature(enable = "avx512f")]
    fn advance(self, low: &[f32; 16], high: &[f32; 16], f: Lifting97) -> (__m512, Self) {
        let high = scaled(high, f.scale_high);
        let delta = lift(scaled(low, f.scale_low), f.delta, self.high, high);
        let gamma = lift(self.high, f.gamma, self.delta, delta);
        let beta = lift(self.delta, f.beta, self.gamma, gamma);
        let alpha = lift(self.gamma, f.alpha, self.beta, beta);
        (
            alpha,
            Self {
                beta,
                gamma,
                delta,
                high,
            },
        )
    }
}

// Work across eight contiguous rows at a time. Completing two pairs in
// registers leaves the four partially lifted rows in their own positions
// for the following sweep. At most one sweep has just one incoming pair.
#[target_feature(enable = "avx512f")]
fn columns97(s: Synthesis, plane: &mut [f32], f: Lifting97) -> bool {
    let mut rows = plane
        .chunks_mut(s.stride)
        .map(|row| row[..s.width].as_chunks_mut::<16>().0);
    // Selection guarantees at least four rows and a whole number of pairs.
    let mut b = rows.next().unwrap();
    let mut g = rows.next().unwrap();
    let mut d = rows.next().unwrap();
    let mut h = rows.next().unwrap();
    let mut bad = 0;
    for i in 0..b.len() {
        let h0 = scaled(&g[i], f.scale_high);
        let h1 = scaled(&h[i], f.scale_high);
        let d0 = lift(scaled(&b[i], f.scale_low), f.delta, h0, h0);
        let d1 = lift(scaled(&d[i], f.scale_low), f.delta, h0, h1);
        let g0 = lift(h0, f.gamma, d0, d1);
        write_float(&mut b[i], lift(d0, f.beta, g0, g0));
        write_float(&mut g[i], g0);
        write_float(&mut d[i], d1);
        write_float(&mut h[i], h1);
    }
    while let Some(low) = rows.next() {
        let high = rows.next().unwrap();
        if let Some(low2) = rows.next() {
            let high2 = rows.next().unwrap();
            for i in 0..b.len() {
                let state = Pending {
                    beta: read_float(&b[i]),
                    gamma: read_float(&g[i]),
                    delta: read_float(&d[i]),
                    high: read_float(&h[i]),
                };
                let (alpha, next) = state.advance(&low[i], &high[i], f);
                let (alpha2, last) = next.advance(&low2[i], &high2[i], f);
                // The oldest beta is already in its final position.
                write_float(&mut g[i], alpha);
                write_float(&mut d[i], next.beta);
                write_float(&mut h[i], alpha2);
                bad |= non_finite(state.beta)
                    | non_finite(alpha)
                    | non_finite(next.beta)
                    | non_finite(alpha2);
                write_float(&mut low[i], last.beta);
                write_float(&mut high[i], last.gamma);
                write_float(&mut low2[i], last.delta);
                write_float(&mut high2[i], last.high);
            }
            (b, g, d, h) = (low, high, low2, high2);
        } else {
            for i in 0..b.len() {
                let state = Pending {
                    beta: read_float(&b[i]),
                    gamma: read_float(&g[i]),
                    delta: read_float(&d[i]),
                    high: read_float(&h[i]),
                };
                let (alpha, next) = state.advance(&low[i], &high[i], f);
                write_float(&mut g[i], alpha);
                bad |= non_finite(state.beta) | non_finite(alpha);
                write_float(&mut d[i], next.beta);
                write_float(&mut h[i], next.gamma);
                write_float(&mut low[i], next.delta);
                write_float(&mut high[i], next.high);
            }
            (b, g, d, h) = (d, h, low, high);
        }
    }
    for i in 0..b.len() {
        let beta = read_float(&b[i]);
        let gamma = read_float(&g[i]);
        let delta = read_float(&d[i]);
        let last_gamma = lift(read_float(&h[i]), f.gamma, delta, delta);
        let last_beta = lift(delta, f.beta, gamma, last_gamma);
        let alpha = lift(gamma, f.alpha, beta, last_beta);
        let last_alpha = lift(last_gamma, f.alpha, last_beta, last_beta);
        write_float(&mut g[i], alpha);
        write_float(&mut d[i], last_beta);
        write_float(&mut h[i], last_alpha);
        bad |=
            non_finite(beta) | non_finite(alpha) | non_finite(last_beta) | non_finite(last_alpha);
    }
    bad == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_requires_complete_vectors_and_pairs_with_a_representable_extent() {
        for (width, height, stride) in [
            (0, 4, 32),
            (31, 4, 32),
            (33, 4, 33),
            (32, 4, 31),
            (32, 2, 32),
            (32, 5, 32),
            (32, 4, usize::MAX),
            (32, 4, usize::MAX / 3),
        ] {
            assert!(Synthesis::select(width, height, stride).is_none());
        }
        let selected = Synthesis::select(32, 4, 35);
        assert_eq!(selected.is_some(), std::is_x86_feature_detected!("avx512f"));
        let Some(kernel) = selected else { return };
        let factors = Lifting97 {
            scale_low: 1.0,
            scale_high: 1.0,
            delta: 0.0,
            gamma: 0.0,
            beta: 0.0,
            alpha: 0.0,
        };
        let mut float = [2.0; 136];
        assert_eq!(kernel.row97(&[0.0; 31], &mut float, factors), None);
        assert_eq!(kernel.row97(&[0.0; 32], &mut float[..31], factors), None);
        assert_eq!(kernel.columns97(&mut float, factors), None);
        assert_eq!(float, [2.0; 136]);
    }
}
