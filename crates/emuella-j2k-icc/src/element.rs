//! Basic numbers (ICC.1:2010 clause 4) and the common start of a tagged
//! element (clause 10).

use crate::error::{Result, malformed, truncated};

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let field = bytes.get(at..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes(*field))
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*field))
}

/// An s15Fixed16Number (4.6) as its signed count of 1/65536.
pub(crate) fn s15_fixed16_at(bytes: &[u8], at: usize) -> Option<i32> {
    u32_at(bytes, at).map(|word| word as i32)
}

/// The exact value of an s15Fixed16Number.
pub(crate) fn fixed_value(units: i32) -> f64 {
    f64::from(units) / 65536.0
}

/// An XYZNumber (4.14).
pub(crate) fn xyz_number_at(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    let field = bytes.get(at..)?.first_chunk::<12>()?;
    let mut value = [0.0; 3];
    for (index, component) in value.iter_mut().enumerate() {
        *component = fixed_value(s15_fixed16_at(field, 4 * index)?);
    }
    Some(value)
}

/// The type signature of an element, whose next four bytes are reserved and
/// zero in every tag type of clause 10.
pub(crate) fn type_signature(element: &[u8]) -> Result<[u8; 4]> {
    let start = element
        .first_chunk::<8>()
        .ok_or_else(|| truncated("a tagged element ends within its type signature"))?;
    let [a, b, c, d, reserved @ ..] = *start;
    if reserved != [0; 4] {
        return Err(malformed(
            "a tagged element's reserved bytes 4 to 7 are not zero",
        ));
    }
    Ok([a, b, c, d])
}

/// The one XYZNumber of an XYZType element (10.29) that holds a matrix column
/// or the media white point.
///
/// ICC.1:2010 10.29 requires tristimulus values to be non-negative. A matrix
/// column may have negative ones all the same: ICC.1:2022 10.31 (PDF page 93)
/// has no such rule, and its foreword (PDF page 4) says that PCSXYZ values can
/// be negative.
pub(crate) fn xyz_element(element: &[u8]) -> Result<[f64; 3]> {
    if type_signature(element)? != *b"XYZ " {
        return Err(malformed(
            "a matrix column or white point tag is not of XYZType",
        ));
    }
    let value = xyz_number_at(element, 8)
        .ok_or_else(|| truncated("an XYZType element ends within its first value"))?;
    if element.len() != 20 {
        return Err(malformed(
            "a matrix column or white point tag does not hold exactly one XYZNumber",
        ));
    }
    Ok(value)
}
