//! The general encoder as the facade offers it: threads, limits, cancellation,
//! caller storage, image views and errors. `general_encode.rs` holds the round
//! trips of what it can write.

use std::sync::atomic::AtomicBool;

use emuella_j2k::{
    ColorModel, ComponentLayout, DecodeMode, DecodeOptions, FileColor, FileFormat,
    FileWriteOptions, GeneralEncodeArray, GeneralEncodeBlockCoder, GeneralEncodeBypassStart,
    GeneralEncodeCodeBlockStyle, GeneralEncodeComment, GeneralEncodeComponent,
    GeneralEncodeComponentCollection, GeneralEncodeComponentStage, GeneralEncodeControl,
    GeneralEncodeDcOffsets, GeneralEncodeDeadzone, GeneralEncodeDecomposition,
    GeneralEncodeFrameRate, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeIrreversibleKernel, GeneralEncodeKernel, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePacketHeaders, GeneralEncodePart2,
    GeneralEncodePart2Component, GeneralEncodePointTable, GeneralEncodePointTransform,
    GeneralEncodeProfile, GeneralEncodeQuantization, GeneralEncodeReversibleKernel,
    GeneralEncodeReversibleStep, GeneralEncodeSplit, GeneralEncodeStep, GeneralEncodeTileParts,
    GeneralEncodeVolume, ImageData, ImageInfo, ImageView, InspectOptions, J2kError, Part2Extension,
    PartialDecodeOptions, Plane, ProgressionOrder, ResolutionLevel, SampleEndian, SampleFormat,
    UnsupportedFeature, decode, decode_partial, encode_general, encode_general_file,
    encode_general_file_into, encode_general_into, encode_general_with,
    general_encode_component_depths, general_encode_components,
    general_encode_decoder_packet_state, general_encode_decorrelation, general_encode_requirements,
    inspect, wrap_codestream,
};

/// Large enough for several threads at one component's transform and blocks.
const WIDTH: usize = 448;
const HEIGHT: usize = 320;

/// A textured plane of 12-bit samples, little-endian.
fn texture(width: usize, height: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    (0..width * height)
        .flat_map(|index| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let slope = 5 * (index % width) + 3 * (index / width);
            ((slope as u32 + state % 97) as u16 & 0x0fff).to_le_bytes()
        })
        .collect()
}

fn planes(width: usize, height: usize) -> [Vec<u8>; 3] {
    [1, 2, 3].map(|seed| texture(width, height, seed))
}

fn components(planes: &[Vec<u8>], width: usize) -> Vec<GeneralEncodeComponent<'_>> {
    planes
        .iter()
        .map(|samples| GeneralEncodeComponent::new(12, false, samples, 2 * width))
        .collect()
}

fn markers() -> GeneralEncodeMarkers<'static> {
    GeneralEncodeMarkers::default()
        .with_tile_part_lengths(true)
        .with_packet_lengths(true)
        .with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders)
        .with_comments(&[GeneralEncodeComment::Latin(b"facade")])
}

/// Decode without presentation, as one plane a component.
fn decoded(codestream: &[u8]) -> Vec<Vec<u8>> {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    match decode(codestream, &options).unwrap().data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planes were asked for"),
    }
}

#[test]
fn the_number_of_threads_does_not_change_the_codestream() {
    let planes = planes(WIDTH, HEIGHT);
    let reversible = components(&planes, WIDTH);
    let step = GeneralEncodeStep::new(14, 0).unwrap();
    let quantised: Vec<_> = reversible
        .iter()
        .map(|component| {
            component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
        })
        .collect();
    let base = GeneralEncodeOptions::default();
    let colour = base.with_component_transform(true);
    let tiled = colour
        .with_tile_size(100, 90)
        .with_progression(ProgressionOrder::Rpcl)
        .with_tile_parts(GeneralEncodeTileParts::ByResolution);
    let mixed = GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement);
    let exact = planes.to_vec();
    for (components, options) in [
        (&reversible, base),
        (&reversible, colour),
        (&reversible, tiled),
        (&reversible, colour.with_block_coder(mixed)),
        (&quantised, colour),
        (&quantised, tiled.with_block_coder(mixed)),
    ] {
        let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, components);
        let encoded = |control: GeneralEncodeControl<'_>| {
            encode_general_with(&image, &options, &markers(), &control).unwrap()
        };
        let control = GeneralEncodeControl::default();
        let serial = encoded(control.with_max_threads(1));
        for threads in [2, 3, 8, 64, 1000] {
            assert!(
                encoded(control.with_max_threads(threads)) == serial,
                "{threads} threads changed the codestream"
            );
        }
        assert!(encoded(control) == serial, "the default threads changed it");
        if std::ptr::eq(components, &reversible) {
            assert!(decoded(&serial) == exact, "the round trip is not exact");
        }
    }
}

#[test]
fn quality_layers_come_through_the_facade() {
    let planes = planes(WIDTH, HEIGHT);
    let components = components(&planes, WIDTH);
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let layers = GeneralEncodeLayers::Passes(&[4, 10, 255]);
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp).with_end_layer(2),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl),
    ];
    let control = GeneralEncodeControl::default();
    for options in [options, options.with_tile_size(150, 170)] {
        for markers in [markers(), markers().with_progression_volumes(&volumes)] {
            let markers = markers.with_quality_layers(layers);
            let encoded = |threads| {
                let control = control.with_max_threads(threads);
                encode_general_with(&image, &options, &markers, &control).unwrap()
            };
            let codestream = encoded(1);
            for threads in [2, 5] {
                assert!(encoded(threads) == codestream, "{threads} threads");
            }
            assert_eq!(decoded(&codestream), planes);
            let error = |layers| {
                let request = DecodeOptions::default()
                    .with_mode(DecodeMode::Components)
                    .with_target_layout(ComponentLayout::Planar)
                    .with_max_quality_layers(Some(layers));
                let ImageData::Planes(partial) = decode(&codestream, &request).unwrap().data else {
                    panic!("planes were asked for");
                };
                let samples = partial.concat();
                let pairs = samples.as_chunks::<2>().0.iter();
                pairs
                    .zip(planes.concat().as_chunks::<2>().0)
                    .map(|(one, other)| {
                        let difference =
                            u16::from_le_bytes(*one).abs_diff(u16::from_le_bytes(*other));
                        u64::from(difference).pow(2)
                    })
                    .sum::<u64>()
            };
            let errors = [1, 2, 3].map(error);
            assert!(errors[0] > 4 * errors[1] && errors[1] > 0 && errors[2] == 0);
        }
    }

    // High-throughput code-blocks, in layers of coding passes and of target
    // sizes.
    let ht = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement);
    let options = options.with_block_coder(ht);
    for layers in [layers, GeneralEncodeLayers::Bytes(&[9000, u64::MAX])] {
        let layered = GeneralEncodeMarkers::default().with_quality_layers(layers);
        let codestream = encode_general_with(&image, &options, &layered, &control).unwrap();
        assert_eq!(decoded(&codestream), planes);
    }
}

/// Targets by the byte and by the rate, shared out by tile and by code-block,
/// within limits and until stopped.
#[test]
fn layers_of_a_target_size_come_through_the_facade() {
    let planes = planes(WIDTH, HEIGHT);
    let components = components(&planes, WIDTH);
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let control = GeneralEncodeControl::default();
    let samples = 3 * WIDTH * HEIGHT;
    let sizes = [samples / 32, samples / 8, samples / 4].map(|bytes| bytes as u64);
    let layered = |layers| markers().with_quality_layers(layers);
    let by_size = layered(GeneralEncodeLayers::Bytes(&sizes));
    let by_rate = layered(GeneralEncodeLayers::MillibitsPerSample(&[250, 1000, 2000]));
    for options in [options, options.with_tile_size(150, 170)] {
        let encoded = |markers, control| encode_general_with(&image, &options, markers, &control);
        let codestream = encoded(&by_size, control.with_max_threads(1)).unwrap();
        let length = codestream.len() as u64;
        // One pass of a large code-block may not fit any more.
        assert!(
            length <= sizes[2] && length > sizes[2] - sizes[2] / 100,
            "{length}"
        );
        for threads in [2, 5] {
            let control = control.with_max_threads(threads);
            assert!(
                encoded(&by_size, control).unwrap() == codestream,
                "{threads} threads"
            );
        }
        assert!(encoded(&by_rate, control).unwrap() == codestream);

        // All coded data is held at once, and counted.
        let one = encode_general_with(&image, &options, &markers(), &control).unwrap();
        let needs = general_encode_requirements(&image, &options, &by_size).unwrap();
        let without = general_encode_requirements(&image, &options, &markers()).unwrap();
        assert!(needs.working_bytes > without.working_bytes);
        let within = |bytes| {
            let control = control.with_max_working_bytes(bytes);
            encoded(&by_size, control)
        };
        let short = within(needs.working_bytes + one.len() as u64 / 2);
        assert!(
            matches!(
                short,
                Err(J2kError::LimitExceeded {
                    limit: "max_working_bytes",
                    ..
                })
            ),
            "{short:?}"
        );
        assert!(within(needs.working_bytes + 5 * one.len() as u64) == Ok(codestream));

        let stop = AtomicBool::new(true);
        let stopped = encoded(&by_size, control.with_stop(&stop));
        assert_eq!(stopped, Err(J2kError::Cancelled));
    }

    let refused = encode_general_with(
        &image,
        &options,
        &layered(GeneralEncodeLayers::Bytes(&[100, 5000])),
        &control,
    );
    assert!(
        matches!(
            refused,
            Err(J2kError::LayerTargetTooSmall { layer: 0, needed, target: 100 }) if needed > 100
        ),
        "{refused:?}"
    );
}

/// Targets of quality, within limits, until stopped, and out of reach.
#[test]
fn layers_of_a_target_quality_come_through_the_facade() {
    let planes = planes(WIDTH, HEIGHT);
    let step = GeneralEncodeStep::new(16, 0).unwrap();
    let components = components(&planes, WIDTH).into_iter().map(|component| {
        component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
    });
    let components: Vec<_> = components.collect();
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let control = GeneralEncodeControl::default();
    let markers =
        |targets| markers().with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(targets));
    let encoded =
        |targets, control| encode_general_with(&image, &options, &markers(targets), &control);
    let targets = [30_000, 40_000, 50_000];
    let codestream = encoded(&targets, control).unwrap();
    for (layers, target) in (1..).zip(targets) {
        let request = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Planar)
            .with_max_quality_layers(Some(layers));
        let ImageData::Planes(partial) = decode(&codestream, &request).unwrap().data else {
            panic!("planes were asked for");
        };
        let samples = partial.concat();
        let pairs = samples.as_chunks::<2>().0.iter();
        let squares = pairs
            .zip(planes.concat().as_chunks::<2>().0)
            .map(|(one, other)| {
                let difference = u16::from_le_bytes(*one).abs_diff(u16::from_le_bytes(*other));
                (f64::from(difference) / 4095.0).powi(2)
            })
            .sum::<f64>();
        let found = -10.0 * (squares / (3 * WIDTH * HEIGHT) as f64).log10();
        assert!(
            (found - f64::from(target) / 1000.0).abs() < 0.6,
            "{layers}: {found}"
        );
    }

    let needs = general_encode_requirements(&image, &options, &markers(&targets)).unwrap();
    let within = |bytes| encoded(&targets, control.with_max_working_bytes(bytes));
    let short = within(needs.working_bytes + codestream.len() as u64 / 2);
    assert!(
        matches!(
            short,
            Err(J2kError::LimitExceeded {
                limit: "max_working_bytes",
                ..
            })
        ),
        "{short:?}"
    );
    assert!(within(needs.working_bytes + 12 * codestream.len() as u64) == Ok(codestream));

    let stop = AtomicBool::new(true);
    let stopped = encoded(&targets, control.with_stop(&stop));
    assert_eq!(stopped, Err(J2kError::Cancelled));

    let refused = encoded(&[30_000, 150_000], control);
    assert!(
        matches!(
            refused,
            Err(J2kError::LayerTargetTooHigh {
                layer: 1,
                reached: 50_000..150_000,
                target: 150_000
            })
        ),
        "{refused:?}"
    );
}

/// A cinema profile refuses by name what breaks it, before the samples exist
/// where they do not matter, and leaves the caller's output alone.
#[test]
fn cinema_profiles_come_through_the_facade() {
    let mut state = 1_u32;
    let noise: Vec<u8> = (0..350 * 350)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            ((state >> 20) as u16).to_le_bytes()
        })
        .collect();
    let components = [GeneralEncodeComponent::new(12, false, &noise, 700); 3];
    let image = GeneralEncodeImage::new(350, 350, &components);
    let profile = GeneralEncodeProfile::Cinema2k(GeneralEncodeFrameRate::new(59, 1));
    let mut precincts = [(8, 8); 33];
    precincts[0] = (7, 7);
    let options = GeneralEncodeOptions::default()
        .with_profile(profile)
        .with_decomposition_levels(1)
        .with_code_block_exponents(5, 5)
        .with_precinct_exponents(precincts)
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent);
    let markers = GeneralEncodeMarkers::default();
    assert!(matches!(
        general_encode_requirements(&image, &options, &markers),
        Err(J2kError::InvalidParameter {
            parameter: "tile_part_lengths",
            ..
        })
    ));

    let markers = markers.with_tile_part_lengths(true);
    let mut output = vec![7; 3];
    let error = encode_general_into(&image, &mut output, &options, &markers, &Default::default());
    // 250 million bits a second in 59 frames.
    assert!(
        matches!(
            error,
            Err(J2kError::LimitExceeded {
                limit: "cinema frame bytes",
                requested: 529_662..,
                maximum: 529_661,
            })
        ),
        "{error:?}"
    );
    assert_eq!(output, [7; 3]);
}

#[test]
fn simple_and_full_functions_agree() {
    let planes = planes(40, 30);
    let components = components(&planes, 40);
    let image = GeneralEncodeImage::new(40, 30, &components);
    let options = GeneralEncodeOptions::default();
    let simple = encode_general(&image, &options).unwrap();
    let none = GeneralEncodeMarkers::default();
    let control = GeneralEncodeControl::default();
    assert_eq!(
        encode_general_with(&image, &options, &none, &control).unwrap(),
        simple
    );
    assert_eq!(decoded(&simple), planes);

    // The codestream goes after what the storage holds, and into its room.
    let mut output = Vec::with_capacity(5 + simple.len());
    output.extend_from_slice(b"above");
    let place = output.as_ptr();
    encode_general_into(&image, &mut output, &options, &none, &control).unwrap();
    assert_eq!(output.split_at(5), (&b"above"[..], &simple[..]));
    assert_eq!(output.as_ptr(), place, "storage with room was replaced");
}

#[test]
fn limits_are_refused_by_name_and_leave_the_output_alone() {
    let planes = planes(120, 90);
    let components = components(&planes, 120);
    let image = GeneralEncodeImage::new(120, 90, &components);
    let options = GeneralEncodeOptions::default();
    let markers = markers();
    let control = GeneralEncodeControl::default();
    let codestream = encode_general_with(&image, &options, &markers, &control).unwrap();
    let length = codestream.len() as u64;
    let needs = general_encode_requirements(&image, &options, &markers).unwrap();
    assert_eq!(needs.component_samples, 3 * 120 * 90);

    let within = |control| {
        let mut output = b"kept".to_vec();
        let result = encode_general_into(&image, &mut output, &options, &markers, &control);
        (result, output)
    };
    let (result, output) = within(control.with_max_output_bytes(length));
    assert_eq!(result, Ok(()));
    assert_eq!(output[4..], codestream);
    let (result, output) = within(control.with_max_output_bytes(length - 1));
    assert!(
        matches!(result, Err(J2kError::LimitExceeded { limit: "max_output_bytes", requested, maximum })
            if requested > maximum && maximum == length - 1),
        "{result:?}"
    );
    assert_eq!(output, b"kept");

    let (result, output) = within(control.with_max_working_bytes(needs.working_bytes - 1));
    assert_eq!(
        result,
        Err(J2kError::LimitExceeded {
            limit: "max_working_bytes",
            requested: needs.working_bytes,
            maximum: needs.working_bytes - 1,
        })
    );
    assert_eq!(output, b"kept");
    // The coded data need more than what is known beforehand.
    let (result, _) = within(control.with_max_working_bytes(needs.working_bytes));
    assert!(matches!(
        result,
        Err(J2kError::LimitExceeded {
            limit: "max_working_bytes",
            ..
        })
    ));
    let (result, output) = within(control.with_max_working_bytes(4 * needs.working_bytes));
    assert_eq!(result, Ok(()));
    assert_eq!(output[4..], codestream);

    let (result, _) = within(control.with_max_threads(0));
    assert!(matches!(
        result,
        Err(J2kError::InvalidParameter {
            parameter: "max_threads",
            ..
        })
    ));
}

#[test]
fn a_set_flag_cancels_the_encode() {
    let planes = planes(120, 90);
    let components = components(&planes, 120);
    let image = GeneralEncodeImage::new(120, 90, &components);
    let stop = AtomicBool::new(true);
    for threads in [1, 4] {
        let control = GeneralEncodeControl::default()
            .with_max_threads(threads)
            .with_stop(&stop);
        let mut output = b"kept".to_vec();
        assert_eq!(
            encode_general_into(
                &image,
                &mut output,
                &GeneralEncodeOptions::default(),
                &GeneralEncodeMarkers::default(),
                &control
            ),
            Err(J2kError::Cancelled)
        );
        assert_eq!(output, b"kept");
    }
}

#[test]
fn views_give_their_components_in_either_byte_order() {
    let (width, height) = (21, 13);
    let planes = planes(width, height);
    let native = components(&planes, width);
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let encoded = |components: &[GeneralEncodeComponent<'_>]| {
        let image = GeneralEncodeImage::new(width as u32, height as u32, components);
        encode_general(&image, &options).unwrap()
    };
    let expected = encoded(&native);
    assert_eq!(decoded(&expected), planes);

    for endian in [SampleEndian::Little, SampleEndian::Big] {
        let format = SampleFormat::with_byte_order(12, false, Some(endian)).unwrap();
        let info = |layout| {
            ImageInfo::new(
                width as u32,
                height as u32,
                3,
                format,
                ColorModel::Rgb,
                layout,
            )
            .unwrap()
        };
        let planar_info = info(ComponentLayout::Planar);
        let interleaved_info = info(ComponentLayout::Interleaved);
        let ordered: Vec<Vec<u8>> = planes
            .iter()
            .map(|plane| {
                let mut plane = plane.clone();
                if endian == SampleEndian::Big {
                    plane
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .for_each(|sample| sample.reverse());
                }
                plane
            })
            .collect();

        let views: Vec<Plane<'_>> = ordered
            .iter()
            .map(|plane| Plane::new(plane, width as u32, height as u32, 2 * width, format).unwrap())
            .collect();
        let planar = general_encode_components(ImageView::Planar {
            info: &planar_info,
            planes: &views,
        })
        .unwrap();
        assert_eq!(encoded(&planar), expected);

        // Rows five bytes longer than their pixels.
        let stride_bytes = 6 * width + 5;
        let mut pixels = vec![0xee; stride_bytes * height];
        for (component, plane) in ordered.iter().enumerate() {
            for (index, sample) in plane.as_chunks::<2>().0.iter().enumerate() {
                let at = index / width * stride_bytes + index % width * 6 + 2 * component;
                pixels[at..at + 2].copy_from_slice(sample);
            }
        }
        let interleaved = general_encode_components(ImageView::Interleaved {
            info: &interleaved_info,
            samples: &pixels,
            stride_bytes,
        })
        .unwrap();
        assert_eq!(encoded(&interleaved), expected);
    }
}

#[test]
fn views_that_contradict_themselves_are_refused() {
    let samples = [0_u8; 64];
    let info = |components, layout| {
        ImageInfo::new(
            4,
            4,
            components,
            SampleFormat::U8,
            ColorModel::Unknown,
            layout,
        )
        .unwrap()
    };
    let plane = Plane::new(&samples, 4, 4, 4, SampleFormat::U8).unwrap();
    let half = Plane::new(&samples, 2, 4, 2, SampleFormat::U8).unwrap();
    let unordered = Plane {
        sample_format: SampleFormat {
            bits_per_sample: 12,
            ..SampleFormat::U8
        },
        ..plane
    };
    let short = Plane {
        samples: &samples[..15],
        ..plane
    };
    let planar = info(2, ComponentLayout::Planar);
    for planes in [&[plane][..], &[plane, half], &[plane, unordered]] {
        let view = ImageView::Planar {
            info: &planar,
            planes,
        };
        assert!(matches!(
            general_encode_components(view),
            Err(J2kError::InvalidParameter {
                parameter: "planes",
                ..
            })
        ));
    }
    let view = ImageView::Planar {
        info: &planar,
        planes: &[plane, short],
    };
    assert!(matches!(
        general_encode_components(view),
        Err(J2kError::BufferTooSmall { required: 16, .. })
    ));
    let view = ImageView::Interleaved {
        info: &info(5, ComponentLayout::Interleaved),
        samples: &samples,
        stride_bytes: 20,
    };
    assert!(matches!(
        general_encode_components(view),
        Err(J2kError::BufferTooSmall { .. })
    ));
}

#[test]
fn failures_keep_their_kind() {
    let samples = [0_u8, 0, 0, 200, 0, 0];
    let components = [GeneralEncodeComponent::new(7, false, &samples, 3)];
    let image = GeneralEncodeImage::new(3, 2, &components);
    let options = GeneralEncodeOptions::default();
    let error = encode_general(&image, &options).unwrap_err();
    assert_eq!(
        error,
        J2kError::SampleOutOfRange {
            component: 0,
            x: 0,
            y: 1
        }
    );
    assert_eq!(
        error.to_string(),
        "sample at column 0, row 1 of component 0 is outside its precision"
    );
    assert!(matches!(
        encode_general(&image, &options.with_decomposition_levels(33)),
        Err(J2kError::InvalidParameter {
            parameter: "decomposition_levels",
            ..
        })
    ));
    // More tiles than SIZ can number.
    let image = GeneralEncodeImage::new(65_536, 1, &components);
    assert_eq!(
        encode_general(&image, &options.with_tile_size(1, 1)),
        Err(J2kError::LimitExceeded {
            limit: "tiles",
            requested: 65_536,
            maximum: 65_535
        })
    );
}

#[test]
fn decoder_packet_state_uses_the_coded_component_count() {
    // The second output component repeats the first. The stage leaves a
    // single component to code, so there is only one set of packets.
    let collections = [GeneralEncodeComponentCollection::new(&[0], &[0, 1])
        .with_array(GeneralEncodeArray::Signed16(&[1, 1]))];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    let extended = GeneralEncodePart2::default().with_component_stages(&stages);
    let plain = GeneralEncodeMarkers::default();
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let component = GeneralEncodeComponent::new(8, false, &[], 16)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(LEVEL));
    let components = [component; 2];
    let image = GeneralEncodeImage::new(16, 16, &components);
    let one = GeneralEncodeImage::new(16, 16, &components[..1]);
    let state =
        general_encode_decoder_packet_state(&image, &options, &plain.with_part2(extended)).unwrap();
    assert_eq!(
        state,
        general_encode_decoder_packet_state(&one, &options, &plain).unwrap()
    );
    assert_eq!(
        state.bytes * 2,
        general_encode_decoder_packet_state(&image, &options, &plain)
            .unwrap()
            .bytes
    );
}

#[test]
fn decoder_packet_state_preserves_the_planning_checks() {
    let markers = GeneralEncodeMarkers::default();
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(0)
        .with_tile_size(16, 16);
    let component = GeneralEncodeComponent::new(8, false, &[], 32);
    let components = [component];
    let image = GeneralEncodeImage::new(32, 16, &components);
    let peak = general_encode_decoder_packet_state(&image, &options, &markers).unwrap();
    assert_eq!(peak.tile_index, 0, "first of two identical tiles");
    assert!(peak.bytes > 0 && peak.bytes <= peak.maximum);

    // A nominal tile may extend beyond the last reference coordinate.
    let end = u32::MAX - 32;
    let edge = image.with_origin(end, end);
    let clipped = options.with_tile_origin(end, end).with_tile_size(64, 64);
    assert!(general_encode_decoder_packet_state(&edge, &clipped, &markers).is_ok());

    let overflowing = [component.with_step_bytes(usize::MAX)];
    let too_wide = GeneralEncodeImage::new(32, 16, &overflowing);
    for (request, options) in [
        (too_wide, options),
        (image.with_origin(end + 1, end), clipped),
        (image, options.with_decomposition_levels(33)),
        (
            GeneralEncodeImage::new(65_536, 1, &components),
            options.with_tile_size(1, 1),
        ),
    ] {
        let error = general_encode_requirements(&request, &options, &markers).unwrap_err();
        assert_eq!(
            general_encode_decoder_packet_state(&request, &options, &markers),
            Err(error)
        );
    }
}

const LEVEL: GeneralEncodeStep = match GeneralEncodeStep::new(9, 0) {
    Ok(step) => step,
    Err(_) => panic!("the step is in range"),
};

/// The inspector names each extension that the encoder writes, no more, and
/// both kinds of code-block decode.
#[test]
fn part_2_extensions_are_declared_as_they_are_used() {
    let plane = texture(32, 32, 5);
    let component = GeneralEncodeComponent::new(12, false, &plane, 64)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(LEVEL));
    let components = [component];
    let image = GeneralEncodeImage::new(32, 32, &components);
    let adjusted =
        [GeneralEncodePart2Component::default()
            .with_deadzone(GeneralEncodeDeadzone::Derived(8000))];
    let bent = [GeneralEncodePart2Component::default().with_point_transform(
        GeneralEncodePointTransform::Table(GeneralEncodePointTable::new(4, &[0, 9, 15], 10)),
    )];
    let trellis = [GeneralEncodePart2Component::default().with_trellis(true)];
    // One level that splits its low-pass part again, which a derived step serves.
    let structured = [GeneralEncodePart2Component::default().with_decomposition(
        GeneralEncodeDecomposition::new(&[GeneralEncodeSplit::Both; 5]).with_sub_levels(&[2], &[]),
    )];
    let kernel = GeneralEncodeIrreversibleKernel::new(false, 1.12, &[&[-0.4], &[0.25, 0.05]]);
    let filtered = [GeneralEncodePart2Component::default()
        .with_kernel(GeneralEncodeKernel::Irreversible(kernel))];
    let halved = [GeneralEncodeComponentCollection::new(&[0], &[0])
        .with_array(GeneralEncodeArray::Float32(&[0.5]))];
    let halved = [GeneralEncodeComponentStage::new(&halved)];
    let none = GeneralEncodePart2::default();
    for (part2, expected) in [
        (
            none.with_component_stages(&halved),
            Part2Extension::MultipleComponentTransform,
        ),
        (
            none.with_components(&trellis),
            Part2Extension::TrellisCodedQuantisation,
        ),
        (
            none.with_components(&structured),
            Part2Extension::ArbitraryDecomposition,
        ),
        (
            none.with_components(&filtered),
            Part2Extension::WholeSampleSymmetricKernel,
        ),
        (
            none.with_dc_offsets(GeneralEncodeDcOffsets::Unsigned8(&[9])),
            Part2Extension::VariableDcOffset,
        ),
        (
            none.with_components(&adjusted),
            Part2Extension::VariableScalarQuantisation,
        ),
        (
            none.with_components(&bent),
            Part2Extension::NonLinearPointTransform,
        ),
    ] {
        for coder in [
            GeneralEncodeBlockCoder::Classic,
            GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
        ] {
            let options = GeneralEncodeOptions::default().with_block_coder(coder);
            let markers = GeneralEncodeMarkers::default().with_part2(part2);
            let codestream =
                encode_general_with(&image, &options, &markers, &Default::default()).unwrap();
            let info = inspect(&codestream, &InspectOptions::default()).unwrap();
            let found = info.codestream.unwrap().part2.unwrap();
            assert_eq!(found.declared, [expected]);
            assert_eq!(found.used, [expected]);
            assert_eq!(decoded(&codestream).len(), 1);
        }
    }

    // A bypass start needs classic code-blocks. Rsiz has no bit for it.
    let bypass =
        GeneralEncodeOptions::default().with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let start = none.with_bypass_start(GeneralEncodeBypassStart::FourthBitplane);
    let markers = GeneralEncodeMarkers::default().with_part2(start);
    let codestream = encode_general_with(&image, &bypass, &markers, &Default::default()).unwrap();
    let info = inspect(&codestream, &InspectOptions::default()).unwrap();
    let found = info.codestream.unwrap().part2.unwrap();
    assert_eq!(found.declared, []);
    assert_eq!(found.used, [Part2Extension::BlockCoderExtensions]);
    let plain = encode_general_with(&image, &bypass, &Default::default(), &Default::default());
    assert_eq!(decoded(&codestream), decoded(&plain.unwrap()));
}

/// No file of Part 1 or 15 takes an extension, and targets take only offsets.
#[test]
fn part_2_is_refused_where_it_has_no_place() {
    let refused = |result: Result<(), J2kError>, name| match result {
        Err(J2kError::InvalidParameter { parameter, .. }) => assert_eq!(parameter, name),
        other => panic!("{other:?}"),
    };
    let plane = texture(32, 32, 5);
    let component = GeneralEncodeComponent::new(12, false, &plane, 64)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(LEVEL));
    let components = [component];
    let image = GeneralEncodeImage::new(32, 32, &components);
    let options = GeneralEncodeOptions::default();
    let none = GeneralEncodeMarkers::default();
    let offsets = GeneralEncodeDcOffsets::Signed16(&[700]);
    let shifted = none.with_part2(GeneralEncodePart2::default().with_dc_offsets(offsets));
    let control = GeneralEncodeControl::default();
    for (format, options) in [
        (FileFormat::Jp2, options),
        (
            FileFormat::Jph,
            options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            )),
        ),
    ] {
        let file = FileWriteOptions::new(format, FileColor::Grayscale);
        let mut output = vec![7];
        assert!(encode_general_file(&image, &options, &none, &control, &file).is_ok());
        refused(
            encode_general_file_into(&image, &mut output, &options, &shifted, &control, &file),
            "part2",
        );
        assert_eq!(output, [7]);
        let codestream = encode_general_with(&image, &options, &shifted, &control).unwrap();
        assert!(matches!(
            wrap_codestream(&codestream, &file),
            Err(J2kError::Unsupported { .. })
        ));
    }

    // Nor has a file place for a bypass start, whose codestream has a CAP
    // marker segment and none of the bits of Rsiz for one extension.
    let bypass = options.with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let start =
        GeneralEncodePart2::default().with_bypass_start(GeneralEncodeBypassStart::SecondBitplane);
    let start = none.with_part2(start);
    let codestream = encode_general_with(&image, &bypass, &start, &control).unwrap();
    for format in [FileFormat::Jp2, FileFormat::Jph] {
        let file = FileWriteOptions::new(format, FileColor::Grayscale);
        refused(
            encode_general_file(&image, &bypass, &start, &control, &file).map(drop),
            "part2",
        );
        assert!(matches!(
            wrap_codestream(&codestream, &file),
            Err(J2kError::Unsupported { .. })
        ));
    }

    let adjusted =
        [GeneralEncodePart2Component::default()
            .with_deadzone(GeneralEncodeDeadzone::Derived(8000))];
    let adjusted = none.with_part2(GeneralEncodePart2::default().with_components(&adjusted));
    for layers in [
        GeneralEncodeLayers::Bytes(&[600]),
        GeneralEncodeLayers::MillibitsPerSample(&[4000]),
        GeneralEncodeLayers::PsnrMillidecibels(&[40_000]),
    ] {
        let adjusted = adjusted.with_quality_layers(layers);
        refused(
            encode_general_with(&image, &options, &adjusted, &control).map(drop),
            "quality_layers",
        );
        let shifted = shifted.with_quality_layers(layers);
        let codestream = encode_general_with(&image, &options, &shifted, &control).unwrap();
        let found = decoded(&codestream).remove(0);
        if let GeneralEncodeLayers::PsnrMillidecibels(_) = layers {
            let squares: f64 = plane
                .chunks(2)
                .zip(found.chunks(2))
                .map(|(before, after)| {
                    let [before, after] = [before, after]
                        .map(|bytes| f64::from(u16::from_le_bytes([bytes[0], bytes[1]])));
                    (before - after).powi(2)
                })
                .sum();
            let ratio = 10.0 * (4095.0_f64.powi(2) * 1024.0 / squares).log10();
            assert!(ratio > 39.9, "{ratio}");
        } else {
            assert!(codestream.len() <= 600);
        }
    }
}

/// The table that a point transform makes is part of what a limit counts, and
/// no sample outside its depth or stop goes unseen.
#[test]
fn point_transforms_keep_to_limits_and_stop() {
    let mut planes = planes(WIDTH, HEIGHT);
    let curve = [0, 40, 255];
    let own = [GeneralEncodePart2Component::default().with_point_transform(
        GeneralEncodePointTransform::Table(GeneralEncodePointTable::new(8, &curve, 11)),
    ); 3];
    let markers = GeneralEncodeMarkers::default()
        .with_part2(GeneralEncodePart2::default().with_components(&own));
    let options = GeneralEncodeOptions::default();
    let requirements = |markers| {
        let components = components(&planes, WIDTH);
        let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
        general_encode_requirements(&image, &options, &markers).unwrap()
    };
    let needed = requirements(markers).working_bytes;
    // Four bytes for each of 2^12 samples.
    let plain = requirements(GeneralEncodeMarkers::default()).working_bytes;
    assert_eq!(needed, plain + (4 << 12));

    let encode = |planes: &[Vec<u8>], control: &GeneralEncodeControl<'_>| {
        let components = components(planes, WIDTH);
        let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
        encode_general_with(&image, &options, &markers, control)
    };
    let control = GeneralEncodeControl::default();
    let limited = control.with_max_working_bytes(needed - 1);
    assert!(matches!(
        encode(&planes, &limited),
        Err(J2kError::LimitExceeded { .. })
    ));
    let stop = AtomicBool::new(true);
    assert_eq!(
        encode(&planes, &control.with_stop(&stop)),
        Err(J2kError::Cancelled)
    );
    let place = 2 * (WIDTH * 7 + 30);
    planes[1][place + 1] = 0x10;
    assert!(matches!(
        encode(&planes, &control),
        Err(J2kError::SampleOutOfRange {
            component: 1,
            x: 30,
            y: 7,
            ..
        })
    ));
}

/// A decomposition that halves one direction alone, a kernel with a scale of
/// the caller's and the number of its sub-bands come through the facade. What a
/// structure or kernel may not be is named, the stop flag stops an encode that
/// uses them, and four threads write what one does.
#[test]
fn decompositions_and_kernels_come_through_the_facade() {
    let planes = planes(WIDTH, HEIGHT);
    let splits = [
        GeneralEncodeSplit::Horizontal,
        GeneralEncodeSplit::Both,
        GeneralEncodeSplit::Vertical,
    ];
    let further = [
        GeneralEncodeSplit::Both,
        GeneralEncodeSplit::Both,
        GeneralEncodeSplit::None,
        GeneralEncodeSplit::Both,
        GeneralEncodeSplit::Horizontal,
    ];
    let shape = GeneralEncodeDecomposition::new(&splits).with_sub_levels(&[2], &further);
    // LL, and then the parts of each level from the coarsest: LH alone, split
    // across; HL, LH and HH, of which LH stays whole; and HL alone, split both
    // ways.
    let gains = [
        &[0][..],
        &[1, 2],
        &[1, 2, 2, 3],
        &[1],
        &[2, 3, 3, 4],
        &[1, 2, 2, 3],
    ]
    .concat();
    assert_eq!(shape.sub_band_gains().unwrap(), gains);
    let steps = [
        GeneralEncodeReversibleStep::new(3, 0, &[-7, 3]),
        GeneralEncodeReversibleStep::new(3, 4, &[1, 1]),
    ];
    let kernel = GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(false, &steps));
    let options = GeneralEncodeOptions::default().with_decomposition_levels(3);
    let encode = |shape: GeneralEncodeDecomposition<'_>, control: &GeneralEncodeControl<'_>| {
        let own = [GeneralEncodePart2Component::default()
            .with_decomposition(shape)
            .with_kernel(kernel); 3];
        let markers = GeneralEncodeMarkers::default()
            .with_part2(GeneralEncodePart2::default().with_components(&own));
        let components = components(&planes, WIDTH);
        let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
        encode_general_with(&image, &options, &markers, control)
    };
    let control = GeneralEncodeControl::default();
    let codestream = encode(shape, &control.with_max_threads(1)).unwrap();
    assert_eq!(
        encode(shape, &control.with_max_threads(4)).unwrap(),
        codestream
    );
    assert_eq!(decoded(&codestream), planes);
    // The finest level splits one direction, and there are three.
    for (discard_levels, reason) in [(1, "unequally"), (3, "unequally"), (4, "fewest")] {
        let mut options = PartialDecodeOptions::default();
        options.resolution = ResolutionLevel::Reduced { discard_levels };
        match decode_partial(&codestream, &options) {
            Err(J2kError::Unsupported { feature, detail }) => {
                assert_eq!(feature, UnsupportedFeature::PartialDecodeMode);
                assert!(detail.contains(reason), "{discard_levels}: {detail}");
            }
            other => panic!("{discard_levels}: {other:?}"),
        }
    }
    let unfinished = GeneralEncodeDecomposition::new(&splits[..2]);
    assert!(matches!(
        encode(unfinished, &control),
        Err(J2kError::InvalidParameter {
            parameter: "decomposition",
            ..
        })
    ));
    let stop = AtomicBool::new(true);
    assert_eq!(
        encode(shape, &control.with_stop(&stop)),
        Err(J2kError::Cancelled)
    );
}

/// Arrays derived from an image whose components are nearly one another, with
/// steps of one size in each, take less than two thirds of the bytes that the
/// same steps take without them, and one component of three comes near the
/// image. Errors keep their kind.
#[test]
fn derived_arrays_come_through_the_facade() {
    const SIDE: usize = 128;
    let one = texture(SIDE, SIDE, 3);
    let mix = |gain: u16, noise: u32| -> Vec<u8> {
        one.chunks(2)
            .zip(texture(SIDE, SIDE, noise).chunks(2))
            .flat_map(|(own, other)| {
                let [own, other] =
                    [own, other].map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
                (own / 8 * gain + other % 4).to_le_bytes()
            })
            .collect()
    };
    let planes = [mix(7, 5), mix(4, 6), mix(6, 7)];
    let plain = components(&planes, SIDE);
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &plain);
    let control = GeneralEncodeControl::default();
    let options = GeneralEncodeOptions::default();
    let indices = [0, 1, 2];
    let encode = |part2: GeneralEncodePart2<'_>| {
        let depths = general_encode_component_depths(&image, &part2).unwrap();
        let mut coded = plain.clone();
        for (component, depth) in coded.iter_mut().zip(depths) {
            // Four exponents less in the finest of five levels, where the step
            // is a half in LH and HL of every component.
            let step = GeneralEncodeStep::new(depth + 6, 0).unwrap();
            component.quantization = GeneralEncodeQuantization::ScalarDerived(step);
        }
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &coded);
        let markers = GeneralEncodeMarkers::default().with_part2(part2);
        encode_general_with(&image, &options, &markers, &control).unwrap()
    };
    let farthest = |codestream: &[u8]| {
        let found = decoded(codestream);
        let pairs = found.iter().zip(&planes).flat_map(|(found, plane)| {
            found.chunks(2).zip(plane.chunks(2)).map(|(one, other)| {
                let [one, other] =
                    [one, other].map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
                one.abs_diff(other)
            })
        });
        pairs.max().unwrap()
    };
    let none = GeneralEncodePart2::default();
    let alone = encode(none);
    let all = general_encode_decorrelation(&image, &none, &indices, 3, &control).unwrap();
    let collections = [all.collection(&indices, &indices)];
    let together =
        encode(none.with_component_stages(&[GeneralEncodeComponentStage::new(&collections)]));
    assert!(
        together.len() * 3 < alone.len() * 2,
        "{} {}",
        together.len(),
        alone.len()
    );
    assert!(farthest(&alone) <= 2 && farthest(&together) <= 2);

    let kept = general_encode_decorrelation(&image, &none, &indices, 1, &control).unwrap();
    let collections = [kept.collection(&indices[..1], &indices)];
    let first =
        encode(none.with_component_stages(&[GeneralEncodeComponentStage::new(&collections)]));
    // What is left out is noise of four levels.
    assert!(
        first.len() < together.len() && farthest(&first) <= 4,
        "{}",
        farthest(&first)
    );

    let refused = general_encode_decorrelation(&image, &none, &[0, 3], 1, &control);
    assert!(matches!(
        refused,
        Err(J2kError::InvalidParameter {
            parameter: "components",
            ..
        })
    ));
    let singular = [GeneralEncodeComponentCollection::new(&indices, &indices)
        .with_array(GeneralEncodeArray::Signed16(&[1; 9]))];
    let stages = [GeneralEncodeComponentStage::new(&singular)];
    assert!(matches!(
        general_encode_component_depths(&image, &none.with_component_stages(&stages)),
        Err(J2kError::InvalidParameter {
            parameter: "component_stages",
            ..
        })
    ));
}
