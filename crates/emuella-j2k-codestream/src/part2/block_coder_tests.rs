//! Codestreams whose arithmetic coding bypass starts early, written by the
//! synthetic encoder, which finds the coding passes of each codeword segment
//! by itself.

use alloc::vec::Vec;

use super::super::decomposition::tests::{assert_decodes, image};
use super::super::point_transform::tests::{decode, decode_request, open, refused, rejected};
use crate::GeneralPart1Request;
use crate::general_part1_fixture::{
    SyntheticPacketHeaders, SyntheticRoi, SyntheticSpec, SyntheticTileOverride, encode,
};
use crate::part2_fixture::COD;

const BYPASS: u8 = 0x01;

fn bypassed(spec: &mut SyntheticSpec, start: u8) {
    spec.code_block_style |= BYPASS;
    spec.bypass_start = Some(start);
}

type Case = (&'static str, fn(&mut SyntheticSpec));

/// Every start with the block coder styles, transforms and packet structures
/// that change codeword segments or the bit-planes of a code-block.
#[test]
fn images_decode_to_the_samples_that_were_coded() {
    let cases: [Case; 11] = [
        ("plain", |_| {}),
        ("terminated", |spec| spec.code_block_style |= 0x04),
        ("predictable", |spec| spec.code_block_style |= 0x10),
        ("terminated and predictable", |spec| {
            spec.code_block_style |= 0x14
        }),
        ("reset, causal and segmented", |spec| {
            spec.code_block_style |= 0x2a
        }),
        ("layers", |spec| spec.layers = 5),
        ("irreversible", |spec| spec.irreversible = true),
        ("trellis", |spec| {
            spec.irreversible = true;
            spec.trellis = true;
        }),
        ("Maxshift", |spec| {
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 1,
                shift: 12,
            });
        }),
        ("packed headers", |spec| {
            spec.tile_size = Some((20, 17));
            spec.layers = 2;
            spec.packet_headers = SyntheticPacketHeaders::Ppm;
        }),
        ("HT", |spec| spec.code_block_style = 0x40),
    ];
    for start in 0..=3 {
        for (name, change) in cases {
            for bits in [8, 14] {
                if name == "Maxshift" && bits > 8 {
                    // Its bit-planes exceed the coefficient store.
                    continue;
                }
                let (spec, components) = image((45, 38), bits, |spec| {
                    bypassed(spec, start);
                    change(spec);
                });
                assert_decodes(&spec, &components, &alloc::format!("{name} {start} {bits}"));
            }
        }
    }
}

/// The start of Part 1, and any start without the bypass, change no packet.
#[test]
fn a_start_that_does_not_apply_changes_nothing() {
    let data = |input: &[u8]| {
        let start = input.windows(2).position(|pair| pair == [0xff, 0x93]);
        input[start.unwrap()..].to_vec()
    };
    let coded = |style, start| {
        let (spec, components) = image((40, 30), 12, |spec| {
            spec.code_block_style = style;
            spec.bypass_start = start;
        });
        (encode(&spec, &components), components)
    };
    for (style, start) in [(BYPASS, 0), (0, 1), (0, 3)] {
        let (plain, components) = coded(style, None);
        let (input, _) = coded(style, Some(start));
        assert_eq!(data(&input), data(&plain));
        for (decoded, component) in decode(&input).iter().zip(components) {
            assert_eq!(*decoded, component.samples);
        }
    }
    let (plain, _) = coded(BYPASS, None);
    for start in 1..=3 {
        assert_ne!(data(&coded(BYPASS, Some(start)).0), data(&plain));
    }
}

/// The COD segment of a tile gives the start for all its components, with or
/// without SXcod, and a COC segment leaves it as it is, beside a COD segment of
/// the tile or alone.
#[test]
fn the_cod_segment_of_a_tile_gives_its_start() {
    for (main, tile) in [
        (Some(1), Some(3)),
        (Some(2), None),
        (None, Some(1)),
        (Some(3), Some(0)),
    ] {
        for (cod, coc) in [(true, false), (false, true), (true, true)] {
            let (spec, components) = image((48, 40), 12, |spec| {
                spec.tile_size = Some((24, 40));
                spec.code_block_style = BYPASS;
                spec.bypass_start = tile;
                let coding = spec.clone();
                spec.bypass_start = main;
                let mut other = SyntheticTileOverride::new(1, coding);
                // Without a COD segment the tile keeps the main start.
                other.cod = cod;
                other.coc = coc;
                spec.tile_overrides = alloc::vec![other];
            });
            if !cod && main.is_none() {
                continue;
            }
            assert_decodes(
                &spec,
                &components,
                &alloc::format!("{main:?} {tile:?} {cod} {coc}"),
            );
        }
    }
}

/// A codestream whose SXcod names another start does not decode to the
/// samples coded, so the tests above do see the start.
#[test]
fn another_start_reads_other_passes() {
    let (spec, components) = image((40, 30), 12, |spec| bypassed(spec, 2));
    let input = encode(&spec, &components);
    let cod = position(&input, COD);
    let end = cod + 2 + usize::from(u16::from_be_bytes([input[cod + 2], input[cod + 3]]));
    assert_eq!(input[end - 2..end], [0, 2]);
    for start in [0, 1, 3] {
        let mut input = input.clone();
        input[end - 1] = start;
        if let Ok(decoded) = decode_request(&input, GeneralPart1Request::default(), 1) {
            assert_ne!(decoded[0], components[0].samples);
        }
    }
}

fn position(input: &[u8], marker: u16) -> usize {
    input
        .windows(2)
        .position(|pair| pair == marker.to_be_bytes())
        .unwrap()
}

/// Reserved bits, a missing capability and a missing field are rejected, and
/// the other extension that the same capabilities declare is refused.
#[test]
fn headers_that_do_not_fit_are_rejected() {
    let (spec, components) = image((20, 20), 8, |spec| bypassed(spec, 1));
    let input = encode(&spec, &components);
    let cod = position(&input, COD);
    let end = cod + 2 + usize::from(input[cod + 3]);
    for (at, value) in [(end - 1, 5), (end - 2, 0x80)] {
        let mut input = input.clone();
        input[at] = value;
        rejected(&input);
    }
    // Without its field the segment is too short.
    let mut short = input.clone();
    short.drain(end - 2..end);
    short[cod + 3] -= 2;
    assert!(open(&short).is_err());
    // Without Scod bit 5 it is too long.
    let mut long = input.clone();
    long[cod + 4] &= !0x20;
    assert!(open(&long).is_err());
    // Without CAP the bit has no meaning.
    let cap = position(&input, 0xff50);
    let mut undeclared = input.clone();
    undeclared.drain(cap..cap + 2 + usize::from(input[cap + 3]));
    assert!(open(&undeclared).is_err());
    // PRCL is the sixth progression order.
    let mut prcl = input;
    prcl[cap + 8] |= 0x40;
    prcl[cod + 5] = 5;
    let message = refused(&prcl).1;
    assert!(
        message.contains("position-resolution level-component-layer"),
        "{message}"
    );
}

/// Altered headers and packets decode or fail, within the time of a test.
#[test]
fn altered_codestreams_do_not_panic() {
    let (spec, components) = image((21, 18), 8, |spec| {
        bypassed(spec, 1);
        spec.layers = 2;
    });
    let input = encode(&spec, &components);
    let data = position(&input, 0xff93);
    let mut decoded = 0;
    for at in 2..(data + 120).min(input.len()) {
        for value in [0x00, 0x01, 0x42, 0x7f, 0x80, 0xff, input[at] ^ 1] {
            let mut altered = input.clone();
            altered[at] = value;
            if (8..40).contains(&at) {
                let _ = open(&altered);
                continue;
            }
            let request = GeneralPart1Request::default();
            decoded += usize::from(decode_request(&altered, request, 1).is_ok());
        }
    }
    for length in 0..input.len().min(data + 200) {
        let _ = decode_request(&input[..length], GeneralPart1Request::default(), 1);
    }
    assert!(decoded > 0);
}

/// The coding passes that share a codeword segment, against Table D.9 with
/// the start of Table A.11bis: a run to the pass before the first raw one,
/// then each significance and refinement pass together and each cleanup pass
/// alone.
#[test]
fn segments_follow_the_start() {
    for (start, first) in [(5, 10), (2, 1), (3, 4), (4, 7)] {
        assert_eq!(crate::first_raw_pass(start), first);
        let mut pass = 0;
        let mut ends = Vec::new();
        while pass < first + 6 {
            assert!(!crate::bypass_pass_continues_segment(pass, first));
            let capacity = crate::bypass_segment_pass_capacity(pass, first);
            for inside in pass + 1..pass + capacity {
                assert!(crate::bypass_pass_continues_segment(inside, first));
                assert_eq!(
                    crate::bypass_segment_pass_capacity(inside, first),
                    capacity - (inside - pass)
                );
            }
            pass += capacity;
            ends.push(pass);
        }
        assert_eq!(ends, [first, first + 2, first + 3, first + 5, first + 6]);
    }
}
