//! Hand-built ICC.1:2010 elements and result checks shared by the tests.

// Each test crate includes this module and uses only some of it.
#![allow(dead_code)]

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

pub fn xyz(value: [f64; 3]) -> Vec<u8> {
    let mut element = b"XYZ \0\0\0\0".to_vec();
    element.extend(value.iter().flat_map(|component| fixed(*component)));
    element
}

/// A version 4.3 profile holding `tags` in order, each padded to four bytes.
pub fn profile(
    class: &[u8; 4],
    space: &[u8; 4],
    pcs: &[u8; 4],
    tags: &[(&[u8; 4], Vec<u8>)],
) -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[8..10].copy_from_slice(&[4, 0x30]);
    bytes[12..16].copy_from_slice(class);
    bytes[16..20].copy_from_slice(space);
    bytes[20..24].copy_from_slice(pcs);
    bytes[36..40].copy_from_slice(b"acsp");
    for (index, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
        bytes[68 + 4 * index..72 + 4 * index].copy_from_slice(&fixed(value));
    }
    bytes.extend((tags.len() as u32).to_be_bytes());
    let mut offset = 132 + 12 * tags.len();
    for (signature, element) in tags {
        bytes.extend(*signature);
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((element.len() as u32).to_be_bytes());
        offset += element.len().next_multiple_of(4);
    }
    for (_, element) in tags {
        bytes.extend(element);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    let size = bytes.len() as u32;
    bytes[..4].copy_from_slice(&size.to_be_bytes());
    bytes
}

const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// The first 48 bytes of a lut8Type or lut16Type element.
fn multi_function(signature: &[u8; 4], inputs: usize, outputs: usize, size: u8) -> Vec<u8> {
    let mut element = signature.to_vec();
    element.extend([0, 0, 0, 0, inputs as u8, outputs as u8, size, 0]);
    element.extend(IDENTITY.iter().flat_map(|entry| fixed(*entry)));
    element
}

pub fn words(values: &[u16]) -> impl Iterator<Item = u8> {
    values.iter().flat_map(|value| value.to_be_bytes())
}

pub fn lut16<const N: usize>(
    size: u8,
    input: &[&[u16]],
    grid: &[u16],
    output: [&[u16]; N],
) -> Vec<u8> {
    let mut element = multi_function(b"mft2", input.len(), N, size);
    element.extend(words(&[input[0].len() as u16, output[0].len() as u16]));
    for table in input {
        element.extend(words(table));
    }
    element.extend(words(grid));
    for table in output {
        element.extend(words(table));
    }
    element
}

pub fn lut8<const N: usize>(
    size: u8,
    input: &[[u8; 256]],
    grid: &[u8],
    output: [[u8; 256]; N],
) -> Vec<u8> {
    let mut element = multi_function(b"mft1", input.len(), N, size);
    element.extend(input.concat());
    element.extend(grid);
    element.extend(output.concat());
    element
}

/// The parts of a lutAToBType or lutBToAType element, already encoded.
#[derive(Clone, Default)]
pub struct Parts {
    pub b: Vec<Vec<u8>>,
    pub matrix: Vec<u8>,
    pub m: Vec<Vec<u8>>,
    pub clut: Vec<u8>,
    pub a: Vec<Vec<u8>>,
}

impl Parts {
    /// The parts as a lutBToAType element of four outputs.
    pub fn to_cmyk(&self) -> Vec<u8> {
        let mut element = self.element(3);
        element[..4].copy_from_slice(b"mBA ");
        element[9] = 4;
        element
    }

    /// The lutAToBType element, with an offset of zero for each empty part.
    pub fn element(&self, inputs: usize) -> Vec<u8> {
        let mut element = b"mAB \0\0\0\0".to_vec();
        element.extend([inputs as u8, 3, 0, 0]);
        element.resize(32, 0);
        // Padding goes before each item that needs it, so none ends the element.
        let curves = |curves: &[Vec<u8>]| {
            curves.iter().fold(Vec::<u8>::new(), |mut bytes, curve| {
                bytes.resize(bytes.len().next_multiple_of(4), 0);
                bytes.extend(curve);
                bytes
            })
        };
        let parts = [
            curves(&self.b),
            self.matrix.clone(),
            curves(&self.m),
            self.clut.clone(),
            curves(&self.a),
        ];
        for (index, part) in parts.iter().enumerate() {
            if !part.is_empty() {
                element.resize(element.len().next_multiple_of(4), 0);
                let offset = element.len() as u32;
                element[12 + 4 * index..16 + 4 * index].copy_from_slice(&offset.to_be_bytes());
                element.extend(part);
            }
        }
        element
    }
}

pub fn clut(sizes: &[u8], width: u8, values: &[u8]) -> Vec<u8> {
    let mut clut = sizes.to_vec();
    clut.resize(16, 0);
    clut.extend([width, 0, 0, 0]);
    clut.extend(values);
    clut
}

pub fn matrix(entries: [f64; 12]) -> Vec<u8> {
    entries.iter().flat_map(|entry| fixed(*entry)).collect()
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
