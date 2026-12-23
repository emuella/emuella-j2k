//! Admission, header and packet-order tests of the general encoder. Round
//! trips through the public decoder are in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;

use super::*;

fn grey(samples: &[u8], stride: usize) -> GeneralEncodeComponent<'_> {
    GeneralEncodeComponent::new(8, false, samples, stride)
}

fn refusal(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
) -> (&'static str, Option<u16>) {
    match encode(image, options) {
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            ..
        }) => (parameter, component),
        other => panic!("expected an invalid parameter, got {other:?}"),
    }
}

#[test]
fn options_outside_part_1_are_refused() {
    let samples = [0; 4];
    let components = [grey(&samples, 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    let options = GeneralEncodeOptions::default();
    assert_eq!(
        refusal(&image, &options.with_decomposition_levels(33)),
        ("decomposition_levels", None)
    );
    for (width, height) in [(1, 6), (6, 1), (11, 2), (2, 11), (6, 7), (255, 255), (0, 0)] {
        assert_eq!(
            refusal(&image, &options.with_code_block_exponents(width, height)),
            ("code_block_exponents", None),
            "{width} {height}"
        );
    }
}

#[test]
fn images_outside_part_1_are_refused() {
    let samples = [0; 4];
    let component = grey(&samples, 2);
    let options = GeneralEncodeOptions::default();
    let one = [component];
    for (width, height) in [(0, 2), (2, 0)] {
        assert_eq!(
            refusal(&GeneralEncodeImage::new(width, height, &one), &options),
            ("image size", None)
        );
    }
    assert_eq!(
        refusal(&GeneralEncodeImage::new(2, 2, &[]), &options),
        ("component count", None)
    );
    let many = vec![component; MAX_COMPONENTS + 1];
    assert_eq!(
        refusal(&GeneralEncodeImage::new(2, 2, &many), &options),
        ("component count", None)
    );
}

#[test]
fn components_that_contradict_their_plane_are_refused() {
    let samples = [0; 16];
    let options = GeneralEncodeOptions::default();
    let good = grey(&samples, 4);
    let refused = |component| refusal(&GeneralEncodeImage::new(4, 4, &[good, component]), &options);
    for bits in [0, 28, 38, 255] {
        assert_eq!(
            refused(GeneralEncodeComponent::new(bits, false, &samples, 16)),
            ("bits_per_sample", Some(1))
        );
    }
    for (x, y) in [(0, 1), (1, 0)] {
        assert_eq!(refused(good.with_separation(x, y)), ("separation", Some(1)));
    }
    assert_eq!(refused(grey(&samples, 3)), ("stride_bytes", Some(1)));
    assert_eq!(refused(grey(&samples, 0)), ("stride_bytes", Some(1)));
    assert_eq!(refused(grey(&samples[..15], 4)), ("samples", Some(1)));
    assert_eq!(refused(grey(&samples, 5)), ("samples", Some(1)));
    // Nine bits take two bytes a sample.
    assert_eq!(
        refused(GeneralEncodeComponent::new(9, false, &samples, 7)),
        ("stride_bytes", Some(1))
    );
    assert!(encode(&GeneralEncodeImage::new(4, 4, &[good, good]), &options).is_ok());
}

/// The largest grid with far too few samples behind it is refused from its
/// description alone.
#[test]
fn a_plane_shorter_than_its_grid_is_refused_before_any_work() {
    let samples = [0; 8];
    let options = GeneralEncodeOptions::default();
    let component = GeneralEncodeComponent::new(8, false, &samples, u32::MAX as usize);
    assert_eq!(
        refusal(
            &GeneralEncodeImage::new(u32::MAX, u32::MAX, &[component]),
            &options
        ),
        ("samples", Some(0))
    );
    let overflowing = GeneralEncodeComponent::new(8, false, &samples, usize::MAX);
    assert_eq!(
        encode(&GeneralEncodeImage::new(2, 3, &[overflowing]), &options),
        Err(GeneralEncodeError::SizeOverflow)
    );
}

#[test]
fn the_component_transform_needs_three_like_components() {
    let samples = [0; 32];
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let base = grey(&samples, 4);
    let refused = |components: &[_]| refusal(&GeneralEncodeImage::new(4, 4, components), &options);
    let expected = ("component_transform", None);
    assert_eq!(refused(&[base, base]), expected);
    assert_eq!(refused(&[base, base, base.with_separation(2, 1)]), expected);
    assert_eq!(refused(&[base, base.with_separation(1, 2), base]), expected);
    let deeper = GeneralEncodeComponent::new(9, false, &samples, 8);
    assert_eq!(refused(&[base, base, deeper]), expected);
    // A fourth component is free.
    let image = [base, base, base, deeper.with_separation(2, 2)];
    assert!(encode(&GeneralEncodeImage::new(4, 4, &image), &options).is_ok());
}

#[test]
fn position_progressions_across_resolutions_need_power_of_two_sampling() {
    let samples = [0; 16];
    let components = [grey(&samples, 4), grey(&samples, 4).with_separation(1, 3)];
    let image = GeneralEncodeImage::new(4, 4, &components);
    let options = GeneralEncodeOptions::default();
    for progression in [ProgressionOrder::Rpcl, ProgressionOrder::Pcrl] {
        assert_eq!(
            refusal(&image, &options.with_progression(progression)),
            ("separation", Some(1))
        );
    }
    for progression in [
        ProgressionOrder::Lrcp,
        ProgressionOrder::Rlcp,
        ProgressionOrder::Cprl,
    ] {
        assert!(encode(&image, &options.with_progression(progression)).is_ok());
    }
}

#[test]
fn samples_outside_their_precision_are_refused_where_they_are() {
    let options = GeneralEncodeOptions::default();
    let attempt = |bits, signed, value: i32, bytes: usize| {
        let mut samples = vec![0_u8; 6 * bytes];
        samples[4 * bytes..5 * bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
        encode(
            &GeneralEncodeImage::new(
                3,
                2,
                &[GeneralEncodeComponent::new(
                    bits,
                    signed,
                    &samples,
                    3 * bytes,
                )],
            ),
            &options,
        )
    };
    let refused = Err(GeneralEncodeError::SampleOutOfRange {
        component: 0,
        x: 1,
        y: 1,
    });
    for (bits, bytes) in [(1, 1), (7, 1), (12, 2), (17, 3), (23, 3), (25, 4), (27, 4)] {
        assert!(attempt(bits, false, (1 << bits) - 1, bytes).is_ok());
        assert_eq!(attempt(bits, false, 1 << bits, bytes), refused);
        let half = 1 << (bits - 1);
        assert!(attempt(bits, true, half - 1, bytes).is_ok());
        assert!(attempt(bits, true, -half, bytes).is_ok());
        assert_eq!(attempt(bits, true, half, bytes), refused);
        assert_eq!(attempt(bits, true, -half - 1, bytes), refused);
    }
    // The top stored bit alone marks an unsigned four-byte sample too large.
    assert_eq!(attempt(27, false, i32::MIN, 4), refused);
}

/// The code-block limit at its exact value and one past it, first as a band
/// of 1024-column strips and then, coded, as one of 4 by 4 blocks.
#[test]
fn code_blocks_in_a_sub_band_are_limited_before_coding() {
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let exceeded = |requested| {
        Err(GeneralEncodeError::LimitExceeded {
            resource: "code-blocks in a sub-band",
            requested,
            limit: MAX_SUBBAND_CODE_BLOCKS,
        })
    };
    let strip = [grey(&[], 0)];
    let count = |width| {
        count_packets(
            &GeneralEncodeImage::new(width, 1, &strip),
            &options.with_code_block_exponents(10, 2),
        )
    };
    assert_eq!(count(1 << 30), Ok(1 << 15));
    assert_eq!(count((1 << 30) + 1), exceeded((1 << 20) + 1));

    let samples = vec![0; 5793 * 5793];
    let components = [grey(&samples, 5793)];
    let image = GeneralEncodeImage::new(5793, 5793, &components);
    let options = options.with_code_block_exponents(2, 2);
    assert_eq!(encode(&image, &options).map(|_| 0), exceeded(1449 * 1449));
    // One level leaves 725 by 725 blocks in each band.
    assert_eq!(
        count_packets(&image, &options.with_decomposition_levels(1)),
        Ok(2)
    );
}

/// 2^30 columns are 2^15 precincts, or 10923 at a separation of three, and
/// three times 10923 is one more than 2^15.
#[test]
fn packets_are_limited_before_coding() {
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(0)
        .with_code_block_exponents(10, 2);
    let count = |components: &[_]| {
        count_packets(&GeneralEncodeImage::new(1 << 30, 1, components), &options)
    };
    let mut components = vec![grey(&[], 0); 128];
    assert_eq!(count(&components), Ok(MAX_PACKETS));
    components.pop();
    components.extend([grey(&[], 0).with_separation(3, 1); 3]);
    let exceeded = |requested| {
        Err(GeneralEncodeError::LimitExceeded {
            resource: "packets",
            requested,
            limit: MAX_PACKETS,
        })
    };
    assert_eq!(count(&components), exceeded(MAX_PACKETS + 1));
    // The count is of the whole image, not up to the limit.
    components.resize(1024 + 3, grey(&[], 0));
    assert_eq!(count(&components), exceeded((1025 << 15) + 1));
}

#[test]
fn storage_and_tile_part_lengths_that_do_not_fit_are_refused() {
    assert_eq!(
        reserve(&mut Vec::<u64>::new(), usize::MAX / 8),
        Err(GeneralEncodeError::AllocationFailed {
            bytes: usize::MAX - 7
        })
    );
    #[cfg(target_pointer_width = "64")]
    {
        assert_eq!(tile_part_length(u32::MAX as usize), Ok(u32::MAX));
        assert_eq!(
            tile_part_length(u32::MAX as usize + 1),
            Err(GeneralEncodeError::SizeOverflow)
        );
    }
}

const fn step(exponent: u8, mantissa: u16) -> IrreversibleQuantizationStep {
    IrreversibleQuantizationStep { exponent, mantissa }
}

#[test]
fn quantisation_outside_part_1_is_refused() {
    use GeneralEncodeQuantization::{Reversible, ScalarDerived, ScalarExpounded};

    // Mid-grey, whose coefficients are all zero.
    let samples = [128; 16];
    let grey = grey(&samples, 4);
    let attempt = |quantization, guard_bits: Option<u8>, levels| {
        let mut component = grey.with_quantization(quantization);
        component.guard_bits = guard_bits;
        encode(
            &GeneralEncodeImage::new(4, 4, &[component]),
            &GeneralEncodeOptions::default().with_decomposition_levels(levels),
        )
        .map_err(|error| match error {
            GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(0),
                ..
            } => parameter,
            other => panic!("expected an invalid parameter, got {other:?}"),
        })
        .map(|_| ())
    };
    let steps = Err("quantization");
    let guards = Err("guard_bits");

    // Field widths.
    assert_eq!(attempt(ScalarDerived(step(8, 2047)), None, 0), Ok(()));
    assert_eq!(attempt(ScalarDerived(step(8, 2048)), None, 0), steps);
    assert_eq!(attempt(ScalarDerived(step(31, 0)), None, 0), Ok(()));
    assert_eq!(attempt(ScalarDerived(step(32, 0)), None, 0), steps);
    assert_eq!(attempt(ScalarDerived(step(255, 0)), None, 0), steps);
    // Equation E-5 takes one off for each level but the coarsest.
    assert_eq!(attempt(ScalarDerived(step(4, 0)), None, 5), Ok(()));
    assert_eq!(attempt(ScalarDerived(step(3, 0)), None, 5), steps);
    assert_eq!(attempt(ScalarDerived(step(31, 0)), None, 32), steps);
    // Thirty levels are the most that one exponent spreads over 30
    // bit-planes.
    assert_eq!(attempt(ScalarDerived(step(30, 0)), None, 30), Ok(()));
    for exponent in 0..=31 {
        assert_eq!(attempt(ScalarDerived(step(exponent, 0)), None, 31), steps);
    }
    // One step for each of 1 + 3 * 2 sub-bands, every one in range.
    let seven = [step(9, 5); 7];
    assert_eq!(attempt(ScalarExpounded(&seven), None, 2), Ok(()));
    assert_eq!(attempt(ScalarExpounded(&seven[..6]), None, 2), steps);
    assert_eq!(attempt(ScalarExpounded(&seven), None, 1), steps);
    assert_eq!(attempt(ScalarExpounded(&[]), None, 0), steps);
    for last in [step(32, 0), step(9, 2048)] {
        let mut seven = seven;
        seven[6] = last;
        let component = grey.with_quantization(ScalarExpounded(&seven));
        assert_eq!(
            refusal(
                &GeneralEncodeImage::new(4, 4, &[component]),
                &GeneralEncodeOptions::default().with_decomposition_levels(2)
            ),
            ("quantization", Some(0))
        );
    }

    // Guard bits: their own range, then 1 to 30 bit-planes a sub-band.
    assert_eq!(attempt(Reversible, Some(7), 1), Ok(()));
    assert_eq!(attempt(Reversible, Some(8), 1), guards);
    assert_eq!(attempt(ScalarDerived(step(2, 0)), Some(0), 0), Ok(()));
    assert_eq!(attempt(ScalarDerived(step(1, 0)), Some(0), 0), guards);
    assert_eq!(attempt(ScalarDerived(step(0, 0)), Some(1), 0), guards);
    assert_eq!(attempt(ScalarDerived(step(0, 0)), Some(2), 0), Ok(()));
    assert_eq!(attempt(ScalarDerived(step(24, 0)), Some(7), 0), Ok(()));
    assert_eq!(attempt(ScalarDerived(step(25, 0)), Some(7), 0), guards);
    // An exponent of 0 needs two guard bits and one of 31 allows none.
    let apart = [step(31, 0), step(1, 0), step(1, 0), step(1, 0)];
    assert_eq!(attempt(ScalarExpounded(&apart), None, 1), steps);
    let apart = [step(30, 0), step(1, 0), step(1, 0), step(1, 0)];
    assert_eq!(attempt(ScalarExpounded(&apart), None, 1), Ok(()));

    // The transforms do not mix.
    let lossy = grey.with_quantization(ScalarDerived(step(8, 0)));
    for components in [[grey, lossy], [lossy, grey]] {
        assert_eq!(
            refusal(
                &GeneralEncodeImage::new(4, 4, &components),
                &GeneralEncodeOptions::default()
            ),
            ("quantization", Some(1))
        );
    }
}

/// Guard bits without quantisation at 27 bits, where one decomposition's HH
/// has an exponent of 29, or 30 in a difference component.
#[test]
fn guard_bits_leave_reversible_sub_bands_thirty_planes() {
    let samples = [0; 16];
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let attempt = |guard_bits: [u8; 3], transform| {
        let components = guard_bits.map(|guard_bits| {
            GeneralEncodeComponent::new(27, false, &samples, 8).with_guard_bits(guard_bits)
        });
        match encode(
            &GeneralEncodeImage::new(2, 2, &components),
            &options.with_component_transform(transform),
        ) {
            Ok(_) => None,
            Err(GeneralEncodeError::InvalidParameter {
                parameter: "guard_bits",
                component,
                ..
            }) => component,
            Err(other) => panic!("{other:?}"),
        }
    };
    assert_eq!(attempt([2, 2, 2], false), None);
    assert_eq!(attempt([2, 2, 3], false), Some(2));
    assert_eq!(attempt([2, 1, 1], true), None);
    assert_eq!(attempt([2, 2, 1], true), Some(1));
}

/// Guard bits that the caller sets are kept, and refused when a coefficient
/// passes them: 8-bit samples of -128 fill one bit-plane more than an
/// exponent of 8 has without guard bits.
#[test]
fn guard_bits_set_by_the_caller_are_not_raised() {
    let attempt = |sample: u8, quantization, guard_bits| {
        let samples = [sample];
        let component = grey(&samples, 1)
            .with_quantization(quantization)
            .with_guard_bits(guard_bits);
        encode(
            &GeneralEncodeImage::new(1, 1, &[component]),
            &GeneralEncodeOptions::default().with_decomposition_levels(0),
        )
        .map(|codestream| codestream[2 + 40 + 3 + 14 + 4] >> 5)
    };
    let overflow = Err(GeneralEncodeError::MagnitudeOverflow { component: 0 });
    for quantization in [
        GeneralEncodeQuantization::Reversible,
        GeneralEncodeQuantization::ScalarDerived(step(8, 0)),
    ] {
        assert_eq!(attempt(0, quantization, 0), overflow);
        assert_eq!(attempt(1, quantization, 0), Ok(0));
        assert_eq!(attempt(255, quantization, 0), Ok(0));
        for guard_bits in 1..=7 {
            assert_eq!(attempt(0, quantization, guard_bits), Ok(guard_bits));
        }
    }
    // A step of 2^-23: 63 of them are 29 bits and 64 are 30. An exponent of
    // 31 leaves 30 bit-planes without guard bits and none for any.
    let finest = GeneralEncodeQuantization::ScalarDerived(step(31, 0));
    assert_eq!(attempt(128 + 127, finest, 0), Ok(0));
    assert_eq!(attempt(0, finest, 0), overflow);
}

/// Equations E-3, E-4 and E-9 worked by hand for 8-bit components.
#[test]
fn coefficients_are_quantised_as_equation_e_9() {
    let samples = [0; 4];
    // One decomposition of two by two samples has a coefficient in each
    // sub-band.
    let quantized = |steps: &[IrreversibleQuantizationStep; 4], plane: [f64; 4]| {
        let component =
            grey(&samples, 2).with_quantization(GeneralEncodeQuantization::ScalarExpounded(steps));
        let components = [component];
        let image = GeneralEncodeImage::new(2, 2, &components);
        let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
        let part = parts(&image, &options).next().unwrap();
        quantize(&part, &plane, 2).unwrap()
    };
    // Step sizes 2^(8-8) = 1 in LL, 2^(9-8) = 2 in HL and LH, 2^(10-8) = 4
    // in HH.
    let equal = [step(8, 0); 4];
    assert_eq!(
        quantized(&equal, [72.9, 72.9, -72.9, -72.9]),
        [72, 36, -36, -18]
    );
    // Neither sign rounds away from zero.
    assert_eq!(quantized(&equal, [0.99, -1.99, 1.99, -3.99]), [0, 0, 0, 0]);
    assert_eq!(quantized(&equal, [1.0, -2.0, 2.0, -4.0]), [1, -1, 1, -1]);
    // 2^-2 * 1.5 = 0.375, 2^1 * (1 + 1/2048), 2^0 * (1 + 2047/2048) and
    // 2^3 * 1.25 = 10.
    let unlike = [step(10, 1024), step(8, 1), step(9, 2047), step(7, 512)];
    assert_eq!(
        quantized(&unlike, [3.0, 4.0, 4.0, 95.0]),
        [8, 1, 2, 9],
        "3 / 0.375, 4 / 2.00098, 4 / 1.99951 and 95 / 10"
    );
}

/// The derived exponents of a first exponent of 10 at three levels, and the
/// place of each expounded step, in the order of F.3.1.
#[test]
fn steps_reach_their_sub_bands() {
    let derived = Steps::Derived(step(10, 77));
    let exponents: Vec<_> = derived.every(3).map(|step| step.exponent).collect();
    assert_eq!(exponents, [10, 10, 10, 10, 9, 9, 9, 8, 8, 8]);
    assert!(derived.every(3).all(|step| step.mantissa == 77));

    let steps: Vec<_> = (0..10).map(|index| step(10, index)).collect();
    let expounded = Steps::Expounded(&steps);
    for (resolution, orientation, place) in [
        (0, Orientation::Ll, 0),
        (1, Orientation::Hl, 1),
        (1, Orientation::Lh, 2),
        (1, Orientation::Hh, 3),
        (2, Orientation::Hl, 4),
        (3, Orientation::Lh, 8),
        (3, Orientation::Hh, 9),
    ] {
        assert_eq!(expounded.step(resolution, orientation).mantissa, place);
    }
    assert!(expounded.every(3).eq(steps.iter().copied()));
}

/// Two guard bits wherever they fit, one at the top precision's difference
/// components, more than two only for coefficients that need them.
#[test]
fn guard_bits_cover_the_coefficients_within_thirty_planes() {
    let geometry = |levels| TileComponent {
        rect: Rect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        },
        levels,
        code_block: (6, 6),
    };
    let chosen = |geometry: &TileComponent, precision, plane: &[i32]| {
        choose_guard_bits(geometry, &Steps::Reversible { precision }, None, plane, 2).unwrap()
    };
    // Zero levels: LL only, of exponent `bits`, so `bits + G - 1` planes.
    let single = |bits, largest: i32| chosen(&geometry(0), bits, &[0, -largest]);
    assert_eq!(single(8, 0), Some(2));
    assert_eq!(single(8, 511), Some(2));
    assert_eq!(single(8, 512), Some(3));
    assert_eq!(single(8, (1 << 14) - 1), Some(7));
    assert_eq!(single(8, 1 << 14), None);
    assert_eq!(single(28, (1 << 29) - 1), Some(2));
    assert_eq!(single(28, 1 << 29), Some(3));
    assert_eq!(single(28, 1 << 30), None);
    // One level: HH has exponent `bits + 2`, though this one is empty, and
    // the first coefficient is LL, the second HL.
    let split = |bits, plane: [i32; 2]| chosen(&geometry(1), bits, &plane);
    assert_eq!(split(27, [0, 0]), Some(2));
    assert_eq!(split(28, [0, 0]), Some(1));
    assert_eq!(split(28, [(1 << 28) - 1, (1 << 29) - 1]), Some(1));
    assert_eq!(split(28, [1 << 28, 0]), None);
    assert_eq!(split(28, [0, -(1 << 29)]), None);
}

/// Main header of three unlike components, written out by hand from Annex A.
#[test]
fn main_header_fields_follow_annex_a() {
    let samples = [0; 64];
    let components = [
        grey(&samples, 5),
        GeneralEncodeComponent::new(12, true, &samples, 6).with_separation(2, 2),
        grey(&samples, 5),
    ];
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_code_block_exponents(10, 2)
        .with_progression(ProgressionOrder::Cprl);
    let codestream = encode(&GeneralEncodeImage::new(5, 3, &components), &options).unwrap();
    #[rustfmt::skip]
    let expected = [
        0xff, 0x4f,
        // SIZ: 38 bytes and three a component; Rsiz 0.
        0xff, 0x51, 0, 47, 0, 0,
        0, 0, 0, 5, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 5, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 3, 7, 1, 1, 0x8b, 2, 2, 7, 1, 1,
        // COD: CPRL, one layer, no component transform, one level, 1024 by
        // 4 code-blocks, 5-3.
        0xff, 0x52, 0, 12, 0, 4, 0, 1, 0, 1, 8, 0, 0, 1,
        // QCD: two guard bits; exponents 8, 9, 9 and 10.
        0xff, 0x5c, 0, 7, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // QCC of component 1 alone: 12, 13, 13 and 14.
        0xff, 0x5d, 0, 8, 1, 0x40, 12 << 3, 13 << 3, 13 << 3, 14 << 3,
        // SOT: ten bytes, tile 0.
        0xff, 0x90, 0, 10, 0, 0,
    ];
    assert_eq!(codestream[..expected.len()], expected);
    let tile_part = expected.len() - 6;
    let length = u32::from_be_bytes(
        codestream[expected.len()..expected.len() + 4]
            .try_into()
            .unwrap(),
    ) as usize;
    assert_eq!(codestream[expected.len() + 4..][..4], [0, 1, 0xff, 0x93]);
    assert_eq!(codestream[tile_part + length..], [0xff, 0xd9]);
}

/// The bytes of a header from its COD marker to its SOT marker.
fn coding_segments(codestream: &[u8], components: usize) -> &[u8] {
    let start = 2 + 40 + 3 * components;
    let end = codestream
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x90, 0, 10])
        .unwrap();
    &codestream[start..end]
}

/// COD, QCD and QCC of quantised components, written out by hand from Tables
/// A.20 and A.28 to A.31.
#[test]
fn quantisation_fields_follow_annex_a() {
    use GeneralEncodeQuantization::{ScalarDerived, ScalarExpounded};

    let samples = [0; 16];
    let expounded = [step(9, 1), step(31, 0), step(0, 0x7ff), step(10, 0x2a5)];
    let base = grey(&samples, 4);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_component_transform(true);

    let components = [
        base.with_quantization(ScalarDerived(step(9, 0x155))),
        base.with_quantization(ScalarDerived(step(9, 0x155)))
            .with_guard_bits(7),
        base.with_quantization(ScalarDerived(step(9, 0x155)))
            .with_guard_bits(2),
        // Of another precision, which these fields do not carry.
        GeneralEncodeComponent::new(3, true, &samples, 4)
            .with_quantization(ScalarDerived(step(9, 0x155))),
    ];
    let codestream = encode(&GeneralEncodeImage::new(4, 4, &components), &options).unwrap();
    #[rustfmt::skip]
    assert_eq!(coding_segments(&codestream, 4), [
        // COD: component transform on, one level, 64 by 64, 9-7.
        0xff, 0x52, 0, 12, 0, 0, 0, 1, 1, 1, 4, 4, 0, 0,
        // QCD: two guard bits, derived; 9 << 11 | 0x155.
        0xff, 0x5c, 0, 5, 0x41, 0x49, 0x55,
        // QCC of component 1, whose guard bits are seven.
        0xff, 0x5d, 0, 6, 1, 0xe1, 0x49, 0x55,
    ]);

    // Exponents 0 and 31 leave no guard bits that suit both.
    let expounded_components = [
        base.with_quantization(ScalarDerived(step(9, 0x155)))
            .with_guard_bits(0),
        base.with_quantization(ScalarExpounded(&expounded[..])),
    ];
    assert_eq!(
        refusal(
            &GeneralEncodeImage::new(4, 4, &expounded_components),
            &options.with_component_transform(false)
        ),
        ("quantization", Some(1))
    );
    let expounded = [step(9, 1), step(29, 0), step(0, 0x7ff), step(10, 0x2a5)];
    let expounded_components = [
        expounded_components[0],
        base.with_quantization(ScalarExpounded(&expounded[..])),
    ];
    let codestream = encode(
        &GeneralEncodeImage::new(4, 4, &expounded_components),
        &options.with_component_transform(false),
    )
    .unwrap();
    #[rustfmt::skip]
    assert_eq!(coding_segments(&codestream, 2)[14..], [
        // QCD: no guard bits, derived.
        0xff, 0x5c, 0, 5, 0x01, 0x49, 0x55,
        // QCC of component 1: 6 + 6 bytes, two guard bits, expounded.
        0xff, 0x5d, 0, 12, 1, 0x42, 0x48, 0x01, 0xe8, 0x00, 0x07, 0xff, 0x52, 0xa5,
    ]);
}

/// From 257 components a QCC names its component in two bytes.
#[test]
fn component_indices_widen_at_257_components() {
    let samples = [0; 2];
    let qcc = |count: usize| {
        let mut components = vec![grey(&samples, 1); count - 1];
        components.push(GeneralEncodeComponent::new(9, false, &samples, 2));
        let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
        let codestream = encode(&GeneralEncodeImage::new(1, 1, &components), &options).unwrap();
        // SOC, SIZ, COD and QCD of one exponent.
        let start = 2 + 2 + 38 + 3 * count + 14 + 2 + 4;
        codestream[start..start + 10].to_vec()
    };
    assert_eq!(qcc(256)[..7], [0xff, 0x5d, 0, 5, 255, 0x40, 9 << 3]);
    assert_eq!(qcc(257)[..8], [0xff, 0x5d, 0, 6, 1, 0, 0x40, 9 << 3]);
}

/// Component, resolution and precinct column of each packet.
fn order(
    image: &GeneralEncodeImage<'_>,
    levels: u8,
    progression: ProgressionOrder,
) -> Vec<(u16, u8, u64)> {
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(levels)
        .with_progression(progression);
    plan_packets(image, &options)
        .unwrap()
        .iter()
        .map(|packet| (packet.component, packet.resolution, packet.precinct.0))
        .collect()
}

/// Two components of 65537 and 32769 columns at one level. Component 0 has
/// two precincts at resolution 0, at grid columns 0 and 65536, and three at
/// resolution 1, at 0, 32768 and 65536. Component 1, of separation 2, has
/// one at resolution 0 and two at resolution 1, at 0 and 65536. The orders
/// below are those loops of B.12.1 run by hand.
#[test]
fn progressions_interleave_precincts_by_grid_position() {
    let components = [grey(&[], 0), grey(&[], 0).with_separation(2, 1)];
    let image = GeneralEncodeImage::new(65_537, 1, &components);
    for progression in [ProgressionOrder::Lrcp, ProgressionOrder::Rlcp] {
        assert_eq!(
            order(&image, 1, progression),
            [
                (0, 0, 0),
                (0, 0, 1),
                (1, 0, 0),
                (0, 1, 0),
                (0, 1, 1),
                (0, 1, 2),
                (1, 1, 0),
                (1, 1, 1)
            ]
        );
    }
    assert_eq!(
        order(&image, 1, ProgressionOrder::Rpcl),
        [
            (0, 0, 0),
            (1, 0, 0),
            (0, 0, 1),
            (0, 1, 0),
            (1, 1, 0),
            (0, 1, 1),
            (0, 1, 2),
            (1, 1, 1)
        ]
    );
    assert_eq!(
        order(&image, 1, ProgressionOrder::Pcrl),
        [
            (0, 0, 0),
            (0, 1, 0),
            (1, 0, 0),
            (1, 1, 0),
            (0, 1, 1),
            (0, 0, 1),
            (0, 1, 2),
            (1, 1, 1)
        ]
    );
    assert_eq!(
        order(&image, 1, ProgressionOrder::Cprl),
        [
            (0, 0, 0),
            (0, 1, 0),
            (0, 1, 1),
            (0, 0, 1),
            (0, 1, 2),
            (1, 0, 0),
            (1, 1, 0),
            (1, 1, 1)
        ]
    );
}

/// The largest sum of response magnitudes, relative to the input's, of any
/// low-pass and any high-pass coefficient at `level` of a transform of a
/// line, with the signs of the input that reach each: the filters' worst
/// case, measured from the transform's response to one large sample.
fn worst_case(level: u8, length: usize, reversible: bool) -> [(f64, Vec<i32>); 2] {
    const SCALE: i32 = 1 << 24;
    let line = TileComponent {
        rect: Rect {
            x0: 0,
            y0: 0,
            x1: length as u64,
            y1: 1,
        },
        levels: level,
        code_block: (6, 6),
    };
    let mut responses = vec![Vec::new(); length];
    for input in 0..length {
        let mut plane = vec![0; length];
        plane[input] = SCALE;
        let plane = if reversible {
            forward_wavelet(&line, &mut plane, length, &mut Vec::new()).unwrap();
            plane.into_iter().map(f64::from).collect()
        } else {
            let mut plane = widen(plane).unwrap();
            forward_irreversible_wavelet(&line, &mut plane, length, &mut Vec::new()).unwrap();
            plane
        };
        for (coefficient, value) in responses.iter_mut().zip(plane) {
            coefficient.push(value);
        }
    }
    let low = line.resolution(0).width() as usize;
    let high = low..low + line.bands(1).next().unwrap().rect.width() as usize;
    [0..low, high].map(|band| {
        responses[band]
            .iter()
            .map(|response| {
                let sum: f64 = response.iter().map(|value| value.abs()).sum();
                let signs = response
                    .iter()
                    .map(|value| if *value < 0.0 { -1 } else { 1 })
                    .collect();
                (sum / f64::from(SCALE), signs)
            })
            .max_by(|a: &(f64, Vec<i32>), b| a.0.total_cmp(&b.0))
            .unwrap()
    })
}

/// A sample of `R` bits is at most `2^(R - 1)` in magnitude once shifted. With
/// two guard bits LL holds four times that, HL and LH eight times and HH
/// sixteen times, and one guard bit halves each. The two-dimensional worst
/// cases are products of the one-dimensional ones, whose growth from level to
/// level dies away: the filters' own gains tend to 1.72 and 2.87, whose
/// products are 2.96, 4.94 and 8.24. Those of the 9-7 are smaller, neither
/// component transform widens its input's range beyond the bit that the
/// reversible one adds, and quantisation only takes from a magnitude.
#[test]
fn two_guard_bits_hold_the_filters_worst_case() {
    for level in 1..=6 {
        let [(low, _), (high, _)] = worst_case(level, 8 << level, true);
        assert!(low < 1.72 && high < 2.87, "level {level}: {low} {high}");
        let [(low, _), (high, _)] = worst_case(level, 8 << level, false);
        assert!(low < 1.39 && high < 2.63, "level {level}: {low} {high}");
    }
}

/// The worst case itself, at full scale in both directions, round trips at
/// the widest precision whose HH sub-bands have room for two guard bits.
/// Under the component transform its difference components can pass thirty
/// bit-planes at 27 bits, which is refused, but not at 26.
#[test]
fn worst_case_images_round_trip_or_are_refused() {
    const LEVEL: u8 = 3;
    const SIDE: usize = 8 << LEVEL;
    let lines = worst_case(LEVEL, SIDE, true).map(|(_, signs)| signs);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(LEVEL);
    let bytes = |bits: u8, sign: i32, vertical: &[i32], horizontal: &[i32]| -> Vec<u8> {
        let half = 1_i32 << (bits - 1);
        vertical
            .iter()
            .flat_map(|y| horizontal.iter().map(move |x| sign * x * y))
            .flat_map(|sign| (if sign > 0 { half - 1 } else { -half }).to_le_bytes())
            .collect()
    };
    let mut refused = 0;
    for vertical in &lines {
        for horizontal in &lines {
            for bits in [25, 26, 27] {
                let direct = bytes(bits, 1, vertical, horizontal);
                let opposite = bytes(bits, -1, vertical, horizontal);
                let plane = |samples| GeneralEncodeComponent::new(bits, true, samples, 4 * SIDE);
                let components = [plane(&direct), plane(&opposite), plane(&direct)];
                let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
                for options in [options, options.with_component_transform(true)] {
                    match encode(&image, &options) {
                        Ok(codestream) => {
                            let decoded =
                                crate::decode_general_part1(&codestream, None, None).unwrap();
                            for (decoded, original) in decoded.components.iter().zip(&components) {
                                assert!(decoded.samples == original.samples);
                            }
                        }
                        Err(error) => {
                            assert_eq!(
                                error,
                                GeneralEncodeError::MagnitudeOverflow { component: 1 }
                            );
                            assert!(bits == 27 && options.component_transform);
                            refused += 1;
                        }
                    }
                }
            }
        }
    }
    assert!((1..4).contains(&refused), "{refused} of 4 refused");
}
