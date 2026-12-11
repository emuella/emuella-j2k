//! Parity of the owned baseline route R11 (`owned-baseline`) with the general
//! path, ahead of its retirement.
//!
//! Every profile that `codestream::is_owned_baseline_profile` admits is
//! reached by a fixture here, and every full-decode request form that R11
//! serves is decoded both as the dispatch does today and with R11 removed
//! from the established routes, which is the general path's answer to the
//! same request. The comparisons cover samples, `ImageInfo`, component
//! descriptors, caller-owned writes, refusals and work counters, and the
//! region-selected and reduced forms that the selective route reaches
//! through R11's admission. Each difference is asserted exactly with the
//! settled decision that covers it. No product behaviour changes here.

use super::prepared_family_parity_tests::{
    Difference, PROBE_INPUTS, codestream_of, detail, json_string, outcome_difference, sha256_hex,
    source_decoder, work_difference,
};
use super::*;
use codestream::owned_baseline_profiles::{OWNED_BASELINE_PROFILES, owned_baseline_profiles};
use std::collections::{BTreeMap, BTreeSet};

const SENTINEL: u8 = 0x5a;
const PADDING: usize = 5;

/// One observed difference: where (fixture, request, layout, endpoint) and
/// what.
type Finding = (String, Difference);

/// `decode_component_info`'s refusal of a planar component request whose
/// full decode R11 takes on equal component grids.
const DESCRIPTOR_REFUSAL: &str = "native component descriptors are resolved for the general Part 1 path, native HTJ2K component grids and unequal native Part 1 grids; other planes follow decode_shape";
/// The direct planar write's refusal of a layer-limited reversible-MCT
/// request (emuella-j2k#234).
const MCT_LAYER_REFUSAL: &str =
    "selective reversible MCT regions require full resolution and all declared quality layers";
/// The owned engine's refusal of an odd absolute tile-component origin.
const ODD_ORIGIN_REFUSAL: &str = "native inverse synthesis requires an even absolute tile-component origin at every decomposed resolution";
/// The direct planar write's refusal of a single-tile codestream with an
/// odd origin.
const ONE_TILE_REFUSAL: &str = "native multi-tile DWT2 decode requires more than one tile";
/// `decode_into`'s refusal of a rendered request that only the general
/// presentation serves.
const PROFILE_SUBSET_REFUSAL: &str =
    "codestream is outside the profile-scoped native Part 1 decode subset";

fn pattern(count: usize, seed: usize) -> Vec<u8> {
    (0..count)
        .map(|index| ((index * 37 + index / 7 * 11 + seed * 13) % 251) as u8)
        .collect()
}

/// Little-endian 16-bit samples of at most 14 significant bits.
fn pattern_u16(count: usize, seed: usize) -> Vec<u8> {
    pattern(count * 2, seed)
        .chunks(2)
        .flat_map(|pair| [pair[0], pair[1] & 0x3f])
        .collect()
}

/// The P4 fixtures, which include the authored multitile, multi-component,
/// quality-layer, sampled and 9-7 shapes, and encodings of each owned
/// profile: grey and RGB, 8 and 16 bits, zero to two decomposition levels,
/// single and multiple tiles, two and four components, sampled components,
/// precincts, an image origin, and the public encoder's raw and JP2 output.
fn fixtures() -> Vec<(String, Vec<u8>)> {
    let mut fixtures = super::prepared_family_parity_tests::fixtures()
        .into_iter()
        .map(|fixture| (fixture.name.to_string(), fixture.bytes))
        .collect::<Vec<_>>();
    let (width, height) = (61_u32, 47_u32);
    let (w, h) = (width as usize, height as usize);
    let grey8 = pattern(w * h, 1);
    let grey16 = pattern_u16(w * h, 2);
    let rgb8 = pattern(w * h * 3, 3);
    let rgb16 = pattern_u16(w * h * 3, 4);
    let g8 = codestream::GrayscaleU8Encode {
        width,
        height,
        samples: &grey8,
        stride_bytes: w,
    };
    let g16 = codestream::GrayscaleU16LeEncode {
        width,
        height,
        samples: &grey16,
        stride_bytes: w * 2,
    };
    let c8 = codestream::RgbU8Encode {
        width,
        height,
        samples: &rgb8,
        stride_bytes: w * 3,
    };
    let c16 = codestream::RgbU16LeEncode {
        width,
        height,
        samples: &rgb16,
        stride_bytes: w * 6,
    };
    let tile = codestream::TileSize {
        width: 32,
        height: 32,
    };
    let planes = (0..4)
        .map(|seed| pattern(w * h, seed + 5))
        .collect::<Vec<_>>();
    let plane_refs = planes.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let half = pattern(w.div_ceil(2) * h, 9);
    let quarter = pattern(w.div_ceil(2) * h.div_ceil(2), 10);
    let sampled = [
        codestream::SubsampledU8TestComponent {
            horizontal_separation: 1,
            vertical_separation: 1,
            samples: &grey8,
        },
        codestream::SubsampledU8TestComponent {
            horizontal_separation: 2,
            vertical_separation: 1,
            samples: &half,
        },
        codestream::SubsampledU8TestComponent {
            horizontal_separation: 2,
            vertical_separation: 2,
            samples: &quarter,
        },
    ];
    let square = pattern(128 * 128, 11);
    let wide = pattern(256 * 192, 12);
    let encoded = [
        ("grey-u8-l0", codestream::encode_grayscale_u8_no_decomp(g8)),
        ("grey-u8-l1", codestream::encode_grayscale_u8_one_decomp(g8)),
        ("grey-u8-l2", codestream::encode_grayscale_u8_two_decomp(g8)),
        (
            "grey-u8-l2-tiles",
            codestream::encode_grayscale_u8_two_decomp_multitile(g8, tile),
        ),
        (
            "grey-u8-l2-tiles-origin",
            codestream::encode_grayscale_u8_two_decomp_multitile_test_fixture(
                g8,
                codestream::NativeMultitileTestGeometry {
                    image_origin_x: 4,
                    image_origin_y: 8,
                    tile_origin_x: 0,
                    tile_origin_y: 0,
                    tile_width: 24,
                    tile_height: 20,
                },
            ),
        ),
        (
            "grey-u16-l0",
            codestream::encode_grayscale_u16_le_no_decomp(g16),
        ),
        (
            "grey-u16-l1",
            codestream::encode_grayscale_u16_le_one_decomp(g16),
        ),
        (
            "grey-u16-l2",
            codestream::encode_grayscale_u16_le_two_decomp(g16),
        ),
        (
            "grey-u16-l2-tiles",
            codestream::encode_grayscale_u16_le_two_decomp_multitile(g16, tile),
        ),
        (
            "grey-u14-l1",
            codestream::encode_grayscale_u16_le_with_precision(g16, 14, 1, None),
        ),
        ("rgb-u8-l0", codestream::encode_rgb_u8_no_decomp(c8)),
        ("rgb-u8-l1", codestream::encode_rgb_u8_one_decomp(c8)),
        ("rgb-u8-l2", codestream::encode_rgb_u8_two_decomp(c8)),
        (
            "rgb-u8-l2-tiles",
            codestream::encode_rgb_u8_two_decomp_multitile(c8, tile),
        ),
        ("rgb-u16-l0", codestream::encode_rgb_u16_le_no_decomp(c16)),
        ("rgb-u16-l1", codestream::encode_rgb_u16_le_one_decomp(c16)),
        ("rgb-u16-l2", codestream::encode_rgb_u16_le_two_decomp(c16)),
        (
            "rgb-u16-l2-tiles",
            codestream::encode_rgb_u16_le_two_decomp_multitile(c16, tile),
        ),
        (
            "two-u8-l0",
            codestream::encode_planar_u8_no_decomp_test_fixture(width, height, &plane_refs[..2]),
        ),
        (
            "four-u8-l0",
            codestream::encode_planar_u8_no_decomp_test_fixture(width, height, &plane_refs),
        ),
        (
            "sampled-l0",
            codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(width, height, &sampled),
        ),
        (
            "sampled-l1",
            codestream::encode_planar_u8_subsampled_one_decomp_test_fixture(
                width, height, &sampled,
            ),
        ),
        (
            "sampled-l2",
            codestream::encode_planar_u8_subsampled_two_decomp_test_fixture(
                width, height, &sampled,
            ),
        ),
        (
            "cprl-precincts",
            codestream::encode_grayscale_u8_cprl_precinct_test_fixture(
                codestream::GrayscaleU8Encode {
                    width: 128,
                    height: 128,
                    samples: &square,
                    stride_bytes: 128,
                },
            ),
        ),
        (
            "cprl-precincts-l1",
            codestream::encode_grayscale_u8_one_decomp_cprl_precinct_test_fixture(
                codestream::GrayscaleU8Encode {
                    width: 256,
                    height: 192,
                    samples: &wide,
                    stride_bytes: 256,
                },
            ),
        ),
    ];
    for (name, bytes) in encoded {
        fixtures.push((
            name.to_string(),
            bytes.unwrap_or_else(|error| panic!("{name}: {error:?}")),
        ));
    }
    // The public encoder, raw and wrapped, reversible and irreversible.
    for (components, format, samples) in [
        (1_u16, SampleFormat::U8, &grey8),
        (1, SampleFormat::U16_LE, &grey16),
        (3, SampleFormat::U8, &rgb8),
        (3, SampleFormat::U16_LE, &rgb16),
    ] {
        let info = ImageInfo::new(
            width,
            height,
            components,
            format,
            if components == 1 {
                ColorModel::Grayscale
            } else {
                ColorModel::Rgb
            },
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let bits = format.bytes_per_sample() * 8;
        for (suffix, options) in [
            ("l0", EncodeOptions::default().with_decomposition_levels(0)),
            ("l2", EncodeOptions::default().with_decomposition_levels(2)),
            (
                "l0-jp2",
                EncodeOptions::default()
                    .with_decomposition_levels(0)
                    .with_format(OutputFormat::Jp2),
            ),
            (
                "l2-jp2",
                EncodeOptions::default()
                    .with_decomposition_levels(2)
                    .with_format(OutputFormat::Jp2),
            ),
            (
                "97",
                EncodeOptions::default()
                    .with_quality(EncodeQuality::TargetRate {
                        bits_per_pixel: 2.0,
                    })
                    .with_transform(WaveletTransform::Irreversible97)
                    .with_decomposition_levels(2),
            ),
        ] {
            let name = format!("encode-{components}x{bits}-{suffix}");
            let view = ImageView::Interleaved {
                info: &info,
                samples,
                stride_bytes: w * usize::from(components) * format.bytes_per_sample(),
            };
            let bytes =
                super::encode(view, &options).unwrap_or_else(|error| panic!("{name}: {error:?}"));
            fixtures.push((name, bytes));
        }
    }
    fixtures
}

fn component_count(input: &[u8]) -> u16 {
    codestream::parse(codestream_of(input))
        .unwrap()
        .siz
        .component_count()
}

/// The full-decode request forms, for an input of `components`: rendered,
/// whole, explicit and reordered component selections, layer limits, and
/// requests that every path refuses. Each runs in both layouts.
fn requests(components: u16) -> Vec<(&'static str, DecodeOptions)> {
    let last = components - 1;
    let base = DecodeOptions::default().with_mode(DecodeMode::Components);
    let mut requests = vec![
        (
            "rendered",
            DecodeOptions::default().with_mode(DecodeMode::Rendered),
        ),
        ("whole", base.clone()),
        (
            "identity",
            base.clone()
                .with_requested_components(ComponentSelection::Indices((0..components).collect())),
        ),
        (
            "component",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![last])),
        ),
        (
            "layer-limited",
            base.clone().with_max_quality_layers(Some(1)),
        ),
        (
            "all-layers",
            base.clone().with_max_quality_layers(Some(u16::MAX)),
        ),
        (
            "component-layer-limited",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![last]))
                .with_max_quality_layers(Some(1)),
        ),
        ("zero-layers", base.clone().with_max_quality_layers(Some(0))),
        (
            "component-outside",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![components])),
        ),
        (
            "rendered-component",
            DecodeOptions::default()
                .with_mode(DecodeMode::Rendered)
                .with_requested_components(ComponentSelection::Indices(vec![0])),
        ),
    ];
    if components > 1 {
        requests.push((
            "components",
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![last, 0])),
        ));
        requests.push((
            "duplicate",
            base.with_requested_components(ComponentSelection::Indices(vec![0, 0])),
        ));
    }
    requests
}

/// The full decode with R11 removed from the established routes, which is
/// the general path's answer to the request: every other step, and both
/// refusal fallbacks, are those that [`decode_with_route`] takes.
fn without_owned_baseline(input: &[u8], options: &DecodeOptions) -> Result<(Image, DecodeRoute)> {
    let (metadata, mut general, layer_limit) = inspect_full_decode(input, options)?;
    if layer_limit {
        return decode_general_part1(input, &metadata, options, &mut general)?
            .map(|image| (image, DecodeRoute::GeneralPart1))
            .ok_or_else(|| J2kError::InternalInvariant {
                message: "the general Part 1 path refused an admitted quality-layer request".into(),
            });
    }
    let native_htj2k = htj2k_kept_on_native_routes(&metadata, &general);
    let routed = (|| {
        jp2_presentation::hand_off_to_general_presentation(input, &metadata, options)?;
        reject_unsupported_rendered_projection(input, &metadata, options)?;
        reject_unsupported_part1_rendered_sampling(input, &metadata, options)?;
        if let Some(routed) = decode_algorithmic_htj2k(input, &metadata, options, &general)? {
            return Ok(routed);
        }
        if let Some(image) = part1_component_zero::decode(input, &metadata, options)? {
            return Ok((image, DecodeRoute::GeneralPart1DomainAdapter));
        }
        decode_general_route(input, &metadata, options, &mut general)
    })();
    match routed {
        Err(refusal) if general_presentation_fallback(&refusal, options) => {
            match general_presentation::for_request(input, &metadata, options, general)? {
                Some(plan) => plan
                    .decode(options)
                    .map(|image| (image, DecodeRoute::GeneralPart1)),
                None => Err(refusal),
            }
        }
        Err(refusal) if native_htj2k => {
            match htj2k_component_request_fallback(input, &metadata, options, &general, &refusal)? {
                Some(mut general) => decode_general_part1(input, &metadata, options, &mut general)?
                    .map(|image| (image, DecodeRoute::GeneralPart1))
                    .ok_or(refusal),
                None => Err(refusal),
            }
        }
        result => result,
    }
}

/// The planes of caller-owned planar storage for `image`.
fn planes_of(image: &Image) -> Vec<(u32, u32, SampleFormat)> {
    if image.component_info.is_empty() {
        let info = &image.info;
        vec![(info.width, info.height, info.sample_format); usize::from(info.components)]
    } else {
        image
            .component_info
            .iter()
            .map(|component| (component.width, component.height, component.sample_format))
            .collect()
    }
}

/// Caller-owned output written by `decode` into padded storage shaped as
/// `info` and, for planar output, `planes`, filled with a sentinel: the
/// samples without the padding and whether the padding was left alone, or
/// the refusal and whether every byte was left alone.
fn write_padded(
    info: &ImageInfo,
    planes: &[(u32, u32, SampleFormat)],
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> (Result<ImageData>, bool) {
    let rows = match info.layout {
        ComponentLayout::Planar => planes
            .iter()
            .map(|(width, height, format)| (*width as usize * format.bytes_per_sample(), *height))
            .collect::<Vec<_>>(),
        ComponentLayout::Interleaved => vec![(
            info.width as usize
                * usize::from(info.components)
                * info.sample_format.bytes_per_sample(),
            info.height,
        )],
    };
    let mut buffers = rows
        .iter()
        .map(|(row, height)| vec![SENTINEL; (row + PADDING) * *height as usize])
        .collect::<Vec<_>>();
    let result = match info.layout {
        ComponentLayout::Planar => {
            let mut views = buffers
                .iter_mut()
                .zip(planes.iter().zip(&rows))
                .map(|(buffer, ((width, height, format), (row, _)))| {
                    PlaneMut::new(buffer, *width, *height, row + PADDING, *format).unwrap()
                })
                .collect::<Vec<_>>();
            decode(&mut ImageViewMut::Planar {
                info,
                planes: &mut views,
            })
        }
        ComponentLayout::Interleaved => decode(&mut ImageViewMut::Interleaved {
            info,
            samples: &mut buffers[0],
            stride_bytes: rows[0].0 + PADDING,
        }),
    };
    match result {
        Ok(()) => {
            let mut untouched = true;
            let mut data = buffers
                .iter()
                .zip(&rows)
                .map(|(buffer, (row, _))| {
                    let mut plane = Vec::new();
                    for chunk in buffer.chunks(row + PADDING) {
                        plane.extend_from_slice(&chunk[..*row]);
                        untouched &= chunk[*row..].iter().all(|byte| *byte == SENTINEL);
                    }
                    plane
                })
                .collect::<Vec<_>>();
            (
                Ok(match info.layout {
                    ComponentLayout::Planar => ImageData::Planes(data),
                    ComponentLayout::Interleaved => ImageData::Interleaved(data.remove(0)),
                }),
                untouched,
            )
        }
        Err(error) => (
            Err(error),
            buffers
                .iter()
                .all(|buffer| buffer.iter().all(|byte| *byte == SENTINEL)),
        ),
    }
}

/// Today's `decode_into` answer, into storage that the general path's image
/// describes, against that image: `None` when it writes the same samples.
/// Padding is never written, nor is any byte of a refused target.
fn decode_into_difference(
    input: &[u8],
    options: &DecodeOptions,
    general: &Image,
    place: &str,
) -> Option<Difference> {
    let (written, untouched) = write_padded(&general.info, &planes_of(general), |target| {
        decode_into(input, target, options)
    });
    assert!(untouched, "{place}: bytes outside the written samples");
    match written {
        Ok(data) => (data != general.data).then(|| Difference::Other("samples differ".into())),
        Err(error) => Some(Difference::Refuses(detail(&error))),
    }
}

fn shape_difference(shape: &DecodeShape, info: &ImageInfo) -> Option<Difference> {
    let described = (
        shape.width,
        shape.height,
        shape.output_components,
        shape.sample_format,
        shape.layout,
    );
    let general = (
        info.width,
        info.height,
        info.components,
        info.sample_format,
        info.layout,
    );
    if described != general {
        return Some(Difference::Other(format!(
            "shape {described:?}; general {general:?}"
        )));
    }
    (shape.color_model != info.color_model).then(|| {
        Difference::ColourModel(
            format!("{:?}", shape.color_model),
            format!("{:?}", info.color_model),
        )
    })
}

/// What the full-decode comparison found.
#[derive(Default)]
struct Survey {
    /// Every owned profile reached by a fixture on which R11 serves.
    profiles: BTreeSet<&'static str>,
    /// Request kinds and layouts that R11 served.
    forms: BTreeSet<String>,
    /// Fixture and request of every planar request that R11 takes: served,
    /// or refused where the general path serves.
    planar_taken: BTreeSet<(String, &'static str)>,
    findings: BTreeSet<Finding>,
}

impl Survey {
    fn note(&mut self, place: String, difference: Option<Difference>) {
        if let Some(difference) = difference {
            self.findings.insert((place, difference));
        }
    }
}

/// Compare every request form on one fixture.
fn survey_fixture(name: &str, input: &[u8], survey: &mut Survey) {
    let profiles = owned_baseline_profiles(codestream_of(input));
    assert_eq!(
        !profiles.is_empty(),
        codestream::is_owned_baseline_profile(codestream_of(input)),
        "{name}"
    );
    let mut served = false;
    for (label, options) in requests(component_count(input)) {
        for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
            let options = options.clone().with_target_layout(layout);
            let place = |what: &str| format!("{name} {label} {layout:?} {what}");
            let routed = decode_with_route(input, &options);
            let general = without_owned_baseline(input, &options);
            let owned = match &routed {
                Ok((_, DecodeRoute::OwnedBaseline)) => {
                    served = true;
                    survey.forms.insert(format!("{label} {layout:?}"));
                    assert!(
                        matches!(general, Ok((_, DecodeRoute::GeneralPart1)) | Err(_)),
                        "{}",
                        place("general route")
                    );
                    true
                }
                // Requests that R11 declines keep their route and answer.
                Ok(declined) => {
                    assert_eq!(
                        Some(declined),
                        general.as_ref().ok(),
                        "{}",
                        place("declined")
                    );
                    false
                }
                // R11 refuses a request that the general path serves.
                Err(_) => general.is_ok(),
            };
            if owned {
                assert!(!profiles.is_empty(), "{}", place("admission"));
                if layout == ComponentLayout::Planar {
                    survey.planar_taken.insert((name.to_string(), label));
                }
            }
            let routed = routed.map(|(image, _)| image);
            let general = general.map(|(image, _)| image);
            assert_eq!(decode(input, &options), routed, "{}", place("decode"));
            survey.note(place("decode"), outcome_difference(&routed, &general));
            let Ok(general) = &general else {
                // Caller-owned output of a refused request is refused
                // without a write.
                let info = ImageInfo {
                    width: 1,
                    height: 1,
                    components: 1,
                    sample_format: SampleFormat::U8,
                    color_model: ColorModel::Unknown,
                    layout,
                };
                let (written, untouched) =
                    write_padded(&info, &[(1, 1, SampleFormat::U8)], |target| {
                        decode_into(input, target, &options)
                    });
                assert!(
                    written.is_err() && untouched,
                    "{}",
                    place("refused decode_into")
                );
                continue;
            };
            survey.note(
                place("decode_shape"),
                match decode_shape(input, &options) {
                    Ok(shape) => shape_difference(&shape, &general.info),
                    Err(error) => Some(Difference::Refuses(detail(&error))),
                },
            );
            if options.mode == DecodeMode::Components && layout == ComponentLayout::Planar {
                survey.note(
                    place("decode_component_info"),
                    match decode_component_info(input, &options) {
                        Ok(descriptors) => (descriptors != general.component_info).then(|| {
                            Difference::Other(format!(
                                "descriptors {descriptors:?}; general {:?}",
                                general.component_info
                            ))
                        }),
                        Err(error) => Some(Difference::Refuses(detail(&error))),
                    },
                );
                // The descriptors that the general path's description
                // resolves are those of its image.
                assert_eq!(
                    part1_component_info(codestream_of(input), &options.requested_components, None)
                        .as_ref(),
                    Ok(&general.component_info),
                    "{}",
                    place("general descriptors")
                );
            }
            survey.note(
                place("decode_into"),
                decode_into_difference(input, &options, general, &place("decode_into")),
            );
        }
    }
    if served {
        survey.profiles.extend(profiles);
    }
}

/// A group of expected findings and the settled decision that covers them,
/// or `None` where none does.
struct Covered {
    decision: Option<u8>,
    endpoint: &'static str,
    fixtures: Vec<String>,
    requests: Vec<&'static str>,
    layouts: &'static [ComponentLayout],
    difference: Difference,
}

const BOTH: &[ComponentLayout] = &[ComponentLayout::Planar, ComponentLayout::Interleaved];
const PLANAR: &[ComponentLayout] = &[ComponentLayout::Planar];
const INTERLEAVED: &[ComponentLayout] = &[ComponentLayout::Interleaved];

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

/// Every difference between today's answers and the general path's on the
/// full-decode fixtures. Each is a refusal today of a request that the
/// general path serves, so retiring R11 can only add success.
fn expected_findings(planar_taken: &BTreeSet<(String, &'static str)>) -> Vec<Covered> {
    let refuses = |detail: &str| Difference::Refuses(detail.to_string());
    let mut expected = vec![
        // R11 refuses an odd image origin at a decomposed resolution, which
        // the general path decodes: decision 10, additive success.
        Covered {
            decision: Some(10),
            endpoint: "decode",
            fixtures: names(&["origin"]),
            requests: vec!["whole", "identity", "component"],
            layouts: BOTH,
            difference: refuses(ODD_ORIGIN_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoint: "decode_into",
            fixtures: names(&["origin"]),
            requests: vec!["rendered"],
            layouts: BOTH,
            difference: refuses(ODD_ORIGIN_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoint: "decode_into",
            fixtures: names(&["origin"]),
            requests: vec!["whole", "identity", "component"],
            layouts: INTERLEAVED,
            difference: refuses(ODD_ORIGIN_REFUSAL),
        },
        // The direct planar write refuses the same image.
        Covered {
            decision: Some(10),
            endpoint: "decode_into",
            fixtures: names(&["origin"]),
            requests: vec![
                "whole",
                "identity",
                "component",
                "layer-limited",
                "all-layers",
                "component-layer-limited",
            ],
            layouts: PLANAR,
            difference: refuses(ONE_TILE_REFUSAL),
        },
        // The direct planar write refuses a layer limit on reversible-MCT
        // codestreams that decode serves on the general path
        // (emuella-j2k#234): decision 12, additive success.
        Covered {
            decision: Some(12),
            endpoint: "decode_into",
            fixtures: names(&[
                "rgb-u8-mct",
                "three-u8-rct",
                "rgb-u8-l0",
                "rgb-u8-l1",
                "rgb-u8-l2",
                "rgb-u8-l2-tiles",
                "rgb-u16-l0",
                "rgb-u16-l1",
                "rgb-u16-l2",
                "rgb-u16-l2-tiles",
                "encode-3x8-l0",
                "encode-3x8-l2",
                "encode-3x8-l0-jp2",
                "encode-3x8-l2-jp2",
                "encode-3x16-l0",
                "encode-3x16-l2",
                "encode-3x16-l0-jp2",
                "encode-3x16-l2-jp2",
            ]),
            requests: vec!["layer-limited", "all-layers", "component-layer-limited"],
            layouts: PLANAR,
            difference: refuses(MCT_LAYER_REFUSAL),
        },
        // Rendered three-component codestreams without a component
        // transformation: R11 declines them, decode serves them on the
        // general presentation, and decode_into refuses. Decision 10,
        // additive success.
        Covered {
            decision: Some(10),
            endpoint: "decode_into",
            fixtures: names(&["three-u8", "three-tiled", "rct-region"]),
            requests: vec!["rendered"],
            layouts: BOTH,
            difference: refuses(PROFILE_SUBSET_REFUSAL),
        },
    ];
    // decode_component_info refuses every planar component request that R11
    // takes on equal component grids; the general path's descriptors for
    // them are checked above. Decision 10, additive success.
    for (fixture, request) in planar_taken {
        if *request != "rendered" && !fixture.starts_with("sampled") && fixture != "subsampled" {
            expected.push(Covered {
                decision: Some(10),
                endpoint: "decode_component_info",
                fixtures: vec![fixture.clone()],
                requests: vec![request],
                layouts: PLANAR,
                difference: refuses(DESCRIPTOR_REFUSAL),
            });
        }
    }
    expected
}

fn expand(expected: &[Covered]) -> BTreeSet<Finding> {
    let mut findings = BTreeSet::new();
    for covered in expected {
        assert!(
            matches!(covered.decision, None | Some(10 | 12 | 13)),
            "a settled decision of this phase"
        );
        for fixture in &covered.fixtures {
            for request in &covered.requests {
                for layout in covered.layouts {
                    assert!(
                        findings.insert((
                            format!("{fixture} {request} {layout:?} {}", covered.endpoint),
                            covered.difference.clone(),
                        )),
                        "duplicate expectation"
                    );
                }
            }
        }
    }
    findings
}

fn assert_findings(found: &BTreeSet<Finding>, expected: &BTreeSet<Finding>) {
    let uncovered = found.difference(expected).collect::<Vec<_>>();
    let missing = expected.difference(found).collect::<Vec<_>>();
    assert!(
        uncovered.is_empty() && missing.is_empty(),
        "uncovered differences {uncovered:#?}; expected but not found {missing:#?}"
    );
}

/// R11 and the general path answer every full-decode request form alike on
/// every owned profile: samples, `ImageInfo`, descriptors, caller-owned
/// writes and refusals. The only differences are refusals today of requests
/// that the general path serves, each named with its settled decision.
#[test]
fn owned_baseline_requests_equal_the_general_path() {
    let mut survey = Survey::default();
    for (name, input) in fixtures() {
        survey_fixture(&name, &input, &mut survey);
    }
    // Every admitted profile is served on some fixture.
    assert_eq!(
        survey.profiles,
        OWNED_BASELINE_PROFILES.into_iter().collect::<BTreeSet<_>>()
    );
    // Every request form that R11 serves is exercised, in both layouts.
    let forms = [
        "rendered",
        "whole",
        "identity",
        "component",
        "components",
        "layer-limited",
        "all-layers",
        "component-layer-limited",
    ]
    .into_iter()
    .flat_map(|form| [format!("{form} Planar"), format!("{form} Interleaved")])
    .collect::<BTreeSet<_>>();
    assert_eq!(survey.forms, forms);
    let expected = expected_findings(&survey.planar_taken);
    // Every full-decode difference is covered.
    assert!(expected.iter().all(|covered| covered.decision.is_some()));
    assert_findings(&survey.findings, &expand(&expected));
}

/// The partial requests through which the selective route reaches R11's
/// region-selected and layer-limited forms, and reduced resolutions.
fn partial_requests(
    width: u32,
    height: u32,
    components: u16,
) -> Vec<(&'static str, PartialDecodeOptions)> {
    let interior = Some(Region {
        x: width / 3,
        y: height / 4,
        width: (width / 3).max(1),
        height: (height / 3).max(1),
    });
    let edge = Some(Region {
        x: width - (width / 5).max(1),
        y: height - (height / 4).max(1),
        width: (width / 5).max(1),
        height: (height / 4).max(1),
    });
    let reduced = ResolutionLevel::Reduced { discard_levels: 1 };
    let base = PartialDecodeOptions::default();
    vec![
        ("interior", base.clone().with_region(interior)),
        ("edge", base.clone().with_region(edge)),
        (
            "component-interior",
            base.clone()
                .with_region(interior)
                .with_components(ComponentSelection::Indices(vec![components - 1])),
        ),
        (
            "layer-limited-interior",
            base.clone()
                .with_region(interior)
                .with_max_quality_layers(Some(1)),
        ),
        (
            "layer-limited",
            base.clone().with_max_quality_layers(Some(1)),
        ),
        ("reduced", base.clone().with_resolution(reduced)),
        (
            "reduced-interior",
            base.with_region(interior).with_resolution(reduced),
        ),
    ]
}

/// The form of the selective route that serves a partial request: R11's
/// region-selected form, or a form of the prepared engine that R11's
/// admission reaches (P4 owns those).
fn selective_form(input: &[u8], request: &PartialDecodeOptions) -> &'static str {
    let metadata = inspect(input, &InspectOptions::default()).unwrap();
    if selective_part1_discard_target_info(input, &metadata, request)
        .unwrap()
        .is_some()
    {
        return "prepared discard";
    }
    let codestream_bytes = codestream_of(input);
    match selective_part1_partial_admission(&metadata, codestream_bytes, request).unwrap() {
        SelectivePartialAdmission::NativeMultitile => "prepared native multi-tile",
        SelectivePartialAdmission::Direct {
            native_subsampled: true,
        } if direct_part1_discard_levels(
            &codestream::parse(codestream_bytes).unwrap(),
            request,
        )
        .unwrap()
            != 0 =>
        {
            "prepared sampled"
        }
        SelectivePartialAdmission::Direct { .. } => "R11 region",
        SelectivePartialAdmission::Declined => unreachable!("the selective route served"),
    }
}

/// Every partial difference on R11's codestreams. R11's region-selected
/// form has none.
fn expected_partial_findings() -> Vec<Covered> {
    let refuses = |detail: &str| Difference::Refuses(detail.to_string());
    let mct = [
        "rgb-u8-mct",
        "three-u8-rct",
        "rgb-u8-l0",
        "rgb-u8-l1",
        "rgb-u8-l2",
        "rgb-u16-l0",
        "rgb-u16-l1",
        "rgb-u16-l2",
        "encode-3x8-l0",
        "encode-3x8-l2",
        "encode-3x8-l0-jp2",
        "encode-3x8-l2-jp2",
        "encode-3x16-l0",
        "encode-3x16-l2",
        "encode-3x16-l0-jp2",
        "encode-3x16-l2-jp2",
    ];
    vec![
        // Not covered by decisions 10, 12 or 13, and not R11's: the prepared
        // engine's native multi-tile form describes a one-component subset of
        // the multi-tile greyscale profile as greyscale where the general
        // path describes it as unknown. P4 increment 1 recorded the same
        // difference for R20 and `prepare_part1_decode` and holds R20 on it.
        // R11's full decode of the same subset equals the general path's.
        Covered {
            decision: None,
            endpoint: "decode_partial prepared native multi-tile",
            fixtures: names(&[
                "native-multitile",
                "grey-u8-l2-tiles",
                "grey-u8-l2-tiles-origin",
            ]),
            requests: vec!["component-interior"],
            layouts: PLANAR,
            difference: Difference::ColourModel("Grayscale".into(), "Unknown".into()),
        },
        // Decision 12 (emuella-j2k#234), additive success: the planar
        // caller-owned write refuses layer-limited requests of
        // reversible-MCT codestreams that the general path serves.
        Covered {
            decision: Some(12),
            endpoint: "decode_partial_into",
            fixtures: names(&mct),
            requests: vec!["layer-limited", "layer-limited-interior"],
            layouts: PLANAR,
            difference: refuses(MCT_LAYER_REFUSAL),
        },
        Covered {
            decision: Some(12),
            endpoint: "decode_partial_into",
            fixtures: names(&["rgb-u8-l2-tiles", "rgb-u16-l2-tiles"]),
            requests: vec!["layer-limited"],
            layouts: PLANAR,
            difference: refuses(MCT_LAYER_REFUSAL),
        },
        // Decision 10, additive success: on a single-tile input with an odd
        // image origin, the planar caller-owned write refuses requests that
        // the general path serves.
        Covered {
            decision: Some(10),
            endpoint: "decode_partial_into",
            fixtures: names(&["origin"]),
            requests: vec![
                "interior",
                "edge",
                "component-interior",
                "layer-limited-interior",
                "layer-limited",
                "reduced",
                "reduced-interior",
            ],
            layouts: PLANAR,
            difference: refuses(ONE_TILE_REFUSAL),
        },
    ]
}

/// The selective route's answers on R11's codestreams, including R11's
/// region-selected and layer-limited forms, and the facade's partial
/// descriptions and caller-owned output around them, equal the general
/// path's for the same request, but for the differences named.
#[test]
fn owned_baseline_region_forms_equal_the_general_path() {
    let mut findings = BTreeSet::new();
    let mut forms = BTreeSet::new();
    for (name, input) in fixtures() {
        if !codestream::is_owned_baseline_profile(codestream_of(&input)) {
            continue;
        }
        let parsed = codestream::parse(codestream_of(&input)).unwrap();
        let (width, height) = (parsed.image_width(), parsed.image_height());
        for (label, request) in partial_requests(width, height, parsed.siz.component_count()) {
            for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
                let request = request.clone().with_target_layout(layout);
                let place = |what: &str| format!("{name} {label} {layout:?} {what}");
                let general = decode_partial_general_part1(&input, &request);
                let routed = decode_partial_with_route(&input, &request);
                let endpoint = match &routed {
                    Ok((_, DecodeRoute::Part1Selective)) => {
                        let form = selective_form(&input, &request);
                        forms.insert(format!("{form} {label} {layout:?}"));
                        format!("decode_partial {form}")
                    }
                    _ => "decode_partial".to_string(),
                };
                if let Some(difference) =
                    outcome_difference(&routed.map(|(image, _)| image), &general)
                {
                    findings.insert((place(&endpoint), difference));
                }
                let Ok(general) = general else {
                    continue;
                };
                // Caller-owned output into storage that the facade
                // describes, against the general path's samples.
                let info = decode_partial_info(&input, &request).unwrap_or(general.info.clone());
                let planes = match decode_partial_component_info(&input, &request) {
                    Ok(components) if layout == ComponentLayout::Planar => components
                        .iter()
                        .map(|component| {
                            (component.width, component.height, component.sample_format)
                        })
                        .collect(),
                    _ => planes_of(&general),
                };
                let (written, untouched) = write_padded(&info, &planes, |target| {
                    decode_partial_into(&input, target, &request)
                });
                assert!(untouched, "{}", place("decode_partial_into padding"));
                if let Some(difference) = match written {
                    Ok(data) => {
                        (data != general.data).then(|| Difference::Other("samples differ".into()))
                    }
                    Err(error) => Some(Difference::Refuses(detail(&error))),
                } {
                    findings.insert((place("decode_partial_into"), difference));
                }
            }
        }
    }
    // R11's region-selected form serves region, component, layer-limited
    // and edge requests in both layouts.
    for form in [
        "interior",
        "edge",
        "component-interior",
        "layer-limited",
        "layer-limited-interior",
    ] {
        for layout in ["Planar", "Interleaved"] {
            assert!(
                forms.contains(&format!("R11 region {form} {layout}")),
                "{form} {layout}"
            );
        }
    }
    let expected = expected_partial_findings();
    // The one uncovered difference is the prepared engine's, not R11's.
    assert!(expected.iter().all(|covered| {
        covered.decision.is_some() || covered.endpoint.starts_with("decode_partial prepared")
    }));
    assert_findings(&findings, &expand(&expected));
}

/// R11 reports no work counters: `decode` and `decode_into` return none,
/// and no C ABI or Python call reports them. Where the owned engine's
/// diagnostic entry points count R11's work, every field equals the general
/// path's for the same request: always for a component selection, and for
/// the whole-image and rendered decodes of the profiles they count. They
/// count nothing for other profiles, or decline those outside their
/// diagnostic subset. After retirement the general path's counts follow the
/// work done (decision 9).
#[test]
fn owned_baseline_work_counters() {
    let mut compared = 0;
    for (name, input) in fixtures() {
        let codestream_bytes = codestream_of(&input);
        if !codestream::is_owned_baseline_profile(codestream_bytes) {
            continue;
        }
        let decoder = source_decoder(&input);
        let last = component_count(&input) - 1;
        let base = DecodeOptions::default().with_mode(DecodeMode::Components);
        for (label, options, owned) in [
            (
                "whole",
                base.clone(),
                codestream::decode_baseline_owned_components_profiled_with_work_counters(
                    codestream_bytes,
                    true,
                ),
            ),
            (
                "component",
                base.clone()
                    .with_requested_components(ComponentSelection::Indices(vec![last])),
                codestream::decode_baseline_owned_components_selected_profiled_with_work_counters(
                    codestream_bytes,
                    &[last],
                    true,
                ),
            ),
            (
                "rendered",
                DecodeOptions::default().with_mode(DecodeMode::Rendered),
                codestream::decode_baseline_owned_rendered_profiled_with_work_counters(
                    codestream_bytes,
                    true,
                ),
            ),
        ] {
            if !matches!(
                decode_with_route(&input, &options),
                Ok((_, DecodeRoute::OwnedBaseline))
            ) {
                continue;
            }
            let place = format!("{name} {label}");
            let request = PartialDecodeOptions::default()
                .with_components(options.requested_components.clone());
            let (_, general) = decoder.decode_with_work(&request, None).unwrap();
            match owned {
                Ok((_, timings)) => {
                    let owned = Part1DecodeWork::from_stage_timings(&timings);
                    // A component selection is always counted; the
                    // whole-image and rendered entry points count only some
                    // profiles.
                    if label == "component" || owned != Part1DecodeWork::default() {
                        assert_eq!(owned, general, "{place}");
                        compared += 1;
                    }
                }
                Err(error) => assert!(
                    label != "component"
                        && matches!(error, codestream::CodestreamError::Unsupported { .. }),
                    "{place}: {error:?}"
                ),
            }
        }
    }
    assert!(compared > 20);
}

/// The settled decision that covers a caller-owned refusal of a request
/// that the general path serves, if any.
fn refusal_cover(difference: &Difference) -> Option<u8> {
    match difference {
        Difference::Refuses(detail) if detail == MCT_LAYER_REFUSAL => Some(12),
        Difference::Refuses(detail)
            if [ODD_ORIGIN_REFUSAL, ONE_TILE_REFUSAL, PROFILE_SUBSET_REFUSAL]
                .contains(&detail.as_str()) =>
        {
            Some(10)
        }
        _ => None,
    }
}

/// The probe's inputs: the Mansfield and Tok streams of `PROBE_INPUTS`,
/// and every Part 4 profile 0 and profile 1 codestream.
fn probe_paths(root: &std::path::Path) -> Vec<String> {
    let mut paths = PROBE_INPUTS[..10]
        .iter()
        .map(|path| (*path).to_string())
        .collect::<Vec<_>>();
    for directory in [
        "jpeg-2000/conformance/15444-4-2024-ed4/files/codestreams_profile0",
        "jpeg-2000/conformance/15444-4-2024-ed4/files/codestreams_profile1",
    ] {
        let mut names = std::fs::read_dir(root.join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".j2k"))
            .collect::<Vec<_>>();
        names.sort();
        paths.extend(names.into_iter().map(|name| format!("{directory}/{name}")));
    }
    paths
}

/// The local, read-only realistic-input probe of R11's whole-image decode.
/// It reads the Mansfield and Tok streams and the Part 4 profile 0 and 1
/// codestreams under the artefact root that
/// `EMUELLA_OWNED_BASELINE_PROBE_ROOT` names into memory, decodes each
/// whole image as the dispatch does and with R11 removed, writes nothing,
/// and prints one JSON line per input and endpoint carrying only the
/// input's identity and size, the number of requests served and the
/// verdict. It fails on any difference that no settled decision covers.
#[test]
#[ignore = "reads the local approved stores named by EMUELLA_OWNED_BASELINE_PROBE_ROOT"]
fn realistic_input_owned_baseline_probe() {
    let root = std::path::PathBuf::from(
        std::env::var_os("EMUELLA_OWNED_BASELINE_PROBE_ROOT")
            .expect("EMUELLA_OWNED_BASELINE_PROBE_ROOT names the artefact root"),
    );
    let mut differing = Vec::new();
    for path in probe_paths(&root) {
        let input = std::fs::read(root.join(&path)).unwrap();
        let digest = sha256_hex(&input);
        let parsed = codestream::parse(codestream_of(&input)).unwrap();
        let size = (
            parsed.image_width(),
            parsed.image_height(),
            parsed.siz.component_count(),
        );
        let admitted = codestream::is_owned_baseline_profile(codestream_of(&input));
        // Per endpoint: answers compared, and differences with their
        // settled cover, if any.
        let mut endpoints = BTreeMap::<&str, (usize, Vec<(String, Option<u8>)>)>::new();
        // The request forms R11 serves on this input.
        let mut forms = Vec::new();
        if admitted {
            let last = size.2 - 1;
            let base = DecodeOptions::default().with_mode(DecodeMode::Components);
            for (label, options) in [
                (
                    "rendered",
                    DecodeOptions::default().with_mode(DecodeMode::Rendered),
                ),
                ("whole", base.clone()),
                (
                    "component",
                    base.clone()
                        .with_requested_components(ComponentSelection::Indices(vec![last])),
                ),
                ("layer-limited", base.with_max_quality_layers(Some(1))),
            ] {
                for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
                    let options = options.clone().with_target_layout(layout);
                    let label = format!("{label} {layout:?}");
                    let Ok((routed, DecodeRoute::OwnedBaseline)) =
                        decode_with_route(&input, &options)
                    else {
                        continue;
                    };
                    forms.push(label.clone());
                    let general = without_owned_baseline(&input, &options).map(|(image, _)| image);
                    let entry = endpoints.entry("R11 decode").or_default();
                    entry.0 += 1;
                    if let Some(difference) = outcome_difference(&Ok(routed), &general) {
                        entry.1.push((format!("{label}: {difference:?}"), None));
                    }
                    let Ok(general) = general else {
                        continue;
                    };
                    let entry = endpoints.entry("decode_into").or_default();
                    entry.0 += 1;
                    if let Some(difference) =
                        decode_into_difference(&input, &options, &general, &path)
                    {
                        let cover = refusal_cover(&difference);
                        entry.1.push((format!("{label}: {difference:?}"), cover));
                    }
                }
            }
            // The owned engine's diagnostic work counters for the whole
            // image, where they count it.
            if let Ok((_, timings)) =
                codestream::decode_baseline_owned_components_profiled_with_work_counters(
                    codestream_of(&input),
                    true,
                )
            {
                let owned = Part1DecodeWork::from_stage_timings(&timings);
                if owned != Part1DecodeWork::default() {
                    let (_, general) = source_decoder(&input)
                        .decode_with_work(&PartialDecodeOptions::default(), None)
                        .unwrap();
                    let entry = endpoints.entry("R11 work counters").or_default();
                    entry.0 += 1;
                    if let Some(difference) = work_difference(&owned, &general) {
                        entry.1.push((format!("whole: {difference:?}"), None));
                    }
                }
            }
        }
        if endpoints.is_empty() {
            println!(
                "{{\"endpoint\":\"R11\",\"path\":{},\"sha256\":\"{digest}\",\"width\":{},\"height\":{},\"components\":{},\"served\":0,\"verdict\":\"{}\"}}",
                json_string(&path),
                size.0,
                size.1,
                size.2,
                if admitted {
                    "not-served"
                } else {
                    "not-admitted"
                },
            );
        }
        for (endpoint, (served, differences)) in &endpoints {
            let covered = differences
                .iter()
                .filter_map(|(_, cover)| *cover)
                .collect::<BTreeSet<_>>();
            let verdict = if differences.is_empty() {
                "bit-identical".to_string()
            } else if differences.iter().all(|(_, cover)| cover.is_some()) {
                format!(
                    "{} bit-identical; {} refused where the general path serves, decision {}",
                    served - differences.len(),
                    differences.len(),
                    covered
                        .iter()
                        .map(u8::to_string)
                        .collect::<Vec<_>>()
                        .join(" and "),
                )
            } else {
                differing.push(format!("{path} {endpoint}"));
                "differs".to_string()
            };
            println!(
                "{{\"endpoint\":{},\"path\":{},\"sha256\":\"{digest}\",\"width\":{},\"height\":{},\"components\":{},\"served\":{served},\"requests\":[{}],\"verdict\":\"{verdict}\",\"differences\":[{}]}}",
                json_string(endpoint),
                json_string(&path),
                size.0,
                size.1,
                size.2,
                forms
                    .iter()
                    .map(|form| json_string(form))
                    .collect::<Vec<_>>()
                    .join(","),
                differences
                    .iter()
                    .map(|(difference, _)| json_string(difference))
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
    }
    assert!(differing.is_empty(), "{differing:?}");
}
