//! Decoding of codestreams with the Part 2 extensions that the general path
//! decodes, through every public entry point.
use super::*;
use codestream::ProgressionOrder;
use codestream::general_part1_fixture::{
    SyntheticComponent, SyntheticPacketLengths, SyntheticSpec, SyntheticTileOverride, encode,
    synthetic_component,
};
use codestream::part2::Part2Extension;
use codestream::part2_fixture::{
    ADS, CBD, COD, Collection, DECORRELATION, DEPENDENCY, DFS, Elements, MCC, MCO, MCT,
    NonLinearity, OFFSET, Offsets, Segment, cbd, component_transform, dco, mcc, mco, mct, nlt,
    with_component_transforms, with_dc_offsets, with_point_transforms, with_precinct_lengths,
    with_selected_component_transforms,
};

pub(crate) const WIDTH: u32 = 37;
pub(crate) const HEIGHT: u32 = 29;
/// Row by row, the image components over the three codestream components.
const MATRIX: [[i64; 3]; 4] = [[1, 1, 0], [0, 1, -1], [2, 0, 1], [1, -1, 1]];
const OFFSETS: [i64; 4] = [128, 100, 90, -3];

fn coded(ht: bool) -> (Vec<u8>, Vec<SyntheticComponent>) {
    let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
    spec.tile_size = Some((20, 16));
    spec.decomposition_levels = 2;
    if ht {
        spec.code_block_style = 0x40;
    }
    let components = (0..3)
        .map(|index| synthetic_component(7, true, WIDTH, HEIGHT, 7 + index))
        .collect::<Vec<_>>();
    (encode(&spec, &components), components)
}

/// A stream with the first `outputs` rows of [`MATRIX`], and its image
/// components as little-endian planes of `depths`.
pub(crate) fn stream(ht: bool, depths: &[(u8, bool)]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let (bytes, components) = coded(ht);
    let rows = &MATRIX[..depths.len()];
    let matrix = rows
        .iter()
        .flatten()
        .map(|element| *element as f32)
        .collect::<Vec<_>>();
    let offsets = OFFSETS[..depths.len()]
        .iter()
        .map(|offset| *offset as i16)
        .collect::<Vec<_>>();
    let outputs = (0..depths.len() as u16).collect::<Vec<_>>();
    let main = [
        (CBD, cbd(depths)),
        (MCT, mct(DECORRELATION, 1, Elements::F32(&matrix))),
        (MCT, mct(OFFSET, 2, Elements::I16(&offsets))),
        (
            MCC,
            mcc(3, &[Collection::irreversible(&[0, 1, 2], &outputs, 1, 2)]),
        ),
        (MCO, mco(&[3])),
    ];
    let planes = rows
        .iter()
        .zip(OFFSETS)
        .zip(depths)
        .map(|((row, offset), (bits, signed))| {
            let (low, high) = if *signed {
                (-(1 << (bits - 1)), (1 << (bits - 1)) - 1)
            } else {
                (0, (1 << bits) - 1)
            };
            (0..components[0].samples.len())
                .flat_map(|at| {
                    let sum = row
                        .iter()
                        .zip(&components)
                        .map(|(element, component)| element * component.samples[at])
                        .sum::<i64>();
                    (sum + offset).clamp(low, high).to_le_bytes()[..usize::from(bits.div_ceil(8))]
                        .to_vec()
                })
                .collect()
        })
        .collect();
    (with_component_transforms(&bytes, &main, &[]), planes)
}

pub(crate) fn planes(image: &Image) -> &[Vec<u8>] {
    match &image.data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planar request returned interleaved samples"),
    }
}

pub(crate) fn components() -> DecodeOptions {
    DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar)
}

/// Decode into planes that `info` describes.
fn into_planes(
    image: &ImageInfo,
    info: &[ComponentInfo],
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> Result<Vec<Vec<u8>>> {
    let row = |component: &ComponentInfo| {
        component.width as usize * component.sample_format.bytes_per_sample()
    };
    let mut buffers = info
        .iter()
        .map(|component| vec![0xa5; row(component) * component.height as usize])
        .collect::<Vec<_>>();
    let mut planes = buffers
        .iter_mut()
        .zip(info)
        .map(|(buffer, component)| {
            PlaneMut::new(
                buffer,
                component.width,
                component.height,
                row(component),
                component.sample_format,
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    decode(&mut ImageViewMut::Planar {
        info: image,
        planes: &mut planes,
    })?;
    Ok(buffers)
}

#[track_caller]
fn refusal<T: core::fmt::Debug>(outcome: Result<T>) -> String {
    match outcome {
        Err(J2kError::Unsupported { detail, .. }) => detail,
        other => panic!("not refused: {other:?}"),
    }
}

/// Every entry point returns the values of the matrix, in as many
/// components as CBD declares.
#[test]
fn every_entry_point_decodes_component_transforms() {
    let depths = [(8, false), (9, true), (8, false), (10, false)];
    for ht in [false, true] {
        let (input, expected) = stream(ht, &depths);
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        assert_eq!(metadata.image, None, "the components differ in depth");
        let part2 = metadata.codestream.unwrap().part2.unwrap();
        assert_eq!(part2.used, [Part2Extension::MultipleComponentTransform]);
        assert_eq!(part2.reconstructed_components, Some(4));

        let options = components();
        let image = decode(&input, &options).unwrap();
        assert_eq!(planes(&image), expected);
        let shape = decode_shape(&input, &options).unwrap();
        assert_eq!((shape.width, shape.height), (WIDTH, HEIGHT));
        assert_eq!(
            (shape.codestream_components, shape.output_components),
            (4, 4)
        );
        assert_eq!(shape.image_info().unwrap(), image.info);
        let info = decode_component_info(&input, &options).unwrap();
        assert_eq!(info, image.component_info);
        for (index, (component, depth)) in info.iter().zip(depths).enumerate() {
            let format = component.sample_format;
            assert_eq!((format.bits_per_sample, format.signed), depth);
            assert_eq!(component.source_component, Some(index as u16));
        }
        let written = into_planes(&image.info, &info, |target| {
            decode_into(&input, target, &options)
        });
        assert_eq!(written.unwrap(), expected);
        let mut incremental = IncrementalDecoder::new();
        incremental.feed(&input);
        assert_eq!(incremental.decode(&options).unwrap(), image);
        #[cfg(feature = "std")]
        {
            let workspace =
                decode_htj2k_with_workspace(&input, &options, &mut Htj2kDecodeWorkspace::new());
            assert_eq!(workspace.unwrap(), ht.then(|| image.clone()));
        }

        // A selection, in order, that shares one format may be interleaved.
        let selected = components()
            .with_requested_components(ComponentSelection::Indices(vec![2, 0]))
            .with_target_layout(ComponentLayout::Interleaved);
        let interleaved = expected[2]
            .iter()
            .zip(&expected[0])
            .flat_map(|(first, second)| [*first, *second])
            .collect::<Vec<_>>();
        let image = decode(&input, &selected).unwrap();
        assert_eq!(image.data, ImageData::Interleaved(interleaved.clone()));
        let mut samples = vec![0; interleaved.len()];
        let mut target = ImageViewMut::Interleaved {
            info: &image.info,
            samples: &mut samples,
            stride_bytes: WIDTH as usize * 2,
        };
        decode_into(&input, &mut target, &selected).unwrap();
        assert_eq!(samples, interleaved);
        assert!(
            refusal(decode(
                &input,
                &components().with_target_layout(ComponentLayout::Interleaved)
            ))
            .contains("share one grid and sample format")
        );
    }
}

#[test]
fn partial_entry_points_decode_component_transforms() {
    let (input, expected) = stream(false, &[(8, false), (9, true), (8, false), (10, false)]);
    let region = Region {
        x: 11,
        y: 6,
        width: 18,
        height: 15,
    };
    let window = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_components(ComponentSelection::Indices(vec![3, 0]))
        .with_region(Some(region));
    let cropped = [3, 0].map(|index: usize| {
        let bytes = expected[index].len() / (WIDTH * HEIGHT) as usize;
        expected[index]
            .chunks_exact(WIDTH as usize * bytes)
            .skip(region.y as usize)
            .take(region.height as usize)
            .flat_map(|row| {
                row[region.x as usize * bytes..][..region.width as usize * bytes].to_vec()
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(planes(&decode_partial(&input, &window).unwrap()), cropped);

    let reduced = window
        .clone()
        .with_region(None)
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let tile = window
        .clone()
        .with_region(None)
        .with_tile(Some(TileSelection {
            tile_x: 1,
            tile_y: 1,
        }));
    let source = SliceSource::new(&input);
    let decoder = SourceDecoder::open(SliceSource::new(&input)).unwrap();
    let index = Part1SourceIndex::new(SliceSource::new(&input)).unwrap();
    for options in [&window, &reduced, &tile] {
        let image = decode_partial(&input, options).unwrap();
        assert_eq!(decoder.decode(options).unwrap(), image);
        assert_eq!(decode_partial_info(&input, options).unwrap(), image.info);
        let info = decode_partial_component_info(&input, options).unwrap();
        assert_eq!(info, image.component_info);
        let written = into_planes(&image.info, &info, |target| {
            decode_partial_into(&input, target, options)
        });
        assert_eq!(written.unwrap(), planes(&image));
        let prepared = prepare_part1_decode(&input, options).unwrap();
        assert_eq!(prepared.component_info(), info);
        let mut workspace = Part1DecodeWorkspace::new();
        for _ in 0..2 {
            let written = into_planes(prepared.info(), &info, |target| {
                let options = Part1ExecutionOptions::default();
                execute_prepared_part1_decode(&prepared, target, &mut workspace, &options).map(drop)
            });
            assert_eq!(written.unwrap(), planes(&image));
        }
    }
    let request = Part1ComponentDecodeRequest {
        component_indices: &[3, 0],
        region: TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        },
        discard_levels: 0,
        max_layers: None,
    };
    for prepared in [
        prepare_part1_decode_from_source(&source, request).unwrap(),
        index.prepare(request).unwrap(),
    ] {
        let info = prepared.component_info().to_vec();
        let mut workspace = Part1DecodeWorkspace::new();
        let written = into_planes(prepared.info(), &info, |target| {
            let options = Part1ExecutionOptions::default();
            execute_prepared_part1_decode(&prepared, target, &mut workspace, &options).map(drop)
        });
        assert_eq!(written.unwrap(), cropped);
    }
    let inspected = inspect_part1_source(&source).unwrap();
    assert_eq!(inspected, index.inspect().unwrap());
    assert_eq!(inspected.image.components, 4);
    assert_eq!(inspected.components[1].sample_format.bits_per_sample, 9);

    // The transformed codestream components have no route, and a request
    // names image components.
    let mut domain = window.clone();
    domain.component_domain = ComponentDomain::Codestream;
    for components in [vec![0], vec![1]] {
        let options = domain
            .clone()
            .with_components(ComponentSelection::Indices(components));
        let detail = refusal(decode_partial(&input, &options));
        assert!(detail.contains("component transform"), "{detail}");
        assert_eq!(refusal(decode_partial_info(&input, &options)), detail);
        assert_eq!(refusal(decoder.info(&options)), detail);
    }
    let options = window.with_components(ComponentSelection::Indices(vec![4]));
    assert!(decode_partial(&input, &options).is_err());
}

/// One or three image components on the image grid render as they are,
/// whatever the codestream holds.
#[test]
fn image_components_render_as_those_of_other_raw_codestreams() {
    for (count, model) in [(1, ColorModel::Grayscale), (3, ColorModel::Rgb)] {
        let (input, expected) = stream(false, &[(8, false); 4][..count]);
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.image.unwrap().color_model, model);
        let options = DecodeOptions::default();
        let image = decode(&input, &options).unwrap();
        assert_eq!(image.info.color_model, model);
        assert_eq!(planes(&image), expected);
        assert_eq!(
            decode_shape(&input, &options)
                .unwrap()
                .image_info()
                .unwrap(),
            image.info
        );
        let written = into_planes(&image.info, &image.component_info, |target| {
            decode_into(&input, target, &options)
        });
        assert_eq!(written.unwrap(), expected);
    }
    let rendered = DecodeOptions::default();
    let (input, _) = stream(false, &[(8, false); 4]);
    assert!(refusal(decode(&input, &rendered)).contains("one component or RGB from three"));
    assert!(refusal(decode_shape(&input, &rendered)).contains("one component or RGB from three"));
    let (input, expected) = stream(false, &[(8, false), (8, true), (8, false)]);
    let image = decode(&input, &rendered).unwrap();
    assert_eq!(planes(&image), expected);
    let outcome = into_planes(&image.info, &image.component_info, |target| {
        decode_into(&input, target, &rendered)
    });
    assert!(refusal(outcome).contains("one sample format"));

    // Component registration would move a rendered component.
    let (bytes, _) = coded(false);
    let main = |offset| {
        [
            (0xff63, vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, offset]),
            (CBD, cbd(&[(8, false); 3])),
            (MCC, mcc(1, &[Collection::null(&[0, 1, 2], &[0, 1, 2])])),
            (MCO, mco(&[1])),
        ]
    };
    let registered = with_component_transforms(&bytes, &main(1), &[]);
    assert!(refusal(decode(&registered, &rendered)).contains("registration"));
    assert!(decode(&registered, &components()).is_ok());
    let unmoved = with_component_transforms(&bytes, &main(0), &[]);
    assert!(decode(&unmoved, &rendered).is_ok());
}

/// The rows and columns of `region` in 8-bit planes of `width` samples.
fn cut(planes: &[Vec<u8>], width: u32, region: Region) -> Vec<Vec<u8>> {
    planes
        .iter()
        .map(|plane| {
            plane
                .chunks_exact(width as usize)
                .skip(region.y as usize)
                .take(region.height as usize)
                .flat_map(|row| &row[region.x as usize..][..region.width as usize])
                .copied()
                .collect()
        })
        .collect()
}

/// A rendered part of a raw codestream is that part of its rendered image,
/// for every way to ask for one.
#[test]
fn rendered_parts_are_parts_of_the_rendered_image() {
    let window = Region {
        x: 11,
        y: 6,
        width: 18,
        height: 15,
    };
    let whole = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    let halved = whole
        .clone()
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let transformed = |ht| stream(ht, &[(8, false); 3]);
    let (input, mut expected) = transformed(false);
    let input = with_point_transforms(&input, &[nlt(None, (8, false), NEGATIVE)], &[]);
    for sample in expected.iter_mut().flatten() {
        *sample = 255 - *sample;
    }
    let inverted = (input, expected);
    for (input, expected) in [
        stream(false, &[(8, false)]),
        transformed(false),
        transformed(true),
        inverted,
    ] {
        let full = decode(&input, &DecodeOptions::default()).unwrap();
        assert_eq!(planes(&full), expected);
        assert_eq!(decode_rendered_partial(&input, &whole).unwrap(), full);
        let part = decode_rendered_partial(&input, &whole.clone().with_region(Some(window)));
        assert_eq!(
            planes(&part.unwrap()),
            cut(&expected, full.info.width, window)
        );

        let half = decode_rendered_partial(&input, &halved).unwrap();
        // The components at that resolution, which a rendering names no more.
        let native = decode_partial(&input, &halved).unwrap();
        assert_eq!(half.data, native.data);
        assert_eq!(half.info.color_model, full.info.color_model);

        let tile = whole.clone().with_tile(Some(TileSelection {
            tile_x: 0,
            tile_y: 0,
        }));
        for options in [
            halved.clone().with_region(Some(window)),
            tile,
            whole.clone().with_max_quality_layers(Some(1)),
        ] {
            let image = decode_rendered_partial(&input, &options).unwrap();
            assert!(
                image
                    .component_info
                    .iter()
                    .all(|component| component.source_component.is_none())
            );
            assert_eq!(image.data, decode_partial(&input, &options).unwrap().data);
            assert_eq!(
                decode_rendered_partial_info(&input, &options).unwrap(),
                image.info
            );
            let written = into_planes(&image.info, &image.component_info, |target| {
                decode_rendered_partial_into(&input, target, &options)
            });
            assert_eq!(written.unwrap(), planes(&image));
            let stop = AtomicBool::new(false);
            assert_eq!(
                decode_rendered_partial_with_stop(&input, &options, &stop).unwrap(),
                image
            );
            stop.store(true, core::sync::atomic::Ordering::Relaxed);
            assert!(matches!(
                decode_rendered_partial_with_stop(&input, &options, &stop),
                Err(J2kError::Cancelled)
            ));
        }
    }
}

/// Raw Part 2 keeps absolute component-grid origins, including after
/// reduction. Part 1 presentation instead reports image-relative positions.
#[test]
fn rendered_descriptions_keep_each_grid_origin() {
    let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
    spec.image_origin = (4, 3);
    let samples = synthetic_component(12, true, WIDTH, HEIGHT, 61);
    let raw = encode(&spec, &[samples]);
    let part2 = with_dc_offsets(&raw, &[dco(Offsets::I16(&[10]))], &[]);
    for (input, origin, reduced) in [(&raw, (0, 0), (1, 1)), (&part2, (4, 3), (3, 3))] {
        let full = DecodeOptions::default();
        let part = PartialDecodeOptions::default()
            .with_region(Some(Region {
                x: 1,
                y: 2,
                width: 9,
                height: 4,
            }))
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
        for (description, result, expected) in [
            (
                decode_rendered_description(input, &full),
                decode(input, &full),
                origin,
            ),
            (
                decode_rendered_partial_description(input, &part),
                decode_rendered_partial(input, &part),
                reduced,
            ),
        ] {
            let description = description.unwrap();
            let image = result.unwrap();
            assert_eq!(description.image, image.info);
            assert_eq!(description.channels, image.component_info);
            let channel = &description.channels[0];
            assert_eq!(channel.source_component, None);
            assert_eq!((channel.x_origin, channel.y_origin), expected);
            assert_eq!(channel.sample_format.bits_per_sample, 12);
            assert!(channel.sample_format.signed);
        }
    }
}

/// What a raw codestream of Part 1 refuses of a rendered part, one of Part 2
/// refuses as well.
#[test]
fn rendered_parts_have_the_refusals_of_other_raw_codestreams() {
    let whole = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    let refused = |input: &[u8], options: &PartialDecodeOptions, detail: &str| {
        for refused in [
            refusal(decode_rendered_partial(input, options)),
            refusal(decode_rendered_partial_info(input, options)),
            refusal(decode_rendered_partial_description(input, options)),
        ] {
            assert!(refused.contains(detail), "{refused}");
        }
    };
    let (input, _) = stream(false, &[(8, false); 3]);
    let selected = ComponentSelection::Indices(vec![0]);
    let selected = whole.clone().with_components(selected);
    refused(&input, &selected, "every rendered channel");
    let mut domain = whole.clone();
    domain.component_domain = ComponentDomain::Codestream;
    refused(&input, &domain, "codestream-domain");
    let discard_levels = 33;
    let deep = whole
        .clone()
        .with_resolution(ResolutionLevel::Reduced { discard_levels });
    refused(&input, &deep, "decomposition levels");
    let outside = whole.clone().with_region(Some(Region {
        x: WIDTH - 1,
        y: 0,
        width: 2,
        height: 1,
    }));
    for (options, name) in [
        (outside, "region"),
        (
            whole.clone().with_max_quality_layers(Some(0)),
            "max_quality_layers",
        ),
    ] {
        assert!(matches!(
            decode_rendered_partial(&input, &options),
            Err(J2kError::InvalidParameter { parameter, .. }) if parameter == name
        ));
    }
    // Only the part counts towards the limit.
    let limited = whole.clone().with_limits(DecodeLimits {
        max_output_samples: 12,
        ..DecodeLimits::default()
    });
    let small = |width| {
        limited.clone().with_region(Some(Region {
            x: 3,
            y: 5,
            width,
            height: 2,
        }))
    };
    assert!(decode_rendered_partial(&input, &small(2)).is_ok());
    assert!(matches!(
        decode_rendered_partial(&input, &small(3)),
        Err(J2kError::LimitExceeded { requested: 18, .. })
    ));

    let (four, _) = stream(false, &[(8, false); 4]);
    refused(&four, &whole, "one component or RGB from three");
    let (mixed, _) = stream(false, &[(8, false), (8, true), (8, false)]);
    let image = decode_rendered_partial(&mixed, &whole).unwrap();
    let outcome = into_planes(&image.info, &image.component_info, |target| {
        decode_rendered_partial_into(&mixed, target, &whole)
    });
    assert!(refusal(outcome).contains("one sample format"));
}

#[test]
fn output_limits_count_image_components() {
    let (input, _) = stream(false, &[(8, false); 4]);
    let samples = u64::from(WIDTH * HEIGHT) * 4;
    let limits = |maximum| DecodeLimits {
        max_output_samples: maximum,
        ..DecodeLimits::default()
    };
    let partial = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    assert!(decode(&input, &components().with_limits(limits(samples))).is_ok());
    let refused = limits(samples - 1);
    for outcome in [
        decode(&input, &components().with_limits(refused)).map(drop),
        decode_shape(&input, &components().with_limits(refused)).map(drop),
        decode_partial(&input, &partial.with_limits(refused)).map(drop),
        inspect(
            &input,
            &InspectOptions {
                limits: refused,
                ..InspectOptions::default()
            },
        )
        .map(drop),
    ] {
        assert!(
            matches!(
                outcome,
                Err(J2kError::LimitExceeded { requested, .. }) if requested == samples
            ),
            "{outcome:?}"
        );
    }
}

/// One tile's stages may be a dependency transform and a wavelet. A request
/// for one component returns its plane of the whole decode.
#[test]
fn dependency_and_wavelet_transforms_decode_in_one_order() {
    let (bytes, components) = coded(false);
    let all = [0, 1, 2];
    let main: Vec<Segment> = vec![
        (CBD, cbd(&[(16, true); 3])),
        (MCT, mct(DEPENDENCY, 1, Elements::I16(&[1, 2, -3, 1, 4]))),
        (
            MCC,
            mcc(1, &[Collection::reversible(&all, &all, 1, 0).dependency()]),
        ),
        (MCC, mcc(2, &[Collection::wavelet(&all, 1, 1, 0)])),
        (MCO, mco(&[1, 2])),
    ];
    let input = with_selected_component_transforms(&bytes, 6, &main, &[]);
    let mut expected = vec![Vec::new(); 3];
    for at in 0..components[0].samples.len() {
        let coded = |index: usize| components[index].samples[at];
        // Equation J-14.
        let first = coded(0);
        let second = (first + 1).div_euclid(2) + coded(1);
        let third = (-3 * first + second + 2).div_euclid(4) + coded(2);
        // One level of 5-3 with two low coefficients and one high one.
        let update = (2 * third + 2).div_euclid(4);
        let (low, high) = (first - update, second - update);
        let between = third + (low + high).div_euclid(2);
        for (plane, sample) in expected.iter_mut().zip([low, between, high]) {
            plane.extend(i16::try_from(sample).unwrap().to_le_bytes());
        }
    }
    let options = self::components();
    assert_eq!(planes(&decode(&input, &options).unwrap()), expected);
    for (index, plane) in expected.iter().enumerate() {
        let selection = ComponentSelection::Indices(vec![index as u16]);
        let options = options.clone().with_requested_components(selection.clone());
        assert_eq!(planes(&decode(&input, &options).unwrap()), [plane.clone()]);
        let partial = PartialDecodeOptions::default()
            .with_components(selection)
            .with_target_layout(ComponentLayout::Planar);
        let decoded = decode_partial(&input, &partial).unwrap();
        assert_eq!(planes(&decoded), [plane.clone()]);
    }
}

/// What the general path does not decode is refused by name, with the same
/// detail from inspection and from a decode.
#[test]
fn component_transforms_outside_the_service_are_refused_by_name() {
    let (bytes, _) = coded(false);
    // The COD of this stream selects array-based transforms alone.
    let main: Vec<Segment> = vec![
        (CBD, cbd(&[(8, false); 3])),
        (MCC, mcc(1, &[Collection::wavelet(&[0, 1, 2], 1, 1, 0)])),
        (MCO, mco(&[1])),
    ];
    let unsupported = with_component_transforms(&bytes, &main, &[]);
    for input in [unsupported, component_transform().bytes()] {
        let detail = refusal(decode(&input, &components()));
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        let SupportStatus::Unsupported {
            detail: inspected, ..
        } = metadata.support
        else {
            panic!("{:?}", metadata.support);
        };
        assert_eq!(inspected, detail);
        let partial = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
        for outcome in [
            decode_shape(&input, &components()).map(drop),
            decode_component_info(&input, &components()).map(drop),
            decode_partial(&input, &partial).map(drop),
            decode_partial_info(&input, &partial).map(drop),
            decode_partial_component_info(&input, &partial).map(drop),
            prepare_part1_decode(&input, &partial).map(drop),
            SourceDecoder::open(SliceSource::new(&input)).map(drop),
            Part1SourceIndex::new(SliceSource::new(&input)).map(drop),
            inspect_part1_source(&SliceSource::new(&input)).map(drop),
        ] {
            assert_eq!(refusal(outcome), detail);
        }
    }

    // Another extension beside a transform is named.
    let (input, _) = point_stream(false);
    let cod = input
        .windows(2)
        .position(|marker| marker == COD.to_be_bytes())
        .unwrap();
    let mut both = input[..cod].to_vec();
    // A rectangular region of interest: its corner, width and height.
    both.extend([0xff, 0x5e, 0, 21, 0, 1, 3]);
    both.extend([0, 0, 2, 2].map(u32::to_be_bytes).concat());
    both.extend(&input[cod..]);
    both[6..8].copy_from_slice(&0x8600_u16.to_be_bytes());
    let name = Part2Extension::ArbitraryRegionOfInterest.name();
    let detail = refusal(decode(&both, &components()));
    assert!(detail.contains(name), "{detail}");
    let support = inspect(&both, &InspectOptions::default()).unwrap().support;
    assert!(matches!(
        support,
        SupportStatus::Unsupported { detail, .. } if detail.contains(name)
    ));
}

/// A version 2 profile of linear RGB data with a matrix model.
pub(crate) fn icc_profile() -> Vec<u8> {
    let fixed = |value: f64| ((value * 65536.0).round() as i32).to_be_bytes();
    let xyz = |value: [f64; 3]| [&b"XYZ \0\0\0\0"[..], &value.map(fixed).concat()].concat();
    let curve = || b"curv\0\0\0\0\0\0\0\0".to_vec();
    let tags = [
        (b"rTRC", curve()),
        (b"gTRC", curve()),
        (b"bTRC", curve()),
        (b"rXYZ", xyz([0.5, 0.25, 0.0])),
        (b"gXYZ", xyz([0.25, 0.5, 0.125])),
        (b"bXYZ", xyz([0.125, 0.125, 0.5])),
        (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
        (b"desc", b"desc\0\0\0\0\0\0\0\0\0\0\0\0".to_vec()),
        (b"cprt", b"text\0\0\0\0none".to_vec()),
    ];
    let mut profile = vec![0; 128];
    profile[8] = 2;
    profile[12..24].copy_from_slice(b"mntrRGB XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    profile[68..80].copy_from_slice(&[0.9642, 1.0, 0.8249].map(fixed).concat());
    profile.extend((tags.len() as u32).to_be_bytes());
    let mut offset = 132 + 12 * tags.len();
    for (tag, element) in &tags {
        profile.extend(*tag);
        profile.extend((offset as u32).to_be_bytes());
        profile.extend((element.len() as u32).to_be_bytes());
        offset += element.len();
    }
    for (_, element) in &tags {
        profile.extend(element);
    }
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    profile
}

/// A file of `brand` holding `codestream`, whose three 8-bit channels have the
/// profile of [`icc_profile`] by colour specification method `method`.
fn icc_file(brand: &[u8; 4], method: u8, codestream: &[u8]) -> Vec<u8> {
    let boxed = |kind: &[u8; 4], content: &[u8]| {
        let length = (content.len() as u32 + 8).to_be_bytes();
        [&length[..], kind, content].concat()
    };
    let header = [
        boxed(
            b"ihdr",
            &[
                &HEIGHT.to_be_bytes()[..],
                &WIDTH.to_be_bytes(),
                &[0, 3, 7, 7, 0, 0],
            ]
            .concat(),
        ),
        boxed(b"colr", &[&[method, 0, 0][..], &icc_profile()].concat()),
    ]
    .concat();
    [
        boxed(b"jP  ", &[13, 10, 0x87, 10]),
        boxed(b"ftyp", &[&brand[..], &[0; 4], brand].concat()),
        boxed(b"jp2h", &header),
        boxed(b"jp2c", codestream),
    ]
    .concat()
}

/// No file is presented from transformed components: an ICC profile, asked for
/// or not, does not get one past the refusal.
#[test]
fn icc_files_with_component_transforms_are_refused_by_name() {
    for (brand, ht) in [(b"jp2 ", false), (b"jph ", true)] {
        let (transformed, _) = stream(ht, &[(8, false); 3]);
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        if ht {
            spec.code_block_style = 0x40;
        }
        let channels = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let plain = encode(&spec, &channels);
        for method in [2, 3] {
            for intent in [None, Some(IccRenderingIntent::Perceptual)] {
                let options = DecodeOptions::default().with_any_icc_profile(intent);
                // The same file without the transforms renders where asked.
                let control = decode(&icc_file(brand, method, &plain), &options);
                assert_eq!(control.is_ok(), method == 2 || intent.is_some());
                let file = icc_file(brand, method, &transformed);
                for detail in [
                    refusal(decode(&file, &options)),
                    refusal(decode_shape(&file, &options)),
                    refusal(decode(
                        &file,
                        &options.clone().with_mode(DecodeMode::Components),
                    )),
                ] {
                    assert!(
                        detail.contains("Part 2 multiple component transformation"),
                        "{detail}"
                    );
                }
            }
        }
    }
}

/// The negative of an 8-bit component.
const NEGATIVE: NonLinearity<'static> = NonLinearity::LookUpTable(0, u32::MAX, 8, &[255, 0]);

/// The coded components, and those that point transforms make of them: the
/// first is converted from binary complement, and the second gets eight more
/// bits, from a table of two points that adds half of the range.
pub(crate) fn point_stream(ht: bool) -> (Vec<u8>, Vec<Vec<u8>>) {
    let (bytes, components) = coded(ht);
    let line = NonLinearity::LookUpTable(0, u32::MAX, 1, &[0, 1]);
    let main = [
        nlt(None, (7, true), NonLinearity::SignMagnitude),
        nlt(Some(1), (14, false), line),
        nlt(Some(2), (7, true), NonLinearity::None),
    ];
    let planes = vec![
        components[0]
            .samples
            .iter()
            .map(|sample| (if *sample < 0 { -65 - sample } else { *sample }) as u8)
            .collect(),
        // 16383 is 127 times 129.
        components[1]
            .samples
            .iter()
            .flat_map(|sample| (((sample + 64) * 129) as u16).to_le_bytes())
            .collect(),
        components[2]
            .samples
            .iter()
            .map(|sample| *sample as u8)
            .collect(),
    ];
    (with_point_transforms(&bytes, &main, &[]), planes)
}

/// Every entry point returns the transformed samples at the depths of NLT.
#[test]
fn every_entry_point_decodes_point_transforms() {
    let depths = [(7, true), (14, false), (7, true)];
    for ht in [false, true] {
        let (input, expected) = point_stream(ht);
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        let part2 = metadata.codestream.unwrap().part2.unwrap();
        assert_eq!(part2.used, [Part2Extension::NonLinearPointTransform]);
        assert_eq!(part2.reconstructed_components, None);

        let options = components();
        let image = decode(&input, &options).unwrap();
        assert_eq!(planes(&image), expected);
        let shape = decode_shape(&input, &options).unwrap();
        assert_eq!(shape.image_info().unwrap(), image.info);
        let info = decode_component_info(&input, &options).unwrap();
        assert_eq!(info, image.component_info);
        let formats = info
            .iter()
            .map(|component| component.sample_format)
            .map(|format| (format.bits_per_sample, format.signed));
        assert_eq!(formats.collect::<Vec<_>>(), depths);
        let written = into_planes(&image.info, &info, |target| {
            decode_into(&input, target, &options)
        });
        assert_eq!(written.unwrap(), expected);
        let mut incremental = IncrementalDecoder::new();
        incremental.feed(&input);
        assert_eq!(incremental.decode(&options).unwrap(), image);
        #[cfg(feature = "std")]
        {
            let workspace =
                decode_htj2k_with_workspace(&input, &options, &mut Htj2kDecodeWorkspace::new());
            assert_eq!(workspace.unwrap(), ht.then(|| image.clone()));
        }

        // Only the first and last components share a format.
        let selected = components()
            .with_requested_components(ComponentSelection::Indices(vec![2, 0]))
            .with_target_layout(ComponentLayout::Interleaved);
        let interleaved = expected[2]
            .iter()
            .zip(&expected[0])
            .flat_map(|(first, second)| [*first, *second])
            .collect::<Vec<_>>();
        let image = decode(&input, &selected).unwrap();
        assert_eq!(image.data, ImageData::Interleaved(interleaved.clone()));
        let mut samples = vec![0; interleaved.len()];
        let mut target = ImageViewMut::Interleaved {
            info: &image.info,
            samples: &mut samples,
            stride_bytes: WIDTH as usize * 2,
        };
        decode_into(&input, &mut target, &selected).unwrap();
        assert_eq!(samples, interleaved);
        assert!(
            refusal(decode(
                &input,
                &components().with_target_layout(ComponentLayout::Interleaved)
            ))
            .contains("share one grid and sample format")
        );
    }
}

#[test]
fn partial_entry_points_decode_point_transforms() {
    let (input, expected) = point_stream(false);
    let window = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_components(ComponentSelection::Indices(vec![1, 0]))
        .with_region(Some(Region {
            x: 11,
            y: 6,
            width: 18,
            height: 15,
        }));
    let cropped = [1, 0].map(|index: usize| {
        let bytes = expected[index].len() / (WIDTH * HEIGHT) as usize;
        expected[index]
            .chunks_exact(WIDTH as usize * bytes)
            .skip(6)
            .take(15)
            .flat_map(|row| row[11 * bytes..][..18 * bytes].to_vec())
            .collect::<Vec<_>>()
    });
    assert_eq!(planes(&decode_partial(&input, &window).unwrap()), cropped);
    let reduced = window
        .clone()
        .with_region(None)
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let decoder = SourceDecoder::open(SliceSource::new(&input)).unwrap();
    for options in [&window, &reduced] {
        let image = decode_partial(&input, options).unwrap();
        assert_eq!(decoder.decode(options).unwrap(), image);
        assert_eq!(decode_partial_info(&input, options).unwrap(), image.info);
        let info = decode_partial_component_info(&input, options).unwrap();
        assert_eq!(info, image.component_info);
        let written = into_planes(&image.info, &info, |target| {
            decode_partial_into(&input, target, options)
        });
        assert_eq!(written.unwrap(), planes(&image));
        let prepared = prepare_part1_decode(&input, options).unwrap();
        let mut workspace = Part1DecodeWorkspace::new();
        let written = into_planes(prepared.info(), &info, |target| {
            let options = Part1ExecutionOptions::default();
            execute_prepared_part1_decode(&prepared, target, &mut workspace, &options).map(drop)
        });
        assert_eq!(written.unwrap(), planes(&image));
    }
    let inspected = inspect_part1_source(&SliceSource::new(&input)).unwrap();
    assert_eq!(inspected.components[1].sample_format.bits_per_sample, 14);

    let mut domain = window;
    domain.component_domain = ComponentDomain::Codestream;
    let detail = refusal(decode_partial(&input, &domain));
    assert!(detail.contains("point transform"), "{detail}");
    assert_eq!(refusal(decode_partial_info(&input, &domain)), detail);
    assert_eq!(refusal(decoder.info(&domain)), detail);
}

/// Three components of one depth render as RGB after a component transform
/// and a point transform.
#[test]
fn point_transforms_follow_component_transforms_in_a_rendered_image() {
    let (input, mut expected) = stream(false, &[(8, false); 3]);
    let input = with_point_transforms(&input, &[nlt(None, (8, false), NEGATIVE)], &[]);
    for sample in expected.iter_mut().flatten() {
        *sample = 255 - *sample;
    }
    let image = decode(&input, &DecodeOptions::default()).unwrap();
    assert_eq!(image.info.color_model, ColorModel::Rgb);
    assert_eq!(planes(&image), expected);
}

/// A gamma transform of a signed component is refused with one detail.
#[test]
fn point_transforms_outside_the_service_are_refused_by_name() {
    let (bytes, _) = coded(false);
    let gamma = NonLinearity::Gamma([0x2_0000, 0x1_0000, 0, 0x1_0000, 0]);
    let input = with_point_transforms(&bytes, &[nlt(None, (8, false), gamma)], &[]);
    let detail = refusal(decode(&input, &components()));
    assert!(detail.contains("gamma"), "{detail}");
    let support = inspect(&input, &InspectOptions::default()).unwrap().support;
    assert!(matches!(
        support,
        SupportStatus::Unsupported { detail: inspected, .. } if inspected == detail
    ));
}

/// Every entry point that takes components returns the planes of [`decode`],
/// which this returns.
#[track_caller]
fn entry_points_agree(input: &[u8], _ht: bool, used: &[Part2Extension]) -> Vec<Vec<u8>> {
    let metadata = inspect(input, &InspectOptions::default()).unwrap();
    assert_eq!(metadata.support, SupportStatus::Supported);
    assert_eq!(metadata.codestream.unwrap().part2.unwrap().used, used);

    let options = components();
    let image = decode(input, &options).unwrap();
    let expected = planes(&image);
    let shape = decode_shape(input, &options).unwrap();
    assert_eq!(shape.image_info().unwrap(), image.info);
    let info = decode_component_info(input, &options).unwrap();
    assert_eq!(info, image.component_info);
    let written = into_planes(&image.info, &info, |target| {
        decode_into(input, target, &options)
    });
    assert_eq!(written.unwrap(), expected);
    let mut incremental = IncrementalDecoder::new();
    incremental.feed(input);
    assert_eq!(incremental.decode(&options).unwrap(), image);
    #[cfg(feature = "std")]
    {
        let workspace =
            decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new());
        assert_eq!(workspace.unwrap(), _ht.then(|| image.clone()));
    }

    let partial = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    assert_eq!(planes(&decode_partial(input, &partial).unwrap()), expected);
    assert_eq!(
        decode_partial_info(input, &partial).unwrap().components,
        image.info.components
    );
    let decoder = SourceDecoder::open(SliceSource::new(input)).unwrap();
    assert_eq!(planes(&decoder.decode(&partial).unwrap()), expected);
    let prepared = prepare_part1_decode(input, &partial).unwrap();
    let written = into_planes(prepared.info(), &info, |target| {
        let options = Part1ExecutionOptions::default();
        let mut workspace = Part1DecodeWorkspace::new();
        execute_prepared_part1_decode(&prepared, target, &mut workspace, &options).map(drop)
    });
    assert_eq!(written.unwrap(), expected);
    let mut domain = partial;
    domain.component_domain = ComponentDomain::Codestream;
    let codestream_components = decode_partial(input, &domain);
    if used.contains(&Part2Extension::VariableDcOffset) {
        assert!(refusal(codestream_components).contains("DC offset"));
    } else {
        assert_eq!(planes(&codestream_components.unwrap()), expected);
    }
    expected.to_vec()
}

/// Precinct lengths alone, which no bit of Rsiz declares, and DC offsets.
#[test]
fn every_entry_point_decodes_offsets_and_precinct_lengths() {
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.tile_size = Some((20, 16));
        spec.progression = ProgressionOrder::Pcrl;
        spec.packet_lengths = SyntheticPacketLengths::Plt;
        spec.code_block_style = if ht { 0x40 } else { 0 };
        let components = (0..3)
            .map(|index| synthetic_component(7, true, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = with_precinct_lengths(&encode(&spec, &components), 1, false);
        let expected = |offsets: [i64; 3]| {
            components
                .iter()
                .zip(offsets)
                .map(|(component, offset)| {
                    component
                        .samples
                        .iter()
                        .map(|sample| (sample + offset).clamp(-64, 63) as u8)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            entry_points_agree(&input, ht, &[Part2Extension::PrecinctLengths]),
            expected([0; 3])
        );
        let input = with_dc_offsets(&input, &[dco(Offsets::I16(&[10, -20, 0]))], &[]);
        assert_eq!(
            entry_points_agree(
                &input,
                ht,
                &[
                    Part2Extension::VariableDcOffset,
                    Part2Extension::PrecinctLengths
                ]
            ),
            expected([10, -20, 0])
        );
    }
}

/// Trellis coded quantisation, whose fine steps bring every sample back within
/// one. Codestream components are the samples of the image.
#[test]
fn every_entry_point_decodes_trellis_coded_indices() {
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.irreversible = true;
        spec.trellis = true;
        spec.code_block_style = if ht { 0x40 } else { 0 };
        let components = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let decoded = entry_points_agree(&input, ht, &[Part2Extension::TrellisCodedQuantisation]);
        for (component, decoded) in components.iter().zip(&decoded) {
            for (sample, decoded) in component.samples.iter().zip(decoded) {
                assert!((sample - i64::from(*decoded)).abs() <= 1);
            }
        }
        let image = decode(&input, &DecodeOptions::default()).unwrap();
        assert_eq!(image.info.color_model, ColorModel::Rgb);
        assert_eq!(planes(&image), decoded);
    }
}

/// A tile split across, then down and across below that, and then both ways,
/// through DFS and ADS. The transform is reversible.
#[test]
fn every_entry_point_decodes_an_arbitrary_decomposition() {
    use codestream::general_part1_fixture::SyntheticBand::{Across, Coded, Down, Joint};
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.code_block_style = if ht { 0x40 } else { 0 };
        // Two levels: d_R is 2 and 1.
        spec.decomposition_segments = vec![(DFS, vec![1, 2, 0x90])];
        spec.decompose(0x81, vec![Across(vec![Coded]), Joint(vec![Coded; 3])]);
        let mut coding = spec.clone();
        // Three sub-levels, then one: d_S is 3, 2 and 0 for HX, its XH and
        // its XL. The parts of XH are as deep as they can be.
        coding.decomposition_segments = vec![(ADS, vec![2, 2, 0xd0, 3, 0xe0])];
        coding.decompose(
            0x82,
            vec![
                Across(vec![Down(vec![Coded, Across(vec![Coded, Coded])])]),
                Joint(vec![Coded; 3]),
            ],
        );
        let mut tile = SyntheticTileOverride::new(0, coding);
        tile.cod = true;
        tile.qcd = true;
        spec.tile_overrides = vec![tile];
        let components = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let decoded = entry_points_agree(&input, ht, &[Part2Extension::ArbitraryDecomposition]);
        for (component, decoded) in components.iter().zip(&decoded) {
            let decoded = decoded.iter().map(|sample| i64::from(*sample));
            assert_eq!(component.samples, decoded.collect::<Vec<_>>());
        }
        let image = decode(&input, &DecodeOptions::default()).unwrap();
        assert_eq!(planes(&image), decoded);
    }
}

/// Kernels of ATK in COD and in the COC of one component of a tile, whose
/// samples return as they were coded.
#[test]
fn every_entry_point_decodes_symmetric_kernels() {
    use codestream::general_part1_fixture::{SyntheticKernel, SyntheticNumbers, SyntheticStep};
    let step = |coefficients: &[f64], offset, exponent| SyntheticStep {
        coefficients: coefficients.to_vec(),
        offset,
        exponent,
    };
    let kernel = |index, starts_odd, steps| SyntheticKernel {
        index,
        starts_odd,
        scale: None,
        steps,
    };
    let steps = vec![step(&[-7.0, 3.0], 3.0, 3), step(&[3.0], 1.0, 2)];
    let main = kernel(2, false, steps);
    let steps = vec![step(&[1.0, -1.0], 1.0, 1), step(&[-3.0], 1.0, 2)];
    let own = kernel(255, true, steps);
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.tile_size = Some((20, 16));
        spec.code_block_style = if ht { 0x40 } else { 0 };
        spec.transform_with(&main);
        let mut coding = spec.clone();
        coding.transform_with(&own);
        spec.decomposition_segments = vec![main.segment(SyntheticNumbers::I8)];
        let mut tile = SyntheticTileOverride::new(1, spec.clone());
        tile.coding.decomposition_segments = vec![own.segment(SyntheticNumbers::F32)];
        tile.component_coding = vec![(2, coding)];
        spec.tile_overrides = vec![tile];
        let components = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let decoded = entry_points_agree(&input, ht, &[Part2Extension::WholeSampleSymmetricKernel]);
        for (component, decoded) in components.iter().zip(&decoded) {
            let decoded = decoded.iter().map(|sample| i64::from(*sample));
            assert_eq!(component.samples, decoded.collect::<Vec<_>>());
        }
        let image = decode(&input, &DecodeOptions::default()).unwrap();
        assert_eq!(planes(&image), decoded);
    }
}

/// Visual masking of every component, and other masking of one in the header
/// of a tile.
#[test]
fn every_entry_point_decodes_visual_masking() {
    use codestream::general_part1_fixture::SyntheticMasking;
    use codestream::part2_fixture::with_visual_masking;
    for ht in [false, true] {
        let main = SyntheticMasking {
            tile: None,
            component: None,
            minimum_level: 0,
            respect_block_boundaries: ht,
            window_width: 2,
            bits_retained: 10,
            alpha: 110,
            beta: 64,
        };
        let tile = SyntheticMasking {
            tile: Some(1),
            component: Some(2),
            minimum_level: 1,
            ..main
        };
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.tile_size = Some((20, 16));
        spec.irreversible = true;
        spec.guard_bits = 4;
        spec.finer_steps = 4;
        spec.code_block_style = if ht { 0x40 } else { 0 };
        spec.visual_masking = vec![tile, main];
        let components = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let used = [Part2Extension::VisualMasking];
        let whole = with_visual_masking(&input, &[main.segment()], &[]);
        let input = with_visual_masking(&input, &[main.segment()], &[(1, vec![tile.segment()])]);
        let decoded = entry_points_agree(&input, ht, &used);
        for (component, decoded) in components.iter().zip(&decoded) {
            for (sample, decoded) in component.samples.iter().zip(decoded) {
                assert!((sample - i64::from(*decoded)).abs() <= 1);
            }
        }
        assert_ne!(
            entry_points_agree(&whole, ht, &used),
            decoded,
            "the segment of the tile counts"
        );
    }
}

/// Steps of single precincts, for one component in the header of a tile, with
/// the bypass of the main COD from the second bit-plane. HT code-blocks have
/// no bypass.
#[test]
fn every_entry_point_decodes_precinct_steps_and_an_early_bypass() {
    use codestream::general_part1_fixture::SyntheticPrecinctQuantiser;
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.tile_size = Some((20, 16));
        spec.irreversible = true;
        spec.finer_steps = 4;
        spec.precincts = Some(vec![(2, 2), (2, 2), (3, 3)]);
        spec.code_block_style = if ht { 0x40 } else { 1 };
        let mut used = vec![Part2Extension::PrecinctDependentQuantisation];
        if !ht {
            spec.bypass_start = Some(1);
            used.push(Part2Extension::BlockCoderExtensions);
        }
        let mut coarse = SyntheticPrecinctQuantiser::new(2, 1);
        coarse.finer_steps = 3;
        let mut fine = coarse.clone();
        fine.tile = Some(1);
        fine.component = Some(2);
        fine.finer_steps = 5;
        spec.precinct_quantisers = vec![coarse, fine];
        let components = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let decoded = entry_points_agree(&input, ht, &used);
        for (component, decoded) in components.iter().zip(&decoded) {
            for (sample, decoded) in component.samples.iter().zip(decoded) {
                assert!((sample - i64::from(*decoded)).abs() <= 1);
            }
        }
        // Halve the steps of the QPD in the main header, with a guard bit
        // less, so that the precinct keeps its bit-planes.
        let qpd = codestream::part2_fixture::QPD.to_be_bytes();
        let at = input.windows(2).position(|pair| pair == qpd).unwrap();
        let mut halved = input.clone();
        halved[at + 6] -= 1 << 5;
        for step in halved[at + 7..at + 13].as_chunks_mut::<2>().0 {
            step[0] += 1 << 3;
        }
        assert_ne!(
            entry_points_agree(&halved, ht, &used),
            decoded,
            "the steps of a segment count"
        );
    }
}

/// HT code-blocks with the trellis take any number of components and sides
/// that the limits on HT decoding once left out.
#[test]
fn ht_trellis_images_of_any_shape_decode() {
    for (count, width, height) in [
        (2, WIDTH, HEIGHT),
        (4, WIDTH, HEIGHT),
        (5, 9, 40),
        (1, 3, 40),
        (3, 40, 2),
        (1, 8200, 5),
        (3, 3, 8193),
    ] {
        let mut spec = SyntheticSpec::new(width, height);
        spec.irreversible = true;
        spec.trellis = true;
        spec.code_block_style = 0x40;
        let components = (0..count)
            .map(|index| synthetic_component(8, false, width, height, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let decoded = entry_points_agree(&input, true, &[Part2Extension::TrellisCodedQuantisation]);
        assert_eq!(decoded.len(), components.len());
        for (component, decoded) in components.iter().zip(&decoded) {
            for (sample, decoded) in component.samples.iter().zip(decoded) {
                assert!((sample - i64::from(*decoded)).abs() <= 1);
            }
        }
    }
}

/// An HTJ2K codestream that declares the trellis and does not use it keeps
/// the native routes, each with the refusal of its own limits. The source
/// route names the extension.
#[test]
fn a_declared_extension_leaves_an_ht_codestream_to_its_route() {
    let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
    spec.irreversible = true;
    spec.code_block_style = 0x40;
    let components = [synthetic_component(8, false, WIDTH, HEIGHT, 7)];
    let mut input = encode(&spec, &components);
    let extension = Part2Extension::TrellisCodedQuantisation;
    input[6..8].copy_from_slice(&0xc004_u16.to_be_bytes());
    let part2 = inspect(&input, &InspectOptions::default())
        .unwrap()
        .codestream
        .and_then(|info| info.part2)
        .unwrap();
    assert_eq!((part2.declared, part2.used), (vec![extension], Vec::new()));
    match decode(&input, &DecodeOptions::default()) {
        Err(J2kError::Unsupported { detail, .. }) => {
            assert!(detail.starts_with("native HTJ2K decode"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    let opened = SourceDecoder::open(SliceSource::new(&input)).map(drop);
    assert!(refusal(opened).contains(extension.name()));
}

/// Adjusted deadzones, whose fine steps bring every sample back within one.
#[test]
fn every_entry_point_decodes_adjusted_deadzones() {
    for ht in [false, true] {
        let mut spec = SyntheticSpec::new(WIDTH, HEIGHT);
        spec.irreversible = true;
        spec.deadzones = vec![20_000, -20_000, 9_000, 0, -32_768, 15_000, 32_767];
        spec.code_block_style = if ht { 0x40 } else { 0 };
        let components = (0..3)
            .map(|index| synthetic_component(8, false, WIDTH, HEIGHT, 7 + index))
            .collect::<Vec<_>>();
        let input = encode(&spec, &components);
        let decoded = entry_points_agree(&input, ht, &[Part2Extension::VariableScalarQuantisation]);
        for (component, decoded) in components.iter().zip(&decoded) {
            for (sample, decoded) in component.samples.iter().zip(decoded) {
                assert!((sample - i64::from(*decoded)).abs() <= 1);
            }
        }
        let image = decode(&input, &DecodeOptions::default()).unwrap();
        assert_eq!(image.info.color_model, ColorModel::Rgb);
        assert_eq!(planes(&image), decoded);
    }
}
