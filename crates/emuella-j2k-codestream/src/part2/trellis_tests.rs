//! Trellis coded quantisation in synthetic codestreams, against values that
//! a walk of each code-block written for these tests gives.

use alloc::vec;
use alloc::vec::Vec;

use super::parse_part2_signalling;
use super::point_transform::tests::{NEGATIVE, decode, decode_request, refused, rejected, row};
use super::quantiser::{Quantiser, Quantisers};
use super::sample_tests::{indexed, indices};
use crate::general_part1::decoded_code_blocks;
use crate::general_part1_fixture::{
    SyntheticComponent, SyntheticQuantisation, SyntheticRoi, SyntheticSpec, SyntheticTileOverride,
    encode, synthetic_component,
};
use crate::part2_fixture::*;
use crate::{GeneralPart1Request, ReferenceGridRect, UnsupportedConstruct};

/// The derived and the expounded style.
const DERIVED: u8 = 9;
const EXPOUNDED: u8 = 10;
/// The step of Equation D-1 where [`indexed`] signals 32.
const HALF_STEP: i64 = 16;

fn trellis(spec: &SyntheticSpec, indices: &[i64], spare: u8) -> Vec<u8> {
    indexed(spec, indices, (EXPOUNDED, 0), spare)
}

/// The samples that D.4.1 gives the indices of one code-block, in scan
/// order.
fn walked(indices: impl IntoIterator<Item = i64>) -> Vec<i64> {
    // The three parities that the state holds, latest first.
    let mut held = [false; 3];
    indices
        .into_iter()
        .map(|index| {
            let second = held[1];
            let odd = index % 2 != 0;
            held = [held[0] ^ held[2] ^ odd, held[0], held[1]];
            let value = match (index, second) {
                (0, _) => 0,
                // Swapped signs.
                (1, true) => -1,
                (-1, true) => 2,
                (1.., false) => 2 * index - 1,
                (1.., true) => 2 * index,
                (_, false) => 2 * index,
                (_, true) => 2 * index + 1,
            };
            let offset = if index.abs() <= 2 { HALF_STEP / 8 } else { 0 };
            value * HALF_STEP - value.signum() * offset
        })
        .collect()
}

/// The samples of a whole tile of `indices` at the origin of `spec`'s image,
/// whose code-blocks have sides of two to the power of `exponents`.
fn expected(spec: &SyntheticSpec, indices: &[i64], exponents: (u8, u8)) -> Vec<i64> {
    let (left, top) = (spec.image_origin.0 as usize, spec.image_origin.1 as usize);
    let (tile_width, tile_height) = spec
        .tile_size
        .map_or((1 << 20, 1 << 20), |(width, height)| {
            (width as usize, height as usize)
        });
    let (width, height) = (spec.width as usize, spec.height as usize);
    let mut samples = vec![0; indices.len()];
    let block_of = |x: usize, y: usize| {
        (
            (y / tile_height, x / tile_width),
            (y >> exponents.1, x >> exponents.0),
        )
    };
    let mut blocks = alloc::collections::BTreeMap::new();
    for y in top..top + height {
        for x in left..left + width {
            let block: &mut Vec<_> = blocks.entry(block_of(x, y)).or_default();
            block.push((x, y));
        }
    }
    for mut block in blocks.into_values() {
        let first = block[0].1;
        block.sort_by_key(|&(x, y)| ((y - first) / 4, x, y));
        let at = |&(x, y): &(usize, usize)| (y - top) * width + x - left;
        let values = walked(block.iter().map(|place| indices[at(place)]));
        for (place, value) in block.iter().zip(values) {
            samples[at(place)] = value;
        }
    }
    samples
}

/// One column of indices by hand, with steps of 16: the states are 0, 4, 6,
/// 3, 1, 4, 2 and 1, and the third, fourth and seventh use the second union
/// quantiser. An index of magnitude one or two moves by an eighth of a step.
#[test]
fn indices_reconstruct_to_values_worked_by_hand() {
    let mut spec = SyntheticSpec::new(1, 8);
    spec.code_block_exponents = (3, 3);
    let input = trellis(&spec, &[1, 2, 1, 5, 4, 3, -1000, -1], 0);
    // 1, 3, -1, 10, 7, 5, -1999 and -2.
    let samples = [14, 46, -14, 160, 112, 80, -31_984, -30];
    assert_eq!(decode(&input), [samples]);
    // The derived style, with the one step.
    let input = indexed(&spec, &[1, 2, 1, 5, 4, 3, -1000, -1], (DERIVED, 0), 0);
    assert_eq!(decode(&input), [samples]);
}

/// Every code-block of a tiled image starts its own walk, whichever block
/// coder coded it, and a Maxshift region of interest does not change the
/// indices.
#[test]
fn every_code_block_starts_from_the_first_state() {
    for (style, shift) in [
        (0, 0),
        (0x40, 0),
        (0xc0, 0),
        (0x08, 0),
        (0, 11),
        (0x40, 11),
        (0xc0, 11),
    ] {
        let mut spec = SyntheticSpec::new(43, 31);
        spec.image_origin = (5, 3);
        spec.tile_size = Some((32, 32));
        spec.code_block_exponents = (4, 3);
        spec.code_block_style = style;
        if style == 0xc0 {
            // Every other code-block is classic.
            spec.part15_population = 0xc000;
            spec.mixed_classic_blocks = true;
        }
        if shift > 0 {
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 0,
                shift,
            });
        }
        let indices = indices(43 * 31);
        let input = trellis(&spec, &indices, 0);
        let samples = expected(&spec, &indices, (4, 3));
        for threads in [1, 3] {
            decoded_code_blocks();
            let decoded = decode_request(&input, GeneralPart1Request::default(), threads);
            assert_eq!(decoded.unwrap(), [&samples[..]], "{style} {shift}");
            if threads == 1 {
                let (ht, classic) = decoded_code_blocks();
                assert_eq!((ht > 0, classic > 0), (style >= 0x40, style != 0x40));
            }
        }
        // A region that cuts code-blocks returns the samples of the image.
        let request = GeneralPart1Request {
            region: Some(ReferenceGridRect::new(22, 9, 41, 27).unwrap()),
            ..GeneralPart1Request::default()
        };
        let cropped = (6..24)
            .flat_map(|y| samples[y * 43 + 17..y * 43 + 36].to_vec())
            .collect::<Vec<_>>();
        assert_eq!(decode_request(&input, request, 1).unwrap(), [cropped]);
    }
}

/// What D.4.2 makes of a sample that the Part 1 quantiser gives.
fn approximated(sample: i64) -> i64 {
    // In half steps this is twice the index and the offset, so that it is odd
    // when the last bit-plane is decoded.
    let halves = sample.abs() / HALF_STEP;
    if halves % 2 == 0 {
        return sample;
    }
    match halves / 2 / 2 * 2 {
        0 => 0,
        index => (2 * index + 1) * HALF_STEP * sample.signum(),
    }
}

/// With one coding pass in each layer, every limit below the last cleanup
/// pass leaves the approximate reconstruction. The limits just below it
/// reach the last bit-plane of some coefficients alone.
#[test]
fn code_blocks_without_their_last_cleanup_pass_are_approximated() {
    for shift in [None, Some(11)] {
        let mut spec = SyntheticSpec::new(24, 17);
        // One code-block, whose ten bit-planes take 28 passes.
        spec.code_block_exponents = (6, 6);
        spec.layers = shift.map_or(28, |shift| 28 + 3 * u16::from(shift));
        if let Some(shift) = shift {
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 0,
                shift,
            });
        }
        let indices = indices(24 * 17);
        let input = trellis(&spec, &indices, 0);
        let plain = indexed(&spec, &indices, (2, 0), 0);
        let mut changed = 0;
        for limit in 1..spec.layers {
            let request = GeneralPart1Request {
                max_layers: Some(limit),
                ..GeneralPart1Request::default()
            };
            let scalar = decode_request(&plain, request, 1).unwrap().remove(0);
            let decoded = decode_request(&input, request, 1).unwrap().remove(0);
            changed += usize::from(decoded != scalar);
            for (scalar, decoded) in scalar.into_iter().zip(decoded) {
                // A clipped sample does not tell its index.
                if ![-32_768, 32_767].contains(&scalar) {
                    assert_eq!(decoded, approximated(scalar), "{shift:?} {limit}");
                }
            }
        }
        assert!(changed >= 2, "{changed}");
        assert_eq!(decode(&input), [expected(&spec, &indices, (6, 6))]);
    }
}

/// A codestream whose code-blocks all end one bit-plane too early has no
/// whole index: each index is then even and stands for two.
#[test]
fn a_codestream_without_the_last_bit_plane_is_approximated() {
    for style in [0, 0x40] {
        let mut spec = SyntheticSpec::new(24, 17);
        spec.code_block_style = style;
        let indices = indices(24 * 17)
            .into_iter()
            .map(|index| index.clamp(-1000, 400))
            .map(|index| if index == -1000 { -512 } else { index })
            .collect::<Vec<_>>();
        let input = trellis(&spec, &indices, 1);
        let samples = indices
            .iter()
            .map(|index| (2 * index + index.signum()) * 2 * HALF_STEP)
            .map(|sample| sample.clamp(-32_768, 32_767))
            .collect::<Vec<_>>();
        assert_eq!(decode(&input), [samples], "{style}");
    }
}

/// A tiled image of three components with several decompositions.
fn coded(bits: u8, change: impl Fn(&mut SyntheticSpec)) -> (Vec<u8>, Vec<SyntheticComponent>) {
    let mut spec = SyntheticSpec::new(90, 70);
    spec.tile_size = Some((64, 70));
    spec.irreversible = true;
    spec.trellis = true;
    spec.decomposition_levels = 3;
    spec.code_block_exponents = (4, 4);
    change(&mut spec);
    let components = (0..3)
        .map(|index| synthetic_component(bits, index == 1, 90, 70, 20 + index))
        .collect::<Vec<_>>();
    (encode(&spec, &components), components)
}

/// The fine steps of the synthetic encoder bring every sample back within
/// one, for components that decode through 32-bit and 64-bit floating point,
/// and a request for part of an image returns the samples of the whole.
#[test]
fn images_decode_close_to_the_samples_that_were_coded() {
    type Change = fn(&mut SyntheticSpec);
    let changes: [Change; 6] = [
        |spec| spec.quantisation = SyntheticQuantisation::Derived,
        |spec| spec.code_block_style = 0x40,
        |spec| spec.component_transform = true,
        |spec| spec.precincts = Some(vec![(4, 4), (5, 4), (5, 5), (4, 5)]),
        |spec| spec.layers = 3,
        |spec| spec.component_qcc = true,
    ];
    for bits in [8, 14, 20] {
        for (at, change) in changes.iter().enumerate() {
            let (input, components) = coded(bits, change);
            let whole = decode(&input);
            for (coded, decoded) in components.iter().zip(&whole) {
                for (sample, decoded) in coded.samples.iter().zip(decoded) {
                    assert!((sample - decoded).abs() <= 1, "{at}: {sample} {decoded}");
                }
            }
            let request = GeneralPart1Request {
                components: Some(&[2, 1]),
                region: Some(ReferenceGridRect::new(50, 11, 80, 51).unwrap()),
                ..GeneralPart1Request::default()
            };
            let part = decode_request(&input, request, 3).unwrap();
            for (index, part) in [2, 1].into_iter().zip(&part) {
                let expected = (11..51)
                    .flat_map(|y| whole[index][y * 90 + 50..y * 90 + 80].to_vec())
                    .collect::<Vec<_>>();
                assert_eq!(*part, expected);
            }
        }
    }
}

/// A constant image keeps its value at each reduced resolution.
#[test]
fn reduced_resolutions_decode() {
    let (input, _) = coded(8, |_| {});
    let mut spec = SyntheticSpec::new(32, 32);
    spec.irreversible = true;
    spec.trellis = true;
    let constant = SyntheticComponent {
        bits_per_sample: 8,
        signed: false,
        samples: vec![201; 32 * 32],
    };
    let flat = encode(&spec, &[constant]);
    for discard_levels in 0..=2 {
        let request = GeneralPart1Request {
            discard_levels,
            ..GeneralPart1Request::default()
        };
        let samples = decode_request(&flat, request, 1).unwrap().remove(0);
        assert_eq!(samples, vec![201; 1024 >> (2 * discard_levels)]);
        assert_eq!(decode_request(&input, request, 1).unwrap().len(), 3);
    }
}

/// A QCC of the tile, its QCD, a QCC and the QCD of the main header, in that
/// order, select the quantiser with the step.
#[test]
fn the_segment_of_the_step_selects_the_quantiser() {
    let coding = |trellis, deadzones: &[i16]| {
        let mut spec = SyntheticSpec::new(32, 16);
        spec.tile_size = Some((16, 16));
        spec.decomposition_levels = 0;
        spec.irreversible = true;
        spec.trellis = trellis;
        spec.deadzones = deadzones.to_vec();
        spec
    };
    let mut spec = coding(true, &[]);
    spec.component_coding = vec![(1, coding(false, &[500])), (2, coding(false, &[]))];
    let mut tile = SyntheticTileOverride::new(1, coding(false, &[-500]));
    tile.qcd = true;
    tile.component_coding = vec![(2, coding(true, &[]))];
    spec.tile_overrides.push(tile);
    let components = (0..3)
        .map(|index| synthetic_component(8, false, 32, 16, 50 + index))
        .collect::<Vec<_>>();
    let input = encode(&spec, &components);
    assert_eq!(input[6..8], [0x80, 0x06]);
    let signalling = parse_part2_signalling(&input).unwrap().unwrap();
    let quantisers = Quantisers::resolve(&signalling).unwrap().unwrap();
    let selected = [0, 1, 2].map(|component| [0, 1].map(|tile| quantisers.get(tile, component, 0)));
    assert_eq!(
        selected,
        [
            [Quantiser::Trellis, Quantiser::Scalar(-500)],
            [Quantiser::Scalar(500), Quantiser::Scalar(-500)],
            [Quantiser::Scalar(0), Quantiser::Trellis],
        ]
    );
    for (component, decoded) in components.iter().zip(&decode(&input)) {
        assert_eq!(component.samples, *decoded);
    }
}

/// DC offsets, component transforms of Annex J and point transforms of
/// Annex K take components that Annex D dequantises.
#[test]
fn other_transforms_follow_trellis_dequantisation() {
    let mut spec = SyntheticSpec::new(32, 20);
    spec.irreversible = true;
    spec.trellis = true;
    let source = [synthetic_component(8, true, 32, 20, 5)];
    let input = encode(&spec, &source);
    let plain = decode(&input).remove(0);

    let main = [
        (CBD, cbd(&[(8, true)])),
        (MCT, mct(DECORRELATION, 1, Elements::F32(&[-1.0]))),
        (MCC, mcc(1, &[Collection::irreversible(&[0], &[0], 1, 0)])),
        (MCO, mco(&[1])),
    ];
    let negated = plain.iter().map(|sample| (-sample).min(127)).collect();
    let transformed = decode(&with_component_transforms(&input, &main, &[]));
    assert_eq!(transformed, [negated] as [Vec<i64>; 1]);

    let offset = with_dc_offsets(&input, &[dco(Offsets::I16(&[20]))], &[]);
    let moved = plain.iter().map(|sample| (sample + 20).min(127)).collect();
    assert_eq!(decode(&offset), [moved] as [Vec<i64>; 1]);

    let table = nlt(None, (8, false), NEGATIVE);
    let transformed = decode(&with_point_transforms(&input, &[table], &[]));
    let expected: Vec<i64> = plain.iter().map(|sample| 127 - sample).collect();
    assert_eq!(transformed, [expected]);
}

/// The reversible transform has no trellis, a style needs its bit of Rsiz,
/// and the values fit the style.
#[test]
fn misplaced_styles_are_rejected() {
    let reversible = row(8, false, &[1, 2, 3, 4]);
    for payload in [
        &[0x49, 0x48, 0][..],
        &[0x4a, 0x48, 0, 0x48, 0, 0x48, 0, 0x48, 0],
    ] {
        let (construct, message) = refused(&with_quantisation(&reversible, payload));
        assert_eq!(construct, UnsupportedConstruct::PacketDecode);
        assert_eq!(
            message,
            "reversible 5/3 packet planning requires no-quantization QCD/QCC"
        );
    }
    let spec = SyntheticSpec::new(8, 8);
    let input = trellis(&spec, &indices(64), 0);
    assert_eq!(input[6..8], [0x80, 0x04]);
    for bits in [0x01, 0x02] {
        let mut input = input.clone();
        input[7] = bits;
        assert!(rejected(&input).contains("reserved"), "{bits}");
    }
    for payload in [
        &[0x49][..],
        &[0x49, 0x48],
        &[0x49, 0x48, 0, 0x48, 0],
        &[0x4a],
        &[0x4a, 0x48, 0, 0x48],
    ] {
        assert!(rejected(&with_quantisation(&input, payload)).contains("style"));
    }
}

/// No change of a header byte makes a decode panic.
#[test]
fn mutated_headers_do_not_panic() {
    for style in [0, 0x40] {
        let mut spec = SyntheticSpec::new(8, 8);
        spec.decomposition_levels = 1;
        spec.irreversible = true;
        spec.trellis = true;
        spec.code_block_style = style;
        let input = encode(&spec, &[synthetic_component(8, false, 8, 8, 1)]);
        let start = input
            .windows(2)
            .position(|pair| pair == [0xff, 0x93])
            .unwrap();
        let mut decoded = 0;
        for at in 2..start {
            for value in [0, 1, 0x20, 0x7f, 0x80, 0xff, input[at] ^ 1, input[at] ^ 4] {
                let mut input = input.clone();
                input[at] = value;
                let result = decode_request(&input, GeneralPart1Request::default(), 1);
                decoded += usize::from(result.is_ok());
            }
        }
        assert!(decoded > 50, "{decoded}");
    }
}

/// The extensions that stay outside are refused beside this one.
#[test]
fn another_extension_is_refused_by_name() {
    let (input, _) = coded(8, |_| {});
    // A rectangle: its corner, width and height.
    let mut region = vec![0, 1, 3];
    region.extend([0, 0, 2, 2].map(u32::to_be_bytes).concat());
    let mut input = with_dc_offsets(&input, &[(RGN, region)], &[]);
    input[6] |= 0x04;
    assert!(refused(&input).1.contains("shaped region of interest"));
}
