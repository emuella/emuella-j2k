//! Parity of the prepared Part 1 family with the general path.
//!
//! The family is the selective Part 1 partial route R20 (`part1-selective`),
//! the direct planar whole-image route R12, the prepared items R23
//! (`prepare_part1_decode`, `prepare_part1_decode_from_source`,
//! `Part1SourceIndex::prepare` and `execute_prepared_part1_decode`, which the
//! C ABI decoder also uses) and the bounded rendered sYCC partial R4. Each
//! test reaches the route on project-authored fixtures and compares what it
//! returns with what the general path returns for the same request:
//! `SourceDecoder` with kept plans for R20 and R23, the general direct
//! caller-owned write for R12, and a window of the general presentation for
//! R4. Samples, `ImageInfo`, component descriptors, caller-owned output on
//! success, refusals and work counters are compared.
//!
//! Where an answer differs, the test asserts the exact difference and names
//! the settled decision of the engine-route consolidation that covers it.
//! Only the structure of a fixture follows its route; every sample is
//! synthetic.
use super::jp2_header_validation_tests as jp2;
use super::*;
use codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
use std::collections::BTreeSet;

const SENTINEL: u8 = 0xa5;
const PADDING: usize = 3;

/// A project-authored input of the family, and its full-resolution size and
/// component count.
pub(super) struct Fixture {
    pub(super) name: &'static str,
    pub(super) bytes: Vec<u8>,
    width: u32,
    height: u32,
    components: u16,
    levels: u8,
}

fn synthetic(
    name: &'static str,
    spec: &SyntheticSpec,
    components: u16,
    bits_per_sample: u8,
) -> Fixture {
    let planes = (0..usize::from(components))
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(bits_per_sample, false, width, height, index as u32 + 7)
        })
        .collect::<Vec<_>>();
    Fixture {
        name,
        bytes: encode(spec, &planes),
        width: spec.width,
        height: spec.height,
        components,
        levels: spec.decomposition_levels,
    }
}

fn public_encode(
    name: &'static str,
    components: u16,
    sample_format: SampleFormat,
    tile: Option<TileSize>,
) -> Fixture {
    let (width, height) = (61_u32, 47_u32);
    let bytes = sample_format.bytes_per_sample();
    let count = width as usize * height as usize * usize::from(components) * bytes;
    let samples = (0..count)
        .map(|index| ((index * 37 + index / 7 * 11) % 251) as u8)
        .collect::<Vec<_>>();
    let model = if components == 1 {
        ColorModel::Grayscale
    } else {
        ColorModel::Rgb
    };
    let info = ImageInfo::new(
        width,
        height,
        components,
        sample_format,
        model,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    let options = EncodeOptions::default()
        .with_decomposition_levels(2)
        .with_tile_size(tile);
    let encoded = super::encode(
        ImageView::Interleaved {
            info: &info,
            samples: &samples,
            stride_bytes: width as usize * usize::from(components) * bytes,
        },
        &options,
    )
    .unwrap();
    Fixture {
        name,
        bytes: encoded,
        width,
        height,
        components,
        levels: 2,
    }
}

fn grey_samples(width: u32, height: u32) -> Vec<u8> {
    (0..width * height)
        .map(|index| u8::try_from((index * 37 + index / width * 19 + 11) % 251).unwrap())
        .collect()
}

/// The inputs that the prepared family serves: one and three components,
/// 8- and 16-bit, both transforms, no and reversible MCT, a component
/// transform region profile, the P0.09 shape, subsampling, a non-zero
/// origin, tiles, the native multi-tile and quality-layer profiles, and a
/// JP2 wrapper.
pub(super) fn fixtures() -> Vec<Fixture> {
    let mut fixtures = vec![
        public_encode("grey-u8", 1, SampleFormat::U8, None),
        public_encode("grey-u16", 1, SampleFormat::U16_LE, None),
        public_encode("rgb-u8-mct", 3, SampleFormat::U8, None),
    ];
    let base = SyntheticSpec::new(61, 47);
    fixtures.push(synthetic("three-u8", &base, 3, 8));
    let mut spec = base.clone();
    spec.component_transform = true;
    fixtures.push(synthetic("three-u8-rct", &spec, 3, 8));
    let mut spec = base.clone();
    spec.irreversible = true;
    fixtures.push(synthetic("grey-97", &spec, 1, 8));
    spec.decomposition_levels = 3;
    fixtures.push(synthetic("three-97-l3", &spec, 3, 12));
    // The structure of Part 4 Profile 0 point P0.09: one 8-bit component of
    // 17 by 37 samples, five irreversible decomposition levels, one tile.
    let mut spec = SyntheticSpec::new(17, 37);
    spec.irreversible = true;
    spec.decomposition_levels = 5;
    spec.code_block_exponents = (6, 6);
    spec.guard_bits = 1;
    fixtures.push(synthetic("p0-09-shape", &spec, 1, 8));
    let mut spec = base.clone();
    spec.tile_size = Some((32, 32));
    fixtures.push(synthetic("three-tiled", &spec, 3, 8));
    let mut spec = base.clone();
    spec.sampling = vec![(1, 1), (2, 1), (1, 2)];
    fixtures.push(synthetic("subsampled", &spec, 3, 8));
    let mut spec = base.clone();
    spec.image_origin = (5, 3);
    fixtures.push(synthetic("origin", &spec, 1, 8));
    let mut spec = base;
    spec.layers = 3;
    fixtures.push(synthetic("three-layers", &spec, 1, 8));

    let (width, height) = (131, 99);
    let samples = grey_samples(width, height);
    let multitile = codestream::encode_grayscale_u8_two_decomp_multitile(
        codestream::GrayscaleU8Encode {
            width,
            height,
            samples: &samples,
            stride_bytes: width as usize,
        },
        codestream::TileSize {
            width: 64,
            height: 48,
        },
    )
    .unwrap();
    fixtures.push(Fixture {
        name: "native-multitile-jp2",
        bytes: jp2::wrap_jp2(&multitile, width, height, 1, 7, None),
        width,
        height,
        components: 1,
        levels: 2,
    });
    fixtures.push(Fixture {
        name: "native-multitile",
        bytes: multitile,
        width,
        height,
        components: 1,
        levels: 2,
    });
    let layered = codestream::encode_grayscale_u8_two_decomp_quality_layer_test_fixture(
        codestream::GrayscaleU8Encode {
            width: 32,
            height: 32,
            samples: &samples[..1024],
            stride_bytes: 32,
        },
    )
    .unwrap();
    fixtures.push(Fixture {
        name: "native-quality-layers",
        bytes: layered.two_layer_codestream,
        width: 32,
        height: 32,
        components: 1,
        levels: 2,
    });
    let rgb = (0..96 * 80 * 3_u32)
        .map(|index| ((index * 13 + index / 288 * 7) % 251) as u8)
        .collect::<Vec<_>>();
    fixtures.push(Fixture {
        name: "rct-region",
        bytes: codestream::encode_part1_reversible_mct_region_test_fixture(
            codestream::RgbU8Encode {
                width: 96,
                height: 80,
                samples: &rgb,
                stride_bytes: 96 * 3,
            },
            false,
        )
        .unwrap(),
        width: 96,
        height: 80,
        components: 3,
        levels: 5,
    });
    fixtures
}

fn region(x: u32, y: u32, width: u32, height: u32) -> Option<Region> {
    Some(Region {
        x,
        y,
        width,
        height,
    })
}

/// The request kinds that the issue names, with the request built for one
/// fixture.
pub(super) fn requests(fixture: &Fixture) -> Vec<(&'static str, PartialDecodeOptions)> {
    let (width, height) = (fixture.width, fixture.height);
    let last = fixture.components - 1;
    let interior = region(width / 5, height / 4, width / 2, height / 3);
    let edge = region(width - 7, height - 5, 7, 5);
    let reduced = |levels: u8| ResolutionLevel::Reduced {
        discard_levels: levels,
    };
    let base = PartialDecodeOptions::default();
    let mut requests = vec![
        ("whole", base.clone()),
        ("region", base.clone().with_region(interior)),
        ("edge-region", base.clone().with_region(edge)),
        (
            "one-sample",
            base.clone()
                .with_region(region(width / 2, height / 2, 1, 1)),
        ),
        (
            "components",
            base.clone()
                .with_components(ComponentSelection::Indices(vec![last, 0])),
        ),
        (
            "component-region",
            base.clone()
                .with_region(interior)
                .with_components(ComponentSelection::Indices(vec![last])),
        ),
        ("reduced", base.clone().with_resolution(reduced(1))),
        (
            "reduced-region",
            base.clone()
                .with_region(interior)
                .with_resolution(reduced(1)),
        ),
        (
            "tile",
            base.clone().with_tile(Some(TileSelection {
                tile_x: 0,
                tile_y: 0,
            })),
        ),
        (
            "last-tile",
            base.clone().with_tile(Some(TileSelection {
                tile_x: 1,
                tile_y: 1,
            })),
        ),
        (
            "layer-limited",
            base.clone().with_max_quality_layers(Some(1)),
        ),
        (
            "layer-limited-region",
            base.clone()
                .with_region(interior)
                .with_max_quality_layers(Some(1)),
        ),
        (
            "combined",
            base.clone()
                .with_region(edge)
                .with_resolution(reduced(1))
                .with_components(ComponentSelection::Indices(vec![last]))
                .with_max_quality_layers(Some(1)),
        ),
    ];
    if fixture.levels >= 2 {
        requests.push(("reduced-two", base.clone().with_resolution(reduced(2))));
        requests.push((
            "reduced-two-region",
            base.clone()
                .with_region(interior)
                .with_resolution(reduced(2)),
        ));
    }
    requests
}

/// Requests that every path refuses.
fn refused_requests(fixture: &Fixture) -> Vec<(&'static str, PartialDecodeOptions)> {
    let (width, height) = (fixture.width, fixture.height);
    let base = PartialDecodeOptions::default();
    vec![
        (
            "region-outside",
            base.clone().with_region(region(width - 2, 0, 3, 1)),
        ),
        ("empty-region", base.clone().with_region(region(1, 1, 0, 4))),
        (
            "row-outside",
            base.clone().with_region(region(0, height, 1, 1)),
        ),
        (
            "component-outside",
            base.clone()
                .with_components(ComponentSelection::Indices(vec![fixture.components])),
        ),
        (
            "too-many-discarded",
            base.clone().with_resolution(ResolutionLevel::Reduced {
                discard_levels: fixture.levels + 1,
            }),
        ),
        ("zero-layers", base.clone().with_max_quality_layers(Some(0))),
        (
            "region-and-tile",
            base.clone()
                .with_region(region(0, 0, 1, 1))
                .with_tile(Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                })),
        ),
        (
            "tile-outside",
            base.with_tile(Some(TileSelection {
                tile_x: 9,
                tile_y: 9,
            })),
        ),
    ]
}

/// The codestream that a general source decoder reads from an input.
pub(super) fn codestream_of(input: &[u8]) -> &[u8] {
    let metadata = inspect(input, &InspectOptions::default()).unwrap();
    primary_part1_codestream_bytes(input, &metadata)
        .unwrap()
        .unwrap()
}

pub(super) fn source_decoder(input: &[u8]) -> SourceDecoder<SliceSource<'_>> {
    SourceDecoder::open(SliceSource::new(codestream_of(input))).unwrap()
}

/// Caller-owned output of `info` and `components`, written by `decode` into
/// padded storage filled with a sentinel, returned without its padding.
pub(super) fn caller_owned<T>(
    info: &ImageInfo,
    components: &[ComponentInfo],
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<T>,
) -> Result<(ImageData, T)> {
    let unpad = |buffer: &[u8], row: usize| {
        buffer
            .chunks(row + PADDING)
            .flat_map(|chunk| &chunk[..row])
            .copied()
            .collect::<Vec<_>>()
    };
    match info.layout {
        ComponentLayout::Planar => {
            let rows = components
                .iter()
                .map(|component| {
                    component.width as usize * component.sample_format.bytes_per_sample()
                })
                .collect::<Vec<_>>();
            let mut buffers = components
                .iter()
                .zip(&rows)
                .map(|(component, row)| vec![SENTINEL; (row + PADDING) * component.height as usize])
                .collect::<Vec<_>>();
            let result = {
                let mut planes = buffers
                    .iter_mut()
                    .zip(components.iter().zip(&rows))
                    .map(|(buffer, (component, row))| {
                        PlaneMut::new(
                            buffer,
                            component.width,
                            component.height,
                            row + PADDING,
                            component.sample_format,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>();
                decode(&mut ImageViewMut::Planar {
                    info,
                    planes: &mut planes,
                })?
            };
            let planes = buffers
                .iter()
                .zip(&rows)
                .map(|(buffer, row)| unpad(buffer, *row))
                .collect();
            Ok((ImageData::Planes(planes), result))
        }
        ComponentLayout::Interleaved => {
            let row = info.width as usize
                * usize::from(info.components)
                * info.sample_format.bytes_per_sample();
            let mut samples = vec![SENTINEL; (row + PADDING) * info.height as usize];
            let result = decode(&mut ImageViewMut::Interleaved {
                info,
                samples: &mut samples,
                stride_bytes: row + PADDING,
            })?;
            Ok((ImageData::Interleaved(unpad(&samples, row)), result))
        }
    }
}

/// What differs between a route's answer and the general path's answer to
/// the same request.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Difference {
    /// Only `ImageInfo::color_model` differs: the route's, then the general
    /// path's.
    ColourModel(String, String),
    /// The route refuses, with this detail, a request that the general path
    /// serves.
    Refuses(String),
    /// The route serves a request that the general path refuses with this
    /// detail.
    Serves(String),
    /// The work counters differ only in synthesis: both decode the same code
    /// blocks and tier-1 coefficients, and the route synthesises a window
    /// of some tile-component that the general path synthesises whole.
    RouteWindows,
    /// The work counters differ only in synthesis: both decode the same code
    /// blocks and tier-1 coefficients, and the general path synthesises a
    /// window of some tile-component that the route synthesises whole.
    GeneralWindows,
    /// The work counters differ only in entropy decoding: the route decodes
    /// more code blocks, and so more tier-1 coefficients, than the general
    /// path, and both synthesise alike.
    CodeBlocks,
    /// Anything else.
    Other(String),
}

pub(super) fn detail(error: &J2kError) -> String {
    match error {
        J2kError::Unsupported { detail, .. } => (*detail).to_string(),
        J2kError::InvalidParameter { message, .. } => (*message).to_string(),
        other => format!("{other:?}"),
    }
}

pub(super) fn info_difference(routed: &ImageInfo, general: &ImageInfo) -> Option<Difference> {
    if routed == general {
        return None;
    }
    let mut recoloured = routed.clone();
    recoloured.color_model = general.color_model;
    Some(if recoloured == *general {
        Difference::ColourModel(
            format!("{:?}", routed.color_model),
            format!("{:?}", general.color_model),
        )
    } else {
        Difference::Other(format!("ImageInfo {routed:?}; general {general:?}"))
    })
}

pub(super) fn image_difference(routed: &Image, general: &Image) -> Option<Difference> {
    if routed.data != general.data {
        return Some(Difference::Other("samples differ".into()));
    }
    if routed.component_info != general.component_info {
        return Some(Difference::Other(format!(
            "descriptors {:?}; general {:?}",
            routed.component_info, general.component_info
        )));
    }
    info_difference(&routed.info, &general.info)
}

pub(super) fn outcome_difference(
    routed: &Result<Image>,
    general: &Result<Image>,
) -> Option<Difference> {
    match (routed, general) {
        (Err(_), Err(_)) => None,
        (Err(error), Ok(_)) => Some(Difference::Refuses(detail(error))),
        (Ok(_), Err(error)) => Some(Difference::Serves(detail(error))),
        (Ok(routed), Ok(general)) => image_difference(routed, general),
    }
}

/// The work counters of two decodes of the same request differ only in how
/// much synthesis they did.
pub(super) fn work_difference(
    routed: &Part1DecodeWork,
    general: &Part1DecodeWork,
) -> Option<Difference> {
    if routed == general {
        return None;
    }
    Some(
        if routed.code_blocks_decoded == general.code_blocks_decoded
            && routed.tier1_coefficients == general.tier1_coefficients
            && routed.windowed_synthesis_component_tiles + routed.full_synthesis_component_tiles
                == general.windowed_synthesis_component_tiles
                    + general.full_synthesis_component_tiles
            && routed.full_synthesis_component_tiles != general.full_synthesis_component_tiles
        {
            if routed.full_synthesis_component_tiles < general.full_synthesis_component_tiles {
                Difference::RouteWindows
            } else {
                Difference::GeneralWindows
            }
        } else if routed.code_blocks_decoded > general.code_blocks_decoded
            && routed.tier1_coefficients > general.tier1_coefficients
            && (Part1DecodeWork {
                code_blocks_decoded: general.code_blocks_decoded,
                tier1_coefficients: general.tier1_coefficients,
                ..*routed
            }) == *general
        {
            Difference::CodeBlocks
        } else {
            Difference::Other(format!("work {routed:?}; general {general:?}"))
        },
    )
}

/// One observed difference: where, and what.
type Finding = (String, Difference);

/// What one comparison of a family route found.
#[derive(Default)]
struct Survey {
    /// Route and request kinds, and route and fixture names, that were
    /// served.
    served: BTreeSet<String>,
    findings: Vec<Finding>,
    /// Each prepared item and the refusal detail with which it declined a
    /// request that the general path serves.
    declined: BTreeSet<(String, String)>,
    /// Source-backed preparations whose `ColorModel::Unknown` differs from the
    /// general path's model.
    source_colour: usize,
}

impl Survey {
    fn note(&mut self, place: String, difference: Option<Difference>) {
        if let Some(difference) = difference {
            self.findings.push((place, difference));
        }
    }
}

fn general_shape(
    decoder: &SourceDecoder<SliceSource<'_>>,
    request: &PartialDecodeOptions,
) -> Result<(ImageInfo, Vec<ComponentInfo>)> {
    let info = decoder.info(request)?;
    Ok((info, decoder.component_info(request)?))
}

/// Caller-owned output as an image whose description is `shape`.
fn written(
    shape: &(ImageInfo, Vec<ComponentInfo>),
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> Result<Image> {
    caller_owned(&shape.0, &shape.1, decode).map(|(data, ())| Image {
        info: shape.0.clone(),
        component_info: shape.1.clone(),
        data,
    })
}

/// The comparisons of one fixture and request: R20 and the facade items
/// around it in both layouts, then R23.
fn compare_request(
    fixture: &Fixture,
    label: &str,
    request: &PartialDecodeOptions,
    decoder: &SourceDecoder<SliceSource<'_>>,
    survey: &mut Survey,
) {
    let input = fixture.bytes.as_slice();
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        let place = |what: &str| format!("{} {label} {layout:?} {what}", fixture.name);
        let request = request.clone().with_target_layout(layout);
        // The general path, twice from one decoder, so that the second
        // answer comes from the plans kept by the first.
        let general = decoder.decode(&request);
        assert_eq!(decoder.decode(&request), general, "{}", place("kept plans"));
        // R20: the owned partial decode, where the selective route serves.
        if let Ok((image, DecodeRoute::Part1Selective)) = decode_partial_with_route(input, &request)
        {
            survey.served.insert(format!("R20 {label}"));
            survey.served.insert(format!("R20 {}", fixture.name));
            survey.note(place("R20"), outcome_difference(&Ok(image), &general));
        }
        // The facade's descriptions. Native component descriptors are
        // described for planar output only, on every path.
        let general_shape = general_shape(decoder, &request);
        let facade_info = decode_partial_info(input, &request);
        survey.note(
            place("decode_partial_info"),
            match (&facade_info, &general_shape) {
                (Ok(facade), Ok((general, _))) => info_difference(facade, general),
                (Err(error), Ok(_)) => Some(Difference::Refuses(detail(error))),
                (Ok(_), Err(error)) => Some(Difference::Serves(detail(error))),
                (Err(_), Err(_)) => None,
            },
        );
        let facade_components = if layout == ComponentLayout::Planar {
            let components = decode_partial_component_info(input, &request);
            survey.note(
                place("decode_partial_component_info"),
                match (&components, &general_shape) {
                    (Ok(facade), Ok((_, general))) => (facade != general).then(|| {
                        Difference::Other(format!("descriptors {facade:?}; general {general:?}"))
                    }),
                    (Err(error), Ok(_)) => Some(Difference::Refuses(detail(error))),
                    (Ok(_), Err(error)) => Some(Difference::Serves(detail(error))),
                    (Err(_), Err(_)) => None,
                },
            );
            components.ok()
        } else {
            Some(Vec::new())
        };
        // Caller-owned output, into storage that the facade describes,
        // against the general direct write into storage that the general
        // path describes. A description difference is reported above, so
        // only the outcome and the samples are compared here.
        if let Ok(shape) = &general_shape {
            let facade_shape = match (facade_info, facade_components) {
                (Ok(info), Some(components)) if layout == ComponentLayout::Interleaved => {
                    (info, components)
                }
                (Ok(info), Some(components)) => (info, components),
                _ => shape.clone(),
            };
            let facade = written(&facade_shape, |target| {
                decode_partial_into(input, target, &request)
            })
            .map(|image| Image {
                info: shape.0.clone(),
                component_info: shape.1.clone(),
                ..image
            });
            let general = written(shape, |target| decoder.decode_into(&request, target));
            survey.note(
                place("decode_partial_into"),
                outcome_difference(&facade, &general),
            );
        }
    }
    compare_prepared(fixture, label, request, decoder, survey);
}

/// The source-backed request equivalent to a partial request, where one is.
pub(super) fn source_request<'a>(
    width: u32,
    height: u32,
    request: &PartialDecodeOptions,
    indices: &'a [u16],
) -> Option<Part1ComponentDecodeRequest<'a>> {
    if request.tile.is_some() {
        return None;
    }
    let region = request.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width,
        height,
    });
    Some(Part1ComponentDecodeRequest {
        component_indices: indices,
        region: TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        },
        discard_levels: match request.resolution {
            ResolutionLevel::Full => 0,
            ResolutionLevel::Reduced { discard_levels } => discard_levels,
        },
        max_layers: request.max_quality_layers,
    })
}

/// R23 against the general path: the shape and samples that one prepared
/// item writes, and its work counters, for one planar request.
pub(super) fn compare_prepared_item(
    prepared: &PreparedPart1Decode<'_>,
    source_backed: bool,
    decoder: &SourceDecoder<SliceSource<'_>>,
    request: &PartialDecodeOptions,
    mut note: impl FnMut(Difference),
) -> bool {
    let Ok(shape) = general_shape(decoder, request) else {
        let error = general_shape(decoder, request).unwrap_err();
        note(Difference::Serves(detail(&error)));
        return false;
    };
    let mut colour = false;
    if source_backed {
        // The source-backed items describe no colour model.
        assert_eq!(prepared.info().color_model, ColorModel::Unknown);
        let mut recoloured = prepared.info().clone();
        recoloured.color_model = shape.0.color_model;
        colour = recoloured.color_model != ColorModel::Unknown;
        if recoloured != shape.0 {
            note(info_difference(prepared.info(), &shape.0).unwrap());
        }
    } else if let Some(difference) = info_difference(prepared.info(), &shape.0) {
        note(difference);
    }
    if prepared.component_info() != shape.1 {
        note(Difference::Other(format!(
            "descriptors {:?}; general {:?}",
            prepared.component_info(),
            shape.1
        )));
        return colour;
    }
    let own_shape = (prepared.info().clone(), shape.1.clone());
    let executed = caller_owned(&own_shape.0, &own_shape.1, |target| {
        execute_prepared_part1_decode(
            prepared,
            target,
            &mut Part1DecodeWorkspace::new(),
            &Part1ExecutionOptions::default().with_collect_work_counters(true),
        )
    });
    let general = caller_owned(&shape.0, &shape.1, |target| {
        decoder.decode_into_with_work(request, target, None)
    });
    match (executed, general) {
        (Ok((data, work)), Ok((general_data, general_work))) => {
            if data != general_data {
                note(Difference::Other("samples differ".into()));
            }
            // Issue #243: under the `parallel` feature the two engines count
            // synthesis differently. Phase P4 increment 3 settles it.
            if !cfg!(feature = "parallel")
                && let Some(difference) = work_difference(&work, &general_work)
            {
                note(difference);
            }
        }
        (Err(error), Ok(_)) => note(Difference::Refuses(detail(&error))),
        (Ok(_), Err(error)) => note(Difference::Serves(detail(&error))),
        (Err(_), Err(_)) => {}
    }
    colour
}

/// R23: each prepared item against the general direct write of the same
/// planar request.
fn compare_prepared(
    fixture: &Fixture,
    label: &str,
    request: &PartialDecodeOptions,
    decoder: &SourceDecoder<SliceSource<'_>>,
    survey: &mut Survey,
) {
    let input = fixture.bytes.as_slice();
    let request = request.clone().with_target_layout(ComponentLayout::Planar);
    let indices = match &request.components {
        ComponentSelection::All => (0..fixture.components).collect(),
        ComponentSelection::Indices(indices) => indices.clone(),
    };
    let codestream = codestream_of(input);
    let index = Part1SourceIndex::new(SliceSource::new(codestream)).unwrap();
    let source = SliceSource::new(codestream);
    let mut prepared = vec![(
        "prepare_part1_decode",
        false,
        prepare_part1_decode(input, &request),
    )];
    if let Some(source_request) = source_request(fixture.width, fixture.height, &request, &indices)
    {
        prepared.push((
            "prepare_part1_decode_from_source",
            true,
            prepare_part1_decode_from_source(&source, source_request),
        ));
        prepared.push((
            "Part1SourceIndex::prepare",
            true,
            index.prepare(source_request),
        ));
    }
    let general_serves = decoder.decode(&request).is_ok();
    for (item, source_backed, prepared) in prepared {
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                if general_serves {
                    survey.declined.insert((item.to_string(), detail(&error)));
                }
                continue;
            }
        };
        survey.served.insert(format!("R23 {label}"));
        survey.served.insert(format!("R23 {}", fixture.name));
        let place = format!("{} {label} {item}", fixture.name);
        let mut findings = Vec::new();
        let colour = compare_prepared_item(&prepared, source_backed, decoder, &request, |found| {
            findings.push((place.clone(), found));
        });
        survey.source_colour += usize::from(colour);
        survey.findings.extend(findings);
    }
}

/// `input` with the packet data of its last tile-part cut to two bytes.
fn damage_last_tile_part(input: &[u8]) -> Vec<u8> {
    let last_sot = input
        .windows(2)
        .rposition(|bytes| bytes == [0xff, 0x90])
        .unwrap();
    let body = last_sot
        + input[last_sot..]
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x93])
            .unwrap()
        + 2;
    let mut damaged = input[..body + 2].to_vec();
    let length = u32::try_from(body + 2 - last_sot).unwrap();
    damaged[last_sot + 6..last_sot + 10].copy_from_slice(&length.to_be_bytes());
    damaged.extend_from_slice(&[0xff, 0xd9]);
    damaged
}

/// Multi-tile fixtures whose last tile has damaged packet data, which a
/// request that does not meet that tile never reads (decision 13).
fn damaged_fixtures() -> Vec<Fixture> {
    fixtures()
        .into_iter()
        .filter_map(|fixture| {
            let name = match fixture.name {
                "native-multitile" => "damaged-native-multitile",
                "three-tiled" => "damaged-three-tiled",
                _ => return None,
            };
            Some(Fixture {
                name,
                bytes: damage_last_tile_part(&fixture.bytes),
                ..fixture
            })
        })
        .collect()
}

const PREPARED: [&str; 3] = [
    "prepare_part1_decode",
    "prepare_part1_decode_from_source",
    "Part1SourceIndex::prepare",
];

/// The differences between the family and the general path, each with the
/// settled decision that covers it, or recorded as uncovered.
fn expected_findings() -> Vec<Finding> {
    let mut expected = Vec::new();
    let mut add = |fixture: &str, label: &str, places: &[&str], difference: &Difference| {
        for place in places {
            expected.push((format!("{fixture} {label} {place}"), difference.clone()));
        }
    };
    // Uncovered by decisions 10, 12 and 13, and so held for the owner: R20
    // and `prepare_part1_decode` describe a one-component subset of the
    // native multi-tile greyscale profile as greyscale, and the facade's
    // description follows R20, where the general path describes its colour
    // model as unknown. Caller-owned output, written into storage that each
    // path describes, is identical.
    add(
        "native-multitile",
        "component-region",
        &[
            "Planar R20",
            "Planar decode_partial_info",
            "prepare_part1_decode",
        ],
        &Difference::ColourModel("Grayscale".into(), "Unknown".into()),
    );
    // Decision 10, additive success: on a single-tile input with a non-zero
    // image origin, the facade's planar caller-owned write, and its
    // component description for full-resolution windows, refuse requests
    // that the general path serves.
    let origin =
        Difference::Refuses("native multi-tile DWT2 decode requires more than one tile".into());
    for label in [
        "region",
        "edge-region",
        "one-sample",
        "component-region",
        "layer-limited",
        "layer-limited-region",
    ] {
        add(
            "origin",
            label,
            &[
                "Planar decode_partial_component_info",
                "Planar decode_partial_into",
            ],
            &origin,
        );
    }
    for label in [
        "reduced",
        "reduced-region",
        "combined",
        "reduced-two",
        "reduced-two-region",
    ] {
        add("origin", label, &["Planar decode_partial_into"], &origin);
    }
    // Decision 12 (#234), additive success: the facade's planar component
    // description and caller-owned write refuse layer-limited requests of
    // reversible-MCT inputs that the general path serves.
    let mct = Difference::Refuses(
        "selective reversible MCT regions require full resolution and all declared quality layers"
            .into(),
    );
    for fixture in ["rgb-u8-mct", "three-u8-rct"] {
        for label in ["layer-limited", "layer-limited-region"] {
            add(
                fixture,
                label,
                &[
                    "Planar decode_partial_component_info",
                    "Planar decode_partial_into",
                ],
                &mct,
            );
        }
    }
    // Decision 13 with decision 10, additive success: on a multi-tile input
    // with a damaged last tile, the facade's planar component description
    // reads packet data and refuses requests that meet that tile, where the
    // general path describes them from their headers. Decoding them fails
    // on every path.
    let truncated = Difference::Refuses("TruncatedInput { needed: 1, remaining: 0 }".into());
    for (fixture, label) in [
        ("damaged-native-multitile", "whole"),
        ("damaged-native-multitile", "edge-region"),
        ("damaged-native-multitile", "layer-limited"),
        ("damaged-three-tiled", "whole"),
        ("damaged-three-tiled", "components"),
        ("damaged-three-tiled", "reduced"),
        ("damaged-three-tiled", "reduced-two"),
        ("damaged-three-tiled", "layer-limited"),
    ] {
        add(
            fixture,
            label,
            &["Planar decode_partial_component_info"],
            &truncated,
        );
    }
    if cfg!(feature = "parallel") {
        return with_damaged_mirror(expected);
    }
    // Work counters follow the work done (decision 9), and decision 10 does
    // not list them: these record work that changes when R23 is rerouted.
    // R23 synthesises a window where the general path synthesises the whole
    // tile-component, so the general path does more synthesis here; phase
    // P4 increment 3 reroutes the counters and settles #243.
    let synthesis = Difference::RouteWindows;
    for (fixture, label) in [
        ("grey-u8", "reduced-two-region"),
        ("grey-u16", "reduced-two-region"),
        ("three-u8", "reduced-two-region"),
        ("grey-97", "reduced-two-region"),
        ("subsampled", "reduced-two-region"),
        ("three-layers", "reduced-two-region"),
        ("native-multitile", "region"),
        ("native-multitile", "component-region"),
        ("native-multitile", "layer-limited-region"),
        ("native-quality-layers", "reduced-two-region"),
        ("rct-region", "region"),
        ("rct-region", "component-region"),
    ] {
        add(fixture, label, &PREPARED, &synthesis);
    }
    for (fixture, label) in [
        ("three-tiled", "reduced-two-region"),
        ("native-multitile-jp2", "region"),
        ("native-multitile-jp2", "component-region"),
        ("native-multitile-jp2", "layer-limited-region"),
        ("native-multitile-jp2", "reduced-two-region"),
        ("native-multitile", "reduced-two-region"),
    ] {
        add(fixture, label, &PREPARED[1..], &synthesis);
    }
    // R23 decodes code blocks that the general path skips, with the same
    // synthesis, so the general path does less entropy decoding here.
    for (fixture, label) in [
        ("three-u8", "one-sample"),
        ("three-u8-rct", "one-sample"),
        ("three-layers", "one-sample"),
        ("grey-97", "region"),
        ("grey-97", "component-region"),
        ("grey-97", "layer-limited-region"),
        ("three-97-l3", "region"),
        ("three-97-l3", "component-region"),
        ("three-97-l3", "layer-limited-region"),
    ] {
        add(fixture, label, &PREPARED, &Difference::CodeBlocks);
    }
    with_damaged_mirror(expected)
}

/// `expected` with each difference of the multi-tile fixtures repeated for
/// their damaged forms: a request that does not meet the damaged tile is
/// answered as on the undamaged input.
fn with_damaged_mirror(mut expected: Vec<Finding>) -> Vec<Finding> {
    let mirrored = expected
        .iter()
        .filter(|(place, _)| {
            place.starts_with("native-multitile ") || place.starts_with("three-tiled ")
        })
        .map(|(place, difference)| (format!("damaged-{place}"), difference.clone()))
        .collect::<Vec<_>>();
    expected.extend(mirrored);
    expected
}

/// Asserts that `findings` are exactly `expected`, listing both sides of
/// any mismatch.
fn assert_findings(mut findings: Vec<Finding>, mut expected: Vec<Finding>) {
    findings.sort();
    expected.sort();
    let unexpected = findings
        .iter()
        .filter(|finding| !expected.contains(finding))
        .collect::<Vec<_>>();
    let missing = expected
        .iter()
        .filter(|finding| !findings.contains(finding))
        .collect::<Vec<_>>();
    assert!(
        unexpected.is_empty() && missing.is_empty() && findings == expected,
        "unexpected {unexpected:#?}\nmissing {missing:#?}"
    );
}

/// R20, R23 and the facade items around them return what `SourceDecoder`
/// returns, whole, windowed, tiled, reduced, component-selected and
/// layer-limited, on every fixture, and every request that the general path
/// refuses is refused by each of them too. Each difference is listed
/// exactly, with the settled decision that covers it.
#[test]
fn prepared_family_requests_equal_the_general_path() {
    let mut survey = Survey::default();
    for fixture in fixtures().into_iter().chain(damaged_fixtures()) {
        let decoder = source_decoder(&fixture.bytes);
        for (label, request) in requests(&fixture) {
            compare_request(&fixture, label, &request, &decoder, &mut survey);
        }
        for (label, request) in refused_requests(&fixture) {
            assert!(
                decoder.decode(&request).is_err(),
                "{} {label}",
                fixture.name
            );
            compare_request(&fixture, label, &request, &decoder, &mut survey);
        }
    }
    assert_findings(survey.findings, expected_findings());
    // Uncovered by decisions 10, 12 and 13, and so held for the owner: the
    // source-backed R23 items describe every image's colour model as
    // unknown, where the general path describes greyscale or RGB. The C ABI
    // publishes no colour model.
    assert!(survey.source_colour > 0);
    // Decision 10, additive success: each prepared item declines, with these
    // details, requests that the general path serves.
    let declined = [
        (
            "Part1SourceIndex::prepare",
            "native multi-tile DWT2 decode requires more than one tile",
        ),
        (
            "Part1SourceIndex::prepare",
            "selective reversible MCT regions require full resolution and all declared quality layers",
        ),
        (
            "Part1SourceIndex::prepare",
            "source-backed quality-layer selection requires the bounded full-image single-component two-layer LRCP profile",
        ),
        (
            "prepare_part1_decode",
            "input is outside the direct selective Part 1 discard profile",
        ),
        (
            "prepare_part1_decode",
            "maximum quality-layer selection requires the bounded raw single-component two-layer LRCP profile with full planar output",
        ),
        (
            "prepare_part1_decode",
            "native multi-tile DWT2 decode requires more than one tile",
        ),
        (
            "prepare_part1_decode",
            "native multi-tile partial decode supports full resolution only",
        ),
        (
            "prepare_part1_decode",
            "prepared Part 1 tile decode requires the bounded native multi-tile profile",
        ),
        (
            "prepare_part1_decode",
            "prepared spatial multi-tile decode requires the bounded native two-decomposition grayscale profile",
        ),
        (
            "prepare_part1_decode",
            "selective reversible MCT regions require full resolution and all declared quality layers",
        ),
        (
            "prepare_part1_decode_from_source",
            "native multi-tile DWT2 decode requires more than one tile",
        ),
        (
            "prepare_part1_decode_from_source",
            "selective reversible MCT regions require full resolution and all declared quality layers",
        ),
        (
            "prepare_part1_decode_from_source",
            "source-backed quality-layer selection requires the bounded full-image single-component two-layer LRCP profile",
        ),
    ]
    .map(|(item, detail)| (item.to_string(), detail.to_string()));
    assert_eq!(survey.declined, BTreeSet::from(declined));
    for required in [
        "R20 whole",
        "R20 region",
        "R20 edge-region",
        "R20 one-sample",
        "R20 components",
        "R20 component-region",
        "R20 reduced",
        "R20 reduced-two",
        "R20 reduced-region",
        "R20 tile",
        "R20 last-tile",
        "R20 layer-limited",
        "R20 layer-limited-region",
        "R20 p0-09-shape",
        "R20 native-multitile",
        "R20 native-multitile-jp2",
        "R20 subsampled",
        "R20 rct-region",
        "R20 damaged-native-multitile",
        "R20 damaged-three-tiled",
        "R23 whole",
        "R23 region",
        "R23 components",
        "R23 component-region",
        "R23 reduced",
        "R23 reduced-two",
        "R23 tile",
        "R23 layer-limited",
        "R23 p0-09-shape",
        "R23 native-multitile",
        "R23 three-tiled",
        "R23 damaged-native-multitile",
    ] {
        assert!(survey.served.contains(required), "{required} not reached");
    }
}

/// The full-resolution windows of a grid of `columns` by `rows` cells.
fn grid(width: u32, height: u32, columns: u32, rows: u32) -> Vec<Region> {
    let edges = |extent: u32, cells: u32| {
        (0..=cells)
            .map(|cell| extent * cell / cells)
            .collect::<Vec<_>>()
    };
    let (xs, ys) = (edges(width, columns), edges(height, rows));
    ys.windows(2)
        .flat_map(|y| {
            xs.windows(2).map(move |x| Region {
                x: x[0],
                y: y[0],
                width: x[1] - x[0],
                height: y[1] - y[0],
            })
        })
        .collect()
}

/// Window sequences: one kept `SourceDecoder` and one kept
/// `Part1SourceIndex` walk a grid of windows, at full and reduced
/// resolution, and each window that R20 or R23 serves returns what the kept
/// decoder returns.
#[test]
fn window_sequences_equal_the_general_path() {
    let mut findings = Vec::new();
    let mut served = BTreeSet::new();
    for fixture in fixtures() {
        let input = fixture.bytes.as_slice();
        let decoder = source_decoder(input);
        let codestream = codestream_of(input);
        let index = Part1SourceIndex::new(SliceSource::new(codestream)).unwrap();
        let indices = (0..fixture.components).collect::<Vec<_>>();
        for (step, window) in grid(fixture.width, fixture.height, 3, 2)
            .into_iter()
            .enumerate()
        {
            for (resolution, discard_levels) in [("full", 0), ("reduced", 1)] {
                let request = PartialDecodeOptions::default()
                    .with_region(Some(window))
                    .with_resolution(if discard_levels == 0 {
                        ResolutionLevel::Full
                    } else {
                        ResolutionLevel::Reduced { discard_levels }
                    });
                let place = format!("{} window {step} {resolution}", fixture.name);
                let general = decoder.decode(&request);
                if let Ok((image, DecodeRoute::Part1Selective)) =
                    decode_partial_with_route(input, &request)
                {
                    served.insert(format!("R20 {}", fixture.name));
                    if let Some(difference) = outcome_difference(&Ok(image), &general) {
                        findings.push((format!("{place} R20"), difference));
                    }
                }
                let source_request =
                    source_request(fixture.width, fixture.height, &request, &indices).unwrap();
                if let Ok(prepared) = index.prepare(source_request) {
                    served.insert(format!("R23 {}", fixture.name));
                    compare_prepared_item(&prepared, true, &decoder, &request, |difference| {
                        findings.push((format!("{place} R23"), difference));
                    });
                }
            }
        }
        // The walk kept the decoder's plans.
        assert!(decoder.retained_bytes() > 0, "{}", fixture.name);
    }
    // Work counters follow the work done (decision 9): rerouting R23 changes
    // them in these windows, to more synthesis where R23 windows a
    // tile-component that the general path synthesises whole, and to less
    // where the general path windows one that R23 synthesises whole. Phase
    // P4 increment 3 reroutes the counters (#243).
    let mut expected = Vec::new();
    if !cfg!(feature = "parallel") {
        for (fixtures, windows, difference) in [
            (
                &["three-tiled"][..],
                &[
                    "0 full",
                    "0 reduced",
                    "2 full",
                    "2 reduced",
                    "3 full",
                    "3 reduced",
                    "5 full",
                    "5 reduced",
                ][..],
                Difference::GeneralWindows,
            ),
            (
                &["native-multitile", "native-multitile-jp2"],
                &[
                    "0 reduced",
                    "2 reduced",
                    "3 full",
                    "3 reduced",
                    "5 full",
                    "5 reduced",
                ],
                Difference::GeneralWindows,
            ),
            (
                &["native-multitile", "native-multitile-jp2"],
                &["1 full", "4 full"],
                Difference::RouteWindows,
            ),
            (
                &["rct-region"],
                &["0 full", "1 full", "2 full", "3 full", "4 full", "5 full"],
                Difference::RouteWindows,
            ),
        ] {
            for fixture in fixtures {
                for window in windows {
                    expected.push((format!("{fixture} window {window} R23"), difference.clone()));
                }
            }
        }
    }
    assert_findings(findings, expected);
    for required in [
        "R20 grey-u8",
        "R20 p0-09-shape",
        "R20 three-tiled",
        "R20 native-multitile",
        "R20 rct-region",
        "R23 grey-u8",
        "R23 p0-09-shape",
        "R23 three-tiled",
        "R23 native-multitile",
        "R23 rct-region",
    ] {
        assert!(served.contains(required), "{required} not reached");
    }
}

fn decode_into_refuses(input: &[u8], options: &DecodeOptions) -> bool {
    let info = ImageInfo {
        width: 1,
        height: 1,
        components: 1,
        sample_format: SampleFormat::U8,
        color_model: ColorModel::Unknown,
        layout: options.target_layout,
    };
    let mut samples = [SENTINEL; 1];
    let refused = decode_into(
        input,
        &mut ImageViewMut::Interleaved {
            info: &info,
            samples: &mut samples,
            stride_bytes: 1,
        },
        options,
    )
    .is_err();
    refused && samples == [SENTINEL]
}

/// The whole-image decode options and the equivalent partial request.
fn whole_image_requests(
    fixture: &Fixture,
) -> Vec<(&'static str, DecodeOptions, PartialDecodeOptions)> {
    let last = fixture.components - 1;
    [
        ("whole", ComponentSelection::All, None),
        (
            "components",
            ComponentSelection::Indices(vec![last, 0]),
            None,
        ),
        ("component", ComponentSelection::Indices(vec![last]), None),
        ("layer-limited", ComponentSelection::All, Some(1)),
        (
            "component-layer-limited",
            ComponentSelection::Indices(vec![last]),
            Some(1),
        ),
    ]
    .into_iter()
    .map(|(label, components, layers)| {
        (
            label,
            DecodeOptions::default()
                .with_mode(DecodeMode::Components)
                .with_requested_components(components.clone())
                .with_max_quality_layers(layers),
            PartialDecodeOptions::default()
                .with_components(components)
                .with_max_quality_layers(layers),
        )
    })
    .collect()
}

/// R12: the direct planar whole-image write, and the public `decode_into`
/// and `decode_component_info` that use it, write and describe what the
/// general direct write does for the same request, in both layouts.
#[test]
fn direct_whole_image_writes_equal_the_general_direct_write() {
    let mut findings = Vec::new();
    let mut served = BTreeSet::new();
    for fixture in fixtures() {
        let input = fixture.bytes.as_slice();
        let decoder = source_decoder(input);
        let metadata = inspect(input, &InspectOptions::default()).unwrap();
        for (label, options, request) in whole_image_requests(&fixture) {
            for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
                let place = |what: &str| format!("{} {label} {layout:?} {what}", fixture.name);
                let options = options.clone().with_target_layout(layout);
                let request = request.clone().with_target_layout(layout);
                let shape = general_shape(&decoder, &request);
                let general = shape.as_ref().map_err(Clone::clone).and_then(|shape| {
                    written(shape, |target| decoder.decode_into(&request, target))
                });
                // Storage for a request that the general path refuses.
                let Some(shape) = shape.ok().or_else(|| {
                    general_shape(
                        &decoder,
                        &PartialDecodeOptions::default().with_target_layout(layout),
                    )
                    .ok()
                }) else {
                    assert!(
                        decode_into_refuses(input, &options),
                        "{}",
                        place("decode_into")
                    );
                    continue;
                };
                if layout == ComponentLayout::Planar {
                    let mut workspace = Part1DecodeWorkspace::new();
                    let mut direct_served = false;
                    let direct = written(&shape, |target| {
                        let result = decode_part1_components_into_direct(
                            input,
                            &metadata,
                            target,
                            &options,
                            &mut workspace,
                        );
                        direct_served = !matches!(result, Ok(false));
                        result.map(drop)
                    });
                    if direct_served {
                        served.insert(format!("R12 {label}"));
                        served.insert(format!("R12 {}", fixture.name));
                        if let Some(difference) = outcome_difference(&direct, &general) {
                            findings.push((place("R12"), difference));
                        }
                    }
                    let components = decode_component_info(input, &options);
                    let difference = match (&components, &general) {
                        (Ok(facade), Ok(general)) => {
                            (*facade != general.component_info).then(|| {
                                Difference::Other(format!(
                                    "descriptors {facade:?}; general {:?}",
                                    general.component_info
                                ))
                            })
                        }
                        (Err(error), Ok(_)) => Some(Difference::Refuses(detail(error))),
                        (Ok(_), Err(error)) => Some(Difference::Serves(detail(error))),
                        (Err(_), Err(_)) => None,
                    };
                    if let Some(difference) = difference {
                        findings.push((place("decode_component_info"), difference));
                    }
                }
                let facade = written(&shape, |target| decode_into(input, target, &options));
                if let Some(difference) = outcome_difference(&facade, &general) {
                    findings.push((place("decode_into"), difference));
                }
            }
        }
    }
    let all = [
        "whole",
        "component",
        "layer-limited",
        "component-layer-limited",
    ];
    let layered = ["layer-limited", "component-layer-limited"];
    let refuses = |detail: &str| Difference::Refuses(detail.into());
    let mut expected = Vec::new();
    // Decision 10, additive success: `decode_component_info` describes only
    // the planes of whole-image requests that the general path serves, and
    // refuses these, which the general path describes.
    let descriptors = refuses(
        "native component descriptors are resolved for the general Part 1 path, native HTJ2K \
         component grids and unequal native Part 1 grids; other planes follow decode_shape",
    );
    let with_components = [
        "whole",
        "components",
        "component",
        "layer-limited",
        "component-layer-limited",
    ];
    for (fixture, labels) in [
        ("grey-u8", &all[..]),
        ("grey-u16", &all),
        ("rgb-u8-mct", &["whole"]),
        ("three-u8", &with_components),
        ("three-u8-rct", &["whole"]),
        ("grey-97", &all),
        ("three-97-l3", &with_components[1..]),
        ("p0-09-shape", &all),
        ("three-tiled", &with_components),
        ("origin", &["whole", "component"]),
        ("three-layers", &["whole", "component"]),
        ("native-multitile-jp2", &all),
        ("native-multitile", &all),
        ("native-quality-layers", &all),
        ("rct-region", &["whole"]),
    ] {
        for label in labels {
            expected.push((
                format!("{fixture} {label} Planar decode_component_info"),
                descriptors.clone(),
            ));
        }
    }
    // Decision 10, additive success, and the whole-image counterpart of
    // decision 12 (#234): R12 refuses layer-limited requests of
    // reversible-MCT inputs, and so does `decode_into` where it uses R12.
    let mct = refuses(
        "selective reversible MCT regions require full resolution and all declared quality layers",
    );
    for (fixture, items) in [
        ("rgb-u8-mct", &["R12", "decode_into"][..]),
        ("three-u8-rct", &["R12", "decode_into"]),
        ("rct-region", &["R12"]),
    ] {
        for label in layered {
            for item in items {
                expected.push((format!("{fixture} {label} Planar {item}"), mct.clone()));
            }
        }
    }
    // Decision 10, additive success: on a single-tile input with a non-zero
    // image origin, R12 and `decode_into` refuse whole-image requests that
    // the general path serves.
    let origin = refuses("native multi-tile DWT2 decode requires more than one tile");
    for label in all {
        for item in ["R12", "decode_into"] {
            expected.push((format!("origin {label} Planar {item}"), origin.clone()));
        }
    }
    let interleaved_origin = refuses(
        "native inverse synthesis requires an even absolute tile-component origin at every \
         decomposed resolution",
    );
    for label in ["whole", "component"] {
        expected.push((
            format!("origin {label} Interleaved decode_into"),
            interleaved_origin.clone(),
        ));
    }
    assert_findings(findings, expected);
    for required in [
        "R12 whole",
        "R12 components",
        "R12 component",
        "R12 layer-limited",
        "R12 component-layer-limited",
        "R12 p0-09-shape",
        "R12 native-multitile",
        "R12 rct-region",
        "R12 three-tiled",
    ] {
        assert!(served.contains(required), "{required} not reached");
    }
}

/// The rendered sYCC 4:2:0 fixtures of R4: a varied 5 by 3 file, one whose
/// conversion clips, and a 129 by 65 file of two reversible decomposition
/// levels, with the windows each is decoded through.
fn rendered_fixtures() -> Vec<(&'static str, Vec<u8>, Vec<Region>)> {
    let every_window = |width: u32, height: u32| {
        let mut windows = Vec::new();
        for y in 0..height {
            for x in 0..width {
                for window_height in 1..=height - y {
                    for window_width in 1..=width - x {
                        windows.push(Region {
                            x,
                            y,
                            width: window_width,
                            height: window_height,
                        });
                    }
                }
            }
        }
        windows
    };
    let varied = core::array::from_fn::<u8, 15, _>(|index| (index * 17) as u8);
    let clipping = [
        0_u8, 32, 64, 96, 128, 160, 192, 224, 255, 1, 127, 200, 250, 80, 40,
    ];
    let mut fixtures = Vec::new();
    for (name, luma, cb, cr) in [
        (
            "varied sYCC",
            varied,
            [10_u8, 60, 110, 160, 210, 250],
            [250_u8, 200, 150, 100, 50, 0],
        ),
        (
            "clipping sYCC",
            clipping,
            [128, 0, 255, 64, 192, 128],
            [128, 255, 0, 192, 64, 128],
        ),
    ] {
        let raw = jp2::sycc_codestream(5, 3, &luma, &cb, &cr);
        fixtures.push((name, jp2::wrap_sycc_jp2(&raw, 5, 3), every_window(5, 3)));
    }
    let mut windows = grid(129, 65, 3, 3);
    windows.extend([
        Region {
            x: 65,
            y: 33,
            width: 17,
            height: 9,
        },
        Region {
            x: 127,
            y: 63,
            width: 2,
            height: 2,
        },
        Region {
            x: 0,
            y: 0,
            width: 129,
            height: 65,
        },
    ]);
    fixtures.push(("two-level sYCC", jp2::rendered_partial_fixture().0, windows));
    fixtures
}

/// The window `region` of a whole image.
fn crop(whole: &Image, region: Region) -> Image {
    let rows = |samples: &[u8], row_bytes: usize, sample_bytes: usize| {
        (region.y..region.y + region.height)
            .flat_map(|y| {
                let start = y as usize * row_bytes + region.x as usize * sample_bytes;
                samples[start..start + region.width as usize * sample_bytes].to_vec()
            })
            .collect::<Vec<_>>()
    };
    let data = match &whole.data {
        ImageData::Planes(planes) => ImageData::Planes(
            planes
                .iter()
                .zip(&whole.component_info)
                .map(|(plane, component)| {
                    let sample_bytes = component.sample_format.bytes_per_sample();
                    rows(plane, component.width as usize * sample_bytes, sample_bytes)
                })
                .collect(),
        ),
        ImageData::Interleaved(samples) => {
            let sample_bytes =
                usize::from(whole.info.components) * whole.info.sample_format.bytes_per_sample();
            ImageData::Interleaved(rows(
                samples,
                whole.info.width as usize * sample_bytes,
                sample_bytes,
            ))
        }
    };
    let mut info = whole.info.clone();
    info.width = region.width;
    info.height = region.height;
    Image {
        info,
        component_info: whole
            .component_info
            .iter()
            .map(|component| ComponentInfo {
                x_origin: region.x,
                y_origin: region.y,
                width: region.width,
                height: region.height,
                ..component.clone()
            })
            .collect(),
        data,
    }
}

/// R4: each window of the bounded rendered sYCC 4:2:0 route, owned,
/// described and written into caller-owned storage, in both layouts, is the
/// same window of the general presentation of the whole image.
#[test]
fn rendered_sycc_windows_equal_windows_of_the_general_presentation() {
    let mut findings = Vec::new();
    let mut windows = 0;
    for (name, input, regions) in rendered_fixtures() {
        for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
            let whole = decode_general_presentation(
                &input,
                &DecodeOptions::default()
                    .with_mode(DecodeMode::Rendered)
                    .with_target_layout(layout),
            )
            .unwrap();
            for region in &regions {
                let place = format!("{name} {region:?} {layout:?}");
                let request = PartialDecodeOptions::default()
                    .with_region(Some(*region))
                    .with_target_layout(layout);
                let general = crop(&whole, *region);
                let owned = decode_rendered_partial(&input, &request);
                if let Some(difference) = outcome_difference(&owned, &Ok(general.clone())) {
                    findings.push((format!("{place} owned"), difference));
                }
                match decode_rendered_partial_info(&input, &request) {
                    Ok(info) => {
                        if let Some(difference) = info_difference(&info, &general.info) {
                            findings.push((format!("{place} info"), difference));
                        }
                    }
                    Err(error) => findings
                        .push((format!("{place} info"), Difference::Refuses(detail(&error)))),
                }
                let shape = (general.info.clone(), general.component_info.clone());
                let into = written(&shape, |target| {
                    decode_rendered_partial_into(&input, target, &request)
                });
                if let Some(difference) = outcome_difference(&into, &Ok(general)) {
                    findings.push((format!("{place} into"), difference));
                }
                windows += 1;
            }
        }
    }
    assert_eq!(findings, []);
    assert_eq!(windows, 384);
}

/// R4's refusals beside its windows: the codestream domain, a reduced
/// resolution and an irreversible sYCC 4:2:0 file. The general presentation
/// renders the irreversible file's whole image, so R4's refusal of its
/// windows becomes success when a window of the general presentation serves
/// it (decision 10, additive success). The general presentation has no
/// codestream-domain or reduced form to compare with.
#[test]
fn rendered_sycc_refusals_beside_the_windows() {
    let (input, _) = jp2::rendered_partial_fixture();
    let window = Some(Region {
        x: 3,
        y: 2,
        width: 9,
        height: 7,
    });
    let refused = |input: &[u8], request: &PartialDecodeOptions| {
        let owned = decode_rendered_partial(input, request).unwrap_err();
        let info = decode_rendered_partial_info(input, request).unwrap_err();
        assert_eq!(detail(&owned), detail(&info));
        detail(&owned)
    };
    let base = PartialDecodeOptions::default().with_region(window);
    assert_eq!(
        refused(
            &input,
            &base
                .clone()
                .with_component_domain(ComponentDomain::Codestream)
        ),
        "rendered output has no codestream-domain form"
    );
    assert_eq!(
        refused(
            &input,
            &base
                .clone()
                .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 }),
        ),
        "rendered partial sYCC decode supports full resolution only"
    );
    let mut spec = SyntheticSpec::new(33, 18);
    spec.sampling = vec![(1, 1), (2, 2), (2, 2)];
    spec.decomposition_levels = 2;
    spec.irreversible = true;
    let components = (0..3_u32)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index as usize);
            synthetic_component(8, false, width, height, 91 + index)
        })
        .collect::<Vec<_>>();
    let mut irreversible = jp2::wrap_jp2(&encode(&spec, &components), 33, 18, 3, 7, None);
    jp2::set_first_colour(&mut irreversible, 1, Some(18));
    assert_eq!(
        refused(&irreversible, &base),
        "rendered partial decode requires reversible 5/3 coding"
    );
    assert!(
        decode_general_presentation(
            &irreversible,
            &DecodeOptions::default().with_mode(DecodeMode::Rendered)
        )
        .is_ok()
    );
}

/// The realistic inputs of the bit-identity probe, relative to the root of
/// the local approved test-data artefact store: a RarePlanes scene in four
/// sample forms and two code-block styles, a second scene and Part 4
/// Profile 0 point P0.09.
pub(super) const PROBE_INPUTS: [&str; 11] = [
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-MS16-style0.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-MS16-style1.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-PAN16-style0.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-PAN16-style1.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB16-style0.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB16-style1.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB8-style0.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-development-v1/streams/94_104001000B823500-RGB8-style1.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-regression-v1/streams/105_104001002F92BB00-RGB8-style0.j2k",
    "rareplanes-expanded-v1/real-scene-viewing-classic-regression-v1/streams/105_104001002F92BB00-RGB8-style1.j2k",
    "jpeg-2000/conformance/15444-4-2024-ed4/files/codestreams_profile0/p0_09.j2k",
];

/// The probe's requests of an image: the whole image, windows of a 3 by 2
/// grid, an interior and an edge window, one sample, a component window,
/// reduced resolutions and a layer limit.
pub(super) fn probe_requests(
    width: u32,
    height: u32,
    components: u16,
) -> Vec<(String, PartialDecodeOptions)> {
    let base = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    let interior = region(
        width / 3,
        height / 4,
        (width / 3).max(1),
        (height / 3).max(1),
    );
    let edge = region(
        width - (width / 7).max(1),
        height - (height / 5).max(1),
        (width / 7).max(1),
        (height / 5).max(1),
    );
    let reduced = |levels| ResolutionLevel::Reduced {
        discard_levels: levels,
    };
    let mut requests = vec![
        ("whole".to_string(), base.clone()),
        ("interior".into(), base.clone().with_region(interior)),
        ("edge".into(), base.clone().with_region(edge)),
        (
            "one-sample".into(),
            base.clone()
                .with_region(region(width / 2, height / 2, 1, 1)),
        ),
        (
            "component-interior".into(),
            base.clone()
                .with_region(interior)
                .with_components(ComponentSelection::Indices(vec![components - 1])),
        ),
        ("reduced".into(), base.clone().with_resolution(reduced(1))),
        (
            "reduced-interior".into(),
            base.clone()
                .with_region(interior)
                .with_resolution(reduced(1)),
        ),
        (
            "reduced-two-interior".into(),
            base.clone()
                .with_region(interior)
                .with_resolution(reduced(2)),
        ),
        (
            "layer-limited-interior".into(),
            base.clone()
                .with_region(interior)
                .with_max_quality_layers(Some(1)),
        ),
    ];
    for (index, window) in grid(width, height, 3, 2).into_iter().enumerate() {
        requests.push((
            format!("grid-{index}"),
            base.clone().with_region(Some(window)),
        ));
    }
    requests
}

/// A JSON string literal.
pub(super) fn json_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            character if character.is_control() => {
                quoted.push_str(&format!("\\u{:04x}", u32::from(character)));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

/// The lowercase hexadecimal SHA-256 digest of `bytes`.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One endpoint's verdict on one input: the requests it served, those it
/// declined that the general path serves, whether every served answer's
/// samples were bit-identical to the general path's, and the other
/// differences, and the work-counter differences, by request.
#[derive(Default)]
struct ProbeVerdict {
    served: usize,
    declined: Vec<String>,
    samples_identical: bool,
    differences: Vec<String>,
    work: Vec<String>,
}

impl ProbeVerdict {
    fn new() -> Self {
        Self {
            samples_identical: true,
            ..Self::default()
        }
    }

    fn note(&mut self, label: &str, difference: Difference) {
        match difference {
            Difference::RouteWindows | Difference::GeneralWindows | Difference::CodeBlocks => {
                self.work.push(format!("{label}: {difference:?}"));
            }
            difference => {
                if difference == Difference::Other("samples differ".into()) {
                    self.samples_identical = false;
                }
                self.differences.push(format!("{label}: {difference:?}"));
            }
        }
    }

    fn print(&self, endpoint: &str, path: &str, digest: &str, size: (u32, u32, u16)) {
        let verdict = if self.served == 0 {
            "not-served"
        } else if self.samples_identical && self.differences.is_empty() {
            "bit-identical"
        } else if self.samples_identical {
            "samples-bit-identical"
        } else {
            "samples-differ"
        };
        let list = |items: &[String]| {
            items
                .iter()
                .map(|item| json_string(item))
                .collect::<Vec<_>>()
                .join(",")
        };
        println!(
            "{{\"endpoint\":{},\"path\":{},\"sha256\":\"{digest}\",\"width\":{},\"height\":{},\"components\":{},\"served\":{},\"verdict\":\"{verdict}\",\"declined\":[{}],\"differences\":[{}],\"work\":[{}]}}",
            json_string(endpoint),
            json_string(path),
            size.0,
            size.1,
            size.2,
            self.served,
            list(&self.declined),
            list(&self.differences),
            list(&self.work),
        );
    }
}

/// The local, read-only realistic-input bit-identity probe of R20, R12 and
/// R23. It reads each input of `PROBE_INPUTS` under the artefact root that
/// `EMUELLA_PREPARED_FAMILY_PROBE_ROOT` names into memory, decodes it by
/// each route and by the general path, writes nothing and prints one JSON
/// line per input and endpoint carrying only the input's identity and size,
/// the number of requests served, the verdict, and the requests declined
/// and the kinds of difference by request. R4 has no
/// realistic input in the approved stores; the C ABI decoder's probe is in
/// `emuella-j2k-capi`. The probe fails if any served answer's samples
/// differ from the general path's.
#[test]
#[ignore = "reads the local approved stores named by EMUELLA_PREPARED_FAMILY_PROBE_ROOT"]
fn realistic_input_bit_identity_probe() {
    let root = std::path::PathBuf::from(
        std::env::var_os("EMUELLA_PREPARED_FAMILY_PROBE_ROOT")
            .expect("EMUELLA_PREPARED_FAMILY_PROBE_ROOT names the artefact root"),
    );
    let mut differing = Vec::new();
    for path in PROBE_INPUTS {
        let input = std::fs::read(root.join(path)).unwrap();
        let digest = sha256_hex(&input);
        let decoder = source_decoder(&input);
        let whole = decoder.info(&PartialDecodeOptions::default()).unwrap();
        let size = (whole.width, whole.height, whole.components);
        let index = Part1SourceIndex::new(SliceSource::new(&input)).unwrap();
        let source = SliceSource::new(input.as_slice());
        let mut r20 = ProbeVerdict::new();
        let mut r23 = [
            ("R23 prepare_part1_decode", false, ProbeVerdict::new()),
            (
                "R23 prepare_part1_decode_from_source",
                true,
                ProbeVerdict::new(),
            ),
            ("R23 Part1SourceIndex::prepare", true, ProbeVerdict::new()),
        ];
        for (label, request) in probe_requests(whole.width, whole.height, whole.components) {
            let general = decoder.decode(&request);
            match decode_partial_with_route(&input, &request) {
                Ok((image, DecodeRoute::Part1Selective)) => {
                    r20.served += 1;
                    if let Some(difference) = outcome_difference(&Ok(image), &general) {
                        r20.note(&label, difference);
                    }
                }
                Err(_) if general.is_ok() => r20.declined.push(label.clone()),
                _ => {}
            }
            let indices = match &request.components {
                ComponentSelection::All => (0..whole.components).collect(),
                ComponentSelection::Indices(indices) => indices.clone(),
            };
            let source_request =
                source_request(whole.width, whole.height, &request, &indices).unwrap();
            let prepared = [
                prepare_part1_decode(&input, &request),
                prepare_part1_decode_from_source(&source, source_request),
                index.prepare(source_request),
            ];
            for ((_, source_backed, verdict), prepared) in r23.iter_mut().zip(prepared) {
                match prepared {
                    Ok(prepared) => {
                        verdict.served += 1;
                        let mut found = Vec::new();
                        compare_prepared_item(
                            &prepared,
                            *source_backed,
                            &decoder,
                            &request,
                            |difference| {
                                found.push(difference);
                            },
                        );
                        for difference in found {
                            verdict.note(&label, difference);
                        }
                    }
                    Err(_) if general.is_ok() => verdict.declined.push(label.clone()),
                    Err(_) => {}
                }
            }
        }
        // R12: whole-image planar writes, against the general direct write.
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        let mut r12 = ProbeVerdict::new();
        let last = whole.components - 1;
        for (label, components, layers) in [
            ("whole", ComponentSelection::All, None),
            ("component", ComponentSelection::Indices(vec![last]), None),
            ("layer-limited", ComponentSelection::All, Some(1)),
        ] {
            let request = PartialDecodeOptions::default()
                .with_target_layout(ComponentLayout::Planar)
                .with_components(components.clone())
                .with_max_quality_layers(layers);
            let options = DecodeOptions::default()
                .with_mode(DecodeMode::Components)
                .with_target_layout(ComponentLayout::Planar)
                .with_requested_components(components)
                .with_max_quality_layers(layers);
            let Ok(shape) = general_shape(&decoder, &request) else {
                continue;
            };
            let general = written(&shape, |target| decoder.decode_into(&request, target));
            let mut workspace = Part1DecodeWorkspace::new();
            let mut served = false;
            let direct = written(&shape, |target| {
                let result = decode_part1_components_into_direct(
                    &input,
                    &metadata,
                    target,
                    &options,
                    &mut workspace,
                );
                served = !matches!(result, Ok(false));
                result.map(drop)
            });
            if served {
                r12.served += 1;
                if let Some(difference) = outcome_difference(&direct, &general) {
                    r12.note(label, difference);
                }
            }
        }
        for (endpoint, verdict) in std::iter::once(("R20", &r20))
            .chain(std::iter::once(("R12", &r12)))
            .chain(
                r23.iter()
                    .map(|(endpoint, _, verdict)| (*endpoint, verdict)),
            )
        {
            verdict.print(endpoint, path, &digest, size);
            if !verdict.samples_identical {
                differing.push(format!("{endpoint} {path}"));
            }
        }
    }
    assert!(differing.is_empty(), "{differing:#?}");
}
