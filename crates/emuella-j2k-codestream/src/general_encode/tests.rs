//! Admission, header and packet-order tests of the general encoder. Round
//! trips through the public decoder are in `emuella-j2k-test-support`.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use super::*;

fn grey(samples: &[u8], stride: usize) -> GeneralEncodeComponent<'_> {
    GeneralEncodeComponent::new(8, false, samples, stride)
}

/// The only tile of an image without a tile grid of its own.
fn whole(image: &GeneralEncodeImage<'_>) -> Rect {
    check_grid(image, &GeneralEncodeOptions::default())
        .unwrap()
        .image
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
fn precinct_exponents_are_limited_by_resolution_level() {
    let samples = [0; 4];
    let components = [grey(&samples, 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(2);
    let attempt = |level: usize, exponents| {
        let mut precincts = MAXIMUM_PRECINCTS;
        precincts[level] = exponents;
        encode(&image, &options.with_precinct_exponents(precincts)).map(|_| ())
    };
    let refused = |level, exponents| match attempt(level, exponents) {
        Err(GeneralEncodeError::InvalidParameter { parameter, .. }) => {
            assert_eq!(parameter, "precinct_exponents");
        }
        other => panic!("level {level}, {exponents:?}: {other:?}"),
    };
    for (low, high) in [(0, 0), (0, 15), (15, 0)] {
        assert_eq!(attempt(0, (low, high)), Ok(()));
    }
    for level in 0..3 {
        assert_eq!(attempt(level, (1, 15)), Ok(()));
        refused(level, (16, 1));
        refused(level, (1, 16));
        refused(level, (255, 255));
    }
    for level in 1..3 {
        refused(level, (0, 1));
        refused(level, (1, 0));
    }
    // Two decompositions leave three resolution levels.
    assert_eq!(attempt(3, (0, 255)), Ok(()));
}

/// Origins and tiles at the last value that B.2 and B.3 allow, and one past
/// it.
#[test]
fn origins_and_tiles_outside_part_1_are_refused() {
    let samples = [0; 64];
    let components = [grey(&samples, 8)];
    let image = GeneralEncodeImage::new(8, 8, &components);
    let options = GeneralEncodeOptions::default();

    let end = u32::MAX - 8;
    assert!(encode(&image.with_origin(end, end), &options).is_ok());
    for (x, y) in [(end + 1, 0), (0, end + 1), (u32::MAX, u32::MAX)] {
        assert_eq!(
            refusal(&image.with_origin(x, y), &options),
            ("image origin", None)
        );
    }

    let image = image.with_origin(20, 10);
    let attempt = |origin: (u32, u32), size: (u32, u32)| {
        encode(
            &image,
            &options
                .with_tile_origin(origin.0, origin.1)
                .with_tile_size(size.0, size.1),
        )
        .map(|_| ())
        .map_err(|error| match error {
            GeneralEncodeError::InvalidParameter { parameter, .. } => parameter,
            other => panic!("{other:?}"),
        })
    };
    assert_eq!(attempt((20, 10), (1, 1)), Ok(()));
    assert_eq!(attempt((21, 10), (9, 9)), Err("tile_origin"));
    assert_eq!(attempt((20, 11), (9, 9)), Err("tile_origin"));
    // The first tile must pass column 20 and row 10.
    assert_eq!(attempt((13, 7), (8, 4)), Ok(()));
    assert_eq!(attempt((13, 7), (7, 4)), Err("tile_origin"));
    assert_eq!(attempt((13, 7), (8, 3)), Err("tile_origin"));
    assert_eq!(attempt((0, 0), (0, 40)), Err("tile_size"));
    assert_eq!(attempt((0, 0), (40, 0)), Err("tile_size"));
    assert_eq!(attempt((0, 0), (u32::MAX, u32::MAX)), Ok(()));
    // Without a tile size the tile reaches the end of the image.
    assert!(encode(&image, &options.with_tile_origin(20, 9)).is_ok());

    // Columns 20 to 27 hold two multiples of seven, and columns 22 to 27 of
    // rows 10 to 17 none of 21: component 1 would have no samples.
    let sparse = |separation| [components[0], components[0].with_separation(separation, 1)];
    assert!(
        encode(
            &GeneralEncodeImage::new(8, 8, &sparse(7)).with_origin(20, 10),
            &options
        )
        .is_ok()
    );
    assert_eq!(
        refusal(
            &GeneralEncodeImage::new(6, 8, &sparse(21)).with_origin(22, 10),
            &options
        ),
        ("separation", Some(1))
    );
}

/// Tiles, tile-components and tile-parts at their limits and one past them,
/// from the description alone.
#[test]
fn tiles_and_tile_parts_are_limited_before_coding() {
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    fn exceeded<T>(resource: &'static str, requested: u64, limit: u64) -> Result<T> {
        Err(GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        })
    }
    let one = [grey(&[], 0)];
    let tiles = |width, height, components: &[_]| {
        check_grid(
            &GeneralEncodeImage::new(width, height, components),
            &options.with_tile_size(3, 5),
        )
        .map(|grid| grid.count())
    };
    assert_eq!(tiles(3 * 255, 5 * 257, &one), Ok(65_535));
    assert_eq!(
        tiles(3 * 256, 5 * 255 + 1, &one),
        exceeded("tiles", 65_536, 65_535)
    );
    let largest = u64::from(u32::MAX);
    assert_eq!(
        check_grid(
            &GeneralEncodeImage::new(u32::MAX, u32::MAX, &one),
            &options.with_tile_size(1, 1)
        ),
        exceeded("tiles", largest * largest, 65_535)
    );
    let many = vec![one[0]; 16_384];
    assert_eq!(tiles(3 * 256, 5, &many), Ok(256));
    assert_eq!(
        tiles(3 * 257, 5, &many),
        exceeded("tile-components", 257 << 14, 1 << 22)
    );

    let samples = [0; 1];
    let parts = |components, division| {
        let components = vec![grey(&samples, 1); components];
        encode(
            &GeneralEncodeImage::new(1, 1, &components),
            &options.with_tile_parts(division),
        )
        .map(|_| ())
    };
    assert_eq!(parts(255, GeneralEncodeTileParts::ByComponent), Ok(()));
    assert_eq!(
        parts(256, GeneralEncodeTileParts::ByComponent),
        exceeded("tile-parts", 256, 255)
    );
    assert_eq!(parts(256, GeneralEncodeTileParts::ByResolution), Ok(()));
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
fn a_component_is_read_from_either_byte_order_and_among_others() {
    // Two signed components of 12 bits, 3 by 2, native and tightly packed.
    let values = [
        [-2048_i16, 2047, 1, -1, 256, -300],
        [5, -6, 700, -800, 0, 1023],
    ];
    let planes = values.map(|plane| plane.map(i16::to_le_bytes).concat());
    let encoded = |components: &[GeneralEncodeComponent<'_>]| {
        let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
        encode(&GeneralEncodeImage::new(3, 2, components), &options).unwrap()
    };
    fn native(samples: &[u8], stride: usize) -> GeneralEncodeComponent<'_> {
        GeneralEncodeComponent::new(12, true, samples, stride)
    }
    let expected = encoded(&[native(&planes[0], 6), native(&planes[1], 6)]);
    for big_endian in [false, true] {
        // Pixels of both components and a byte between them, and rows with
        // another between them but none after the last.
        let mut pixels = Vec::new();
        for index in 0..6 {
            for plane in values {
                pixels.extend(if big_endian {
                    plane[index].to_be_bytes()
                } else {
                    plane[index].to_le_bytes()
                });
            }
            pixels.push(0xaa);
            if index == 2 {
                pixels.push(0xbb);
            }
        }
        pixels.pop();
        let pixels = &pixels[..];
        let among = |start: usize| {
            native(&pixels[start..], 16)
                .with_step_bytes(5)
                .with_big_endian(big_endian)
        };
        assert_eq!(encoded(&[among(0), among(2)]), expected);
        // The second component ends where the storage does.
        let components = [native(&pixels[2..pixels.len() - 1], 16).with_step_bytes(5)];
        assert_eq!(
            refusal(
                &GeneralEncodeImage::new(3, 2, &components),
                &GeneralEncodeOptions::default()
            ),
            ("samples", Some(0))
        );
    }
}

#[test]
fn sample_steps_shorter_than_a_sample_or_longer_than_a_row_are_refused() {
    let samples = [0; 64];
    let options = GeneralEncodeOptions::default();
    let component = GeneralEncodeComponent::new(12, false, &samples, 6);
    for (step, expected) in [(0, "step_bytes"), (1, "step_bytes"), (3, "stride_bytes")] {
        let components = [component.with_step_bytes(step)];
        assert_eq!(
            refusal(&GeneralEncodeImage::new(3, 2, &components), &options),
            (expected, Some(0))
        );
    }
    let components = [component.with_step_bytes(usize::MAX)];
    assert_eq!(
        encode(&GeneralEncodeImage::new(3, 2, &components), &options),
        Err(GeneralEncodeError::SizeOverflow)
    );
}

#[test]
fn requirements_need_no_samples() {
    let markers = GeneralEncodeMarkers::default();
    let component = GeneralEncodeComponent::new(16, false, &[], 200);
    let components = [component, component.with_separation(2, 1)];
    let image = GeneralEncodeImage::new(100, 70, &components);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let needs = requirements(&image, &options, &markers).unwrap();
    assert_eq!(needs.component_samples, 100 * 70 + 50 * 70);
    // Sub-bands of 50 by 35 and of 25 by 35 fit a code-block of 64 by 64 each.
    assert_eq!(needs.code_blocks, 8);
    // Four bytes a coefficient of the larger component, and the coder's.
    assert!(needs.working_bytes >= 100 * 70 * 4 + CODER_BYTES as u64);
    assert_eq!(refusal(&image, &options), ("samples", Some(0)));
    let absent = options.with_decomposition_levels(33);
    assert!(matches!(
        requirements(&image, &absent, &markers),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "decomposition_levels",
            ..
        })
    ));
}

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
    let lossy = base.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)));
    for components in [
        [lossy, base, base],
        [base, lossy, lossy],
        [base, base, lossy],
    ] {
        assert_eq!(refused(&components), expected);
        // Without the component transform they may differ.
        let options = options.with_component_transform(false);
        assert!(encode(&GeneralEncodeImage::new(4, 4, &components), &options).is_ok());
    }
    // A fourth component is free, and all are in how they are coded.
    let other = lossy.with_separation(2, 2);
    let one_level = GeneralEncodeCoding::default().with_decomposition_levels(1);
    let image = [base, base.with_coding(&one_level), base, other];
    assert!(encode(&GeneralEncodeImage::new(4, 4, &image), &options).is_ok());
}

/// A component's own coding has the limits of the options', and names the
/// component. Its steps must suit its own levels.
#[test]
fn codings_outside_part_1_are_refused() {
    fn refused(component: GeneralEncodeComponent<'_>) -> &'static str {
        let options = GeneralEncodeOptions::default();
        let image = [grey(&[0; 4], 2), component];
        let (parameter, index) = refusal(&GeneralEncodeImage::new(2, 2, &image), &options);
        assert_eq!(index, Some(1));
        parameter
    }
    let samples = [0; 4];
    let base = grey(&samples, 2);
    let options = GeneralEncodeOptions::default();
    let coding = GeneralEncodeCoding::default();
    let levels = coding.with_decomposition_levels(33);
    assert_eq!(refused(base.with_coding(&levels)), "decomposition_levels");
    for (width, height) in [(1, 6), (2, 11), (6, 7), (255, 255)] {
        let blocks = coding.with_code_block_exponents(width, height);
        assert_eq!(refused(base.with_coding(&blocks)), "code_block_exponents");
    }
    for (level, exponents) in [(0, (16, 1)), (1, (0, 1)), (5, (1, 0))] {
        let mut precincts = MAXIMUM_PRECINCTS;
        precincts[level] = exponents;
        let precincts = coding.with_precinct_exponents(precincts);
        assert_eq!(refused(base.with_coding(&precincts)), "precinct_exponents");
    }
    let four = [step(9, 0); 4];
    let lossy = base.with_quantization(GeneralEncodeQuantization::ScalarExpounded(&four));
    let one_level = coding.with_decomposition_levels(1);
    assert_eq!(refused(lossy), "quantization");
    let image = [base, lossy.with_coding(&one_level)];
    assert!(encode(&GeneralEncodeImage::new(2, 2, &image), &options).is_ok());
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

/// The place is one in the component's plane, whatever tile holds it.
#[test]
fn samples_are_refused_at_their_place_in_the_plane() {
    let mut samples = [0; 7 * 5];
    samples[3 * 7 + 6] = 2;
    let component = GeneralEncodeComponent::new(1, false, &samples, 7);
    assert_eq!(
        encode(
            &GeneralEncodeImage::new(7, 5, &[component]).with_origin(11, 13),
            &GeneralEncodeOptions::default()
                .with_tile_origin(10, 12)
                .with_tile_size(3, 2)
        ),
        Err(GeneralEncodeError::SampleOutOfRange {
            component: 0,
            x: 6,
            y: 3
        })
    );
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
        let image = GeneralEncodeImage::new(width, 1, &strip);
        let options = options.with_code_block_exponents(10, 2);
        count_packets(
            &image,
            &Settings::plain(&options),
            &Layers::One,
            None,
            whole(&image),
            &Execution::unlimited(),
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
        count_packets(
            &image,
            &Settings::plain(&options.with_decomposition_levels(1)),
            &Layers::One,
            None,
            whole(&image),
            &Execution::unlimited()
        ),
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
        let image = GeneralEncodeImage::new(1 << 30, 1, components);
        count_packets(
            &image,
            &Settings::plain(&options),
            &Layers::One,
            None,
            whole(&image),
            &Execution::unlimited(),
        )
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
    // The count is of the whole tile, not up to the limit.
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

const fn step(exponent: u8, mantissa: u16) -> GeneralEncodeStep {
    GeneralEncodeStep { exponent, mantissa }
}

/// A step holds the values of Table A.30's fields and no others.
#[test]
fn steps_outside_their_fields_are_refused() {
    let greatest = GeneralEncodeStep::new(31, 2047).unwrap();
    assert_eq!((greatest.exponent(), greatest.mantissa()), (31, 2047));
    assert_eq!(GeneralEncodeStep::new(0, 0), Ok(step(0, 0)));
    for (exponent, mantissa, error, message) in [
        (
            32,
            0,
            GeneralEncodeStepError::ExponentOutOfRange { exponent: 32 },
            "step exponent 32 is more than 31",
        ),
        (
            255,
            2048,
            GeneralEncodeStepError::ExponentOutOfRange { exponent: 255 },
            "step exponent 255 is more than 31",
        ),
        (
            31,
            2048,
            GeneralEncodeStepError::MantissaOutOfRange { mantissa: 2048 },
            "step mantissa 2048 is more than 2047",
        ),
    ] {
        assert_eq!(GeneralEncodeStep::new(exponent, mantissa), Err(error));
        assert_eq!(error.to_string(), message);
    }
}

#[test]
fn a_derived_step_is_the_nearest_to_its_size() {
    use GeneralEncodeStepError::SizeOutOfRange;
    let derived = |size, bits, levels| {
        GeneralEncodeStep::derived_for_size(size, bits, levels)
            .map(|step| (step.exponent(), step.mantissa()))
    };
    // A step of 1 is that of exponent 8 at 8 bits (equation E-3), and every
    // level after the first adds one to the exponent of LL, from which the
    // finer sub-bands count down.
    for (levels, exponent) in [(0, 8), (1, 8), (2, 9), (5, 12), (24, 31)] {
        assert_eq!(derived(1.0, 8, levels), Ok((exponent, 0)), "{levels}");
    }
    assert_eq!(derived(1.0, 8, 25), Err(SizeOutOfRange));
    // 4/3 of 2^-2, and 0.333... of 2^11 is 682.67.
    assert_eq!(derived(1.0 / 3.0, 8, 1), Ok((10, 683)));
    // Half way between two mantissas goes up, and past the last to the next
    // power of two.
    assert_eq!(derived(1.0 + 0.5 / 2048.0, 8, 1), Ok((8, 1)));
    assert_eq!(derived(1.0 + 0.49 / 2048.0, 8, 1), Ok((8, 0)));
    assert_eq!(derived(1.0 + 2047.4 / 2048.0, 8, 1), Ok((8, 2047)));
    assert_eq!(derived(1.0 + 2047.5 / 2048.0, 8, 1), Ok((7, 0)));
    // The ends of the exponents.
    assert_eq!(derived(511.0, 8, 1), Ok((0, 2040)));
    assert_eq!(derived(512.0, 8, 1), Err(SizeOutOfRange));
    assert_eq!(derived(2.0_f64.powi(-23), 8, 1), Ok((31, 0)));
    assert_eq!(derived(2.0_f64.powi(-24), 8, 1), Err(SizeOutOfRange));
    for size in [
        0.0,
        -0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::MIN_POSITIVE / 2.0,
    ] {
        assert_eq!(derived(size, 8, 5), Err(SizeOutOfRange), "{size}");
    }
    assert_eq!(derived(1.0, u8::MAX, u8::MAX), Err(SizeOutOfRange));
    assert!(SizeOutOfRange.to_string().contains("no exponent"));
}

/// The steps that a codec derives for the sub-bands have the size asked for,
/// halved at each coarser level.
#[test]
fn a_derived_step_has_its_size_at_every_level() {
    for (size, bits, levels) in [(0.75, 8_u8, 4_u8), (3.0, 12, 1), (1.0 / 64.0, 16, 7)] {
        let step = GeneralEncodeStep::derived_for_size(size, bits, levels).unwrap();
        for level in 1..=levels {
            // Equation E-5: the exponent falls by one a level towards the
            // finest, which is level 1.
            let own = GeneralEncodeStep::new(step.exponent() - levels + level, step.mantissa());
            let expected = size / f64::from(1_u32 << (level - 1));
            assert_eq!(own.unwrap().size(bits, 0).unwrap(), expected, "{level}");
        }
    }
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

    assert_eq!(attempt(ScalarDerived(step(31, 2047)), None, 0), Ok(()));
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
    let quantized = |steps: &[GeneralEncodeStep; 4], plane: [f64; 4]| {
        let component =
            grey(&samples, 2).with_quantization(GeneralEncodeQuantization::ScalarExpounded(steps));
        let components = [component];
        let image = GeneralEncodeImage::new(2, 2, &components);
        let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
        let grid = check_grid(&image, &options).unwrap();
        let part = parts(
            &image,
            &Settings::plain(&options),
            Default::default(),
            &grid,
            grid.image,
        )
        .next()
        .unwrap();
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
    let bands = SubBands {
        levels: 3,
        shape: None,
    };
    let derived = Steps::Derived(step(10, 77));
    let exponents: Vec<_> = derived.every(&bands).map(|step| step.exponent).collect();
    assert_eq!(exponents, [10, 10, 10, 10, 9, 9, 9, 8, 8, 8]);
    assert!(derived.every(&bands).all(|step| step.mantissa == 77));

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
        let band = SubBand::dyadic(3, resolution, orientation);
        assert_eq!(expounded.step(&band).mantissa, place);
    }
    assert!(expounded.every(&bands).eq(steps.iter().copied()));
}

/// Two guard bits, or three where there may be HT code-blocks, wherever they
/// fit, or as many as do, and the largest coefficients that the bit-planes
/// they leave can hold.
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
        shape: None,
        code_block: (6, 6),
        precincts: MAXIMUM_PRECINCTS,
    };
    let coded = |coder, component: u16, bits, levels| {
        let options = GeneralEncodeOptions::default()
            .with_block_coder(coder)
            .with_decomposition_levels(levels)
            .with_component_transform(true);
        Quantization::new(
            component,
            &GeneralEncodeComponent::new(bits, true, &[], 0),
            &Settings::plain(Box::leak(Box::new(options))),
            &Coded::unextended(bits, true),
        )
    };
    let quantization =
        |component, bits, levels| coded(GeneralEncodeBlockCoder::Classic, component, bits, levels);
    let holds = |quantization: Quantization<'_>, levels, plane: [i32; 2]| {
        quantization.holds(&geometry(levels), &plane, 2).unwrap()
    };
    // Zero levels: LL only, of exponent `bits`, so `bits + 1` planes.
    let single = quantization(0, 8, 0);
    assert_eq!(single.guard_bits, 2);
    assert!(holds(single, 0, [0, -511]));
    assert!(!holds(single, 0, [0, -512]));
    assert!(!holds(single, 0, [i32::MIN, 0]));
    // One level: HH has exponent `bits + 2`, and one more in a difference
    // component. The first coefficient is LL, the second HL.
    assert_eq!(quantization(0, 27, 1).guard_bits, 2);
    let split = quantization(1, 27, 1);
    assert_eq!(split.guard_bits, 1);
    assert!(holds(split, 1, [(1 << 28) - 1, (1 << 29) - 1]));
    assert!(!holds(split, 1, [1 << 28, 0]));
    assert!(!holds(split, 1, [0, -(1 << 29)]));

    for coder in [HT_CLEANUP, HT_REFINEMENT, MIXED_CLEANUP, MIXED_REFINEMENT] {
        for (component, bits, levels, guard_bits) in [
            (0, 1, 0, 3),
            (0, 8, 5, 3),
            // HH has an exponent of 28, and 28 + 3 - 1 is thirty.
            (0, 26, 1, 3),
            (1, 26, 1, 2),
            (0, 27, 0, 3),
            (0, 27, 1, 2),
            (1, 27, 1, 1),
        ] {
            let quantization = coded(coder, component, bits, levels);
            assert_eq!(quantization.guard_bits, guard_bits, "{bits} {levels}");
        }
        let component = GeneralEncodeComponent::new(8, true, &[], 0).with_guard_bits(2);
        let options = GeneralEncodeOptions::default().with_block_coder(coder);
        assert_eq!(
            Quantization::new(
                0,
                &component,
                &Settings::plain(&options),
                &Coded::unextended(8, true)
            )
            .guard_bits,
            2
        );
    }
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

/// Every byte of a codestream of two tiles in several tile-parts, written
/// out by hand. The image is columns 5 to 16 of row 2, mid-grey, so that each
/// packet is one zero byte; the tiles are columns 5 to 11 and 12 to 16. The
/// packets are those of the test below.
#[test]
fn tiles_and_tile_parts_follow_annex_a() {
    let samples = [128; 12];
    let components = [grey(&samples, 12), grey(&samples, 12).with_separation(2, 1)];
    let mut precincts = MAXIMUM_PRECINCTS;
    precincts[..2].copy_from_slice(&[(1, 0), (2, 3)]);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_progression(ProgressionOrder::Pcrl)
        .with_precinct_exponents(precincts)
        .with_tile_origin(5, 0)
        .with_tile_size(7, 9)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent);
    let image = GeneralEncodeImage::new(12, 1, &components).with_origin(5, 2);
    #[rustfmt::skip]
    let expected = [
        0xff, 0x4f,
        0xff, 0x51, 0, 44, 0, 0,
        0, 0, 0, 17, 0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0, 2,
        0, 0, 0, 7, 0, 0, 0, 9, 0, 0, 0, 5, 0, 0, 0, 0,
        0, 2, 7, 1, 1, 7, 2, 1,
        // COD: 12 bytes and a precinct for each of two resolution levels,
        // height first in each byte.
        0xff, 0x52, 0, 14, 1, 3, 0, 1, 0, 1, 4, 4, 0, 1, 0x01, 0x32,
        0xff, 0x5c, 0, 7, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // Tile 0: four tile-parts, of 2, 1, 2 and 2 packets.
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 16, 0, 4, 0xff, 0x93, 0, 0,
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 15, 1, 4, 0xff, 0x93, 0,
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 16, 2, 4, 0xff, 0x93, 0, 0,
        0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 16, 3, 4, 0xff, 0x93, 0, 0,
        // Tile 1: four of two packets.
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 16, 0, 4, 0xff, 0x93, 0, 0,
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 16, 1, 4, 0xff, 0x93, 0, 0,
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 16, 2, 4, 0xff, 0x93, 0, 0,
        0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 16, 3, 4, 0xff, 0x93, 0, 0,
        0xff, 0xd9,
    ];
    assert_eq!(encode(&image, &options).unwrap(), expected);
}

/// A tile may hold no sample of any component. It has one tile-part, without
/// packets.
#[test]
fn a_tile_without_samples_has_an_empty_tile_part() {
    let samples = [128; 2];
    let components = [grey(&samples, 2).with_separation(4, 1)];
    // Columns 0 to 5 hold samples at 0 and 4, and the tile at 2 none.
    let image = GeneralEncodeImage::new(6, 1, &components);
    for division in [
        GeneralEncodeTileParts::Single,
        GeneralEncodeTileParts::ByResolution,
        GeneralEncodeTileParts::ByComponent,
    ] {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(0)
            .with_tile_size(2, 1)
            .with_tile_parts(division);
        let codestream = encode(&image, &options).unwrap();
        #[rustfmt::skip]
        assert_eq!(codestream[codestream.len() - 46..], [
            0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 15, 0, 1, 0xff, 0x93, 0,
            0xff, 0x90, 0, 10, 0, 1, 0, 0, 0, 14, 0, 1, 0xff, 0x93,
            0xff, 0x90, 0, 10, 0, 2, 0, 0, 0, 15, 0, 1, 0xff, 0x93, 0,
            0xff, 0xd9,
        ]);
    }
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

/// COC and QCC of components that differ from component 0, written out by hand
/// from A.6.2 and Tables A.14, A.15 and A.19 to A.21.
#[test]
fn component_coding_fields_follow_annex_a() {
    use GeneralEncodeQuantization::ScalarDerived;

    let samples = [0; 16];
    let base = grey(&samples, 4);
    let derived = base.with_quantization(ScalarDerived(step(9, 0x155)));
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let header = |components: &[_], options: &GeneralEncodeOptions, delimited| {
        let markers = GeneralEncodeMarkers::default()
            .with_start_of_packet(delimited)
            .with_end_of_packet_header(delimited);
        let image = GeneralEncodeImage::new(4, 4, components);
        let codestream = encode_with_markers(&image, options, &markers).unwrap();
        coding_segments(&codestream, components.len()).to_vec()
    };

    let mut every_style = GeneralEncodeCodeBlockStyle::NONE;
    for style in STYLES {
        every_style = every_style.with(style);
    }
    let mut precincts = MAXIMUM_PRECINCTS;
    (precincts[1], precincts[2]) = ((5, 6), (7, 8));
    let deep = options
        .coding()
        .with_decomposition_levels(2)
        .with_code_block_exponents(3, 4)
        .with_code_block_style(every_style)
        .with_precinct_exponents(precincts);
    // Precincts of a level that one decomposition does not reach.
    let mut unused = MAXIMUM_PRECINCTS;
    unused[2] = (3, 3);
    let same = options.coding().with_precinct_exponents(unused);
    let bypass = options
        .coding()
        .with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let components = [
        base,
        base.with_coding(&deep),
        derived,
        base.with_coding(&same),
        base.with_coding(&bypass),
    ];
    #[rustfmt::skip]
    let expected = [
        0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1,
        // QCD: the seven exponents of component 1, which has the most levels,
        // and so a QCC with four for component 0.
        0xff, 0x5c, 0, 10, 0x40,
        8 << 3, 9 << 3, 9 << 3, 10 << 3, 9 << 3, 9 << 3, 10 << 3,
        0xff, 0x5d, 0, 8, 0, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // COC of component 1: 9 bytes and three precincts, which Scoc
        // announces; two levels, 8 by 16, all six styles, 5-3.
        0xff, 0x53, 0, 12, 1, 1, 2, 1, 2, 0x3f, 1, 0xff, 0x65, 0x87,
        // Component 2: the coding of COD but 9-7, and its step.
        0xff, 0x53, 0, 9, 2, 0, 1, 4, 4, 0, 0,
        0xff, 0x5d, 0, 6, 2, 0x41, 0x49, 0x55,
        // Component 3: the coding of COD, and the exponents of component 0.
        0xff, 0x5d, 0, 8, 3, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // Component 4 differs from those two in style.
        0xff, 0x53, 0, 9, 4, 0, 1, 4, 4, 1, 1,
        0xff, 0x5d, 0, 8, 4, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
    ];
    assert_eq!(header(&components, &options, false), expected);

    // COD describes component 0, whose own coding declares precincts, and
    // alone says whether there are SOP and EPH markers. A derived step serves
    // any number of levels.
    let components = [derived.with_coding(&deep), derived];
    #[rustfmt::skip]
    let expected = [
        0xff, 0x52, 0, 15, 7, 0, 0, 1, 0, 2, 1, 2, 0x3f, 0, 0xff, 0x65, 0x87,
        0xff, 0x5c, 0, 5, 0x41, 0x49, 0x55,
        0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0, 0,
    ];
    assert_eq!(header(&components, &options, true), expected);

    // The first derived step serves for QCD, though another component has
    // more levels.
    let components = [base, derived, base.with_coding(&deep)];
    #[rustfmt::skip]
    let expected = [
        0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1,
        0xff, 0x5c, 0, 5, 0x41, 0x49, 0x55,
        0xff, 0x5d, 0, 8, 0, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0, 0,
        0xff, 0x53, 0, 12, 2, 1, 2, 1, 2, 0x3f, 1, 0xff, 0x65, 0x87,
        0xff, 0x5d, 0, 11, 2, 0x40,
        8 << 3, 9 << 3, 9 << 3, 10 << 3, 9 << 3, 9 << 3, 10 << 3,
    ];
    assert_eq!(header(&components, &options, false), expected);

    // A coding of its own that is the options' changes nothing.
    let own = options.coding();
    let image = |components| GeneralEncodeImage::new(4, 4, components);
    assert_eq!(
        encode(&image(&[base.with_coding(&own), derived]), &options),
        encode(&image(&[base, derived.with_coding(&own)]), &options)
    );
}

/// From 257 components a COC names its component in two bytes.
#[test]
fn coded_component_indices_widen_at_257_components() {
    let samples = [0];
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let own = options
        .coding()
        .with_code_block_style(GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS);
    let coc = |count: usize| {
        let mut components = vec![grey(&samples, 1); count];
        components[count - 1] = components[0].with_coding(&own);
        let codestream = encode(&GeneralEncodeImage::new(1, 1, &components), &options).unwrap();
        // COD of 14 bytes and QCD of one exponent, 6 bytes.
        coding_segments(&codestream, count)[20..].to_vec()
    };
    assert_eq!(coc(256), [0xff, 0x53, 0, 9, 255, 0, 0, 4, 4, 0x20, 1]);
    assert_eq!(coc(257), [0xff, 0x53, 0, 10, 1, 0, 0, 0, 4, 4, 0x20, 1]);
}

const HT_CLEANUP: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);
const HT_REFINEMENT: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement);
const MIXED_CLEANUP: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup);
const MIXED_REFINEMENT: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement);

/// Rsiz, CAP, COD and COC of HT code-blocks, written out by hand from Part 1
/// A.5 and Part 15 A.2 to A.4. CAP comes right after SIZ. The sub-bands of
/// eight bits have up to 11 magnitude bit-planes, which is the bound that P =
/// 3 declares.
#[test]
fn high_throughput_header_fields_follow_annex_a() {
    let samples = [0; 16];
    let base = grey(&samples, 4);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_block_coder(HT_CLEANUP);
    let causal = options
        .coding()
        .with_block_coder(HT_REFINEMENT)
        .with_code_block_style(GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL);
    let refined = options.coding().with_block_coder(HT_REFINEMENT);
    let classic = options
        .coding()
        .with_block_coder(GeneralEncodeBlockCoder::Classic);
    let header = |components: &[_]| {
        let image = GeneralEncodeImage::new(4, 4, components);
        encode(&image, &options).unwrap()
    };

    #[rustfmt::skip]
    let expected = [
        // Pcap: the bit of Part 15. Ccap15: every code-block HT, P = 4.
        0xff, 0x50, 0, 8, 0, 2, 0, 0, 0, 4,
        0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0x40, 1,
        // Three guard bits.
        0xff, 0x5c, 0, 7, 0x60, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        // Component 1 alone differs: which passes there are is not declared.
        0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0x48, 1,
    ];
    let components = [base, base.with_coding(&causal), base.with_coding(&refined)];
    let codestream = header(&components);
    assert_eq!(codestream[4..8], [0, 47, 0x40, 0]);
    assert_eq!(coding_segments(&codestream, 3), expected);

    #[rustfmt::skip]
    let expected = [
        // A tile-component is all HT or all classic.
        0xff, 0x50, 0, 8, 0, 2, 0, 0, 0x80, 4,
        0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1,
        0xff, 0x5c, 0, 7, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0x40, 1,
        // The guard bits differ as the kinds do.
        0xff, 0x5d, 0, 8, 1, 0x60, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
    ];
    let codestream = header(&[base.with_coding(&classic), base]);
    assert_eq!(codestream[4..8], [0, 44, 0x40, 0]);
    assert_eq!(coding_segments(&codestream, 2), expected);

    // With a component of both kinds the first two bits of Ccap15 are set,
    // whatever the others have, and so are the last two of its style. The
    // samples are all zero, so what is declared is not what was coded.
    let styles = GeneralEncodeCodeBlockStyle::RESET_CONTEXTS
        .with(GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL)
        .with(GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION)
        .with(GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS);
    let mixed = options
        .coding()
        .with_block_coder(MIXED_REFINEMENT)
        .with_code_block_style(styles);
    #[rustfmt::skip]
    let expected = [
        0xff, 0x50, 0, 8, 0, 2, 0, 0, 0xc0, 4,
        0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1,
        0xff, 0x5c, 0, 7, 0x40, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        0xff, 0x53, 0, 9, 1, 0, 1, 4, 4, 0xfa, 1,
        0xff, 0x5d, 0, 8, 1, 0x60, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
        0xff, 0x53, 0, 9, 2, 0, 1, 4, 4, 0x40, 1,
        0xff, 0x5d, 0, 8, 2, 0x60, 8 << 3, 9 << 3, 9 << 3, 10 << 3,
    ];
    let components = [base.with_coding(&classic), base.with_coding(&mixed), base];
    let codestream = header(&components);
    assert_eq!(codestream[4..8], [0, 47, 0x40, 0]);
    assert_eq!(coding_segments(&codestream, 3), expected);

    // Without HT code-blocks nothing says that there could be any.
    let codestream = header(&[base.with_coding(&classic)]);
    assert_eq!(codestream[4..8], [0, 41, 0, 0]);
    assert_eq!(coding_segments(&codestream, 1)[..2], [0xff, 0x52]);
}

/// Ccap15 field by field, from Part 15 A.3 and the magnitude bounds of 8.7.3
/// worked by hand from the sub-bands' bit-planes.
#[test]
fn high_throughput_capabilities_follow_what_is_written() {
    use GeneralEncodeQuantization::{ScalarDerived, ScalarExpounded};

    fn capability(
        components: &[GeneralEncodeComponent<'_>],
        levels: u8,
        markers: &GeneralEncodeMarkers<'_>,
    ) -> u16 {
        let options = GeneralEncodeOptions::default()
            .with_block_coder(HT_CLEANUP)
            .with_decomposition_levels(levels);
        let image = GeneralEncodeImage::new(4, 4, components);
        let codestream = encode_with_markers(&image, &options, markers).unwrap();
        let cap = coding_segments(&codestream, components.len());
        assert_eq!(cap[..8], [0xff, 0x50, 0, 8, 0, 2, 0, 0]);
        u16::from_be_bytes([cap[8], cap[9]])
    }
    fn lossy(quantization: GeneralEncodeQuantization<'_>, levels: u8) -> u16 {
        let component = grey(&[0; 16], 4).with_quantization(quantization);
        capability(&[component], levels, &GeneralEncodeMarkers::default())
    }

    let samples = [0; 4 * 16];
    let classic = GeneralEncodeCoding::default();
    let none = GeneralEncodeMarkers::default();
    let reversible = |bits: u8, guard_bits, levels| {
        let stride = 4 * usize::from(bits.div_ceil(8));
        let component = GeneralEncodeComponent::new(bits, true, &samples, stride);
        capability(&[component.with_guard_bits(guard_bits)], levels, &none)
    };
    // The bit-planes are the precision, the gain of HH and the guard bits
    // less one. The least bound is eight and the greatest reached 31.
    assert_eq!(reversible(1, 1, 1), 0);
    assert_eq!(reversible(8, 1, 0), 0);
    assert_eq!(reversible(8, 2, 0), 1);
    assert_eq!(reversible(8, 1, 1), 2);
    assert_eq!(reversible(8, 7, 5), 8);
    assert_eq!(reversible(24, 2, 1), 19);
    assert_eq!(reversible(25, 2, 1), 20);
    assert_eq!(reversible(27, 2, 1), 20);

    // Three guard bits make the bit-planes two more than the exponent. The
    // 9-7 bound of a sub-band is less by its level and more by one.
    assert_eq!(lossy(ScalarDerived(step(9, 0)), 0), 1 << 5 | 4);
    assert_eq!(lossy(ScalarDerived(step(9, 0)), 1), 1 << 5 | 3);
    // At five levels every bound is seven: the exponent falls with the level.
    assert_eq!(lossy(ScalarDerived(step(9, 0)), 5), 1 << 5);
    // LL and the coarser sub-bands are of level 2, the others of level 1.
    let mut steps = [step(9, 0); 7];
    assert_eq!(lossy(ScalarExpounded(&steps), 2), 1 << 5 | 3);
    steps[1].exponent = 13;
    assert_eq!(lossy(ScalarExpounded(&steps), 2), 1 << 5 | 6);
    steps[6].exponent = 13;
    assert_eq!(lossy(ScalarExpounded(&steps), 2), 1 << 5 | 7);

    // Classic components count for the first field alone.
    let base = grey(&samples, 4);
    let deep = GeneralEncodeComponent::new(16, false, &samples, 8);
    let coarse = base.with_quantization(ScalarDerived(step(9, 0)));
    let mixed = [
        base,
        deep.with_coding(&classic),
        coarse.with_coding(&classic),
    ];
    assert_eq!(capability(&mixed, 5, &none), 1 << 15 | 4);

    // Those of both kinds count for every field, as their blocks may be HT.
    let both = classic.with_block_coder(MIXED_CLEANUP);
    let mixed = [base, deep.with_coding(&both), coarse.with_coding(&classic)];
    assert_eq!(capability(&mixed, 5, &none), 0b11 << 14 | 12);
    let mixed = [base, coarse.with_coding(&both)];
    assert_eq!(capability(&mixed, 5, &none), 0b11 << 14 | 1 << 5 | 4);

    // Progression changes in the main header leave tile-part headers alone,
    // as do packet headers there.
    let volumes = [GeneralEncodeVolume::new(ProgressionOrder::Rlcp)];
    let tiles = [GeneralEncodeTileProgression::new(0, &volumes)];
    let headers = |place| none.with_packet_headers(place);
    for (markers, heterogeneous) in [
        (none.with_progression_volumes(&volumes), false),
        (headers(GeneralEncodePacketHeaders::MainHeader), false),
        (none.with_tile_progressions(&tiles), true),
        (headers(GeneralEncodePacketHeaders::TilePartHeaders), true),
    ] {
        let expected = u16::from(heterogeneous) << 11 | 4;
        assert_eq!(capability(&[base], 1, &markers), expected, "{markers:?}");
    }

    // Several layers with targets may give a code-block several HT sets.
    // Those of coding passes share out one set, and a single layer has one.
    let layers = |layers| none.with_quality_layers(layers);
    for (markers, multiple) in [
        (layers(GeneralEncodeLayers::Passes(&[1, 3])), false),
        (layers(GeneralEncodeLayers::Bytes(&[999])), false),
        (layers(GeneralEncodeLayers::Bytes(&[999; 2])), true),
        (
            layers(GeneralEncodeLayers::PsnrMillidecibels(&[1, 2])),
            true,
        ),
    ] {
        let expected = u16::from(multiple) << 13 | 4;
        assert_eq!(capability(&[base], 1, &markers), expected, "{markers:?}");
    }
}

/// Part 15 leaves an HT code-block one style.
#[test]
fn high_throughput_blocks_refuse_the_styles_of_classic_ones() {
    let samples = [0; 4];
    let image = [grey(&samples, 2)];
    let image = GeneralEncodeImage::new(2, 2, &image);
    let causal = GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL;
    for block_coder in [HT_CLEANUP, HT_REFINEMENT] {
        let options = GeneralEncodeOptions::default().with_block_coder(block_coder);
        assert!(encode(&image, &options.with_code_block_style(causal)).is_ok());
        for style in STYLES.into_iter().filter(|style| *style != causal) {
            for style in [style, style.with(causal)] {
                let options = options.with_code_block_style(style);
                assert_eq!(refusal(&image, &options), ("code_block_style", None));
                let own = options.coding();
                let components = [grey(&samples, 2), grey(&samples, 2).with_coding(&own)];
                assert_eq!(
                    refusal(
                        &GeneralEncodeImage::new(2, 2, &components),
                        &GeneralEncodeOptions::default()
                    ),
                    ("code_block_style", Some(1))
                );
            }
        }
    }
}

/// Part 15 A.4 leaves a component of both kinds the styles that put a classic
/// code-block in one codeword segment.
#[test]
fn components_of_both_kinds_refuse_styles_of_several_segments() {
    let samples = [0; 4];
    let image = [grey(&samples, 2)];
    let image = GeneralEncodeImage::new(2, 2, &image);
    for block_coder in [MIXED_CLEANUP, MIXED_REFINEMENT] {
        let options = GeneralEncodeOptions::default().with_block_coder(block_coder);
        for chosen in 0..64 {
            let style = STYLES
                .into_iter()
                .enumerate()
                .filter(|(bit, _)| chosen >> bit & 1 != 0)
                .fold(GeneralEncodeCodeBlockStyle::NONE, |styles, (_, style)| {
                    styles.with(style)
                });
            let options = options.with_code_block_style(style);
            if chosen & 0b101 == 0 {
                assert!(encode(&image, &options).is_ok(), "{style:?}");
                continue;
            }
            assert_eq!(refusal(&image, &options), ("code_block_style", None));
            let own = options.coding();
            let components = [grey(&samples, 2), grey(&samples, 2).with_coding(&own)];
            assert_eq!(
                refusal(
                    &GeneralEncodeImage::new(2, 2, &components),
                    &GeneralEncodeOptions::default()
                ),
                ("code_block_style", Some(1))
            );
        }
    }
}

/// Every code-block that the packets of a one-tile codestream hold, as they
/// describe it, with its bytes.
fn packet_blocks(codestream: &[u8]) -> Vec<(crate::PacketCodeBlockContribution, Vec<u8>)> {
    use crate::PacketByteSource;

    let parsed = crate::parse(codestream).unwrap();
    let scope = crate::CodestreamPacketScope::new(codestream, &parsed, None);
    let [tile] = crate::tile_rects(&parsed).unwrap()[..] else {
        panic!("one tile was coded");
    };
    let payload = scope.tile_payload_spans(tile).unwrap();
    let packets = crate::parse_default_precinct_packets_in_scope(
        &scope,
        tile,
        &payload,
        None,
        None,
        None,
        crate::PacketOrganisationConfig::GENERAL_PART1,
        crate::HtCodingSetRetention::Complete,
    )
    .unwrap();
    assert_eq!(packets.undecided_mixed, []);
    let blocks = packets.contributions.into_iter().map(|mut block| {
        let start = core::mem::take(&mut block.payload_offset);
        assert_eq!(block.segment_ranges, []);
        let bytes = payload.contiguous_slice(start, block.codeword_len);
        let bytes = bytes.unwrap().to_vec();
        (block, bytes)
    });
    blocks.collect()
}

/// The packets of a component of both kinds of code-block hold, block by
/// block, the shorter of what they hold when every block is of one kind, and
/// the HT one of two alike. The kind of each is read from the packet headers
/// alone.
#[test]
fn components_of_both_kinds_keep_the_shorter_of_each_block() {
    let (width, height) = (61, 47);
    let mut state = 1_u32;
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state >> 8
    };
    // From the top, noise of all the bits, then of fewer, then a slope.
    let mut plane = |bits: u32| -> Vec<u8> {
        (0..width * height)
            .flat_map(|index| {
                let (x, y) = (index % width, index / width);
                let level = noise() & ((1 << bits) - 1);
                let level = match y / 12 {
                    0 => level,
                    1 => level >> (bits / 2),
                    2 => level >> (bits - 1),
                    _ => (x + y) >> 3,
                };
                level
                    .to_le_bytes()
                    .into_iter()
                    .take(bits.div_ceil(8) as usize)
            })
            .collect()
    };
    let (shallow, deep) = (plane(8), plane(16));
    let deep = GeneralEncodeComponent::new(16, false, &deep, 2 * width as usize);
    let components = [
        grey(&shallow, width as usize),
        deep,
        deep.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(14, 77))),
    ]
    // The same for every coder, so that the missing bit-planes compare.
    .map(|component| component.with_guard_bits(3));
    let image = GeneralEncodeImage::new(width, height, &components);

    // How many blocks were shorter as HT ones, alike, and shorter as classic.
    let mut outcomes = [0; 3];
    for passes in [
        GeneralEncodeHtPasses::Cleanup,
        GeneralEncodeHtPasses::Refinement,
    ] {
        for (exponents, own_style) in [
            ((2, 2), GeneralEncodeCodeBlockStyle::NONE),
            ((3, 2), GeneralEncodeCodeBlockStyle::RESET_CONTEXTS),
            ((2, 4), GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION),
            ((3, 3), GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS),
            ((6, 6), GeneralEncodeCodeBlockStyle::NONE),
        ] {
            for causal in [
                GeneralEncodeCodeBlockStyle::NONE,
                GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
            ] {
                let coded = |coder, style| {
                    let options = GeneralEncodeOptions::default()
                        .with_decomposition_levels(2)
                        .with_code_block_exponents(exponents.0, exponents.1)
                        .with_code_block_style(style)
                        .with_block_coder(coder);
                    packet_blocks(&encode(&image, &options).unwrap())
                };
                let classic = coded(GeneralEncodeBlockCoder::Classic, own_style.with(causal));
                let high_throughput =
                    coded(GeneralEncodeBlockCoder::HighThroughput(passes), causal);
                let mixed = coded(
                    GeneralEncodeBlockCoder::Mixed(passes),
                    own_style.with(causal),
                );
                assert_eq!(classic.len(), mixed.len());
                assert_eq!(high_throughput.len(), mixed.len());
                for ((classic, high_throughput), mixed) in
                    classic.iter().zip(&high_throughput).zip(&mixed)
                {
                    assert!(!classic.0.ht_coded && high_throughput.0.ht_coded);
                    let order = high_throughput.1.len().cmp(&classic.1.len());
                    outcomes[(order as i8 + 1) as usize] += 1;
                    let kept = if order.is_le() {
                        high_throughput
                    } else {
                        classic
                    };
                    assert_eq!(mixed, kept);
                }
            }
        }
    }
    assert!(outcomes.iter().all(|&count| count > 50), "{outcomes:?}");
}

const STYLES: [GeneralEncodeCodeBlockStyle; 6] = [
    GeneralEncodeCodeBlockStyle::BYPASS,
    GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
    GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
    GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
    GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
    GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
];

/// The coding passes and the bytes of each codeword segment of one LL
/// code-block of `width` columns.
fn coded_segments(
    coefficients: &[i32],
    width: usize,
    style: GeneralEncodeCodeBlockStyle,
) -> Vec<(u8, Vec<u8>)> {
    coded_block(
        coefficients,
        width,
        14,
        style,
        GeneralEncodeBlockCoder::Classic,
    )
    .0
}

/// The segments of a code-block as above, and its zero bit-planes.
fn coded_block(
    coefficients: &[i32],
    width: usize,
    bitplanes: u8,
    style: GeneralEncodeCodeBlockStyle,
    coder: GeneralEncodeBlockCoder,
) -> (Vec<(u8, Vec<u8>)>, u8) {
    let rect = Rect {
        x0: 0,
        y0: 0,
        x1: width as u64,
        y1: (coefficients.len() / width) as u64,
    };
    let block = BlockToCode {
        band: Band {
            own: SubBand::dyadic(0, 0, Orientation::Ll),
            rect,
            plane_origin: (0, 0),
        },
        rect,
        bitplanes,
        style,
        bypass_from: 5,
        weight: None,
    };
    let execution = Execution::unlimited();
    let mut coded = CodedTile::new(&execution, Detail::Segments);
    let mut workspace = Tier1Workspace::default();
    let indices = Indices {
        values: coefficients,
        stride: width,
        trellis: None,
    };
    block
        .code_with(coder, indices, &mut workspace, &mut coded)
        .unwrap();
    let mut data = &coded.data[..];
    let segments = coded.segments.iter().map(|segment| {
        let (own, rest) = data.split_at(segment.length as usize);
        data = rest;
        (segment.passes, own.to_vec())
    });
    let segments: Vec<_> = segments.collect();
    assert!(data.is_empty());
    let [block] = coded.blocks[..] else {
        panic!("one block was coded");
    };
    assert_eq!(block.length as usize, coded.data.len());
    assert_eq!(usize::from(block.segments), segments.len());
    assert_eq!(
        block.passes,
        segments.iter().map(|(passes, _)| passes).sum::<u8>()
    );
    (segments, block.zero_planes)
}

/// The passes of an HT code-block of 14 bit-planes, its segments, and the
/// bit-planes above those of its cleanup pass (Part 15 B.1 to B.3): all but
/// the last, or but the last two under refinement passes. The refinement
/// segments are worked out in `emuella-j2k-ht`.
#[test]
fn refinement_passes_code_only_what_they_can_reach() {
    let cleanup = |row: &[i32]| {
        let block = try_encode_ht_cleanup_block(row, row.len() as u16, 1, row.len(), 14);
        (1, block.unwrap().unwrap().segment)
    };
    let coded = |row: &[i32], bitplanes, coder| {
        let style = GeneralEncodeCodeBlockStyle::NONE;
        coded_block(row, row.len(), bitplanes, style, coder)
    };
    let row = [2, 1, -1, 0];
    assert_eq!(coded(&row, 14, HT_CLEANUP), (vec![cleanup(&row)], 13));
    let refined = vec![cleanup(&[1, 0, 0, 0]), (2, vec![0b1_0011, 0])];
    assert_eq!(coded(&row, 14, HT_REFINEMENT), (refined.clone(), 12));
    assert_eq!(coded(&row, 2, HT_REFINEMENT), (refined, 0));
    // Two passes all the same where every bit of theirs is zero.
    let row = [-4, 0, 0, 0];
    let refined = vec![cleanup(&[-2, 0, 0, 0]), (2, vec![0])];
    assert_eq!(coded(&row, 14, HT_REFINEMENT), (refined, 12));

    // A magnitude of 1 out of reach, or none above 1.
    for row in [[2, 0, 1, 0], [1, -1, 1, 1]] {
        assert_eq!(coded(&row, 14, HT_REFINEMENT), (vec![cleanup(&row)], 13));
    }
    let row = [0, 1, -1, 1];
    assert_eq!(coded(&row, 1, HT_REFINEMENT), (vec![cleanup(&row)], 0));
    for coder in [HT_CLEANUP, HT_REFINEMENT] {
        assert_eq!(coded(&[0; 4], 14, coder), (vec![], 13));
    }
}

/// Where codewords end, for the 16 passes of six bit-planes: at the end;
/// under the bypass after pass 9 and then after each refinement and cleanup
/// pass; or after every pass. Whatever the style, no codeword ends in 0xFF or
/// holds what a decoder could take for a marker (B.10.7 and D.4).
#[test]
fn codewords_end_where_their_style_says() {
    let mut state = 1_u32;
    let coefficients: Vec<_> = (0..64)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as i32 % 127 - 63
        })
        .collect();
    for chosen in 0..64_u8 {
        let style = (0..6)
            .filter(|bit| chosen & (1 << bit) != 0)
            .fold(GeneralEncodeCodeBlockStyle::NONE, |style, bit| {
                style.with(STYLES[bit])
            });
        let segments = coded_segments(&coefficients, 8, style);
        let passes: Vec<_> = segments.iter().map(|(passes, _)| *passes).collect();
        let expected: &[u8] = match (chosen & 4 != 0, chosen & 1 != 0) {
            (true, _) => &[1; 16],
            (false, true) => &[10, 2, 1, 2, 1],
            (false, false) => &[16],
        };
        assert_eq!(passes, expected, "style {chosen:#04x}");
        for (_, bytes) in segments {
            assert_ne!(bytes.last(), Some(&0xff), "style {chosen:#04x}");
            assert!(
                bytes
                    .windows(2)
                    .all(|pair| pair[0] != 0xff || pair[1] <= 0x8f),
                "style {chosen:#04x}"
            );
        }
    }
}

/// Raw passes worked by hand from D.6 (PDF page 126) for coefficients of five
/// bit-planes in one row, whose passes 10 and 11 are the first raw ones. Those
/// of 16 or more are significant from the start, so the refinement pass sends
/// the last bit of each. Bits fill bytes from the top, a zero follows eight
/// ones, and predictable termination fills the last byte with 0, 1, 0 and so
/// on.
#[test]
fn raw_passes_are_packed_as_clause_d_6() {
    let bypass = GeneralEncodeCodeBlockStyle::BYPASS;
    let predictable = bypass.with(GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION);
    let every_pass = predictable.with(GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS);
    let raw = |row: &[i32], style| {
        let segments = coded_segments(row, row.len(), style);
        assert_eq!(segments.len(), 3);
        segments[1].clone()
    };
    assert_eq!(raw(&[21], predictable), (2, vec![0b1010_1010]));
    assert_eq!(raw(&[20], predictable), (2, vec![0b0010_1010]));
    assert_eq!(raw(&[17; 7], predictable), (2, vec![0b1111_1110]));
    // The last byte is not 0xFF, so eight ones take a second.
    assert_eq!(raw(&[17; 8], predictable), (2, vec![0xff, 0b0010_1010]));
    assert_eq!(raw(&[17; 9], predictable), (2, vec![0xff, 0b0101_0101]));
    let (_, plain) = raw(&[17; 9], bypass);
    assert_eq!((plain[0], plain[1] >> 6, plain.len()), (0xff, 0b01, 2));

    // The second coefficient becomes significant in the raw significance
    // pass, `1`, with a negative sign, `1`; the first is refined by `0`.
    let row = [16, -1];
    assert_eq!(raw(&row, predictable), (2, vec![0b1100_1010]));
    let segments = coded_segments(&row, 2, every_pass);
    assert_eq!(segments.len(), 13);
    assert_eq!(segments[10], (1, vec![0b1101_0101]));
    assert_eq!(segments[11], (1, vec![0b0010_1010]));
    // A pass that codes nothing leaves its segment empty.
    assert_eq!(coded_segments(&[21], 1, every_pass)[10], (1, vec![]));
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
    planned(image, &options)
}

fn planned(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> Vec<(u16, u8, u64)> {
    plan_packets(
        image,
        &Settings::plain(options),
        &Layers::One,
        None,
        whole(image),
        &Execution::unlimited(),
    )
    .unwrap()
    .iter()
    .map(|packet| (packet.component, packet.resolution, packet.precinct.0))
    .collect()
}

/// Eight columns of two components, with precincts two and four samples wide
/// at the two resolution levels of component 0, which both start at grid
/// columns 0 and 4. Component 1 has three resolution levels: the lowest has
/// two samples in precincts of one, at 0 and 4, and the others one precinct
/// each. The orders are the loops of B.12.1 run by hand.
#[test]
fn progressions_interleave_components_of_unlike_levels() {
    let precincts = |widths: &[u8]| {
        let mut exponents = MAXIMUM_PRECINCTS;
        for (exponents, width) in exponents.iter_mut().zip(widths) {
            exponents.0 = *width;
        }
        exponents
    };
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_precinct_exponents(precincts(&[1, 2]));
    let deeper = options
        .coding()
        .with_decomposition_levels(2)
        .with_precinct_exponents(precincts(&[0, 2, 3]));
    let samples = [0; 8];
    let components = [grey(&samples, 8), grey(&samples, 8).with_coding(&deeper)];
    let image = GeneralEncodeImage::new(8, 1, &components);
    #[rustfmt::skip]
    let expected = [
        (ProgressionOrder::Lrcp, [
            (0, 0, 0), (0, 0, 1), (1, 0, 0), (1, 0, 1),
            (0, 1, 0), (0, 1, 1), (1, 1, 0),
            (1, 2, 0),
        ]),
        (ProgressionOrder::Rpcl, [
            (0, 0, 0), (1, 0, 0), (0, 0, 1), (1, 0, 1),
            (0, 1, 0), (1, 1, 0), (0, 1, 1),
            (1, 2, 0),
        ]),
        (ProgressionOrder::Pcrl, [
            (0, 0, 0), (0, 1, 0), (1, 0, 0), (1, 1, 0), (1, 2, 0),
            (0, 0, 1), (0, 1, 1), (1, 0, 1),
        ]),
        (ProgressionOrder::Cprl, [
            (0, 0, 0), (0, 1, 0), (0, 0, 1), (0, 1, 1),
            (1, 0, 0), (1, 1, 0), (1, 2, 0), (1, 0, 1),
        ]),
    ];
    for (progression, expected) in expected {
        let options = options.with_progression(progression);
        assert_eq!(planned(&image, &options), expected, "{progression:?}");
    }

    // Volumes must reach the most levels of any component.
    let ends = |end| {
        let volumes = [GeneralEncodeVolume::new(ProgressionOrder::Lrcp).with_resolutions(0, end)];
        let markers = GeneralEncodeMarkers::default().with_progression_volumes(&volumes);
        encode_with_markers(&image, &options, &markers).map(|_| ())
    };
    assert_eq!(ends(3), Ok(()));
    assert!(matches!(
        ends(2),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "volumes",
            component: Some(1),
            ..
        })
    ));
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

/// A row of `length` samples from column `start`.
fn row(start: u64, length: usize, levels: u8) -> TileComponent<'static> {
    TileComponent {
        rect: Rect {
            x0: start,
            y0: 0,
            x1: start + length as u64,
            y1: 1,
        },
        levels,
        shape: None,
        code_block: (6, 6),
        precincts: MAXIMUM_PRECINCTS,
    }
}

/// The packets of the tile at columns 5 to 11 of components of separations 1
/// and 2, at one level, with precincts of two columns at the lowest
/// resolution level and four above. Component 0 has precincts 1 and 2 at
/// each level: the first starts at grid column 4, before the tile, and the
/// second at 8. Component 1 has samples 3 to 5. Its full resolution has
/// precincts 0 and 1, at 0 and 8, and its lowest, sample 2 alone, starts
/// where precinct 1 does, at 8: the conditions of B.12.1.3 to B.12.1.5 pass
/// it over at the tile's corner. The orders below are those loops run by
/// hand, and the tile-parts follow from them.
#[test]
fn progressions_and_tile_parts_follow_an_off_origin_tile() {
    let components = [grey(&[], 0), grey(&[], 0).with_separation(2, 1)];
    let image = GeneralEncodeImage::new(12, 1, &components).with_origin(5, 2);
    let mut precincts = MAXIMUM_PRECINCTS;
    precincts[..2].copy_from_slice(&[(1, 0), (2, 3)]);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_precinct_exponents(precincts)
        .with_tile_origin(5, 0)
        .with_tile_size(7, 9);
    let tile = check_grid(&image, &options)
        .unwrap()
        .tiles()
        .next()
        .unwrap();
    // Component, resolution and precinct column; packets to a tile-part by
    // resolution and by component.
    type Expected = ([(u16, u8, u64); 7], &'static [usize], &'static [usize]);
    let layers: Expected = (
        [
            (0, 0, 1),
            (0, 0, 2),
            (1, 0, 1),
            (0, 1, 1),
            (0, 1, 2),
            (1, 1, 0),
            (1, 1, 1),
        ],
        &[3, 4],
        &[2, 1, 2, 2],
    );
    let cases: [(ProgressionOrder, Expected); 5] = [
        (ProgressionOrder::Lrcp, layers),
        (ProgressionOrder::Rlcp, layers),
        (
            ProgressionOrder::Rpcl,
            (
                [
                    (0, 0, 1),
                    (0, 0, 2),
                    (1, 0, 1),
                    (0, 1, 1),
                    (1, 1, 0),
                    (0, 1, 2),
                    (1, 1, 1),
                ],
                &[3, 4],
                &[2, 1, 1, 1, 1, 1],
            ),
        ),
        (
            ProgressionOrder::Pcrl,
            (
                [
                    (0, 0, 1),
                    (0, 1, 1),
                    (1, 1, 0),
                    (0, 0, 2),
                    (0, 1, 2),
                    (1, 0, 1),
                    (1, 1, 1),
                ],
                &[1, 2, 1, 1, 1, 1],
                &[2, 1, 2, 2],
            ),
        ),
        (
            ProgressionOrder::Cprl,
            (
                [
                    (0, 0, 1),
                    (0, 1, 1),
                    (0, 0, 2),
                    (0, 1, 2),
                    (1, 1, 0),
                    (1, 0, 1),
                    (1, 1, 1),
                ],
                &[1, 1, 1, 2, 1, 1],
                &[4, 3],
            ),
        ),
    ];
    for (progression, (order, by_resolution, by_component)) in cases {
        let options = options.with_progression(progression);
        let packets = plan_packets(
            &image,
            &Settings::plain(&options),
            &Layers::One,
            None,
            tile,
            &Execution::unlimited(),
        )
        .unwrap();
        let found: Vec<_> = packets
            .iter()
            .map(|packet| (packet.component, packet.resolution, packet.precinct.0))
            .collect();
        assert_eq!(found, order, "{progression:?}");
        for (division, expected) in [
            (GeneralEncodeTileParts::Single, &[7][..]),
            (GeneralEncodeTileParts::ByResolution, by_resolution),
            (GeneralEncodeTileParts::ByComponent, by_component),
        ] {
            let lengths: Vec<_> = tile_parts(&options.with_tile_parts(division), &packets)
                .map(<[Packet]>::len)
                .collect();
            assert_eq!(lengths, expected, "{progression:?} {division:?}");
        }
    }
}

/// The largest sum of response magnitudes, relative to the input's, of any
/// low-pass and any high-pass coefficient at `level` of a transform of a
/// line from column `start`, with the signs of the input that reach each: the
/// filters' worst case, measured from the transform's response to one large
/// sample. A band without coefficients has a sum of zero.
fn worst_case(level: u8, start: u64, length: usize, reversible: bool) -> [(f64, Vec<i32>); 2] {
    const SCALE: i32 = 1 << 24;
    let line = row(start, length, level);
    let mut responses = vec![Vec::new(); length];
    for input in 0..length {
        let mut plane = vec![0; length];
        plane[input] = SCALE;
        let plane = if reversible {
            forward_wavelet(
                &line,
                &mut plane,
                length,
                &mut Vec::new(),
                &Execution::unlimited(),
                1,
            )
            .unwrap();
            plane.into_iter().map(f64::from).collect()
        } else {
            let mut plane = widen(plane, &Coded::unextended(8, true)).unwrap();
            forward_irreversible_wavelet(
                &line,
                &mut plane,
                length,
                &mut Vec::new(),
                &Execution::unlimited(),
                1,
            )
            .unwrap();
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
            .unwrap_or_default()
    })
}

/// A sample of `R` bits is at most `2^(R - 1)` in magnitude once shifted. With
/// two guard bits LL holds four times that, HL and LH eight times and HH
/// sixteen times, and one guard bit halves each. The two-dimensional worst
/// cases are products of the one-dimensional ones, whose growth from level to
/// level dies away: the filters' own gains tend to 1.72 and 2.87, whose
/// products are 2.96, 4.94 and 8.24. Those of the 9-7 are smaller, neither
/// component transform widens its input's range beyond the bit that the
/// reversible one adds, and quantisation only takes from a magnitude. Lines
/// that start anywhere and end soon, as a tile's can, gain no more: that of
/// one sample, at most two.
#[test]
fn two_guard_bits_hold_the_filters_worst_case() {
    for level in 1..=6 {
        let short = (0..24).flat_map(|start| (1..24).map(move |length| (start, length)));
        for (start, length) in short.chain([(0, 8 << level), (1, 8 << level)]) {
            let [(low, _), (high, _)] = worst_case(level, start, length, true);
            assert!(low < 1.72 && high < 2.87, "level {level}: {low} {high}");
            let [(low, _), (high, _)] = worst_case(level, start, length, false);
            assert!(low < 1.39 && high < 2.63, "level {level}: {low} {high}");
        }
    }
}

/// A line of one sample at an odd coordinate is a high-pass coefficient of
/// twice its value (F.4.6, PDF page 150). Columns are split before rows, so
/// one row at an odd coordinate is doubled before the reversible transform
/// rounds, and one column after it.
#[test]
fn a_lone_odd_sample_doubles() {
    let coefficients = |x0, y0, width, height, plane: &[i32]| {
        let geometry = TileComponent {
            rect: Rect {
                x0,
                y0,
                x1: x0 + width,
                y1: y0 + height,
            },
            // Coordinates of 0, 8 and 16 stay even at every level. The low
            // band of a lone odd one is empty, with nothing to split again.
            levels: 3,
            ..row(0, 1, 0)
        };
        let mut reversible = plane.to_vec();
        let mut real: Vec<_> = plane.iter().copied().map(f64::from).collect();
        let stride = width as usize;
        forward_wavelet(
            &geometry,
            &mut reversible,
            stride,
            &mut Vec::new(),
            &Execution::unlimited(),
            1,
        )
        .unwrap();
        forward_irreversible_wavelet(
            &geometry,
            &mut real,
            stride,
            &mut Vec::new(),
            &Execution::unlimited(),
            1,
        )
        .unwrap();
        (reversible, real)
    };
    for (x0, y0, factor) in [(8, 16, 1), (8, 5, 2), (3, 16, 2), (3, 5, 4)] {
        let (reversible, real) = coefficients(x0, y0, 1, 1, &[-7]);
        assert_eq!(reversible, [-7 * factor]);
        assert_eq!(real, [f64::from(-7 * factor)]);
    }
    // Samples 10 and 5 in one row, at an odd one, are 20 and 10. Then
    // 10 - 20 = -10, and 20 + floor((-10 - 10 + 2) / 4) = 15; at an even row
    // 5 - 10 = -5 and 10 + floor((-5 - 5 + 2) / 4) = 8. The low coefficients
    // stay as they are at even places.
    assert_eq!(coefficients(0, 0, 2, 1, &[10, 5]).0, [8, -5]);
    assert_eq!(coefficients(0, 1, 2, 1, &[10, 5]).0, [15, -10]);
    // In one column, at an odd one, 8 and -5 double.
    assert_eq!(coefficients(0, 0, 1, 2, &[10, 5]).0, [8, -5]);
    assert_eq!(coefficients(1, 0, 1, 2, &[10, 5]).0, [16, -10]);
    let even = coefficients(0, 0, 2, 1, &[10, 5]).1;
    let doubled: Vec<_> = even.iter().map(|value| 2.0 * value).collect();
    assert_eq!(coefficients(0, 1, 2, 1, &[10, 5]).1, doubled);
    assert_eq!(coefficients(1, 0, 1, 2, &[10, 5]).1, doubled);
}

/// The worst case itself, at full scale in both directions, round trips at
/// the widest precision whose HH sub-bands have room for two guard bits.
/// Under the component transform its difference components can pass thirty
/// bit-planes at 27 bits, which is refused, but not at 26.
#[test]
fn worst_case_images_round_trip_or_are_refused() {
    const LEVEL: u8 = 3;
    const SIDE: usize = 8 << LEVEL;
    let lines = worst_case(LEVEL, 0, SIDE, true).map(|(_, signs)| signs);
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
