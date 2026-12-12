//! Parity of the native HTJ2K routes R7 (`ht-lossy-full`), R8
//! (`ht-lossless-native`) and R14 (`ht-lossy-partial`) with the general
//! path, ahead of their retirement.
//!
//! These are the only HTJ2K `DecodeRoute`s still served. Fixtures here
//! reach every profile R7 admits, and R8's profiles: one and three
//! components; signed and unsigned samples at 8, 10, 12 and 16 bits; the
//! reversible component transform; levels 0 to 3; tiles; image and tile
//! origins; layers; RPCL; square and non-square code-blocks; and SOP and EPH.
//! Fixtures also reach every request form that the three routes serve. Each request is answered as the dispatch answers it today
//! and by the general path: the general Part 1 path admitted on the input's
//! HTJ2K codestream, with the general presentation for rendered output. The
//! comparisons cover samples, `ImageInfo`, component descriptors,
//! caller-owned writes, refusals and work counters. Each difference is
//! asserted exactly with the settled decision that covers it, or as
//! uncovered where none does; #219 is pinned as it is today. No product behaviour changes here.

use super::prepared_family_parity_tests::{
    Difference, detail, info_difference, json_string, outcome_difference, sha256_hex,
};
use super::*;
use codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
use std::collections::{BTreeMap, BTreeSet};

const SENTINEL: u8 = 0x3c;
const PADDING: usize = 4;

/// One observed difference: where (fixture, request, layout, endpoint) and
/// what.
type Finding = (String, Difference);

/// R8's answer to a component subset: every codestream component, the whole
/// image (emuella-j2k#219).
const WHOLE_FOR_SUBSET: &str =
    "every codestream component for a component subset (emuella-j2k#219)";

fn pattern(count: usize, seed: usize) -> Vec<u8> {
    (0..count)
        .map(|index| ((index * 37 + index / 7 * 11 + seed * 13) % 251) as u8)
        .collect()
}

/// Encode a planar image of `components` patterned planes with a public
/// HTJ2K encoder. 16-bit samples keep at most 15 significant bits.
fn encode_pattern(
    (width, height): (u32, u32),
    components: u16,
    format: SampleFormat,
    encode_with: impl FnOnce(ImageView<'_>) -> Result<Vec<u8>>,
) -> Vec<u8> {
    let bytes = format.bytes_per_sample();
    let row = width as usize * bytes;
    let planes = (0..usize::from(components))
        .map(|component| {
            let samples = pattern(row * height as usize, component + 1);
            if bytes == 2 {
                samples
                    .chunks(2)
                    .flat_map(|pair| [pair[0], pair[1] & 0x7f])
                    .collect()
            } else {
                samples
            }
        })
        .collect::<Vec<Vec<u8>>>();
    let color_model = if components == 1 {
        ColorModel::Grayscale
    } else {
        ColorModel::Rgb
    };
    let info = ImageInfo::new(
        width,
        height,
        components,
        format,
        color_model,
        ComponentLayout::Planar,
    )
    .unwrap();
    let views = planes
        .iter()
        .map(|plane| Plane::new(plane, width, height, row, format).unwrap())
        .collect::<Vec<_>>();
    encode_with(ImageView::Planar {
        info: &info,
        planes: &views,
    })
    .unwrap()
}

/// An authored HTJ2K codestream of `components` unsigned components of
/// `bits` bits. The authored CAP marker signals a cleanup magnitude bound
/// of 27, which R8 refuses; the samples fit 18 bits, so it is rewritten to
/// signal 18.
fn authored(mutate: impl FnOnce(&mut SyntheticSpec), components: u32, bits: u8) -> Vec<u8> {
    authored_samples(mutate, components, bits, false)
}

/// As `authored`, with signed samples when `signed` is set.
fn authored_samples(
    mutate: impl FnOnce(&mut SyntheticSpec),
    components: u32,
    bits: u8,
    signed: bool,
) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(70, 50);
    spec.code_block_style = 0x40;
    spec.decomposition_levels = 0;
    spec.code_block_exponents = (4, 4);
    mutate(&mut spec);
    let parts = (0..components)
        .map(|component| synthetic_component(bits, signed, spec.width, spec.height, component + 3))
        .collect::<Vec<_>>();
    let mut bytes = encode(&spec, &parts);
    let cap = bytes
        .windows(2)
        .position(|marker| marker == [0xff, 0x50])
        .unwrap();
    // Marker, Lcap and Pcap precede Ccap^15, whose low five bits signal the
    // bound.
    let low = cap + 2 + 2 + 4 + 1;
    bytes[low] = (bytes[low] & !0x1f) | 10;
    bytes
}

/// The HTJ2K fixtures and the route that serves each one's whole image in
/// planar component output.
pub(super) fn fixtures() -> Vec<(&'static str, Vec<u8>, DecodeRoute)> {
    use DecodeRoute::{GeneralPart1, HtLosslessNative as R8, HtLossyFull as R7};
    let small = (67, 45);
    let large = (300, 260);
    let lossless = |levels| Htj2kEncodeOptions::default().with_decomposition_levels(levels);
    let lossy = |bits_per_pixel| Htj2kLossyEncodeOptions { bits_per_pixel };
    let (u8_, u16_) = (SampleFormat::U8, SampleFormat::U16_LE);
    let rgb = pattern(49 * 49 * 3, 5);
    let rct = |levels| {
        codestream::encode_htj2k_rgb_u8_reversible_mct_decomp_test_fixture(
            codestream::RgbU8Encode {
                width: 49,
                height: 49,
                samples: &rgb,
                stride_bytes: 49 * 3,
            },
            levels,
        )
        .unwrap()
    };
    let grey12 = pattern(40 * 30 * 2, 6)
        .chunks(2)
        .flat_map(|pair| [pair[0], pair[1] & 0x0f])
        .collect::<Vec<_>>();
    vec![
        // R8: the public lossless encoder's single-tile level 0 and level 1
        // profiles, raw and JPH, one and three components, 8 and 16 bits.
        (
            "grey8-l0",
            encode_pattern(small, 1, u8_, |view| encode_htj2k(view, &lossless(0))),
            R8,
        ),
        (
            "grey8-l1",
            encode_pattern(small, 1, u8_, |view| encode_htj2k(view, &lossless(1))),
            R8,
        ),
        (
            "grey16-l1",
            encode_pattern(small, 1, u16_, |view| encode_htj2k(view, &lossless(1))),
            R8,
        ),
        (
            "rgb8-l0",
            encode_pattern(small, 3, u8_, |view| encode_htj2k(view, &lossless(0))),
            R8,
        ),
        (
            "rgb8-l1",
            encode_pattern(small, 3, u8_, |view| encode_htj2k(view, &lossless(1))),
            R8,
        ),
        (
            "rgb16-l0",
            encode_pattern(small, 3, u16_, |view| encode_htj2k(view, &lossless(0))),
            R8,
        ),
        (
            "rgb8-l1-large",
            encode_pattern(large, 3, u8_, |view| encode_htj2k(view, &lossless(1))),
            R8,
        ),
        (
            "grey8-l1-jph",
            encode_pattern(small, 1, u8_, |view| encode_htj2k_jph(view, &lossless(1))),
            R8,
        ),
        (
            "rgb8-l0-jph",
            encode_pattern(small, 3, u8_, |view| encode_htj2k_jph(view, &lossless(0))),
            R8,
        ),
        (
            "rgb16-l1-jph",
            encode_pattern(small, 3, u16_, |view| encode_htj2k_jph(view, &lossless(1))),
            R8,
        ),
        ("rct-l1", rct(1), R8),
        (
            "grey12-l0",
            codestream::encode_htj2k_grayscale_u16_le_no_decomp_with_precision(
                codestream::GrayscaleU16LeEncode {
                    width: 40,
                    height: 30,
                    samples: &grey12,
                    stride_bytes: 80,
                },
                12,
            )
            .unwrap(),
            R8,
        ),
        // R8: authored multitile level 0, multi-level 8-bit greyscale,
        // quality layers, another progression, 32 by 32 and 64 by 64
        // code-blocks, SOP and EPH markers, and 12-bit samples.
        (
            "grey8-tiles",
            authored(|spec| spec.tile_size = Some((32, 32)), 1, 8),
            R8,
        ),
        (
            "rgb8-tiles",
            authored(|spec| spec.tile_size = Some((32, 32)), 3, 8),
            R8,
        ),
        (
            "grey8-l2",
            authored(|spec| spec.decomposition_levels = 2, 1, 8),
            R8,
        ),
        (
            "grey8-l3-cb64",
            authored(
                |spec| {
                    spec.decomposition_levels = 3;
                    spec.code_block_exponents = (6, 6);
                    spec.guard_bits = 1;
                },
                1,
                8,
            ),
            R8,
        ),
        (
            "rgb8-l1-layers",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.layers = 2;
                },
                3,
                8,
            ),
            R8,
        ),
        (
            "grey8-l1-rpcl",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.progression = codestream::ProgressionOrder::Rpcl;
                },
                1,
                8,
            ),
            R8,
        ),
        (
            "grey8-l1-cb32",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.code_block_exponents = (5, 5);
                },
                1,
                8,
            ),
            R8,
        ),
        (
            "rgb8-sop",
            authored(
                |spec| {
                    spec.sop = true;
                    spec.eph = true;
                },
                3,
                8,
            ),
            R8,
        ),
        (
            "grey12-l1",
            authored(|spec| spec.decomposition_levels = 1, 1, 12),
            R8,
        ),
        // Signed samples, the reversible component transform on signed and
        // 16-bit samples, image and tile origins, a non-square code-block
        // and a precision other than 8, 12 or 16.
        ("grey8s-l0", authored_samples(|_| {}, 1, 8, true), R8),
        (
            "grey16s-l1",
            authored_samples(|spec| spec.decomposition_levels = 1, 1, 16, true),
            R8,
        ),
        ("rgb8s-l0", authored_samples(|_| {}, 3, 8, true), R8),
        (
            "rgb8s-l1",
            authored_samples(|spec| spec.decomposition_levels = 1, 3, 8, true),
            R8,
        ),
        (
            "rct8s-l1",
            authored_samples(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.component_transform = true;
                },
                3,
                8,
                true,
            ),
            R8,
        ),
        (
            "rct16-l1",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.component_transform = true;
                },
                3,
                16,
            ),
            R8,
        ),
        (
            "rct16s-l0",
            authored_samples(|spec| spec.component_transform = true, 3, 16, true),
            R8,
        ),
        (
            "rct8-l0",
            authored(|spec| spec.component_transform = true, 3, 8),
            R8,
        ),
        (
            "grey8-origin",
            authored(
                |spec| {
                    spec.image_origin = (5, 3);
                    spec.tile_origin = (2, 1);
                },
                1,
                8,
            ),
            R8,
        ),
        (
            "rgb8-origin-tiles",
            authored(
                |spec| {
                    spec.image_origin = (5, 3);
                    spec.tile_origin = (1, 2);
                    spec.tile_size = Some((32, 32));
                },
                3,
                8,
            ),
            R8,
        ),
        (
            "grey8-l1-cb-wide",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.code_block_exponents = (6, 3);
                },
                1,
                8,
            ),
            R8,
        ),
        (
            "grey10-l1",
            authored(|spec| spec.decomposition_levels = 1, 1, 10),
            R8,
        ),
        (
            "grey8s-l2",
            authored_samples(|spec| spec.decomposition_levels = 2, 1, 8, true),
            GeneralPart1,
        ),
        (
            "grey8-l1-origin",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.image_origin = (5, 3);
                },
                1,
                8,
            ),
            GeneralPart1,
        ),
        // Just outside R8: more than one level on RGB or on more than 8
        // bits, and precinct partitions.
        ("rct-l2", rct(2), GeneralPart1),
        (
            "rgb8-l2",
            authored(|spec| spec.decomposition_levels = 2, 3, 8),
            GeneralPart1,
        ),
        (
            "grey12-l2",
            authored(|spec| spec.decomposition_levels = 2, 1, 12),
            GeneralPart1,
        ),
        (
            "grey8-l1-precincts",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.precincts = Some(vec![(4, 4), (5, 5)]);
                },
                1,
                8,
            ),
            GeneralPart1,
        ),
        // R7: the public lossy encoder, raw and JPH, one and three
        // components, 8 and 16 bits. Raw 16-bit greyscale is also R14's.
        (
            "lossy-grey8",
            encode_pattern(small, 1, u8_, |view| encode_htj2k_lossy(view, &lossy(2.0))),
            R7,
        ),
        (
            "lossy-rgb8",
            encode_pattern(small, 3, u8_, |view| encode_htj2k_lossy(view, &lossy(8.0))),
            R7,
        ),
        (
            "lossy-grey16",
            encode_pattern(small, 1, u16_, |view| encode_htj2k_lossy(view, &lossy(2.0))),
            R7,
        ),
        (
            "lossy-rgb16",
            encode_pattern(small, 3, u16_, |view| encode_htj2k_lossy(view, &lossy(2.0))),
            R7,
        ),
        (
            "lossy-grey16-large",
            encode_pattern(large, 1, u16_, |view| encode_htj2k_lossy(view, &lossy(2.0))),
            R7,
        ),
        (
            "lossy-rgb8-large",
            encode_pattern(large, 3, u8_, |view| encode_htj2k_lossy(view, &lossy(2.0))),
            R7,
        ),
        (
            "lossy-grey16-jph",
            encode_pattern(small, 1, u16_, |view| {
                encode_htj2k_lossy_jph(view, &lossy(2.0))
            }),
            R7,
        ),
        (
            "lossy-rgb8-jph",
            encode_pattern(small, 3, u8_, |view| {
                encode_htj2k_lossy_jph(view, &lossy(8.0))
            }),
            R7,
        ),
    ]
}

fn native_route(route: DecodeRoute) -> bool {
    matches!(
        route,
        DecodeRoute::HtLossyFull | DecodeRoute::HtLosslessNative | DecodeRoute::HtLossyPartial
    )
}

fn image_of(input: &[u8]) -> ImageInfo {
    inspect(input, &InspectOptions::default())
        .unwrap()
        .image
        .unwrap()
}

/// The general Part 1 path's inspection, admitted on the input's HTJ2K
/// codestream.
fn admitted(input: &[u8], metadata: &Metadata) -> GeneralPart1Inspection {
    let codestream_bytes = primary_htj2k_codestream_bytes(input, metadata)
        .unwrap()
        .unwrap();
    let parsed = codestream::parse(codestream_bytes).unwrap();
    match admit_general_part1_codestream(codestream_bytes, &parsed) {
        Some(admission) => GeneralPart1Inspection::Admitted(Box::new((parsed, admission))),
        None => GeneralPart1Inspection::Refused,
    }
}

/// The general path's answer to a full-decode request: the general Part 1
/// path admitted on the input's HTJ2K codestream, and for rendered output
/// the general presentation over it.
pub(super) fn general_answer(input: &[u8], options: &DecodeOptions) -> Result<Image> {
    let (metadata, _, _) = inspect_full_decode(input, options)?;
    let mut general = admitted(input, &metadata);
    if options.mode == DecodeMode::Rendered {
        return match general_presentation::for_request(input, &metadata, options, general)? {
            Some(plan) => plan.decode(options),
            None => Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "the general presentation does not render this input",
            )),
        };
    }
    decode_general_part1(input, &metadata, options, &mut general)?.ok_or_else(|| {
        unsupported(
            UnsupportedFeature::EntropyCoder,
            "the general Part 1 path does not admit this codestream",
        )
    })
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
    if let Err(error) = result {
        let untouched = buffers
            .iter()
            .all(|buffer| buffer.iter().all(|byte| *byte == SENTINEL));
        return (Err(error), untouched);
    }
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
    let data = match info.layout {
        ComponentLayout::Planar => ImageData::Planes(data),
        ComponentLayout::Interleaved => ImageData::Interleaved(data.remove(0)),
    };
    (Ok(data), untouched)
}

/// A caller-owned write into storage that `general` describes, against
/// `general`: `None` when it writes the same samples. Padding is never
/// written, nor is any byte of a refused target.
fn write_difference(
    general: &Image,
    place: &str,
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> Option<Difference> {
    let (written, untouched) = write_padded(&general.info, &planes_of(general), decode);
    assert!(untouched, "{place}: bytes outside the written samples");
    match written {
        Ok(data) => (data != general.data).then(|| Difference::Other("samples differ".into())),
        Err(error) => Some(Difference::Refuses(detail(&error))),
    }
}

/// A refused request's caller-owned write is refused without a write.
fn assert_refused_write(
    layout: ComponentLayout,
    place: &str,
    decode: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) {
    let info = ImageInfo {
        width: 1,
        height: 1,
        components: 1,
        sample_format: SampleFormat::U8,
        color_model: ColorModel::Unknown,
        layout,
    };
    let (written, untouched) = write_padded(&info, &[(1, 1, SampleFormat::U8)], decode);
    assert!(written.is_err() && untouched, "{place}");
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

fn descriptor_difference(
    descriptors: Result<Vec<ComponentInfo>>,
    general: &[ComponentInfo],
) -> Option<Difference> {
    match descriptors {
        Ok(descriptors) => (descriptors != general).then(|| {
            Difference::Other(format!("descriptors {descriptors:?}; general {general:?}"))
        }),
        Err(error) => Some(Difference::Refuses(detail(&error))),
    }
}

/// What a survey found.
#[derive(Default)]
struct Survey {
    /// Each native route served, with the request forms it served.
    forms: BTreeMap<&'static str, BTreeSet<String>>,
    findings: BTreeSet<Finding>,
}

impl Survey {
    fn note(&mut self, place: String, difference: Option<Difference>) {
        if let Some(difference) = difference {
            self.findings.insert((place, difference));
        }
    }
}

/// The full-decode request forms of an image of `components` components.
fn requests(components: u16) -> Vec<(&'static str, DecodeOptions)> {
    let base = DecodeOptions::default().with_mode(DecodeMode::Components);
    let last = components - 1;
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

/// The difference between a routed answer and the general path's, with
/// #219 named: R8's answer to a component subset is the whole image.
fn decode_difference(
    input: &[u8],
    options: &DecodeOptions,
    routed: &Result<Image>,
    general: &Result<Image>,
) -> Option<Difference> {
    if let (Ok(image), Ok(general)) = (routed, general) {
        let whole = options
            .clone()
            .with_requested_components(ComponentSelection::All);
        // The whole image, with the colour model of a component selection.
        let unfiltered = decode(input, &whole).is_ok_and(|whole| {
            whole.data == image.data
                && whole.component_info == image.component_info
                && ImageInfo {
                    color_model: ColorModel::Unknown,
                    ..whole.info
                } == image.info
        });
        if image.info.components != general.info.components
            && matches!(options.requested_components, ComponentSelection::Indices(_))
            && unfiltered
        {
            return Some(Difference::Other(WHOLE_FOR_SUBSET.into()));
        }
    }
    outcome_difference(routed, general)
}

/// Compare every full-decode request form on one fixture through `decode`,
/// `decode_shape`, `decode_component_info`, `decode_into` and the HTJ2K
/// workspace entry, each workspace reused across the whole survey.
fn survey_full(
    name: &str,
    input: &[u8],
    workspaces: &mut (Part1DecodeWorkspace, Htj2kDecodeWorkspace),
    survey: &mut Survey,
) {
    for (label, options) in requests(image_of(input).components) {
        for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
            let options = options.clone().with_target_layout(layout);
            let place = |what: &str| format!("{name} {label} {layout:?} {what}");
            let routed = decode_with_route(input, &options);
            let general = general_answer(input, &options);
            match &routed {
                Ok((_, route)) if native_route(*route) => {
                    survey
                        .forms
                        .entry(route.name())
                        .or_default()
                        .insert(format!("{label} {layout:?}"));
                }
                // A request that the native routes decline and the general
                // Part 1 path serves gets the general path's answer.
                Ok((image, DecodeRoute::GeneralPart1)) => {
                    assert_eq!(
                        Ok(image),
                        general.as_ref(),
                        "{}",
                        place("declined to the general path")
                    );
                    continue;
                }
                // The domain adapter's answers are not the native routes'.
                Ok(_) => continue,
                Err(_) => {}
            }
            let routed = routed.map(|(image, _)| image);
            assert_eq!(decode(input, &options), routed, "{}", place("decode"));
            survey.note(
                place("decode"),
                decode_difference(input, &options, &routed, &general),
            );
            let htj2k =
                decode_htj2k_with_workspace(input, &options, &mut workspaces.1).and_then(|image| {
                    image.ok_or_else(|| {
                        unsupported(UnsupportedFeature::InputFormat, "declined as not HTJ2K")
                    })
                });
            let Ok(general) = &general else {
                assert!(htj2k.is_err(), "{}", place("decode_htj2k_with_workspace"));
                assert_refused_write(layout, &place("refused decode_into"), |target| {
                    decode_into_with_workspace(input, target, &options, &mut workspaces.0)
                });
                continue;
            };
            survey.note(
                place("decode_htj2k_with_workspace"),
                decode_difference(input, &options, &htj2k, &Ok(general.clone())),
            );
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
                    descriptor_difference(
                        decode_component_info(input, &options),
                        &general.component_info,
                    ),
                );
            }
            survey.note(
                place("decode_into"),
                write_difference(general, &place("decode_into"), |target| {
                    decode_into_with_workspace(input, target, &options, &mut workspaces.0)
                }),
            );
        }
    }
}

/// The partial request forms of an image: a 3 by 2 grid of windows, an
/// interior, an edge and a whole-image window, one sample, windows at
/// reduced resolutions, reduced whole images, and windows outside R14's
/// admission.
fn partial_requests(
    width: u32,
    height: u32,
    components: u16,
) -> Vec<(String, PartialDecodeOptions)> {
    let window = |x, y, w: u32, h: u32| {
        Some(Region {
            x,
            y,
            width: w.max(1),
            height: h.max(1),
        })
    };
    let zero = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_components(ComponentSelection::Indices(vec![0]));
    let interior = window(width / 3, height / 4, width / 3, height / 3);
    let reduced = |discard_levels| ResolutionLevel::Reduced { discard_levels };
    let mut requests = Vec::new();
    let (columns, rows) = (3, 2);
    for row in 0..rows {
        for column in 0..columns {
            let (x0, x1) = (width * column / columns, width * (column + 1) / columns);
            let (y0, y1) = (height * row / rows, height * (row + 1) / rows);
            requests.push((
                format!("grid-{column}-{row}"),
                zero.clone().with_region(window(x0, y0, x1 - x0, y1 - y0)),
            ));
        }
    }
    let named = [
        ("interior", zero.clone().with_region(interior)),
        (
            "edge",
            zero.clone().with_region(window(
                width - (width / 5).max(1),
                height - (height / 4).max(1),
                width / 5,
                height / 4,
            )),
        ),
        (
            "whole-window",
            zero.clone().with_region(window(0, 0, width, height)),
        ),
        (
            "sample",
            zero.clone()
                .with_region(window(width / 2, height / 2, 1, 1)),
        ),
        (
            "interior-discard-1",
            zero.clone()
                .with_region(interior)
                .with_resolution(reduced(1)),
        ),
        (
            "interior-discard-2",
            zero.clone()
                .with_region(interior)
                .with_resolution(reduced(2)),
        ),
        ("reduced-1", zero.clone().with_resolution(reduced(1))),
        ("reduced-2", zero.clone().with_resolution(reduced(2))),
        ("reduced-3", zero.clone().with_resolution(reduced(3))),
        (
            "interior-all-components",
            zero.clone()
                .with_components(ComponentSelection::All)
                .with_region(interior),
        ),
        (
            "interior-interleaved",
            zero.clone()
                .with_target_layout(ComponentLayout::Interleaved)
                .with_region(interior),
        ),
        (
            "interior-layer-limited",
            zero.clone()
                .with_region(interior)
                .with_max_quality_layers(Some(1)),
        ),
        (
            "interior-tile",
            zero.clone()
                .with_region(interior)
                .with_tile(Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                })),
        ),
        (
            "interior-codestream-domain",
            zero.clone()
                .with_region(interior)
                .with_component_domain(ComponentDomain::Codestream),
        ),
        (
            "reduced-1-codestream-domain",
            zero.clone()
                .with_resolution(reduced(1))
                .with_component_domain(ComponentDomain::Codestream),
        ),
        (
            "component-outside",
            zero.with_components(ComponentSelection::Indices(vec![components]))
                .with_region(interior),
        ),
    ];
    requests.extend(
        named
            .into_iter()
            .map(|(label, options)| (label.to_string(), options)),
    );
    requests
}

/// Compare every partial request form on one fixture through
/// `decode_partial`, `decode_partial_info`, `decode_partial_component_info`
/// and `decode_partial_into`, one workspace reused across the whole survey.
fn survey_partial(
    name: &str,
    input: &[u8],
    workspace: &mut Part1DecodeWorkspace,
    survey: &mut Survey,
) {
    let image = image_of(input);
    for (label, options) in partial_requests(image.width, image.height, image.components) {
        let place = |what: &str| format!("{name} {label} {what}");
        let routed = decode_partial_with_route(input, &options);
        let general = decode_partial_general_part1(input, &options);
        match &routed {
            Ok((_, route)) if native_route(*route) => {
                survey
                    .forms
                    .entry(route.name())
                    .or_default()
                    .insert(label.clone());
            }
            Ok((image, DecodeRoute::GeneralPart1)) => {
                assert_eq!(
                    Ok(image),
                    general.as_ref(),
                    "{}",
                    place("declined to the general path")
                );
                continue;
            }
            Ok(_) => continue,
            Err(_) => {}
        }
        let routed = routed.map(|(image, _)| image);
        assert_eq!(
            decode_partial(input, &options),
            routed,
            "{}",
            place("decode_partial")
        );
        survey.note(
            place("decode_partial"),
            outcome_difference(&routed, &general),
        );
        let Ok(general) = &general else {
            assert_refused_write(options.target_layout, &place("refused into"), |target| {
                decode_partial_into_with_workspace(input, target, &options, workspace)
            });
            continue;
        };
        survey.note(
            place("decode_partial_info"),
            match decode_partial_info(input, &options) {
                Ok(info) => info_difference(&info, &general.info),
                Err(error) => Some(Difference::Refuses(detail(&error))),
            },
        );
        if options.target_layout == ComponentLayout::Planar {
            survey.note(
                place("decode_partial_component_info"),
                descriptor_difference(
                    decode_partial_component_info(input, &options),
                    &general.component_info,
                ),
            );
        }
        survey.note(
            place("decode_partial_into"),
            write_difference(general, &place("decode_partial_into"), |target| {
                decode_partial_into_with_workspace(input, target, &options, workspace)
            }),
        );
    }
}

/// Every fixture's whole image takes the route the fixture names.
#[test]
fn ht_fixtures_take_their_routes() {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let mut wrong = Vec::new();
    for (name, input, route) in fixtures() {
        let taken = decode_with_route(&input, &options).map(|(_, route)| route);
        if taken != Ok(route) {
            wrong.push(format!("{name}: {taken:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Findings grouped by request, layout, endpoint and difference, for a
/// readable failure.
fn grouped(findings: &BTreeSet<&Finding>) -> Vec<String> {
    let mut groups = BTreeMap::<(String, String), Vec<String>>::new();
    for (place, difference) in findings {
        let (fixture, rest) = place.split_once(' ').unwrap();
        groups
            .entry((rest.to_string(), format!("{difference:?}")))
            .or_default()
            .push(fixture.to_string());
    }
    groups
        .into_iter()
        .map(|((rest, difference), fixtures)| format!("{rest}: {difference} on {fixtures:?}"))
        .collect()
}

fn assert_findings(found: &BTreeSet<Finding>, expected: &BTreeSet<Finding>) {
    let uncovered = found.difference(expected).collect::<BTreeSet<_>>();
    let missing = expected.difference(found).collect::<BTreeSet<_>>();
    assert!(
        uncovered.is_empty() && missing.is_empty(),
        "uncovered differences {:#?}; expected but not found {:#?}",
        grouped(&uncovered),
        grouped(&missing)
    );
}

/// A group of expected findings and the settled decision that covers them,
/// or `None` where none does.
struct Covered {
    decision: Option<u8>,
    endpoints: &'static [&'static str],
    fixtures: &'static [&'static str],
    requests: &'static [&'static str],
    /// The layouts of a full-decode group; a partial request names its own.
    layouts: &'static [Option<ComponentLayout>],
    difference: Difference,
}

const BOTH: &[Option<ComponentLayout>] = &[
    Some(ComponentLayout::Planar),
    Some(ComponentLayout::Interleaved),
];
const PLANAR: &[Option<ComponentLayout>] = &[Some(ComponentLayout::Planar)];
const PARTIAL: &[Option<ComponentLayout>] = &[None];

fn expand(expected: &[Covered]) -> BTreeSet<Finding> {
    let mut findings = BTreeSet::new();
    for covered in expected {
        assert!(
            matches!(covered.decision, None | Some(10..=13)),
            "a settled decision of this phase"
        );
        for fixture in covered.fixtures {
            for request in covered.requests {
                for layout in covered.layouts {
                    for endpoint in covered.endpoints {
                        let place = match layout {
                            Some(layout) => format!("{fixture} {request} {layout:?} {endpoint}"),
                            None => format!("{fixture} {request} {endpoint}"),
                        };
                        assert!(
                            findings.insert((place, covered.difference.clone())),
                            "duplicate expectation"
                        );
                    }
                }
            }
        }
    }
    findings
}

/// R8's three-component fixtures.
const R8_RGB: &[&str] = &[
    "rct-l1",
    "rct16-l1",
    "rct16s-l0",
    "rct8-l0",
    "rct8s-l1",
    "rgb16-l0",
    "rgb16-l1-jph",
    "rgb8-l0",
    "rgb8-l0-jph",
    "rgb8-l1",
    "rgb8-l1-large",
    "rgb8-l1-layers",
    "rgb8-origin-tiles",
    "rgb8-sop",
    "rgb8-tiles",
    "rgb8s-l0",
    "rgb8s-l1",
];
/// R8's fixtures.
const R8_ALL: &[&str] = &[
    "grey10-l1",
    "grey12-l0",
    "grey12-l1",
    "grey16-l1",
    "grey16s-l1",
    "grey8-l0",
    "grey8-l1",
    "grey8-l1-cb-wide",
    "grey8-l1-cb32",
    "grey8-l1-jph",
    "grey8-l1-rpcl",
    "grey8-l2",
    "grey8-l3-cb64",
    "grey8-origin",
    "grey8-tiles",
    "grey8s-l0",
    "rct-l1",
    "rct16-l1",
    "rct16s-l0",
    "rct8-l0",
    "rct8s-l1",
    "rgb16-l0",
    "rgb16-l1-jph",
    "rgb8-l0",
    "rgb8-l0-jph",
    "rgb8-l1",
    "rgb8-l1-large",
    "rgb8-l1-layers",
    "rgb8-origin-tiles",
    "rgb8-sop",
    "rgb8-tiles",
    "rgb8s-l0",
    "rgb8s-l1",
];
/// R7's fixtures.
const R7_ALL: &[&str] = &[
    "lossy-grey16",
    "lossy-grey16-jph",
    "lossy-grey16-large",
    "lossy-grey8",
    "lossy-rgb16",
    "lossy-rgb8",
    "lossy-rgb8-jph",
    "lossy-rgb8-large",
];

/// R7's refusal of a component selection or rendered output of a JPH file.
const R7_JPH_REFUSAL: &str = "full-image irreversible HT requires all native components; rendered and subset output are not admitted";
/// The HTJ2K workspace entry's refusal of a component selection that no
/// general Part 1 decode serves today.
const WORKSPACE_SUBSET_REFUSAL: &str =
    "component-subset full decode is not enabled for this HTJ2K profile";
/// `decode_component_info`'s refusal of a request that R7 or R8 serves.
const DESCRIPTOR_REFUSAL: &str = "native component descriptors are resolved for the general Part 1 path, native HTJ2K component grids and unequal native Part 1 grids; other planes follow decode_shape";
/// A caller-owned write of R8's whole image for a component subset into
/// storage for the subset.
const SUBSET_WRITE_REFUSAL: &str = "target image info must match decoded image info";
/// The refusal of a spatial region of a lossy HT 16-bit greyscale source
/// that R14 does not serve.
const R14_REFUSAL: &str = "lossy HT spatial regions require raw planar component zero, no tile or layer limit, and zero through two discarded levels";

/// The settled decision that covers a difference, if any.
fn cover(difference: &Difference) -> Option<u8> {
    match difference {
        Difference::Other(detail) if detail == WHOLE_FOR_SUBSET => Some(11),
        Difference::Refuses(detail) if detail == SUBSET_WRITE_REFUSAL => Some(11),
        Difference::Refuses(detail)
            if [
                R7_JPH_REFUSAL,
                WORKSPACE_SUBSET_REFUSAL,
                DESCRIPTOR_REFUSAL,
                R14_REFUSAL,
            ]
            .contains(&detail.as_str()) =>
        {
            Some(10)
        }
        _ => None,
    }
}

/// The 70x50 8-bit descriptors of `components` source components, each
/// with `origin` on its grid.
fn origin_descriptors(components: u16, origin: (u32, u32)) -> Vec<ComponentInfo> {
    (0..components)
        .map(|component| ComponentInfo {
            source_component: Some(component),
            width: 70,
            height: 50,
            x_origin: origin.0,
            y_origin: origin.1,
            horizontal_separation: 1,
            vertical_separation: 1,
            sample_format: SampleFormat::U8,
        })
        .collect()
}

/// R8's descriptors for an image whose origin is (5, 3): every component's
/// origin is zero, where the general path reports (5, 3).
fn origin_difference(components: u16) -> Difference {
    Difference::Other(format!(
        "descriptors {:?}; general {:?}",
        origin_descriptors(components, (0, 0)),
        origin_descriptors(components, (5, 3))
    ))
}

/// Every difference between today's full-decode answers and the general
/// path's, each with its settled decision. Each is #219, a refusal today of
/// a request that the general path serves, or R8's descriptor origins,
/// which no decision covers.
fn expected_full() -> Vec<Covered> {
    let refuses = |detail: &str| Difference::Refuses(detail.to_string());
    vec![
        // Uncovered: for an image origin other than zero, R8's descriptors
        // place every component at zero; the general path places each at
        // the image origin on its grid. Samples and `ImageInfo` agree. No
        // settled decision covers this change, which retiring R8 makes.
        Covered {
            decision: None,
            endpoints: &["decode"],
            fixtures: &["grey8-origin"],
            requests: &["whole", "identity", "component"],
            layouts: BOTH,
            difference: origin_difference(1),
        },
        Covered {
            decision: None,
            endpoints: &["decode"],
            fixtures: &["rgb8-origin-tiles"],
            requests: &["whole", "identity"],
            layouts: BOTH,
            difference: origin_difference(3),
        },
        Covered {
            decision: None,
            endpoints: &["decode_htj2k_with_workspace"],
            fixtures: &["grey8-origin"],
            requests: &["whole"],
            layouts: BOTH,
            difference: origin_difference(1),
        },
        Covered {
            decision: None,
            endpoints: &["decode_htj2k_with_workspace"],
            fixtures: &["rgb8-origin-tiles"],
            requests: &["whole"],
            layouts: BOTH,
            difference: origin_difference(3),
        },
        // #219: R8 answers a component subset of a three-component image
        // with the whole image, which a write sized for the subset refuses.
        // Decision 11: retiring R8 corrects it.
        Covered {
            decision: Some(11),
            endpoints: &["decode"],
            fixtures: R8_RGB,
            requests: &["component", "components"],
            layouts: BOTH,
            difference: Difference::Other(WHOLE_FOR_SUBSET.into()),
        },
        Covered {
            decision: Some(11),
            endpoints: &["decode_into"],
            fixtures: R8_RGB,
            requests: &["component", "components"],
            layouts: BOTH,
            difference: refuses(SUBSET_WRITE_REFUSAL),
        },
        // R7 refuses component selections of a JPH file, which the general
        // path serves: decision 10, additive success.
        Covered {
            decision: Some(10),
            endpoints: &[
                "decode",
                "decode_shape",
                "decode_into",
                "decode_htj2k_with_workspace",
            ],
            fixtures: &["lossy-grey16-jph", "lossy-rgb8-jph"],
            requests: &["identity", "component"],
            layouts: BOTH,
            difference: refuses(R7_JPH_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoints: &[
                "decode",
                "decode_shape",
                "decode_into",
                "decode_htj2k_with_workspace",
            ],
            fixtures: &["lossy-rgb8-jph"],
            requests: &["components"],
            layouts: BOTH,
            difference: refuses(R7_JPH_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoints: &["decode_component_info"],
            fixtures: &["lossy-grey16-jph", "lossy-rgb8-jph"],
            requests: &["identity", "component"],
            layouts: PLANAR,
            difference: refuses(R7_JPH_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoints: &["decode_component_info"],
            fixtures: &["lossy-rgb8-jph"],
            requests: &["components"],
            layouts: PLANAR,
            difference: refuses(R7_JPH_REFUSAL),
        },
        // The HTJ2K workspace entry refuses every component selection that
        // R8 takes, and so does not fall back: decision 10, additive
        // success.
        Covered {
            decision: Some(10),
            endpoints: &["decode_htj2k_with_workspace"],
            fixtures: R8_ALL,
            requests: &["identity", "component"],
            layouts: BOTH,
            difference: refuses(WORKSPACE_SUBSET_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoints: &["decode_htj2k_with_workspace"],
            fixtures: R8_RGB,
            requests: &["components"],
            layouts: BOTH,
            difference: refuses(WORKSPACE_SUBSET_REFUSAL),
        },
        // decode_component_info refuses every planar component request that
        // R7 or R8 takes; the general path resolves the descriptors of its
        // image. Decision 10, additive success.
        Covered {
            decision: Some(10),
            endpoints: &["decode_component_info"],
            fixtures: R7_ALL,
            requests: &["whole"],
            layouts: PLANAR,
            difference: refuses(DESCRIPTOR_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoints: &["decode_component_info"],
            fixtures: R8_ALL,
            requests: &["whole", "identity", "component"],
            layouts: PLANAR,
            difference: refuses(DESCRIPTOR_REFUSAL),
        },
        Covered {
            decision: Some(10),
            endpoints: &["decode_component_info"],
            fixtures: R8_RGB,
            requests: &["components"],
            layouts: PLANAR,
            difference: refuses(DESCRIPTOR_REFUSAL),
        },
    ]
}

/// Every difference between today's partial answers and the general path's,
/// each with its settled decision: R14's family refuses the spatial
/// regions of a lossy HT 16-bit greyscale JPH file, which the general path
/// serves. Decision 10, additive success.
fn expected_partial() -> Vec<Covered> {
    let windows: &[&str] = &[
        "grid-0-0",
        "grid-1-0",
        "grid-2-0",
        "grid-0-1",
        "grid-1-1",
        "grid-2-1",
        "interior",
        "edge",
        "whole-window",
        "sample",
        "interior-discard-1",
        "interior-discard-2",
        "interior-all-components",
        "interior-layer-limited",
        "interior-codestream-domain",
    ];
    let refuses = Difference::Refuses(R14_REFUSAL.into());
    vec![
        Covered {
            decision: Some(10),
            endpoints: &[
                "decode_partial",
                "decode_partial_info",
                "decode_partial_component_info",
                "decode_partial_into",
            ],
            fixtures: &["lossy-grey16-jph"],
            requests: windows,
            layouts: PARTIAL,
            difference: refuses.clone(),
        },
        Covered {
            decision: Some(10),
            endpoints: &[
                "decode_partial",
                "decode_partial_info",
                "decode_partial_into",
            ],
            fixtures: &["lossy-grey16-jph"],
            requests: &["interior-interleaved"],
            layouts: PARTIAL,
            difference: refuses,
        },
    ]
}

/// Every expected difference carries the settled decision that `cover`
/// names, or none where `cover` names none.
fn assert_covered(expected: &[Covered]) {
    for covered in expected {
        assert_eq!(covered.decision, cover(&covered.difference));
    }
}

/// R7 and R8 answer every full-decode request form that they serve as the
/// general path does: samples, `ImageInfo`, descriptors, caller-owned
/// writes and refusals, through `decode`, `decode_shape`,
/// `decode_component_info`, `decode_into` and the HTJ2K workspace entry.
/// Each difference is asserted with its settled decision, or as uncovered
/// where none does; #219 is pinned as it is today.
#[test]
fn ht_full_decode_requests_equal_the_general_path() {
    let mut survey = Survey::default();
    let mut workspaces = (Part1DecodeWorkspace::new(), Htj2kDecodeWorkspace::new());
    for (name, input, _) in fixtures() {
        survey_full(name, &input, &mut workspaces, &mut survey);
    }
    // Every form that R7 and R8 serve is exercised, in both layouts.
    let forms = |names: &[&str]| {
        names
            .iter()
            .flat_map(|form| [format!("{form} Planar"), format!("{form} Interleaved")])
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(survey.forms.len(), 2);
    assert_eq!(survey.forms["ht-lossy-full"], forms(&["whole"]));
    assert_eq!(
        survey.forms["ht-lossless-native"],
        forms(&["rendered", "whole", "identity", "component", "components"])
    );
    let expected = expected_full();
    assert_covered(&expected);
    assert_findings(&survey.findings, &expand(&expected));
}

/// R14 answers every partial request form that it serves as the general
/// path does, through a window sequence that reuses one workspace:
/// samples, `ImageInfo`, descriptors, caller-owned writes and refusals,
/// through `decode_partial`, `decode_partial_info`,
/// `decode_partial_component_info` and `decode_partial_into`.
#[test]
fn ht_partial_requests_equal_the_general_path() {
    let mut survey = Survey::default();
    let mut workspace = Part1DecodeWorkspace::new();
    for (name, input, _) in fixtures() {
        survey_partial(name, &input, &mut workspace, &mut survey);
    }
    // Every window form that R14 serves is exercised: whole-image,
    // interior, edge and one-sample windows, a window grid, windows and
    // whole images at reduced resolutions, and codestream-domain requests.
    assert_eq!(survey.forms.len(), 1);
    assert_eq!(
        survey.forms["ht-lossy-partial"],
        [
            "edge",
            "grid-0-0",
            "grid-0-1",
            "grid-1-0",
            "grid-1-1",
            "grid-2-0",
            "grid-2-1",
            "interior",
            "interior-codestream-domain",
            "interior-discard-1",
            "interior-discard-2",
            "reduced-1",
            "reduced-1-codestream-domain",
            "reduced-2",
            "sample",
            "whole-window",
        ]
        .into_iter()
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
    );
    let expected = expected_partial();
    assert_covered(&expected);
    assert_findings(&survey.findings, &expand(&expected));
}

/// The general path's work-counted decode of `options` on the input's
/// HTJ2K codestream.
fn general_work(input: &[u8], options: &PartialDecodeOptions) -> (Image, Part1DecodeWork) {
    let metadata = inspect(input, &InspectOptions::default()).unwrap();
    let codestream_bytes = primary_htj2k_codestream_bytes(input, &metadata)
        .unwrap()
        .unwrap();
    SourceDecoder::open(SliceSource::new(codestream_bytes))
        .unwrap()
        .decode_with_work(options, None)
        .unwrap()
}

/// R7, R8 and R14 count no work: the facade calls that reach them return
/// no `Part1DecodeWork`, which only `SourceDecoder` reports. The general
/// path counts every component request they serve, with the same samples,
/// so after retirement the counts follow the work done (decision 9). A
/// full decode synthesises no tile-component in part.
#[test]
fn ht_route_requests_are_counted_by_the_general_path() {
    let mut counted = 0;
    for (name, input, _) in fixtures() {
        let components = image_of(&input).components;
        for (label, options) in requests(components) {
            if options.mode != DecodeMode::Components {
                continue;
            }
            let options = options.with_target_layout(ComponentLayout::Planar);
            let Ok((routed, route)) = decode_with_route(&input, &options) else {
                continue;
            };
            if !native_route(route) || label == "component" || label == "components" {
                // R8's subsets are #219's whole images.
                continue;
            }
            let request = PartialDecodeOptions::default()
                .with_components(options.requested_components.clone());
            let (image, work) = general_work(&input, &request);
            assert_eq!(image.data, routed.data, "{name} {label}");
            assert!(work.code_blocks_decoded > 0 && work.tier1_coefficients > 0);
            assert_eq!(work.windowed_synthesis_component_tiles, 0, "{name} {label}");
            counted += 1;
        }
        let image = image_of(&input);
        for (label, options) in partial_requests(image.width, image.height, components) {
            let Ok((routed, DecodeRoute::HtLossyPartial)) =
                decode_partial_with_route(&input, &options)
            else {
                continue;
            };
            let (image, work) = general_work(&input, &options);
            assert_eq!(image, routed, "{name} {label}");
            assert!(work.code_blocks_decoded > 0 && work.tier1_coefficients > 0);
            counted += 1;
        }
    }
    assert!(counted > 50, "{counted}");
}

/// The Part 4 HTJ2K inputs and the HT Vegas candidate, relative to the root
/// of the local approved test-data artefact store.
pub(super) fn probe_paths(root: &std::path::Path) -> Vec<String> {
    let files = "jpeg-2000/conformance/15444-4-2024-ed4/files";
    let mut paths = Vec::new();
    for (directory, extension) in [
        ("htj2k_bsets_profile0", ".j2k"),
        ("htj2k_bsets_profile1", ".j2k"),
        ("testfiles_jph", ".jph"),
    ] {
        let mut stack = vec![format!("{files}/{directory}")];
        while let Some(directory) = stack.pop() {
            for entry in std::fs::read_dir(root.join(&directory)).unwrap() {
                let entry = entry.unwrap();
                let path = format!("{directory}/{}", entry.file_name().into_string().unwrap());
                if entry.file_type().unwrap().is_dir() {
                    stack.push(path);
                } else if path.ends_with(extension) {
                    paths.push(path);
                }
            }
        }
    }
    paths.sort();
    paths.push(format!("{files}/codestreams_hifi/hifi_ht1_02.j2k"));
    paths.push("spacenet-psrgb16-v1/lossy-vegas-candidate/representation/payload.j2c".into());
    paths
}

/// The probe's full-decode requests: the whole image in both layouts,
/// rendered output, the last component and a layer limit.
fn probe_full_requests(components: u16) -> Vec<(String, DecodeOptions)> {
    let base = DecodeOptions::default().with_mode(DecodeMode::Components);
    let mut requests = vec![
        (
            "rendered".to_string(),
            DecodeOptions::default().with_mode(DecodeMode::Rendered),
        ),
        (
            "layer-limited Planar".into(),
            base.clone().with_max_quality_layers(Some(1)),
        ),
        (
            "component Planar".into(),
            base.clone()
                .with_requested_components(ComponentSelection::Indices(vec![components - 1])),
        ),
    ];
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        requests.push((
            format!("whole {layout:?}"),
            base.clone().with_target_layout(layout),
        ));
    }
    requests
}

/// The local, read-only realistic-input probe of R7, R8 and R14. It reads
/// the Part 4 HTJ2K profile 0 and 1 codestreams, the high-fidelity HT
/// codestream, the JPH files and the HT Vegas candidate under the artefact
/// root that `EMUELLA_HT_ROUTE_PROBE_ROOT` names into memory, answers each
/// request as the dispatch does and as the general path does, writes
/// nothing, and prints one JSON line per input carrying only its identity,
/// size, the route of each request, the number of requests a native route
/// took and the verdict. It fails on any difference that no settled
/// decision covers.
#[test]
#[ignore = "reads the local approved stores named by EMUELLA_HT_ROUTE_PROBE_ROOT"]
fn realistic_input_ht_route_probe() {
    let root = std::path::PathBuf::from(
        std::env::var_os("EMUELLA_HT_ROUTE_PROBE_ROOT")
            .expect("EMUELLA_HT_ROUTE_PROBE_ROOT names the artefact root"),
    );
    let mut uncovered = Vec::new();
    for path in probe_paths(&root) {
        let input = std::fs::read(root.join(&path)).unwrap();
        let digest = sha256_hex(&input);
        let image = image_of(&input);
        let mut routes = Vec::new();
        let mut taken = 0;
        let mut differences = Vec::<(String, Option<u8>)>::new();
        let mut note = |label: &str, difference: Option<Difference>| {
            if let Some(difference) = difference {
                let covered = cover(&difference);
                differences.push((format!("{label}: {difference:?}"), covered));
            }
        };
        for (label, options) in probe_full_requests(image.components) {
            let routed = decode_with_route(&input, &options);
            routes.push(format!(
                "{label}: {}",
                routed.as_ref().map_or_else(
                    |error| format!("refused ({})", detail(error)),
                    |(_, route)| { route.name().to_string() }
                )
            ));
            let native = matches!(&routed, Ok((_, route)) if native_route(*route));
            let refused = routed.is_err();
            if !native && !refused {
                continue;
            }
            let general = general_answer(&input, &options);
            if refused && general.is_err() {
                continue;
            }
            taken += 1;
            let routed = routed.map(|(image, _)| image);
            note(
                &label,
                decode_difference(&input, &options, &routed, &general),
            );
            if let Ok(general) = &general {
                note(
                    &format!("{label} decode_into"),
                    write_difference(general, &path, |target| {
                        decode_into(&input, target, &options)
                    }),
                );
            }
        }
        let partial = partial_requests(image.width, image.height, image.components);
        for (label, options) in partial.into_iter().filter(|(label, _)| {
            ["interior", "edge", "interior-discard-1", "reduced-1"].contains(&label.as_str())
        }) {
            let routed = decode_partial_with_route(&input, &options);
            routes.push(format!(
                "partial {label}: {}",
                routed.as_ref().map_or_else(
                    |error| format!("refused ({})", detail(error)),
                    |(_, route)| { route.name().to_string() }
                )
            ));
            let native = matches!(&routed, Ok((_, route)) if native_route(*route));
            let general = decode_partial_general_part1(&input, &options);
            if !native && !(routed.is_err() && general.is_ok()) {
                continue;
            }
            taken += 1;
            let routed = routed.map(|(image, _)| image);
            note(
                &format!("partial {label}"),
                outcome_difference(&routed, &general),
            );
            if let Ok(general) = &general {
                let mut workspace = Part1DecodeWorkspace::new();
                note(
                    &format!("partial {label} decode_partial_into"),
                    write_difference(general, &path, |target| {
                        decode_partial_into_with_workspace(&input, target, &options, &mut workspace)
                    }),
                );
            }
        }
        let decisions = differences
            .iter()
            .filter_map(|(_, covered)| *covered)
            .collect::<BTreeSet<_>>();
        let verdict = if taken == 0 {
            "not-taken".to_string()
        } else if differences.is_empty() {
            "bit-identical".to_string()
        } else if differences.iter().all(|(_, covered)| covered.is_some()) {
            format!(
                "{} of {taken} differ, covered by decision {}",
                differences.len(),
                decisions
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(" and ")
            )
        } else {
            uncovered.push(path.clone());
            "differs".to_string()
        };
        let list = |items: &mut dyn Iterator<Item = &String>| {
            items
                .map(|item| json_string(item))
                .collect::<Vec<_>>()
                .join(",")
        };
        println!(
            "{{\"path\":{},\"sha256\":\"{digest}\",\"width\":{},\"height\":{},\"components\":{},\"routes\":[{}],\"taken\":{taken},\"verdict\":\"{verdict}\",\"differences\":[{}]}}",
            json_string(&path),
            image.width,
            image.height,
            image.components,
            list(&mut routes.iter()),
            list(&mut differences.iter().map(|(difference, _)| difference)),
        );
    }
    assert!(uncovered.is_empty(), "{uncovered:?}");
}
