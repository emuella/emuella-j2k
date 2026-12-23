//! Lookup-table elements, checked against values worked from the text of
//! ICC.1:2010 with hand-built tables.

use emuella_j2k_icc::{Error, Lut, LutType, UnsupportedFeature};
use support::{assert_components, curv, fixed, is_malformed, is_truncated, para};

mod support;

/// One fifth of 65535, so that small whole multiples are exact tenths.
const FIFTH: u16 = 13107;

const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// The first 48 bytes of a lut8Type or lut16Type element.
fn multi_function(signature: &[u8; 4], inputs: usize, size: u8) -> Vec<u8> {
    let mut element = signature.to_vec();
    element.extend([0, 0, 0, 0, inputs as u8, 3, size, 0]);
    element.extend(IDENTITY.iter().flat_map(|entry| fixed(*entry)));
    element
}

fn words(values: &[u16]) -> impl Iterator<Item = u8> {
    values.iter().flat_map(|value| value.to_be_bytes())
}

fn lut16(size: u8, input: &[&[u16]], grid: &[u16], output: [&[u16]; 3]) -> Vec<u8> {
    let mut element = multi_function(b"mft2", input.len(), size);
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

fn lut8(size: u8, input: &[[u8; 256]], grid: &[u8], output: [[u8; 256]; 3]) -> Vec<u8> {
    let mut element = multi_function(b"mft1", input.len(), size);
    element.extend(input.concat());
    element.extend(grid);
    element.extend(output.concat());
    element
}

/// The parts of a lutAToBType element, already encoded.
#[derive(Clone, Default)]
struct Parts {
    b: Vec<Vec<u8>>,
    matrix: Vec<u8>,
    m: Vec<Vec<u8>>,
    clut: Vec<u8>,
    a: Vec<Vec<u8>>,
}

impl Parts {
    /// The element, with an offset of zero for each empty part.
    fn element(&self, inputs: usize) -> Vec<u8> {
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

fn clut(sizes: &[u8], width: u8, values: &[u8]) -> Vec<u8> {
    let mut clut = sizes.to_vec();
    clut.resize(16, 0);
    clut.extend([width, 0, 0, 0]);
    clut.extend(values);
    clut
}

fn matrix(entries: [f64; 12]) -> Vec<u8> {
    entries.iter().flat_map(|entry| fixed(*entry)).collect()
}

/// Every part of a lutAToBType, with one input.
fn all_parts() -> Parts {
    Parts {
        b: vec![curv(&[]), para(0, &[2.0]), curv(&[0xFFFF, 0])],
        matrix: matrix([
            0.5, 0.25, 0.0, 0.0, 1.0, -0.5, 2.0, 0.0, 0.0, 0.125, 0.0, -0.25,
        ]),
        m: vec![curv(&[0x0200]), curv(&[]), curv(&[0xFFFF, 0])],
        clut: clut(&[2], 1, &[0, 255, 0, 255, 0, 255]),
        a: vec![curv(&[0, 0xFFFF, 0])],
    }
}

#[track_caller]
fn assert_values(element: &[u8], device: &[f64], expected: [f64; 3]) {
    let lut = Lut::parse(element).expect("the lookup table is valid");
    let actual = lut.evaluate(device).expect("the device values fit");
    assert_components(actual, expected);
}

/// Three grid points along each of two channels, in fifths of the range. The
/// second and third outputs depend on one channel each.
const SQUARE: [[u8; 3]; 9] = [
    [0, 0, 5],
    [1, 2, 5],
    [2, 5, 5],
    [3, 0, 1],
    [5, 2, 1],
    [0, 5, 1],
    [4, 0, 0],
    [1, 2, 0],
    [5, 5, 0],
];

/// 10.8: the first channel varies least rapidly.
#[test]
fn a_grid_is_exact_at_its_points_and_linear_between_them() {
    let grid: Vec<u16> = SQUARE
        .iter()
        .flatten()
        .map(|value| u16::from(*value) * FIFTH)
        .collect();
    let line: &[u16] = &[0, 0xFFFF];
    let element = lut16(3, &[line; 2], &grid, [line; 3]);
    for (point, values) in SQUARE.iter().enumerate() {
        let device = [(point / 3) as f64 / 2.0, (point % 3) as f64 / 2.0];
        let expected = values.map(|value| f64::from(value) / 5.0);
        assert_values(&element, &device, expected);
    }
    for (device, expected) in [
        // Halfway along the first channel only: (1 + 5) / 2 fifths.
        ([0.25, 0.5], [0.6, 0.4, 0.6]),
        // The middle of a cell: (0 + 1 + 3 + 5) / 4 fifths.
        ([0.25, 0.25], [0.45, 0.2, 0.6]),
        // 3/4 and 1/4 of the way across the last cell. The second channel
        // gives 3.75 and 2 fifths, and the first 2.4375 between them.
        ([0.875, 0.625], [0.4875, 0.55, 0.05]),
        // Outside the domain, and not a number.
        ([-1.0, 7.0], [0.4, 1.0, 1.0]),
        ([f64::NAN, 0.5], [0.2, 0.4, 1.0]),
    ] {
        assert_values(&element, &device, expected);
    }
}

/// 10.8: each channel has its own table before and after the grid.
#[test]
fn a_lut16_applies_its_input_and_output_tables() {
    let input: [&[u16]; 2] = [&[0xFFFF, 0, 0], &[0, 2 * FIFTH, 0xFFFF]];
    // The first output is the first channel, the second the second.
    let grid = [0, 0, 1, 0, 5, 1, 5, 0, 1, 5, 5, 1].map(|value| value * FIFTH);
    let output: [&[u16]; 3] = [&[0xFFFF, 0], &[FIFTH, 3 * FIFTH], &[0, 0xFFFF]];
    let element = lut16(2, &input, &grid, output);
    for (device, expected) in [
        // The input tables give 0.5 and 0.7.
        ([0.25, 0.75], [0.5, 0.48, 0.2]),
        // They give 0 and 0.2.
        ([1.0, 0.25], [1.0, 0.28, 0.2]),
    ] {
        assert_values(&element, &device, expected);
    }
    assert_eq!(
        Lut::parse(&element).map(|lut| (lut.lut_type(), lut.inputs())),
        Ok((LutType::Lut16, 2))
    );
}

/// 10.9: 256 table entries, and bytes that are parts of 255.
#[test]
fn a_lut8_scales_bytes_and_interpolates_its_tables() {
    let line: [u8; 256] = std::array::from_fn(|entry| entry as u8);
    let reversed = line.map(|entry| 255 - entry);
    let step = line.map(|entry| if entry < 128 { 0 } else { 255 });
    let grid: Vec<u8> = SQUARE.iter().flatten().map(|value| value * 51).collect();
    let element = lut8(3, &[line, reversed], &grid, [line, reversed, line]);
    assert_values(&element, &[0.875, 0.375], [0.4875, 0.45, 0.05]);
    assert_values(&element, &[0.5, 1.0], [0.6, 1.0, 0.2]);
    assert_eq!(
        Lut::parse(&element).map(|lut| (lut.lut_type(), lut.inputs())),
        Ok((LutType::Lut8, 2))
    );

    let element = lut8(2, &[step], &[0, 0, 51, 255, 51, 51], [line, line, step]);
    for (device, first) in [(127.0, 0.0), (127.5, 0.5), (127.75, 0.75), (128.0, 1.0)] {
        assert_values(&element, &[device / 255.0], [first, 0.2 * first, 0.0]);
    }
}

/// 10.10.1: the four permitted combinations of parts.
#[test]
fn a_lut_a_to_b_applies_the_parts_it_has() {
    let all = all_parts();
    let curves_only = Parts {
        b: all.b.clone(),
        ..Parts::default()
    };
    assert_values(
        &curves_only.element(3),
        &[0.5, 0.5, 0.125],
        [0.5, 0.25, 0.875],
    );

    let with_matrix = Parts {
        clut: Vec::new(),
        a: Vec::new(),
        ..all.clone()
    }
    .element(3);
    // The "M" curves give 1/4, 1/2 and 3/4, and the matrix 3/8, 1/8 and 1/4.
    assert_values(&with_matrix, &[0.5, 0.5, 0.25], [0.375, 0.015_625, 0.75]);
    // The matrix gives 5/8, -1/2 and 7/4, clipped to 5/8, 0 and 1.
    assert_values(&with_matrix, &[1.0, 0.0, 0.0], [0.625, 0.0, 0.0]);

    // The "A" curve gives 1/2, and the grid 1/2, 1/2 and 1/2.
    let with_grid = Parts {
        matrix: Vec::new(),
        m: Vec::new(),
        ..all.clone()
    }
    .element(1);
    assert_values(&with_grid, &[0.25], [0.5, 0.25, 0.5]);
    // It gives 1/4, and the grid 1/4, 3/4 and 1/4.
    assert_values(&with_grid, &[0.875], [0.25, 0.5625, 0.75]);

    // After the same grid values, the "M" curves give 1/16, 3/4 and 3/4, and
    // the matrix 11/32, 3/8 and -1/8.
    let element = all.element(1);
    assert_values(&element, &[0.875], [0.343_75, 0.140_625, 1.0]);
    // Padding may follow the last part.
    let padded = [&element[..], &[0; 2]].concat();
    assert_eq!(Lut::parse(&padded), Lut::parse(&element));
    assert_eq!(
        Lut::parse(&element).map(|lut| (lut.lut_type(), lut.inputs())),
        Ok((LutType::LutAToB, 1))
    );
}

/// 10.10.3: a grid size for each channel, and values of one or two bytes.
#[test]
fn a_clut_may_differ_in_size_between_channels() {
    let mut bytes = Vec::new();
    for point in 0..24_usize {
        let [c, m, y, k] = [point / 12, point / 4 % 3, point / 2 % 2, point % 2];
        bytes.push(([1, 3][c] * [0, 5, 1][m] * [2, 1][y] * [1, 8][k]) as u8);
        bytes.push((20 * c + 40 * m + 5 * y + 100 * k) as u8);
        bytes.push(point as u8);
    }
    let double: Vec<u8> = bytes.iter().flat_map(|byte| [*byte; 2]).collect();
    for (width, values) in [(1, &bytes), (2, &double)] {
        let element = Parts {
            b: vec![curv(&[]); 3],
            clut: clut(&[2, 3, 2, 2], width, values),
            a: vec![
                curv(&[0x0200]),
                curv(&[]),
                curv(&[0xFFFF, 0]),
                para(0, &[1.0]),
            ],
            ..Parts::default()
        }
        .element(4);
        for (device, [c, m, y, k]) in [
            ([0.0, 0.5, 1.0, 1.0], [0.0, 0.5, 0.0, 1.0]),
            ([0.5, 0.25, 0.75, 0.125], [0.25, 0.25, 0.25, 0.125]),
            ([0.75, 0.875, 0.5, 0.625], [0.5625, 0.875, 0.5, 0.625]),
        ] {
            // The second channel's part of the product is 0, 5 and 1.
            let middle = if m <= 0.5 { 10.0 * m } else { 9.0 - 8.0 * m };
            let expected = [
                (1.0 + 2.0 * c) * middle * (2.0 - y) * (1.0 + 7.0 * k),
                20.0 * c + 80.0 * m + 5.0 * y + 100.0 * k,
                12.0 * c + 8.0 * m + 2.0 * y + k,
            ];
            assert_values(&element, &device, expected.map(|value| value / 255.0));
        }
    }
}

/// 10.10.1 lets the "A", "M" and "B" curves share their data.
#[test]
fn curves_may_be_shared_between_parts() {
    let corners: Vec<u8> = (0..8_u8)
        .flat_map(|point| [point >> 2 & 1, point >> 1 & 1, point & 1])
        .map(|bit| bit * 255)
        .collect();
    let mut element = Parts {
        b: vec![curv(&[0x0200]); 3],
        // The outputs are the second, third and first channels.
        matrix: matrix([0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        clut: clut(&[2; 3], 1, &corners),
        ..Parts::default()
    }
    .element(3);
    element.copy_within(12..16, 20);
    element.copy_within(12..16, 28);
    let device = [0.5_f64, 0.75, 0.875];
    assert_values(
        &element,
        &device,
        [device[1], device[2], device[0]].map(|value| value.powi(8)),
    );
}

/// The most channels that Table 19 names, with two grid points each. The
/// results of multilinear interpolation have closed forms.
#[test]
fn fifteen_channels_are_interpolated() {
    let grid: Vec<u16> = (0..1_u16 << 15)
        .flat_map(|point| {
            let all = if point == 0x7FFF { 0xFFFF } else { 0 };
            let any = if point == 0 { 0 } else { 0xFFFF };
            [point, all, any]
        })
        .collect();
    let line: &[u16] = &[0, 0xFFFF];
    let as_lut16 = lut16(2, &[line; 15], &grid, [line; 3]);
    let as_a_to_b = Parts {
        b: vec![curv(&[]); 3],
        clut: clut(&[2; 15], 2, &words(&grid).collect::<Vec<_>>()),
        a: vec![curv(&[]); 15],
        ..Parts::default()
    }
    .element(15);
    let rising: [f64; 15] = std::array::from_fn(|channel| (channel + 1) as f64 / 16.0);
    let mut mixed = rising;
    mixed[3] = 0.0;
    mixed[14] = 1.0;
    for device in [[0.0; 15], [1.0; 15], [0.9; 15], rising, mixed] {
        let index = device.iter().fold(0.0, |sum, value| 2.0 * sum + value);
        let all: f64 = device.iter().product();
        let none: f64 = device.iter().map(|value| 1.0 - value).product();
        let expected = [index / 65535.0, all, 1.0 - none];
        assert_values(&as_lut16, &device, expected);
        assert_values(&as_a_to_b, &device, expected);
    }
}

#[test]
fn the_number_of_device_values_must_match() {
    let element = all_parts().element(1);
    let lut = Lut::parse(&element).expect("the lookup table is valid");
    assert_eq!(lut.evaluate(&[]), None);
    assert_eq!(lut.evaluate(&[0.5; 2]), None);
    assert!(lut.evaluate(&[0.5]).is_some());
}

fn small_luts() -> [Vec<u8>; 3] {
    let line: &[u16] = &[0, 0xFFFF];
    let bytes = std::array::from_fn(|entry| entry as u8);
    [
        lut16(2, &[line], &[0, 1, 2, 3, 4, 5], [line; 3]),
        lut8(2, &[bytes], &[0, 1, 2, 3, 4, 5], [bytes; 3]),
        all_parts().element(1),
    ]
}

#[track_caller]
fn assert_changes_refused(valid: &[u8], changes: &[(usize, &[u8])]) {
    assert!(Lut::parse(valid).is_ok());
    for (at, value) in changes {
        let mut element = valid.to_vec();
        element[*at..at + value.len()].copy_from_slice(value);
        assert!(is_malformed(Lut::parse(&element)), "{at} {value:?}");
    }
}

#[test]
fn invalid_headers_are_refused() {
    let [lut16, lut8, a_to_b] = small_luts();
    for valid in [&lut16, &lut8] {
        assert_changes_refused(
            valid,
            &[
                (0, b"mft3"),
                (7, &[1]),
                (8, &[0]),
                (8, &[16]),
                // One grid point has no spacing.
                (10, &[0]),
                (10, &[1]),
                (11, &[1]),
                // A matrix that is not quite the identity.
                (15, &[1]),
                (19, &[1]),
                (44, &[0xFF]),
            ],
        );
        let longer = [&valid[..], &[0]].concat();
        assert!(is_malformed(Lut::parse(&longer)));
    }
    // 10.8 allows 2 to 4096 entries.
    assert_changes_refused(
        &lut16,
        &[
            (48, &[0, 1]),
            (48, &[0x10, 1]),
            (50, &[0, 0]),
            (50, &[0xFF; 2]),
        ],
    );
    assert_changes_refused(
        &a_to_b,
        &[
            (0, b"mBA "),
            (7, &[1]),
            (8, &[0]),
            (8, &[16]),
            (10, &[1]),
            (11, &[1]),
        ],
    );
    for valid in small_luts() {
        for outputs in [0, 1, 2, 4, 255] {
            let mut element = valid.clone();
            element[9] = outputs;
            assert!(matches!(
                Lut::parse(&element),
                Err(Error::Unsupported {
                    feature: UnsupportedFeature::LookupTable,
                    ..
                })
            ));
        }
    }
}

/// 10.8 allows 4096 entries in a table.
#[test]
fn the_longest_tables_are_read() {
    let ramp: Vec<u16> = (0..4096).map(|entry| entry * 16).collect();
    let line: &[u16] = &[0, 0xFFFF];
    let element = lut16(2, &[&ramp], &[0, 0, 0, 0xFFFF, 0, 0], [line; 3]);
    assert_values(&element, &[1.0], [65520.0 / 65535.0, 0.0, 0.0]);
}

#[test]
fn invalid_parts_are_refused() {
    let valid = all_parts().element(1);
    let offset = |part: usize| {
        let at = 12 + 4 * part;
        u32::from_be_bytes(*valid[at..].first_chunk().expect("an offset"))
    };
    // Each part is needed: "B" always, and the others in pairs.
    for part in 0..5 {
        assert_changes_refused(&valid, &[(12 + 4 * part, &[0; 4])]);
        for value in [4, 28, offset(part) + 2] {
            assert_changes_refused(&valid, &[(12 + 4 * part, &value.to_be_bytes())]);
        }
        for value in [valid.len().next_multiple_of(4) as u32 + 4, u32::MAX - 3] {
            let mut element = valid.clone();
            element[12 + 4 * part..16 + 4 * part].copy_from_slice(&value.to_be_bytes());
            assert!(is_truncated(Lut::parse(&element)), "{part} {value}");
        }
    }
    let clut = offset(3) as usize;
    assert_changes_refused(
        &valid,
        &[
            (clut, &[0]),
            (clut, &[1]),
            // The size of a dimension that one input does not have.
            (clut + 1, &[2]),
            (clut + 15, &[2]),
            (clut + 16, &[0]),
            (clut + 16, &[3]),
            (clut + 17, &[1]),
            (clut + 19, &[1]),
            // An "A" curve's signature, and an "M" curve's reserved bytes.
            (offset(4) as usize, b"XYZ "),
            (offset(2) as usize + 4, &[1]),
        ],
    );
    // Without a CLUT, the inputs must equal the outputs.
    for inputs in [1, 2, 4] {
        let curves = Parts {
            b: vec![curv(&[]); 3],
            ..Parts::default()
        };
        assert!(is_malformed(Lut::parse(&curves.element(inputs))));
    }
}

/// Grids far larger than the data, whose lengths also overflow, are refused
/// before any storage is reserved for them.
#[test]
fn oversized_grids_are_refused() {
    let line: &[u16] = &[0, 0xFFFF];
    let element = lut16(255, &[line; 15], &[0; 6], [line; 3]);
    assert!(is_truncated(Lut::parse(&element)));
    for sizes in [[255; 15], [2; 15]] {
        let element = Parts {
            b: vec![curv(&[]); 3],
            clut: clut(&sizes, 2, &[0; 48]),
            a: vec![curv(&[]); 15],
            ..Parts::default()
        }
        .element(15);
        assert!(is_truncated(Lut::parse(&element)));
    }
}

/// Every truncation is refused, and no changed byte makes a panic or a value
/// outside the range.
#[test]
fn damaged_luts_fail_closed() {
    for valid in small_luts() {
        for length in 0..valid.len() {
            assert!(is_truncated(Lut::parse(&valid[..length])), "{length}");
        }
        for at in 0..valid.len().min(320) {
            for change in 1..=u8::MAX {
                let mut element = valid.clone();
                element[at] ^= change;
                let Ok(lut) = Lut::parse(&element) else {
                    continue;
                };
                let values = lut.evaluate(&[0.3]).expect("one input still fits");
                assert!(values.iter().all(|value| (0.0..=1.0).contains(value)));
            }
        }
    }
}
