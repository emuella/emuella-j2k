//! What the encoder writes and computes for Part 2, against values worked by
//! hand from the equations and tables of ISO/IEC 15444-2:2021. None is one of
//! the standard's examples. Round trips are in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use super::super::geometry::Orientation;
use super::super::{
    GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeHtPasses, GeneralEncodeMarkers, GeneralEncodeStep,
    Settings, check_grid, encode_with_markers, load_plane, parts, quantize, requirements, widen,
};
use super::*;

/// One, in the units of a gamma parameter.
const ONE: u32 = 1 << 16;
/// The nearest that a gamma parameter gets to a half.
const HALF: u32 = 1 << 15;

fn step(exponent: u8, mantissa: u16) -> GeneralEncodeStep {
    GeneralEncodeStep::new(exponent, mantissa).unwrap()
}

/// Encode 4 by 4 samples of zero in each of `components`.
fn encode(
    components: &[GeneralEncodeComponent<'_>],
    options: &GeneralEncodeOptions,
    part2: GeneralEncodePart2<'_>,
) -> Result<Vec<u8>> {
    encode_with_markers(
        &GeneralEncodeImage::new(4, 4, components),
        options,
        &GeneralEncodeMarkers::default().with_part2(part2),
    )
}

fn plane(bits: u8, signed: bool) -> GeneralEncodeComponent<'static> {
    GeneralEncodeComponent::new(bits, signed, &[0; 64], 16)
}

fn one_level() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_decomposition_levels(1)
}

const NOTHING: GeneralEncodePart2Component<'static> = GeneralEncodePart2Component {
    point_transform: GeneralEncodePointTransform::None,
    deadzone: GeneralEncodeDeadzone::Standard,
    trellis: false,
    decomposition: None,
    kernel: None,
};

const SIGN_MAGNITUDE: GeneralEncodePart2Component<'static> = GeneralEncodePart2Component {
    point_transform: GeneralEncodePointTransform::SignMagnitude,
    ..NOTHING
};

/// The segments between those of `components` components in SIZ and the first
/// SOT.
fn after_siz(codestream: &[u8], components: usize) -> &[u8] {
    let start = 2 + 2 + 38 + 3 * components;
    let end = codestream
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x90, 0, 10])
        .unwrap();
    &codestream[start..end]
}

/// Table A.2 and Table A.10 of Part 1, with and without CAP.
#[test]
fn rsiz_declares_what_is_used() {
    let lossy = |component: GeneralEncodeComponent<'static>| {
        component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)))
    };
    let components = [lossy(plane(8, true))];
    let deadzone = [NOTHING.with_deadzone(GeneralEncodeDeadzone::Derived(1))];
    let all = [deadzone[0].with_point_transform(GeneralEncodePointTransform::SignMagnitude)];
    let none = GeneralEncodePart2::default();
    let offsets = none.with_dc_offsets(GeneralEncodeDcOffsets::Unsigned8(&[3]));
    for (part2, plain, extended) in [
        (none, [0, 0], [0x40, 0]),
        (none.with_components(&[NOTHING]), [0, 0], [0x40, 0]),
        (offsets, [0x80, 1], [0xc0, 1]),
        (none.with_components(&deadzone), [0x80, 2], [0xc0, 2]),
        (
            none.with_components(&[SIGN_MAGNITUDE]),
            [0x82, 0],
            [0xc2, 0],
        ),
        (offsets.with_components(&all), [0x82, 3], [0xc2, 3]),
    ] {
        assert_eq!(part2.is_used(), plain != [0, 0]);
        let codestream = encode(&components, &one_level(), part2).unwrap();
        assert_eq!(codestream[6..8], plain);
        assert_ne!(codestream[45..47], [0xff, 0x50], "no CAP");
        let ht = one_level().with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        ));
        let codestream = encode(&components, &ht, part2).unwrap();
        assert_eq!(codestream[6..8], extended);
        // CAP names Part 15 alone: no bit of Ccap2 has a use here.
        assert_eq!(codestream[45..53], [0xff, 0x50, 0, 8, 0, 2, 0, 0]);
    }
}

/// Scod, SXcod, CAP and Rsiz of a bypass start (A.2.3, A.3.13 and Tables A.2,
/// A.5 and A.11bis, pages 27 to 30 and 51), alone and beside precincts, Part 15
/// and other extensions.
#[test]
fn bypass_starts_follow_annex_a() {
    const BYPASS: u8 = 1;
    let cap = [0xff, 0x50, 0, 8, 0x40, 0, 0, 0, 0x80, 0];
    let bypass = one_level().with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let of = |start| GeneralEncodePart2::default().with_bypass_start(start);
    let components = [plane(8, false)];
    for (start, code) in [
        (GeneralEncodeBypassStart::SecondBitplane, 1),
        (GeneralEncodeBypassStart::ThirdBitplane, 2),
        (GeneralEncodeBypassStart::FourthBitplane, 3),
    ] {
        assert_eq!(of(start).bypass_from(), code + 1);
        let codestream = encode(&components, &bypass, of(start)).unwrap();
        assert_eq!(codestream[6..8], [0xc0, 0]);
        let found = after_siz(&codestream, 1);
        assert_eq!(found[..10], cap);
        #[rustfmt::skip]
        assert_eq!(found[10..26], [
            0xff, 0x52, 0, 14, 0x20, 0, 0, 1, 0, 1, 4, 4, BYPASS, 1, 0, code,
        ]);
        assert_eq!(found[26..28], [0xff, 0x5c]);
        // It is the end of the segment, after the sizes of precincts.
        let mut precincts = [(15, 15); 33];
        precincts[0] = (7, 8);
        let options = bypass.with_precinct_exponents(precincts);
        let codestream = encode(&components, &options, of(start)).unwrap();
        #[rustfmt::skip]
        assert_eq!(after_siz(&codestream, 1)[10..28], [
            0xff, 0x52, 0, 16, 0x21, 0, 0, 1, 0, 1, 4, 4, BYPASS, 1, 0x87, 0xff, 0, code,
        ]);
    }

    // A second component of HT code-blocks without the style, whose COC has no
    // such field, in a codestream with DC offsets.
    let ht = one_level()
        .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        ))
        .coding();
    let components = [components[0], components[0].with_coding(&ht)];
    let part2 = of(GeneralEncodeBypassStart::FourthBitplane)
        .with_dc_offsets(GeneralEncodeDcOffsets::Unsigned8(&[128, 128]));
    let codestream = encode(&components, &bypass, part2).unwrap();
    assert_eq!(codestream[6..8], [0xc0, 1]);
    let found = after_siz(&codestream, 2);
    // The bits of Pcap and the fields after it go by the number of the part.
    assert_eq!(found[..10], [0xff, 0x50, 0, 10, 0x40, 2, 0, 0, 0x80, 0]);
    // Both kinds of code-block, by component.
    assert_eq!(found[10] & 0b1100_1000, 0b1000_0000);
    assert_eq!(found[12..16], [0xff, 0x52, 0, 14]);
    assert_eq!(found[16..28], [0x20, 0, 0, 1, 0, 1, 4, 4, BYPASS, 1, 0, 3]);
    #[rustfmt::skip]
    assert_eq!(found[37..48], [0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0x40, 1]);

    // Of a stage, the codestream's component has the style.
    let quantized = GeneralEncodeQuantization::ScalarDerived(step(8, 0));
    let components = [plane(8, false).with_quantization(quantized)];
    let collections = [GeneralEncodeComponentCollection::new(&[0], &[0])];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    let part2 = of(GeneralEncodeBypassStart::SecondBitplane).with_component_stages(&stages);
    let codestream = encode(&components, &bypass, part2).unwrap();
    assert_eq!(codestream[6..8], [0xc1, 0]);
    assert_eq!(
        after_siz(&codestream, 1)[10..26],
        [
            0xff, 0x52, 0, 14, 0x20, 0, 0, 1, 2, 1, 4, 4, BYPASS, 0, 0, 1
        ]
    );
}

/// A start is refused where no code-block that the codestream has is one with a
/// bypass.
#[test]
fn a_bypass_start_needs_a_bypass() {
    let part2 =
        GeneralEncodePart2::default().with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane);
    let refused = |components: &[GeneralEncodeComponent<'_>], options, part2| {
        let error = encode(components, options, part2).unwrap_err();
        matches!(
            error,
            GeneralEncodeError::InvalidParameter {
                parameter: "bypass_start",
                component: None,
                ..
            }
        )
    };
    let plain = one_level();
    let bypass = plain.with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let own = bypass.coding();
    let lossy = |component: GeneralEncodeComponent<'static>| {
        component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)))
    };
    let components = [lossy(plane(8, true)); 2];
    assert!(refused(&components, &plain, part2));
    let with_own = [components[0], components[1].with_coding(&own)];
    assert!(encode(&with_own, &plain, part2).is_ok());
    let ht = plain
        .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Refinement,
        ))
        .coding();
    let none = components.map(|component| component.with_coding(&ht));
    assert!(refused(&none, &bypass, part2));
    // The codestream has the first of these alone.
    let twice = [GeneralEncodeComponentCollection::new(&[0], &[0, 1])
        .with_array(GeneralEncodeArray::Signed16(&[1, 1]))];
    let twice = [GeneralEncodeComponentStage::new(&twice)];
    let part2 = part2.with_component_stages(&twice);
    assert!(refused(&with_own, &plain, part2));
    let with_own = [with_own[1], with_own[0]];
    assert!(encode(&with_own, &plain, part2).is_ok());
}

/// Adjustments of zero, and parameters that ask for nothing, leave a Part 1
/// codestream as it is.
#[test]
fn nothing_used_changes_nothing() {
    let steps = [step(8, 0), step(9, 1), step(9, 2), step(10, 3)];
    for quantization in [
        GeneralEncodeQuantization::ScalarDerived(step(8, 5)),
        GeneralEncodeQuantization::ScalarExpounded(&steps),
    ] {
        let components = [plane(8, false).with_quantization(quantization); 2];
        let plain = encode(&components, &one_level(), GeneralEncodePart2::default()).unwrap();
        let mut idle = vec![
            [NOTHING; 2],
            [NOTHING.with_deadzone(GeneralEncodeDeadzone::Derived(0)); 2],
        ];
        if quantization == GeneralEncodeQuantization::ScalarExpounded(&steps) {
            idle.push([NOTHING.with_deadzone(GeneralEncodeDeadzone::Expounded(&[0; 4])); 2]);
        }
        for own in idle {
            let part2 = GeneralEncodePart2::default().with_components(&own);
            assert_eq!(encode(&components, &one_level(), part2).unwrap(), plain);
        }
    }
}

/// Equation A-1 and Tables A.20 and A.21, one segment for each type.
#[test]
fn dc_offset_segments_follow_annex_a() {
    let part2 = |offsets| GeneralEncodePart2::default().with_dc_offsets(offsets);
    let components = [
        plane(12, true),
        plane(12, false).with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0))),
    ];
    #[rustfmt::skip]
    let cases: [(GeneralEncodeDcOffsets<'_>, &[u8]); 4] = [
        (
            GeneralEncodeDcOffsets::Unsigned8(&[0, 200]),
            &[0xff, 0x70, 0, 5, 0, 0, 200],
        ),
        (
            GeneralEncodeDcOffsets::Signed16(&[-2, 0x123]),
            &[0xff, 0x70, 0, 7, 1, 0xff, 0xfe, 0x01, 0x23],
        ),
        (
            // Sign, eight bits of exponent plus 127, and the fraction:
            // -3 is -2^1 * 1.5, and 0.375 is 2^-2 * 1.5.
            GeneralEncodeDcOffsets::Float32(&[-3.0, 0.375]),
            &[0xff, 0x70, 0, 11, 2, 0xc0, 0x40, 0, 0, 0x3e, 0xc0, 0, 0],
        ),
        (
            // Eleven bits of exponent plus 1023: 20 is 2^4 * 1.25.
            GeneralEncodeDcOffsets::Float64(&[-3.0, 20.0]),
            &[
                0xff, 0x70, 0, 19, 3,
                0xc0, 0x08, 0, 0, 0, 0, 0, 0,
                0x40, 0x34, 0, 0, 0, 0, 0, 0,
            ],
        ),
    ];
    for (offsets, expected) in cases {
        let codestream = encode(&components, &one_level(), part2(offsets)).unwrap();
        let segments = after_siz(&codestream, 2);
        assert!(segments.ends_with(expected), "{segments:02x?}");
    }
}

/// Equation A-7 and Tables A.43 to A.46, one segment for each transform.
#[test]
fn point_transform_segments_follow_annex_a() {
    let gamma = GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(
        [0x02_0000, 0x01_0002, 0x00_0003, 0x01_0405, 0x00_0006],
        9,
    ));
    let table = |precision, values, signed| {
        GeneralEncodePointTransform::Table(
            GeneralEncodePointTable::new(precision, values, 10)
                .with_range(0x0102_0304, 0xf000_0001)
                .with_coded_signed(signed),
        )
    };
    #[rustfmt::skip]
    let cases: [(GeneralEncodePointTransform<'_>, u8, bool, u8, &[u8]); 5] = [
        // The depth in SIZ, less one, with the sign above it; then the
        // segment, in which 16 unsigned bits are 15 and signed ones 0x8f.
        (GeneralEncodePointTransform::SignMagnitude, 16, true, 0x8f, &[
            0xff, 0x76, 0, 6, 0xff, 0xff, 0x8f, 3,
        ]),
        (gamma, 16, false, 8, &[
            0xff, 0x76, 0, 21, 0xff, 0xff, 15, 1,
            2, 0, 0, 1, 0, 2, 0, 0, 3, 1, 4, 5, 0, 0, 6,
        ]),
        (table(7, &[0, 1, 127], false), 16, true, 9, &[
            0xff, 0x76, 0, 20, 0xff, 0xff, 0x8f, 2,
            0, 2, 1, 2, 3, 4, 0xf0, 0, 0, 1, 7, 0, 1, 127,
        ]),
        (table(9, &[2, 0x1ff], true), 32, false, 0x89, &[
            0xff, 0x76, 0, 21, 0xff, 0xff, 31, 2,
            0, 1, 1, 2, 3, 4, 0xf0, 0, 0, 1, 9, 0, 2, 1, 0xff,
        ]),
        (table(17, &[2, 0x1_0203], false), 16, false, 9, &[
            0xff, 0x76, 0, 25, 0xff, 0xff, 15, 2,
            0, 1, 1, 2, 3, 4, 0xf0, 0, 0, 1, 17, 0, 0, 0, 2, 0, 1, 2, 3,
        ]),
    ];
    for (transform, bits, signed, declared, expected) in cases {
        let own = [NOTHING.with_point_transform(transform)];
        let part2 = GeneralEncodePart2::default().with_components(&own);
        let image = [plane(bits, signed)];
        let markers = GeneralEncodeMarkers::default().with_part2(part2);
        let image = GeneralEncodeImage::new(4, 4, &image);
        let mut segments = Vec::new();
        part2
            .check(&image, &one_level(), markers.quality_layers)
            .unwrap();
        part2.put_segments(&mut segments, &image);
        assert_eq!(segments, expected);
        assert_eq!(part2.segment_bytes(&image), expected.len());
        // Zero is the lowest sample of an unsigned component alone, which
        // makes no difference to the header.
        let codestream = encode_with_markers(&image, &one_level(), &markers).unwrap();
        assert_eq!(codestream[42], declared);
        assert!(after_siz(&codestream, 1).ends_with(expected));
    }
}

/// One segment names every component only where it is right for all.
#[test]
fn point_transforms_are_named_for_all_components_or_each() {
    let written = |components: &[GeneralEncodeComponent<'_>], own: &[_]| {
        let part2 = GeneralEncodePart2::default()
            .with_components(own)
            .with_dc_offsets(GeneralEncodeDcOffsets::Unsigned8(&[1; 3][..own.len()]));
        let codestream = encode(components, &one_level(), part2).unwrap();
        let segments = after_siz(&codestream, components.len());
        let start = segments.windows(2).position(|bytes| bytes == [0xff, 0x70]);
        segments[start.unwrap() + 5 + own.len()..].to_vec()
    };
    let wide = plane(12, true);
    let narrow = plane(8, true);
    let both = [SIGN_MAGNITUDE; 2];
    #[rustfmt::skip]
    let cases: [(&[_], &[_], &[u8]); 4] = [
        (&[wide; 2], &both, &[0xff, 0x76, 0, 6, 0xff, 0xff, 0x8b, 3]),
        (&[wide, narrow], &both, &[
            0xff, 0x76, 0, 6, 0, 0, 0x8b, 3,
            0xff, 0x76, 0, 6, 0, 1, 0x87, 3,
        ]),
        (&[wide; 2], &[NOTHING, SIGN_MAGNITUDE], &[0xff, 0x76, 0, 6, 0, 1, 0x8b, 3]),
        (&[wide; 3], &[SIGN_MAGNITUDE, SIGN_MAGNITUDE, NOTHING], &[
            0xff, 0x76, 0, 6, 0, 0, 0x8b, 3,
            0xff, 0x76, 0, 6, 0, 1, 0x8b, 3,
        ]),
    ];
    for (components, own, expected) in cases {
        assert_eq!(written(components, own), expected);
    }
}

/// Table A.12's three styles, in QCD and in QCC.
#[test]
fn deadzone_styles_follow_annex_a() {
    let derived = GeneralEncodeQuantization::ScalarDerived(step(8, 0x155));
    let steps = [step(8, 0), step(9, 1), step(10, 2), step(11, 0x7ff)];
    let expounded = GeneralEncodeQuantization::ScalarExpounded(&steps);
    let adjustments = [1, -2, 0x1234, i16::MIN];
    #[rustfmt::skip]
    let cases: [(GeneralEncodeQuantization<'_>, GeneralEncodeDeadzone<'_>, &[u8]); 3] = [
        // Two guard bits and the style; the adjustment comes before its step,
        // of five bits of exponent and eleven of mantissa.
        (derived, GeneralEncodeDeadzone::Derived(-3), &[
            0x43, 0xff, 0xfd, 0x41, 0x55,
        ]),
        (expounded, GeneralEncodeDeadzone::Derived(0x4000), &[
            0x44, 0x40, 0, 0x40, 0, 0x48, 1, 0x50, 2, 0x5f, 0xff,
        ]),
        (expounded, GeneralEncodeDeadzone::Expounded(&adjustments), &[
            0x45,
            0, 1, 0x40, 0,
            0xff, 0xfe, 0x48, 1,
            0x12, 0x34, 0x50, 2,
            0x80, 0, 0x5f, 0xff,
        ]),
    ];
    for (quantization, deadzone, expected) in cases {
        let components = [
            plane(8, false),
            plane(8, false).with_quantization(quantization),
        ];
        let own = [NOTHING, NOTHING.with_deadzone(deadzone)];
        let part2 = GeneralEncodePart2::default().with_components(&own);
        let codestream = encode(&components, &one_level(), part2).unwrap();
        let mut coded = vec![0xff, 0x5d, 0, expected.len() as u8 + 3, 1];
        coded.extend(expected);
        let segments = after_siz(&codestream, 2);
        assert!(segments.ends_with(&coded), "{segments:02x?}");

        let part2 = GeneralEncodePart2::default().with_components(&own[1..]);
        let codestream = encode(&components[1..], &one_level(), part2).unwrap();
        let mut coded = vec![0xff, 0x5c, 0, expected.len() as u8 + 2];
        coded.extend(expected);
        assert!(after_siz(&codestream, 1).ends_with(&coded));
    }
    // Components that differ in the deadzone alone have quantisations of their
    // own.
    let components = [plane(8, false).with_quantization(derived); 2];
    let own =
        [1, 2].map(|adjustment| NOTHING.with_deadzone(GeneralEncodeDeadzone::Derived(adjustment)));
    let part2 = GeneralEncodePart2::default().with_components(&own);
    let codestream = encode(&components, &one_level(), part2).unwrap();
    assert!(after_siz(&codestream, 2).ends_with(&[0xff, 0x5d, 0, 8, 1, 0x43, 0, 2, 0x41, 0x55]));
}

/// Table A.12's two styles of a trellis, in QCD and in QCC, beside bit 2 of
/// Rsiz (Table A.2). Their steps are written as Part 1's are.
#[test]
fn trellis_styles_follow_annex_a() {
    let derived = GeneralEncodeQuantization::ScalarDerived(step(8, 0x155));
    let steps = [step(8, 0), step(9, 1), step(10, 2), step(11, 0x7ff)];
    let expounded = GeneralEncodeQuantization::ScalarExpounded(&steps);
    let trellis = NOTHING.with_trellis(true);
    #[rustfmt::skip]
    let cases: [(GeneralEncodeQuantization<'_>, &[u8]); 2] = [
        // Two guard bits and the style, then five bits of exponent and eleven
        // of mantissa for each step.
        (derived, &[0x49, 0x41, 0x55]),
        (expounded, &[0x4a, 0x40, 0, 0x48, 1, 0x50, 2, 0x5f, 0xff]),
    ];
    for (quantization, expected) in cases {
        let component = plane(8, false).with_quantization(quantization);
        // One component of two has a trellis, and the other none.
        for (components, own) in [
            ([plane(8, false), component], [NOTHING, trellis]),
            ([component; 2], [NOTHING, trellis]),
        ] {
            let part2 = GeneralEncodePart2::default().with_components(&own);
            let codestream = encode(&components, &one_level(), part2).unwrap();
            assert_eq!(codestream[6..8], [0x80, 4]);
            let mut coded = vec![0xff, 0x5d, 0, expected.len() as u8 + 3, 1];
            coded.extend(expected);
            let segments = after_siz(&codestream, 2);
            assert!(segments.ends_with(&coded), "{segments:02x?}");
        }
        for (own, rsiz) in [
            (trellis, [0x80, 4]),
            (
                trellis.with_deadzone(GeneralEncodeDeadzone::Derived(0)),
                [0x80, 4],
            ),
            (
                trellis.with_point_transform(GeneralEncodePointTransform::SignMagnitude),
                [0x82, 4],
            ),
        ] {
            let own = [own];
            let part2 = GeneralEncodePart2::default().with_components(&own);
            let components = [component];
            let codestream = encode(&components, &one_level(), part2).unwrap();
            assert_eq!(codestream[6..8], rsiz);
            let mut coded = vec![0xff, 0x5c, 0, expected.len() as u8 + 2];
            coded.extend(expected);
            let mut segments = after_siz(&codestream, 1);
            if rsiz[0] & 2 != 0 {
                // NLT of an unsigned component of eight bits ends the header.
                segments = segments
                    .strip_suffix(&[0xff, 0x76, 0, 6, 0xff, 0xff, 7, 3])
                    .unwrap();
            }
            assert!(segments.ends_with(&coded), "{segments:02x?}");

            let ht = one_level().with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            ));
            let codestream = encode(&components, &ht, part2).unwrap();
            assert_eq!(codestream[6..8], [rsiz[0] | 0x40, 4]);
            assert_eq!(codestream[45..53], [0xff, 0x50, 0, 8, 0, 2, 0, 0]);
        }
    }
}

/// A code-block of one row that the 9-7 transform leaves alone: of the samples
/// less 128, in half steps of 4, the values 5, 5, 4, 7, -8, 10 and -5 are those
/// of the indices 3, 3, 2, 4, -4, 5 and -3 along states 0, 4, 2, 1, 4, 6 and 3.
/// It decodes to the samples: the 4 alone moves, by an eighth of a half step to
/// 143.5, which rounds back to the even 144.
#[test]
fn indices_are_those_of_the_trellis() {
    let values = [5, 5, 4, 7, -8, 10, -5];
    let samples = values.map(|value| (128 + 4 * value) as u8);
    // 2^(8 - 5) is a step of 8.
    let component = GeneralEncodeComponent::new(8, false, &samples, 1)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(step(5, 0)));
    let components = [component];
    let image = GeneralEncodeImage::new(1, 7, &components);
    let own = [NOTHING.with_trellis(true)];
    let markers = GeneralEncodeMarkers::default()
        .with_part2(GeneralEncodePart2::default().with_components(&own));
    // States follow stripes of four rows, one column wide.
    for coder in crate::general_encode::rate::tests::CODERS {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(0)
            .with_block_coder(coder);
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        let decoded = crate::general_encode::rate::tests::decoded(&codestream, None);
        assert_eq!(decoded.components[0].samples, samples, "{coder:?}");
    }
}

/// Refinement passes could only end a high-throughput code-block where a
/// decoder cannot follow the trellis, so there are none.
#[test]
fn a_trellis_has_no_high_throughput_refinement_passes() {
    let samples: Vec<u8> = (0..256_u32).map(|n| (n * n * 37 / 11) as u8).collect();
    let component = GeneralEncodeComponent::new(8, false, &samples, 16)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(step(7, 0)));
    let components = [component];
    let image = GeneralEncodeImage::new(16, 16, &components);
    let encoded = |passes, own| {
        let own = [own];
        let options = one_level().with_block_coder(GeneralEncodeBlockCoder::HighThroughput(passes));
        let markers = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_components(&own));
        encode_with_markers(&image, &options, &markers).unwrap()
    };
    let [cleanup, refinement] = [
        GeneralEncodeHtPasses::Cleanup,
        GeneralEncodeHtPasses::Refinement,
    ]
    .map(|passes| [NOTHING, NOTHING.with_trellis(true)].map(|own| encoded(passes, own)));
    assert_ne!(cleanup[0], refinement[0]);
    // What tells of the passes, in Ccap15, is about the scalar quantiser too.
    assert_eq!(cleanup[1][55..], refinement[1][55..]);
}

/// What `own` makes of the samples of a component of `bits` bits.
fn transformed(
    transform: GeneralEncodePointTransform<'_>,
    (bits, signed): (u8, bool),
) -> impl Fn(i64) -> i64 {
    move |sample| {
        let components = [plane(bits, signed)];
        let own = [NOTHING.with_point_transform(transform)];
        let image = GeneralEncodeImage::new(4, 4, &components);
        let part2 = GeneralEncodePart2::default().with_components(&own);
        part2
            .check(&image, &one_level(), GeneralEncodeLayers::One)
            .unwrap();
        part2.coded(0, &image, &one_level()).forward(sample)
    }
}

/// PDF page 150: a negative sample gives up its two's complement.
#[test]
fn sign_magnitude_follows_annex_k() {
    let forward = transformed(GeneralEncodePointTransform::SignMagnitude, (8, true));
    // -(-128 + 128) - 1 would leave out the sign, which counts -128.
    let samples = [0, 1, 127, -1, -2, -127, -128];
    assert_eq!(samples.map(&forward), [0, 1, 127, -128, -127, -2, -1]);
    let forward = transformed(GeneralEncodePointTransform::SignMagnitude, (8, false));
    assert_eq!([0, 200].map(forward), [0, 200]);
}

/// Equation K-1 worked by hand. The value coded is the middle of those that
/// decode to the sample, or the nearest.
#[test]
fn gammas_follow_annex_k() {
    // y = z^2 on scales from zero to one, with next to no linear piece.
    let square = |coded_bits| {
        GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(
            [2 * ONE, ONE, 0, ONE, 0],
            coded_bits,
        ))
    };
    let forward = transformed(square(8), (8, false));
    // 0 and 1 decode to 0 and to sqrt(255) = 15.97, which is nearest to 9 and
    // above, 8 being as far from both; 39 decodes to 99.7 and 40 to 101.
    let samples = [0, 1, 8, 9, 16, 100, 255];
    assert_eq!(samples.map(forward), [0, 0, 0, 1, 1, 39, 255]);
    // In ten bits 99.5 to 100.5 is 155.8 to 158.9, and from 254.5 up is from
    // 1019.0 up.
    let forward = transformed(square(10), (8, false));
    assert_eq!([0, 100, 255].map(forward), [0, 157, 1021]);

    // y = z / 2 up to a quarter, and 1.5 z - 0.5 above.
    let pieces = GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(
        [ONE, HALF, ONE / 4, ONE + HALF, HALF],
        8,
    ));
    let forward = transformed(pieces, (8, false));
    // 25 and 26 decode to 50 and 52; 178 and 179 both to 204, by 203.7 and
    // 204.3; 253 and 254 both to 254, by 253.7 and 254.3; 255 to itself.
    let samples = [0, 50, 51, 52, 204, 254, 255];
    assert_eq!(samples.map(forward), [0, 25, 25, 26, 178, 253, 255]);
}

/// Equations K-6 to K-9 the other way round, by hand.
#[test]
fn tables_follow_annex_k() {
    let table = GeneralEncodePointTransform::Table;
    // Sixteen coded values 17 apart: 25 is nearer to 17 and 26 to 34.
    let forward = transformed(
        table(GeneralEncodePointTable::new(8, &[0, 255], 4)),
        (8, false),
    );
    assert_eq!([0, 17, 25, 26, 255].map(forward), [0, 1, 1, 2, 15]);
    // Of four coded values, at 0, 2/3, 4/3 and 2 of the two intervals, the
    // first two decode to nothing, the third to a third of the range. The
    // second is the last below 40, which nothing decodes to.
    let bent = GeneralEncodePointTable::new(2, &[0, 0, 3], 2);
    let forward = transformed(table(bent), (8, false));
    assert_eq!([0, 40, 85, 255].map(forward), [0, 1, 2, 3]);
    // The same, with either side of the transform shifted by half its range.
    let forward = transformed(table(bent), (8, true));
    assert_eq!([-128, -88, -43, 127].map(forward), [0, 1, 2, 3]);
    let forward = transformed(table(bent.with_coded_signed(true)), (8, false));
    assert_eq!([0, 40, 85, 255].map(forward), [-2, -1, 0, 1]);
    // From one to two thirds of the range: below and above are flat.
    let short = GeneralEncodePointTable::new(8, &[0, 255], 2).with_range(0x5555_5555, 0xaaaa_aaaa);
    let forward = transformed(table(short), (8, false));
    assert_eq!([0, 127, 128, 255].map(forward), [0, 1, 2, 2]);
}

/// Every sample gets a coded value that decodes as near to it as any does.
/// The decoder's side is written anew here from Equations K-2 and K-6 to K-9,
/// in floating point.
#[test]
fn no_coded_value_decodes_nearer() {
    let curve = [0.0, 0.05, 0.05, 0.4, 0.45, 1.0];
    let entries = curve.map(|value: f64| (value * 4095.0) as u32);
    type Decoded = fn(f64) -> f64;
    let from_table: Decoded = |y| {
        let entries =
            [0.0, 0.05, 0.05, 0.4, 0.45, 1.0].map(|value: f64| (value * 4095.0).trunc() / 4095.0);
        let along = y * 5.0;
        let index = (along as usize).min(4);
        entries[index] + (entries[index + 1] - entries[index]) * (along - index as f64)
    };
    // y = 5 z up to a tenth, and 1.1 z^0.45 - 0.1 or so above.
    let parameters = [29491, 5 * ONE, 6553, ONE + 6554, 6554];
    let from_gamma: Decoded = |y| {
        let part = |raw: u32| f64::from(raw >> 16) + f64::from(raw & 0xffff) / 65535.0;
        if y <= part(6553) {
            y / 5.0
        } else {
            ((y + part(6554)) / part(ONE + 6554)).powf(1.0 / part(29491))
        }
    };
    for (coded_bits, bits) in [(8, 8), (10, 8), (8, 10), (12, 6), (5, 12)] {
        let transforms = [
            (
                GeneralEncodePointTransform::Table(GeneralEncodePointTable::new(
                    12, &entries, coded_bits,
                )),
                from_table,
            ),
            (
                GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(parameters, coded_bits)),
                from_gamma,
            ),
        ];
        for (transform, decoded) in transforms {
            let forward = transformed(transform, (bits, false));
            let scale = |bits| f64::from((1_u32 << bits) - 1);
            let decode = |value: i64| {
                let value = decoded(value as f64 / scale(coded_bits)) * scale(bits);
                value.round_ties_even().min(scale(bits)) as i64
            };
            let codes: Vec<i64> = (0..1 << coded_bits).map(decode).collect();
            let mut last = 0;
            for sample in 0..1_i64 << bits {
                let value = forward(sample);
                let nearest = codes
                    .iter()
                    .map(|code| (code - sample).abs())
                    .min()
                    .unwrap();
                assert_eq!((codes[value as usize] - sample).abs(), nearest, "{sample}");
                assert!(value >= last, "larger samples get no smaller codes");
                last = value;
            }
        }
    }
}

/// The samples that the transforms after them take, and the guard bits in QCD.
/// Equation B-3 takes the offset from each.
#[test]
fn offsets_are_subtracted() {
    let loaded = |component: GeneralEncodeComponent<'_>, samples: &[u8], offset: f64| {
        let components = [GeneralEncodeComponent {
            samples,
            stride_bytes: samples.len(),
            ..component
        }];
        let image = GeneralEncodeImage::new(samples.len() as u32, 1, &components);
        let offsets = [offset];
        let part2 = GeneralEncodePart2::default()
            .with_dc_offsets(GeneralEncodeDcOffsets::Float64(&offsets));
        let options = one_level();
        part2.check(&image, &options, GeneralEncodeLayers::One)?;
        let grid = check_grid(&image, &options)?;
        let part = parts(&image, &Settings::plain(&options), part2, &grid, grid.image)
            .next()
            .unwrap();
        let plane = load_plane(&part, &Execution::unlimited())?;
        Ok((widen(plane, &part.coded)?, part.quantization.guard_bits))
    };
    let lossy = |signed| {
        plane(8, signed).with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)))
    };
    let bytes = [0, 100, 255];
    // Half the range is what Part 1 subtracts.
    for (offset, expected, guard_bits) in [
        (128.0, [-128.0, -28.0, 127.0], 2),
        (100.0, [-100.0, 0.0, 155.0], 3),
        (0.0, [0.0, 100.0, 255.0], 3),
        (255.0, [-255.0, -155.0, 0.0], 3),
        (-1.0, [1.0, 101.0, 256.0], 3),
        (-2.0, [2.0, 102.0, 257.0], 4),
        (1000.0, [-1000.0, -900.0, -745.0], 5),
        (1e4, [-1e4, -9900.0, -9745.0], 7),
    ] {
        let result: Result<_> = loaded(plane(8, false), &bytes, offset);
        assert_eq!(result, Ok((expected.to_vec(), guard_bits)));
    }
    // A signed component has no shift of its own: 100 and 255 are 100 and -1.
    for (offset, expected, guard_bits) in [
        (0.0, [0.0, 100.0, -1.0], 2),
        (-1.0, [1.0, 101.0, 0.0], 2),
        (1.0, [-1.0, 99.0, -2.0], 3),
        (0.75, [-0.75, 99.25, -1.75], 3),
        (-128.25, [128.25, 228.25, 127.25], 3),
    ] {
        let result: Result<_> = loaded(lossy(true), &bytes, offset);
        assert_eq!(result, Ok((expected.to_vec(), guard_bits)));
    }
    // 2^26 is the farthest that a sample may be from zero.
    let farthest = f64::from(1 << 26);
    for (offset, admitted) in [
        (farthest, true),
        (farthest + 0.5, false),
        (-farthest + 255.0, true),
        (-farthest + 254.0, false),
        (f64::MAX, false),
        (-f64::MAX, false),
    ] {
        let result: Result<_> = loaded(lossy(false), &bytes, offset);
        assert_eq!(result.is_ok(), admitted, "{offset}");
    }
}

/// Under a component transform every component has room for the offsets of
/// all three.
#[test]
fn offsets_under_the_component_transform_widen_all_three() {
    let components = [plane(8, false); 4];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let part2 = GeneralEncodePart2::default()
        .with_dc_offsets(GeneralEncodeDcOffsets::Signed16(&[128, 128, 1000, 0]));
    // Samples less 1000 are within 2^10, three bits more than 128. Those of
    // component 3 are up to 255.
    for (transform, extra) in [(false, [0, 0, 3, 1]), (true, [3, 3, 3, 1])] {
        let options = one_level().with_component_transform(transform);
        let found = [0, 1, 2, 3].map(|index| part2.coded(index, &image, &options).extra_guard_bits);
        assert_eq!(found, extra);
    }
}

/// Equation C-4 by hand: for steps of 2 and adjustments of a half, minus a
/// half, minus one and all but 2^-15.
#[test]
fn deadzones_follow_annex_c() {
    let quantized = |adjustment, values: [f64; 4]| {
        let steps = [step(7, 0), step(8, 0), step(8, 0), step(9, 0)];
        let components = [
            plane(8, false).with_quantization(GeneralEncodeQuantization::ScalarExpounded(&steps))
        ];
        let image = GeneralEncodeImage::new(2, 2, &components);
        let own = [NOTHING.with_deadzone(GeneralEncodeDeadzone::Derived(adjustment))];
        let part2 = GeneralEncodePart2::default().with_components(&own);
        let options = one_level();
        let grid = check_grid(&image, &options).unwrap();
        let part = parts(&image, &Settings::plain(&options), part2, &grid, grid.image)
            .next()
            .unwrap();
        quantize(&part, &values, 2).unwrap()
    };
    assert_eq!(quantized(1 << 14, [0.99, 1.0, -1.0, -0.99]), [0, 1, -1, 0]);
    assert_eq!(quantized(1 << 14, [2.99, 3.0, -3.0, -2.99]), [1, 2, -2, -1]);
    assert_eq!(
        quantized(-(1 << 14), [2.99, 3.0, -3.0, -2.99]),
        [0, 1, -1, 0]
    );
    assert_eq!(quantized(-(1 << 14), [4.99, 5.0, -5.0, 0.0]), [1, 2, -2, 0]);
    assert_eq!(quantized(i16::MIN, [3.99, 4.0, -4.0, -3.99]), [0, 1, -1, 0]);
    assert_eq!(quantized(i16::MIN, [5.99, 6.0, -6.0, 0.5]), [1, 2, -2, 0]);
    let least = 2.0 / 32768.0;
    assert_eq!(
        quantized(i16::MAX, [least, -least, least * 0.99, 2.0]),
        [1, -1, 0, 1]
    );
}

/// Each sub-band takes its own adjustment: LL, HL, LH and HH.
#[test]
fn expounded_deadzones_reach_their_sub_bands() {
    let own = GeneralEncodeDeadzone::Expounded(&[1, 2, 3, 4, 5, 6, 7]);
    let found = [
        (0, Orientation::Ll),
        (1, Orientation::Hl),
        (1, Orientation::Lh),
        (1, Orientation::Hh),
        (2, Orientation::Hl),
        (2, Orientation::Lh),
        (2, Orientation::Hh),
    ]
    .map(|(resolution, orientation)| own.adjustment(&SubBand::dyadic(2, resolution, orientation)));
    assert_eq!(found, [1, 2, 3, 4, 5, 6, 7]);
}

/// What has no form or no meaning in a codestream is refused by name, before
/// any sample is read.
#[test]
fn parameters_outside_part_2_are_refused() {
    let refusal = |component: GeneralEncodeComponent<'_>, own, options: &GeneralEncodeOptions| {
        let own = [NOTHING, own];
        let components = [plane(8, false), component];
        let markers = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_components(&own));
        match requirements(
            &GeneralEncodeImage::new(4, 4, &components),
            options,
            &markers,
        ) {
            Err(GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(1),
                ..
            }) => parameter,
            other => panic!("{other:?}"),
        }
    };
    let options = one_level();
    let point = |component, transform| {
        let own = NOTHING.with_point_transform(transform);
        refusal(component, own, &options)
    };
    let gamma = |parameters, bits| {
        GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(parameters, bits))
    };
    let identity = [ONE, ONE, 0, ONE, 0];
    let mut refused = Vec::new();
    for place in [0, 1, 3] {
        let mut zero = identity;
        zero[place] = 0;
        refused.push((plane(8, false), gamma(zero, 8)));
    }
    for place in 0..5 {
        let mut wide = identity;
        wide[place] = 1 << 24;
        refused.push((plane(8, false), gamma(wide, 8)));
    }
    refused.extend([
        (plane(8, true), gamma(identity, 8)),
        (plane(8, false), gamma(identity, 0)),
        (plane(8, false), gamma(identity, 28)),
        // Up to a half as it is, then from a quarter on.
        (plane(8, false), gamma([ONE, ONE, HALF, 2 * ONE, 0], 8)),
    ]);
    let table = GeneralEncodePointTable::new(8, &[0, 255], 8);
    let long = [0; MAX_TABLE_VALUES + 1];
    refused.extend(
        [
            table.with_range(5, 5),
            table.with_range(5, 4),
            GeneralEncodePointTable::new(0, &[0, 0], 8),
            GeneralEncodePointTable::new(33, &[0, 0], 8),
            GeneralEncodePointTable::new(7, &[0, 128], 8),
            GeneralEncodePointTable::new(8, &[0], 8),
            GeneralEncodePointTable::new(8, &[], 8),
            GeneralEncodePointTable::new(8, &long, 27),
            GeneralEncodePointTable::new(8, &[0, 1, 2], 1),
            GeneralEncodePointTable::new(8, &[1, 0], 8),
            GeneralEncodePointTable::new(8, &[0, 255], 0),
            GeneralEncodePointTable::new(8, &[0, 255], 28),
            GeneralEncodePointTable::new(8, &[0, 255], 255),
        ]
        .map(|table| (plane(8, false), GeneralEncodePointTransform::Table(table))),
    );
    for (component, transform) in refused {
        assert_eq!(
            point(component, transform),
            "point_transform",
            "{transform:?}"
        );
    }
    for bits in [0, 33, 255] {
        for transform in [
            gamma(identity, 8),
            GeneralEncodePointTransform::Table(table),
        ] {
            assert_eq!(point(plane(bits, false), transform), "bits_per_sample");
        }
    }
    for bits in [0, 28, 255] {
        let transform = GeneralEncodePointTransform::SignMagnitude;
        assert_eq!(point(plane(bits, true), transform), "bits_per_sample");
    }

    let steps = [step(8, 0); 4];
    let derived = GeneralEncodeQuantization::ScalarDerived(steps[0]);
    let expounded = GeneralEncodeQuantization::ScalarExpounded(&steps);
    for (quantization, deadzone) in [
        (
            GeneralEncodeQuantization::Reversible,
            GeneralEncodeDeadzone::Derived(1),
        ),
        (
            GeneralEncodeQuantization::Reversible,
            GeneralEncodeDeadzone::Derived(0),
        ),
        (
            GeneralEncodeQuantization::Reversible,
            GeneralEncodeDeadzone::Expounded(&[1; 4]),
        ),
        (derived, GeneralEncodeDeadzone::Expounded(&[1; 4])),
        (expounded, GeneralEncodeDeadzone::Expounded(&[1; 3])),
        (expounded, GeneralEncodeDeadzone::Expounded(&[1; 7])),
        (expounded, GeneralEncodeDeadzone::Expounded(&[])),
    ] {
        let component = plane(8, false).with_quantization(quantization);
        let own = NOTHING.with_deadzone(deadzone);
        assert_eq!(
            refusal(component, own, &options),
            "deadzone",
            "{deadzone:?}"
        );
    }

    let trellis = NOTHING.with_trellis(true);
    for (quantization, deadzone) in [
        (
            GeneralEncodeQuantization::Reversible,
            GeneralEncodeDeadzone::Standard,
        ),
        (derived, GeneralEncodeDeadzone::Derived(-1)),
        (expounded, GeneralEncodeDeadzone::Derived(1)),
        (expounded, GeneralEncodeDeadzone::Expounded(&[0, 0, 0, 1])),
    ] {
        let component = plane(8, false).with_quantization(quantization);
        let own = trellis.with_deadzone(deadzone);
        assert_eq!(refusal(component, own, &options), "trellis", "{own:?}");
    }
}

#[test]
fn offsets_outside_part_2_are_refused() {
    fn refusal(
        components: &[GeneralEncodeComponent<'_>],
        offsets: GeneralEncodeDcOffsets<'_>,
    ) -> Option<Option<u16>> {
        let markers = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_dc_offsets(offsets));
        let image = GeneralEncodeImage::new(4, 4, components);
        match requirements(&image, &one_level(), &markers) {
            Err(GeneralEncodeError::InvalidParameter {
                parameter: "dc_offsets",
                component,
                ..
            }) => Some(component),
            Ok(_) => None,
            other => panic!("{other:?}"),
        }
    }
    let whole = [plane(8, false); 2];
    let lossy = whole.map(|component| {
        component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)))
    });
    for offsets in [&[][..], &[1], &[1; 3]] {
        assert_eq!(
            refusal(&whole, GeneralEncodeDcOffsets::Unsigned8(offsets)),
            Some(None)
        );
    }
    for (offset, reversible, irreversible) in [
        (f32::NAN, Some(Some(1)), Some(Some(1))),
        (f32::INFINITY, Some(Some(1)), Some(Some(1))),
        (f32::NEG_INFINITY, Some(Some(1)), Some(Some(1))),
        (f32::MAX, Some(Some(1)), Some(Some(1))),
        (f32::MIN_POSITIVE, Some(Some(1)), None),
        (1.5, Some(Some(1)), None),
        (-0.0, None, None),
        (-7.0, None, None),
    ] {
        let offsets = [0.0, offset];
        let offsets = GeneralEncodeDcOffsets::Float32(&offsets);
        assert_eq!(refusal(&whole, offsets), reversible, "{offset}");
        assert_eq!(refusal(&lossy, offsets), irreversible, "{offset}");
    }
    // Ldco is 3 + 8 * 8191 = 65531, and eight more do not fit.
    let many = vec![plane(8, false); 8192];
    let offsets = vec![128.0; 8192];
    let float = |count: usize| GeneralEncodeDcOffsets::Float64(&offsets[..count]);
    assert_eq!(refusal(&many[..8191], float(8191)), None);
    assert_eq!(refusal(&many, float(8192)), Some(None));
}

/// Bits, not values, make two sets of offsets the same.
#[test]
fn offsets_are_equal_when_their_bytes_are() {
    use GeneralEncodeDcOffsets::{Float32, Float64, Signed16, Unsigned8};
    assert_eq!(Float64(&[f64::NAN]), Float64(&[f64::NAN]));
    assert_ne!(Float32(&[0.0]), Float32(&[-0.0]));
    assert_eq!(Float32(&[0.5]), Float32(&[0.5]));
    assert_eq!(Signed16(&[-1]), Signed16(&[-1]));
    assert_ne!(Signed16(&[1]), Unsigned8(&[1]));
    assert_ne!(Unsigned8(&[1]), Unsigned8(&[1, 1]));
}

/// The parameters of all components, targets and point transforms together.
#[test]
fn parameters_of_the_whole_image_are_refused() {
    let components = [plane(8, true); 2];
    let image = GeneralEncodeImage::new(4, 4, &components);
    fn refusal(
        markers: GeneralEncodeMarkers<'_>,
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
    ) -> Option<&'static str> {
        match requirements(image, options, &markers) {
            Err(GeneralEncodeError::InvalidParameter {
                parameter,
                component: None,
                ..
            }) => Some(parameter),
            Ok(_) => None,
            other => panic!("{other:?}"),
        }
    }
    let part2 = GeneralEncodePart2::default();
    let markers = GeneralEncodeMarkers::default();
    for own in [&[NOTHING][..], &[NOTHING; 3]] {
        let markers = markers.with_part2(part2.with_components(own));
        assert_eq!(refusal(markers, &image, &one_level()), Some("part2"));
    }
    let lossy = components.map(|component| {
        component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)))
    });
    let image = GeneralEncodeImage::new(4, 4, &lossy);
    let adjusted = [
        NOTHING,
        NOTHING.with_deadzone(GeneralEncodeDeadzone::Derived(-1)),
    ];
    let complement = [NOTHING, SIGN_MAGNITUDE];
    for layers in [
        GeneralEncodeLayers::Bytes(&[u64::MAX]),
        GeneralEncodeLayers::MillibitsPerSample(&[100_000]),
        GeneralEncodeLayers::PsnrMillidecibels(&[1000]),
    ] {
        let markers = markers.with_quality_layers(layers);
        for own in [&adjusted, &complement] {
            let markers = markers.with_part2(part2.with_components(own));
            let found = refusal(markers, &image, &one_level());
            assert_eq!(found, Some("quality_layers"));
        }
        // The errors of a trellis are counted as it decodes.
        let trellis = [NOTHING, NOTHING.with_trellis(true)];
        let trellis = markers.with_part2(part2.with_components(&trellis));
        assert_eq!(refusal(trellis, &image, &one_level()), None);
        // An offset changes no error.
        let offsets = part2.with_dc_offsets(GeneralEncodeDcOffsets::Signed16(&[1, 2]));
        let found = refusal(markers.with_part2(offsets), &image, &one_level());
        assert_eq!(found, None);
    }
    let passes = markers
        .with_quality_layers(GeneralEncodeLayers::Passes(&[1, 255]))
        .with_part2(part2.with_components(&adjusted));
    assert_eq!(refusal(passes, &image, &one_level()), None);

    // The coded depths must agree, not those of the samples.
    let components = [plane(12, false), plane(8, false), plane(8, false)];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let options = one_level().with_component_transform(true);
    let transform = |coded_bits| {
        NOTHING.with_point_transform(GeneralEncodePointTransform::Table(
            GeneralEncodePointTable::new(1, &[0, 1], coded_bits),
        ))
    };
    for (coded_bits, expected) in [(8, None), (12, Some("component_transform"))] {
        let own = [transform(coded_bits), NOTHING, NOTHING];
        let markers = markers.with_part2(part2.with_components(&own));
        assert_eq!(refusal(markers, &image, &options), expected);
    }
}

/// Tables that components do not share count together; one that all share
/// counts once.
#[test]
fn point_transforms_are_limited_together() {
    let values: Vec<u32> = (0..MAX_TABLE_VALUES as u32).collect();
    let own = vec![
        NOTHING.with_point_transform(GeneralEncodePointTransform::Table(
            GeneralEncodePointTable::new(32, &values, 13),
        ));
        513
    ];
    let mut components = vec![plane(8, false); 513];
    let need = |components: &[GeneralEncodeComponent<'_>]| {
        let markers = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_components(&own[..components.len()]));
        requirements(
            &GeneralEncodeImage::new(4, 4, components),
            &one_level(),
            &markers,
        )
    };
    assert!(need(&components).is_ok());
    components[0].signed = true;
    // Each takes 2 + 6 + 11 + 4 * 8192 = 32787 bytes, and 511 fit 2^24.
    assert!(need(&components[..511]).is_ok());
    assert_eq!(
        need(&components[..512]).unwrap_err(),
        GeneralEncodeError::LimitExceeded {
            resource: "bytes of point transforms",
            requested: 512 * 32787,
            limit: 1 << 24,
        }
    );
}

/// Samples of up to 16 bits come from a table where there are as many, and the
/// table is counted. It changes no value, and no sample outside the depth
/// passes either way.
#[test]
fn tabulated_samples_are_the_same() {
    let curve = [0, 9, 90, 600, 1023];
    let table = GeneralEncodePointTable::new(10, &curve, 12);
    let own = [NOTHING.with_point_transform(GeneralEncodePointTransform::Table(table))];
    let part2 = GeneralEncodePart2::default().with_components(&own);
    let execution = Execution::unlimited();
    for signed in [false, true] {
        let components = [plane(10, signed)];
        let image = GeneralEncodeImage::new(4, 4, &components);
        let coded = part2.coded(0, &image, &one_level());
        let samples = |count| Samples::new(&coded, &components[0], count, &execution).unwrap();
        let (mut one_by_one, mut tabulated) = (samples(1023), samples(1024));
        assert!(one_by_one.table.is_empty());
        assert_eq!(tabulated.table.len(), 1024);
        let mut admitted = 0;
        for word in 0..1 << 16 {
            let value = one_by_one.get(word, 2).unwrap();
            assert_eq!(tabulated.get(word, 2).unwrap(), value);
            let sample = if signed {
                i32::from(word as u16 as i16)
            } else {
                word as i32
            };
            let range = if signed { -512..512 } else { 0..1024 };
            assert_eq!(value.is_some(), range.contains(&sample));
            admitted += u32::from(value.is_some());
        }
        assert_eq!(admitted, 1024);
    }
    assert_eq!(part2.table_bytes(0, 10, 1023), 0);
    assert_eq!(part2.table_bytes(0, 10, 1024), 4096);
    assert_eq!(part2.table_bytes(0, 16, u64::MAX), 1 << 18);
    assert_eq!(part2.table_bytes(0, 17, u64::MAX), 0);
    assert_eq!(part2.table_bytes(1, 10, 1024), 0);
}

/// The stop flag is looked at while a table is made and while samples are
/// transformed one by one.
#[test]
fn transforming_can_be_stopped() {
    let own = [
        NOTHING.with_point_transform(GeneralEncodePointTransform::Table(
            GeneralEncodePointTable::new(1, &[0, 1], 8),
        )),
    ];
    let part2 = GeneralEncodePart2::default().with_components(&own);
    let components = [plane(16, false)];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let coded = part2.coded(0, &image, &one_level());
    let execution = Execution::unlimited();
    execution.checks.store(2, Ordering::Relaxed);
    let made = Samples::new(&coded, &components[0], 1 << 16, &execution);
    assert_eq!(made.err(), Some(GeneralEncodeError::Cancelled));
    execution.checks.store(1, Ordering::Relaxed);
    let mut samples = Samples::new(&coded, &components[0], 1, &execution).unwrap();
    let done = (0..).find(|_| samples.get(7, 2).is_err());
    assert_eq!(done, Some(2 * SAMPLES_BETWEEN_CHECKS - 1));
}
