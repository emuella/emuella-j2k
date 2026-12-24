//! Elementary functions built from basic IEEE 754 operations, so that results
//! do not depend on a platform's mathematics library.
//!
//! The module is public so that `emuella-j2k-core` renders restricted profiles
//! with the same functions. It is hidden from the documentation because it is
//! not part of this package's interface.

/// `value` clipped to 0 to 1, with NaN taken as 0.
#[must_use]
pub fn clip_unit(value: f64) -> f64 {
    // Also maps NaN to zero.
    if value >= 1.0 {
        1.0
    } else if value > 0.0 {
        value
    } else {
        0.0
    }
}

/// `x` raised to `y` for non-negative `x`, with zero to a positive power
/// zero. The same arithmetic serves every build and target, with or without
/// `std`, so rendered samples do not depend on a platform's mathematics
/// library; its relative error is a few units in the last place, far below
/// the resolution of any output precision.
#[must_use]
pub fn power(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        1.0
    } else if x > 0.0 {
        exponential(y * logarithm(x))
    } else {
        0.0
    }
}

/// ISO/IEC 15444-1:2024 Equation J-8, the sRGB encoding of a linear value,
/// which is clipped to 0 to 1 first.
#[must_use]
pub fn encode_srgb(linear: f64) -> f64 {
    let linear = clip_unit(linear);
    if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * power(linear, 1.0 / 2.4) - 0.055
    }
}

/// The natural logarithm of a positive finite `x`.
#[must_use]
pub fn logarithm(x: f64) -> f64 {
    let mut bits = x.to_bits();
    let mut exponent = 0_i64;
    if bits >> 52 == 0 {
        // Normalise a subnormal value.
        bits = (x * f64::from_bits(((1023 + 54) as u64) << 52)).to_bits();
        exponent -= 54;
    }
    exponent += ((bits >> 52) & 0x7ff) as i64 - 1023;
    let mut mantissa = f64::from_bits((bits & ((1_u64 << 52) - 1)) | (1023_u64 << 52));
    if mantissa > core::f64::consts::SQRT_2 {
        mantissa /= 2.0;
        exponent += 1;
    }
    // ln(m) = 2 atanh(s) with s = (m - 1) / (m + 1), |s| < 0.172.
    let s = (mantissa - 1.0) / (mantissa + 1.0);
    let square = s * s;
    let mut term = s;
    let mut sum = 0.0;
    for odd in (1..=31).step_by(2) {
        sum += term / f64::from(odd);
        term *= square;
    }
    2.0 * sum + exponent as f64 * core::f64::consts::LN_2
}

/// `e` raised to `t`.
fn exponential(t: f64) -> f64 {
    if t < -745.0 {
        return 0.0;
    }
    if t > 709.0 {
        return f64::INFINITY;
    }
    // t = k ln 2 + r with |r| <= ln 2 / 2.
    let scaled = t / core::f64::consts::LN_2;
    let k = if scaled >= 0.0 {
        (scaled + 0.5) as i64
    } else {
        (scaled - 0.5) as i64
    };
    let r = t - k as f64 * core::f64::consts::LN_2;
    let mut term = 1.0;
    let mut sum = 1.0;
    for n in 1..=24 {
        term *= r / f64::from(n);
        sum += term;
    }
    let two_to = |power: i64| f64::from_bits(((power + 1023) as u64) << 52);
    if k < -1022 {
        sum * two_to(-1022) * two_to(k + 1022)
    } else {
        sum * two_to(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_matches_closed_forms() {
        assert_eq!(power(0.0, 2.2), 0.0);
        assert_eq!(power(1.0, 2.2), 1.0);
        assert_eq!(power(0.25, 0.0), 1.0);
        for (x, y, expected) in [
            (0.25, 0.5, 0.5),
            (2.0, 10.0, 1024.0),
            (0.5, 3.0, 0.125),
            (1e-300, 0.5, 1e-150),
        ] {
            let actual = power(x, y);
            assert!(((actual - expected) / expected).abs() < 1e-13, "{x}^{y}");
        }
        assert!((logarithm(core::f64::consts::E) - 1.0).abs() < 1e-15);
        // A subnormal argument.
        assert!(((logarithm(5e-324) / -744.440_071_921_381_3) - 1.0).abs() < 1e-14);
    }

    #[test]
    fn srgb_encoding_follows_its_two_pieces() {
        assert_eq!(encode_srgb(-1.0), 0.0);
        assert_eq!(encode_srgb(0.002), 12.92 * 0.002);
        assert!((encode_srgb(1.0) - 1.0).abs() < 1e-15);
        assert!((encode_srgb(0.5) - (1.055 * 0.5_f64.powf(1.0 / 2.4) - 0.055)).abs() < 1e-14);
        assert_eq!(encode_srgb(2.0), encode_srgb(1.0));
    }
}
