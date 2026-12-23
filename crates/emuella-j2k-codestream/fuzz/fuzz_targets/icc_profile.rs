#![no_main]

use emuella_j2k_icc::{Curve, PcsColour, Profile};
use libfuzzer_sys::fuzz_target;

const DEVICE: [f64; 7] = [-1.0, 0.0, 0.04, 0.5, 1.0, 2.0, f64::NAN];

fuzz_target!(|data: &[u8]| {
    if let Ok(curve) = Curve::parse(data) {
        for x in DEVICE {
            assert!((0.0..=1.0).contains(&curve.evaluate(x)));
        }
    }
    models(data);
    // The same bytes as the tag table and elements after a valid header, so
    // that they reach the models without the fuzzer finding that header.
    let Some((&choice, body)) = data.split_first() else {
        return;
    };
    let body = &body[..body.len() / 4 * 4];
    let mut profile = vec![0; 128];
    profile[0..4].copy_from_slice(&(128 + body.len() as u32).to_be_bytes());
    profile[8] = 4;
    let class = [b"scnr", b"mntr", b"prtr", b"spac"][usize::from(choice & 3)];
    profile[12..16].copy_from_slice(class);
    let space = [b"RGB ", b"GRAY", b"3CLR", b"CMYK"][usize::from(choice >> 2 & 3)];
    profile[16..20].copy_from_slice(space);
    let pcs = [b"XYZ ", b"Lab "][usize::from(choice >> 4 & 1)];
    profile[20..24].copy_from_slice(pcs);
    profile[36..40].copy_from_slice(b"acsp");
    profile[68..80].copy_from_slice(&[0, 0, 0xF6, 0xD6, 0, 1, 0, 0, 0, 0, 0xD3, 0x2D]);
    profile.extend_from_slice(body);
    models(&profile);
});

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
}

fn finite(colour: PcsColour) {
    let (PcsColour::Xyz(value) | PcsColour::Lab(value)) = colour;
    assert!(value.iter().all(|component| component.is_finite()));
}
