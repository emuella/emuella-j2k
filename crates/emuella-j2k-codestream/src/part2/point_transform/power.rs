//! A power function of `f64` arithmetic alone, so that decoded samples do not
//! depend on the mathematical library of the platform.

use core::f64::consts::{LN_2, LOG2_E, SQRT_2};

/// `base` to the power `exponent`, for a positive `exponent` and a `base`
/// that is zero or a normal positive number.
///
/// The relative error is a few units in the last place for each binary order
/// of magnitude of the result.
pub(in crate::part2) fn power(base: f64, exponent: f64) -> f64 {
    if base == 0.0 {
        return 0.0;
    }
    exp2(exponent * log2(base))
}

fn log2(value: f64) -> f64 {
    const MANTISSA: u64 = (1 << 52) - 1;
    let bits = value.to_bits();
    let mut scale = ((bits >> 52) & 0x7ff) as i32 - 1023;
    let mut mantissa = f64::from_bits(bits & MANTISSA | 1.0_f64.to_bits());
    if mantissa > SQRT_2 {
        mantissa /= 2.0;
        scale += 1;
    }
    // ln(m) = 2 artanh((m - 1) / (m + 1)), whose argument is below 0.172.
    let argument = (mantissa - 1.0) / (mantissa + 1.0);
    let square = argument * argument;
    let series = (0..12).rev().fold(0.0, |sum, term| {
        sum * square + 1.0 / f64::from(2 * term + 1)
    });
    f64::from(scale) + 2.0 * argument * series * LOG2_E
}

fn exp2(exponent: f64) -> f64 {
    if exponent >= 1023.0 {
        return f64::INFINITY;
    }
    if exponent <= -1021.0 {
        return 0.0;
    }
    let mut whole = exponent as i32;
    let mut part = exponent - f64::from(whole);
    if part > 0.5 {
        whole += 1;
        part -= 1.0;
    } else if part < -0.5 {
        whole -= 1;
        part += 1.0;
    }
    // The power series of the exponential function, whose argument is at most
    // 0.347.
    let argument = part * LN_2;
    let series = (1..=14)
        .rev()
        .fold(1.0, |sum, term| 1.0 + sum * argument / f64::from(term));
    series * f64::from_bits(((whole + 1023) as u64) << 52)
}
