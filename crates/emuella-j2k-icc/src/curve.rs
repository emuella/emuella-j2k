//! One-dimensional curves: curveType (ICC.1:2010 10.5) and
//! parametricCurveType (10.16), whose function type 4 is read from
//! ICC.1:2022 10.18 (PDF page 85) instead.

use alloc::vec::Vec;

use crate::element::{fixed_value, s15_fixed16_at, type_signature, u16_at, u32_at};
use crate::error::{Error, Result, UnsupportedFeature, malformed, truncated, unsupported};
use crate::math::{clip_unit, power};

/// A curve with domain and range 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve(Kind);

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    /// curveType without entries.
    Identity,
    /// curveType with one entry, the exponent.
    Gamma(f64),
    /// curveType with two or more entries, uniformly spaced over the domain.
    Table(Vec<u16>),
    Parametric(Parametric),
}

/// A parametricCurveType function. At and above `threshold` it is
/// `(a X + b)^g + power_offset`; below, it is `slope X + linear_offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Parametric {
    g: f64,
    a: f64,
    b: f64,
    threshold: Threshold,
    power_offset: f64,
    slope: f64,
    linear_offset: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Threshold {
    /// `X >= -b/a`, which with a positive `a` is where `a X + b >= 0`.
    BaseNonNegative,
    /// `X >= d`.
    At(f64),
}

impl Curve {
    pub(crate) const IDENTITY: Self = Self(Kind::Identity);

    /// Read a whole curveType or parametricCurveType element.
    ///
    /// # Errors
    ///
    /// Any [`Error`] except [`Error::MissingTag`].
    pub fn parse(element: &[u8]) -> Result<Self> {
        let (curve, length) = Self::read(element)?;
        if length != element.len() {
            return Err(malformed("a curve element is longer than its contents"));
        }
        Ok(curve)
    }

    /// The curve at the start of `bytes`, and its length in bytes.
    pub(crate) fn read(bytes: &[u8]) -> Result<(Self, usize)> {
        let (kind, length) = match &type_signature(bytes)? {
            b"curv" => sampled(bytes)?,
            b"para" => parametric(bytes)?,
            _ => {
                return Err(malformed(
                    "a curve is neither curveType nor parametricCurveType",
                ));
            }
        };
        Ok((Self(kind), length))
    }

    /// A sampled curve of `entries`, of which there are at least two.
    pub(crate) fn table(entries: impl ExactSizeIterator<Item = u16>) -> Result<Self> {
        table(entries).map(Self)
    }

    /// The curve's value at `x`. Both `x` and the value are clipped to 0 to
    /// 1, and a NaN `x` is taken as 0.
    #[must_use]
    pub fn evaluate(&self, x: f64) -> f64 {
        let x = clip_unit(x);
        clip_unit(match &self.0 {
            Kind::Identity => x,
            Kind::Gamma(gamma) => power(x, *gamma),
            Kind::Table(entries) => interpolate(entries, x),
            Kind::Parametric(function) => function.evaluate(x),
        })
    }
}

impl Parametric {
    fn evaluate(&self, x: f64) -> f64 {
        // At and above the threshold the base is not negative even after
        // rounding: the checks of `parametric` make it so exactly, and `b` is
        // a representable number.
        let base = self.a * x + self.b;
        let above = match self.threshold {
            Threshold::BaseNonNegative => base >= 0.0,
            Threshold::At(d) => x >= d,
        };
        if above {
            power(base, self.g) + self.power_offset
        } else {
            self.slope * x + self.linear_offset
        }
    }
}

/// Linear interpolation among two or more entries, for `x` in 0 to 1.
fn interpolate(entries: &[u16], x: f64) -> f64 {
    let last = entries.len() - 1;
    let position = x * last as f64;
    // The position is non-negative, so truncation floors it.
    let index = (position as usize).min(last);
    let low = f64::from(entries[index]);
    let high = f64::from(entries[(index + 1).min(last)]);
    (low + (position - index as f64) * (high - low)) / 65535.0
}

/// A curveType element's curve and length in bytes.
fn sampled(element: &[u8]) -> Result<(Kind, usize)> {
    const ENTRIES: usize = 12;
    let short = || truncated("a curveType element ends within its entries");
    let count = u32_at(element, 8).ok_or_else(short)?;
    let end = usize::try_from(count)
        .ok()
        .and_then(|count| count.checked_mul(2))
        .and_then(|length| length.checked_add(ENTRIES))
        .ok_or_else(short)?;
    // The entries are known to be present before storage is reserved.
    let (entries, _) = element
        .get(ENTRIES..end)
        .ok_or_else(short)?
        .as_chunks::<2>();
    let kind = match entries {
        [] => Kind::Identity,
        // A u8Fixed8Number (4.9).
        [gamma] => Kind::Gamma(f64::from(u16::from_be_bytes(*gamma)) / 256.0),
        _ => table(entries.iter().map(|entry| u16::from_be_bytes(*entry)))?,
    };
    Ok((kind, end))
}

fn table(entries: impl ExactSizeIterator<Item = u16>) -> Result<Kind> {
    let mut table = Vec::new();
    table
        .try_reserve_exact(entries.len())
        .map_err(|_| Error::OutOfMemory)?;
    table.extend(entries);
    Ok(Kind::Table(table))
}

/// A parametricCurveType element's curve and length in bytes (Tables 64 and
/// 65, and Table 68 of ICC.1:2022 for function type 4).
fn parametric(element: &[u8]) -> Result<(Kind, usize)> {
    const PARAMETERS: usize = 12;
    let short = || truncated("a parametricCurveType element ends within its parameters");
    let function = u16_at(element, 8).ok_or_else(short)?;
    if u16_at(element, 10).ok_or_else(short)? != 0 {
        return Err(malformed(
            "a parametricCurveType element's reserved bytes 10 and 11 are not zero",
        ));
    }
    let count = match function {
        0 => 1,
        1 => 3,
        2 => 4,
        3 => 5,
        4 => 7,
        _ => {
            return Err(unsupported(
                UnsupportedFeature::CurveFunction,
                "the parametric function type is not 0 to 4",
            ));
        }
    };
    let mut units = [0_i32; 7];
    for (index, parameter) in units[..count].iter_mut().enumerate() {
        *parameter = s15_fixed16_at(element, PARAMETERS + 4 * index).ok_or_else(short)?;
    }
    let [g, a, b, c, d, e, f] = units;
    // The note to 10.16 leaves these curves undefined. The last comparison is
    // d < -b/a multiplied by a positive a, exactly, in units of 2^-32.
    if g <= 0
        || (function != 0 && a <= 0)
        || (function >= 3 && i64::from(a) * i64::from(d) + (i64::from(b) << 16) < 0)
    {
        return Err(malformed(
            "a parametric curve's parameters leave it undefined",
        ));
    }
    let [g, a, b, c, d, e, f] = [g, a, b, c, d, e, f].map(fixed_value);
    let mut curve = Parametric {
        g,
        a,
        b,
        threshold: Threshold::BaseNonNegative,
        power_offset: 0.0,
        slope: 0.0,
        linear_offset: 0.0,
    };
    match function {
        0 => curve.a = 1.0,
        2 => {
            curve.power_offset = c;
            curve.linear_offset = c;
        }
        // Function type 3 leaves e and f at zero.
        3 | 4 => {
            curve.threshold = Threshold::At(d);
            curve.power_offset = e;
            curve.slope = c;
            curve.linear_offset = f;
        }
        _ => {}
    }
    Ok((Kind::Parametric(curve), PARAMETERS + 4 * count))
}
