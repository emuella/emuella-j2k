//! Hand-built ICC.1:2010 elements and result checks shared by the tests.

use emuella_j2k_icc::Error;

/// An s15Fixed16Number (4.6).
pub fn fixed(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

pub fn curv(entries: &[u16]) -> Vec<u8> {
    let mut element = b"curv\0\0\0\0".to_vec();
    element.extend((entries.len() as u32).to_be_bytes());
    element.extend(entries.iter().flat_map(|entry| entry.to_be_bytes()));
    element
}

pub fn para(function: u16, parameters: &[f64]) -> Vec<u8> {
    let mut element = b"para\0\0\0\0".to_vec();
    element.extend(function.to_be_bytes());
    element.extend([0; 2]);
    element.extend(parameters.iter().flat_map(|value| fixed(*value)));
    element
}

#[track_caller]
pub fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-12,
        "{actual} is not {expected}"
    );
}

#[track_caller]
pub fn assert_components(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert_close(actual, expected);
    }
}

pub fn is_malformed<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Malformed { .. }))
}

pub fn is_truncated<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Truncated { .. }))
}
