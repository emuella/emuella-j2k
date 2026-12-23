//! The general encoder as the facade offers it: threads, limits, cancellation,
//! caller storage, image views and errors. `general_encode.rs` holds the round
//! trips of what it can write.

use std::sync::atomic::AtomicBool;

use emuella_j2k::{
    ColorModel, ComponentLayout, DecodeMode, DecodeOptions, GeneralEncodeBlockCoder,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeFrameRate,
    GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodePacketHeaders, GeneralEncodeProfile,
    GeneralEncodeQuantization, GeneralEncodeStep, GeneralEncodeTileParts, GeneralEncodeVolume,
    ImageData, ImageInfo, ImageView, J2kError, Plane, ProgressionOrder, SampleEndian, SampleFormat,
    decode, encode_general, encode_general_into, encode_general_with, general_encode_components,
    general_encode_requirements,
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
