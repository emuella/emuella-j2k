#![no_main]

use emuella_j2k_icc::{Curve, Lut, PcsColour, Profile, RenderingIntent, Transform};
use libfuzzer_sys::fuzz_target;

const DEVICE: [f64; 7] = [-1.0, 0.0, 0.04, 0.5, 1.0, 2.0, f64::NAN];

fuzz_target!(|data: &[u8]| {
    if let Ok(curve) = Curve::parse(data) {
        for x in DEVICE {
            assert!((0.0..=1.0).contains(&curve.evaluate(x)));
        }
    }
    lut(data);
    multi_function(data, 3);
    multi_function(data, 4);
    embedded_parts(data, 3);
    embedded_parts(data, 4);
    models(data);
    // The same bytes as the tag table and elements after a valid header, so
    // that they reach the models without the fuzzer finding that header.
    let Some((&choice, body)) = data.split_first() else {
        return;
    };
    let body = &body[..body.len() / 4 * 4];
    let mut profile = vec![0; 128];
    profile[0..4].copy_from_slice(&(128 + body.len() as u32).to_be_bytes());
    profile[8] = [4, 2][usize::from(choice >> 5 & 1)];
    let class = [b"scnr", b"mntr", b"prtr", b"spac"][usize::from(choice & 3)];
    profile[12..16].copy_from_slice(class);
    let space = [b"RGB ", b"GRAY", b"XYZ ", b"CMYK"][usize::from(choice >> 2 & 3)];
    profile[16..20].copy_from_slice(space);
    let pcs = [b"XYZ ", b"Lab "][usize::from(choice >> 4 & 1)];
    profile[20..24].copy_from_slice(pcs);
    profile[36..40].copy_from_slice(b"acsp");
    profile[68..80].copy_from_slice(&[0, 0, 0xF6, 0xD6, 0, 1, 0, 0, 0, 0, 0xD3, 0x2D]);
    profile.extend_from_slice(body);
    models(&profile);
});

fn lut(element: &[u8]) {
    // Three inputs and four outputs, from the PCS to CMYK.
    if let Some([3, 4]) = element.get(8..10) {
        for pcs in [b"XYZ ", b"Lab "] {
            for major in [4, 2] {
                to_device_profile(element, major, pcs);
            }
        }
    }
    for pcs in [b"XYZ ", b"Lab "] {
        table_profile(element, 4, pcs);
        // Version 2 has no lutAToBType, but matrices for data in XYZ.
        table_profile(element, 2, pcs);
    }
    let Ok(lut) = Lut::parse(element) else {
        return;
    };
    for x in DEVICE {
        let device: Vec<f64> = (0..lut.inputs())
            .map(|channel| x / (channel + 1) as f64)
            .collect();
        let values = lut.evaluate(&device).expect("one value for each input");
        assert!(values.iter().all(|value| (0.0..=1.0).contains(value)));
    }
}

/// The bytes as the tables of a lut8Type or lut16Type with a valid header and
/// the length that it needs, repeated to fill it.
fn multi_function(data: &[u8], outputs: usize) {
    let [choice, inputs, size, entries, rest @ ..] = data else {
        return;
    };
    let [inputs, size] = [inputs % 16, size % 34].map(usize::from);
    let inputs = if outputs == 3 { inputs } else { 3 };
    let words = choice & 1 == 1;
    let (signature, width, entries) = if words {
        (b"mft2", 2, usize::from(*entries))
    } else {
        (b"mft1", 1, 256)
    };
    let grid = size.saturating_pow(inputs as u32).saturating_mul(outputs);
    let length = ((inputs + outputs) * entries)
        .saturating_add(grid)
        .saturating_mul(width);
    if length > 1 << 18 || rest.is_empty() {
        return;
    }
    let mut element = signature.to_vec();
    element.extend([0, 0, 0, 0, inputs as u8, outputs as u8, size as u8, 0]);
    let mut bytes = rest.iter().cycle();
    for index in 0..9 {
        element.extend(match (choice & 2, index % 4) {
            (0, 0) => [0, 1, 0, 0],
            (0, _) => [0; 4],
            _ => std::array::from_fn(|_| *bytes.next().expect("the bytes repeat")),
        });
    }
    if words {
        element.extend([(entries as u16).to_be_bytes(); 2].concat());
    }
    element.extend(rest.iter().cycle().take(length));
    lut(&element);
}

/// The bytes as the parts of a lutAToBType, or of a lutBToAType with four
/// outputs, each with a valid layout.
fn embedded_parts(data: &[u8], outputs: usize) {
    let [choice, inputs, rest @ ..] = data else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    let mut bytes = rest.iter().copied().cycle();
    let mut take = |count: usize| bytes.by_ref().take(count).collect::<Vec<u8>>();
    let (with_grid, with_matrix) = (choice & 1 == 1, choice & 2 == 2);
    let inputs = if with_grid && outputs == 3 {
        usize::from(inputs % 16)
    } else {
        3
    };
    let mut parts = [const { Vec::new() }; 5];
    parts[0] = curves(3, &mut take);
    if with_matrix {
        parts[1] = take(48);
        parts[2] = curves(3, &mut take);
    }
    if with_grid {
        let mut sizes = take(inputs);
        for size in &mut sizes {
            *size = 2 + *size % if inputs > 6 { 1 } else { 4 };
        }
        let width = 1 + (choice >> 2 & 1);
        let points: usize = sizes.iter().copied().map(usize::from).product();
        sizes.resize(16, 0);
        parts[3] = [
            sizes,
            vec![width, 0, 0, 0],
            take(points * outputs * usize::from(width)),
        ]
        .concat();
        parts[4] = curves(if outputs == 3 { inputs } else { outputs }, &mut take);
    }
    let mut element = if outputs == 3 { b"mAB " } else { b"mBA " }.to_vec();
    element.extend([0, 0, 0, 0, inputs as u8, outputs as u8, 0, 0]);
    element.resize(32, 0);
    for (index, part) in parts.iter().enumerate() {
        if !part.is_empty() {
            element.resize(element.len().next_multiple_of(4), 0);
            let offset = element.len() as u32;
            element[12 + 4 * index..16 + 4 * index].copy_from_slice(&offset.to_be_bytes());
            element.extend(part);
        }
    }
    lut(&element);
}

/// `count` curves whose types, parameters and entries come from `take`.
fn curves(count: usize, take: &mut impl FnMut(usize) -> Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..count {
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        let choice = take(1)[0];
        let low = choice & 3;
        if choice & 4 == 0 {
            bytes.extend(b"curv\0\0\0\0\0\0\0");
            bytes.push(low);
            bytes.extend(take(2 * usize::from(low)));
        } else {
            bytes.extend(b"para\0\0\0\0\0");
            let function = choice >> 3 & 7;
            bytes.extend([function, 0, 0]);
            // Small positive exponents and slopes, so that most are defined.
            for index in 0..[1, 3, 4, 5, 7, 7, 7, 7][usize::from(function)] {
                let [a, b] = [take(1)[0], take(1)[0]];
                bytes.extend(if index < 2 {
                    [0, a & 3, b, 1]
                } else {
                    [0, 0, a, b]
                });
            }
        }
    }
    bytes
}

fn models(bytes: &[u8]) {
    let Ok(profile) = Profile::parse(bytes) else {
        return;
    };
    if let Ok(model) = profile.grey_model() {
        for x in DEVICE {
            finite(model.evaluate(x));
        }
    }
    if let Ok(model) = profile.matrix_model() {
        for x in DEVICE {
            finite(model.evaluate([x, 0.5, 1.0 - x]));
        }
    }
    for intent in [
        RenderingIntent::Perceptual,
        RenderingIntent::MediaRelativeColorimetric,
        RenderingIntent::Saturation,
        RenderingIntent::IccAbsoluteColorimetric,
    ] {
        if let Ok(transform) = profile.transform(intent) {
            convert(&transform);
        }
        if let Ok(transform) = profile.transform_with_black_point_compensation(intent) {
            convert(&transform);
        }
    }
}

fn convert(transform: &Transform<'_>) {
    // A table of many channels is slow, and `lut` covers it.
    if transform.inputs() > 6 {
        return;
    }
    for x in DEVICE {
        let device: Vec<f64> = (0..transform.inputs())
            .map(|channel| x / (channel + 1) as f64)
            .collect();
        let colour = transform
            .evaluate(&device)
            .expect("one value for each input");
        finite(colour);
        for output in [colour.to_xyz(), colour.to_linear_srgb()] {
            finite(PcsColour::Xyz(output));
        }
        let encoded = colour.to_srgb();
        assert!(encoded.iter().all(|value| (0.0..=1.0).contains(value)));
    }
}

/// `element` as each lookup-table tag of a profile of `major` version that
/// suits its inputs.
fn table_profile(element: &[u8], major: u8, pcs: &[u8; 4]) {
    let space = match element.get(8) {
        Some(1) => b"GRAY",
        Some(3) if major == 2 => b"XYZ ",
        Some(3) => b"Lab ",
        Some(4) => b"CMYK",
        _ => return,
    };
    let tags = [b"A2B0", b"A2B1", b"wtpt"];
    let start = 132 + 12 * tags.len();
    let white = element.len().next_multiple_of(4) + start;
    let mut profile = vec![0; 128];
    profile[8] = major;
    profile[12..16].copy_from_slice(b"spac");
    profile[16..20].copy_from_slice(space);
    profile[20..24].copy_from_slice(pcs);
    profile[36..40].copy_from_slice(b"acsp");
    profile.extend((tags.len() as u32).to_be_bytes());
    for (tag, offset, size) in [
        (tags[0], start, element.len()),
        (tags[1], start, element.len()),
        (tags[2], white, 20),
    ] {
        profile.extend(tag);
        profile.extend((offset as u32).to_be_bytes());
        profile.extend((size as u32).to_be_bytes());
    }
    profile.extend(element);
    profile.resize(white, 0);
    profile.extend(b"XYZ \0\0\0\0\0\0\xC0\0\0\0\xD0\0\0\0\xA0\0");
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    models(&profile);
}

/// `element` as the `B2A0` of a CMYK profile of `major` version whose colours
/// vary with every ink.
fn to_device_profile(element: &[u8], major: u8, pcs: &[u8; 4]) {
    let mut table = b"mft2\0\0\0\0\x04\x03\x02\0".to_vec();
    for index in 0..9 {
        table.extend(if index % 4 == 0 { [0, 1, 0, 0] } else { [0; 4] });
    }
    table.extend([0, 2, 0, 2]);
    table.extend([0, 0, 0xFF, 0xFF].repeat(4));
    table.extend((0..48_u16).flat_map(|value| (value * 1300).to_be_bytes()));
    table.extend([0, 0, 0xFF, 0xFF].repeat(3));
    let start = 132 + 12 * 2;
    let second = start + table.len();
    let mut profile = vec![0; 128];
    profile[8] = major;
    profile[12..16].copy_from_slice(b"spac");
    profile[16..20].copy_from_slice(b"CMYK");
    profile[20..24].copy_from_slice(pcs);
    profile[36..40].copy_from_slice(b"acsp");
    profile.extend(2_u32.to_be_bytes());
    for (tag, offset, size) in [
        (b"A2B0", start, table.len()),
        (b"B2A0", second, element.len()),
    ] {
        profile.extend(tag);
        profile.extend((offset as u32).to_be_bytes());
        profile.extend((size as u32).to_be_bytes());
    }
    profile.extend(table);
    profile.extend(element);
    profile.resize(profile.len().next_multiple_of(4), 0);
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    models(&profile);
}

fn finite(colour: PcsColour) {
    let (PcsColour::Xyz(value) | PcsColour::Lab(value)) = colour;
    assert!(value.iter().all(|component| component.is_finite()));
}
