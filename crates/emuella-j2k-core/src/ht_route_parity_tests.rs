//! Parity of the retired native HTJ2K routes R7 (`ht-lossy-full`), R8
//! (`ht-lossless-native`) and R14 (`ht-lossy-partial`) with the general
//! path, which now serves their requests.
//!
//! Fixtures here reach every profile that R7 admitted, and R8's profiles:
//! one and three components; signed and unsigned samples at 8, 10, 12, 15
//! and 16 bits; the reversible component transform; levels 0 to 3; tiles;
//! image and tile origins; layers; RPCL; square and non-square code-blocks;
//! and SOP and EPH. Fixtures also reach every request form that the three
//! routes served, R8's parallel decode at eight workers included. Each
//! request is answered as the dispatch answers it and by the general path:
//! the general Part 1 path admitted on the input's HTJ2K codestream, with the
//! general presentation for rendered output. The comparisons cover samples,
//! `ImageInfo`, component descriptors, caller-owned writes, refusals and
//! work counters, and find no difference.
//!
//! The answers that the retired routes gave are recorded as digests, and the
//! dispatch reproduces each of them on the general path, except where a
//! settled decision corrects the route: decision 11, a component subset
//! that R8 answered with the whole image (emuella-j2k#219), and decision 20,
//! R8's component descriptors at an image origin other than zero. Under
//! decisions 31 and 32 the general path refuses the requests that R8 served
//! above its bound of 256 Mi decoded samples per request.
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
/// of 27, which R8 refused; every fixture's coefficients fit 18 bits, so it
/// is rewritten to signal 18.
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

/// The route that served a fixture's whole image in planar component output
/// before R7 and R8 retired, with the stable name it reported. It records
/// history: no decode reports these routes now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FormerRoute {
    /// R7, the native two-level irreversible HTJ2K full decode.
    HtLossyFull,
    /// R8, the native lossless HTJ2K decode, including its parallel form.
    HtLosslessNative,
    /// The general Part 1 path, which already served the fixture.
    GeneralPart1,
}

impl FormerRoute {
    /// The name the route reported in records and logs.
    const fn name(self) -> &'static str {
        match self {
            Self::HtLossyFull => "ht-lossy-full",
            Self::HtLosslessNative => "ht-lossless-native",
            Self::GeneralPart1 => "general-part1",
        }
    }
}

/// The HTJ2K fixtures and the route that served each one's whole image in
/// planar component output before R7 and R8 retired.
pub(super) fn fixtures() -> Vec<(&'static str, Vec<u8>, FormerRoute)> {
    use FormerRoute::{GeneralPart1, HtLosslessNative as R8, HtLossyFull as R7};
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
            "grey16-l0",
            encode_pattern(small, 1, u16_, |view| encode_htj2k(view, &lossless(0))),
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
        // At 15 bits, so that the transformed components and one level fit
        // the signalled bound of 18.
        (
            "rct15-l1",
            authored(
                |spec| {
                    spec.decomposition_levels = 1;
                    spec.component_transform = true;
                },
                3,
                15,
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
    match admit_general_part1_codestream(codestream_bytes, &parsed).unwrap() {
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
            Some(plan) => plan.decode(options, None),
            None => Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "the general presentation does not render this input",
            )),
        };
    }
    decode_general_part1(input, &metadata, options, &mut general, None)?.ok_or_else(|| {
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
    /// The request forms that the general Part 1 path served on the
    /// fixtures of each route that served them before R7 and R8 retired.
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
        // R8 decoded in parallel when a request allowed more than one
        // worker.
        (
            "whole-8-workers",
            base.clone()
                .with_limits(DecodeLimits::default().with_max_threads(8)),
        ),
        (
            "rendered-8-workers",
            DecodeOptions::default()
                .with_mode(DecodeMode::Rendered)
                .with_limits(DecodeLimits::default().with_max_threads(8)),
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

/// The rendered projection's refusal in the HTJ2K workspace entry.
const RENDERED_REFUSAL: &str =
    "rendered projection from high-bit-depth or signed component samples is not implemented";

/// Whether `difference` is a refusal by the HTJ2K workspace entry that
/// predates the retirement of R7 and R8 and that it keeps, unchanged: it
/// declines a fixture that neither served, and its rendered projection
/// refuses samples above 8 bits or signed samples.
fn kept_workspace_refusal(
    input: &[u8],
    former: FormerRoute,
    label: &str,
    difference: &Difference,
) -> bool {
    let Difference::Refuses(detail) = difference else {
        return false;
    };
    let format = image_of(input).sample_format;
    (former == FormerRoute::GeneralPart1 && detail == "declined as not HTJ2K")
        || (label.starts_with("rendered")
            && (format.bits_per_sample > 8 || format.signed)
            && detail == RENDERED_REFUSAL)
}

/// Compare every full-decode request form on one fixture through `decode`,
/// `decode_shape`, `decode_component_info`, `decode_into` and the HTJ2K
/// workspace entry, each workspace reused across the whole survey.
fn survey_full(
    (name, input, former): (&str, &[u8], FormerRoute),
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
                Ok((_, DecodeRoute::GeneralPart1)) => {
                    survey
                        .forms
                        .entry(former.name())
                        .or_default()
                        .insert(format!("{label} {layout:?}"));
                }
                // The domain adapter's answers are not the retired routes'.
                Ok(_) => continue,
                Err(_) => {}
            }
            let routed = routed.map(|(image, _)| image);
            assert_eq!(decode(input, &options), routed, "{}", place("decode"));
            if options.mode == DecodeMode::Rendered {
                let description = decode_rendered_description(input, &options);
                assert_eq!(
                    description
                        .as_ref()
                        .map(|output| (&output.image, &output.channels)),
                    routed
                        .as_ref()
                        .map(|image| (&image.info, &image.component_info)),
                    "{}",
                    place("decode_rendered_description"),
                );
            }
            survey.note(place("decode"), outcome_difference(&routed, &general));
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
            let htj2k = outcome_difference(&htj2k, &Ok(general.clone()));
            if !htj2k
                .as_ref()
                .is_some_and(|difference| kept_workspace_refusal(input, former, label, difference))
            {
                survey.note(place("decode_htj2k_with_workspace"), htj2k);
            }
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
/// reduced resolutions, reduced whole images, and windows outside the
/// admission of R14, the retired lossy HT partial route.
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
    (name, input, former): (&str, &[u8], FormerRoute),
    workspace: &mut Part1DecodeWorkspace,
    survey: &mut Survey,
) {
    let image = image_of(input);
    for (label, options) in partial_requests(image.width, image.height, image.components) {
        let place = |what: &str| format!("{name} {label} {what}");
        let routed = decode_partial_with_route(input, &options);
        let general = decode_partial_general_part1(input, &options);
        match &routed {
            Ok((_, DecodeRoute::GeneralPart1)) => {
                survey
                    .forms
                    .entry(former.name())
                    .or_default()
                    .insert(label.clone());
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

/// Every fixture's whole image takes the general Part 1 path, those that R7
/// and R8 served included.
#[test]
fn ht_fixtures_take_the_general_path() {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar);
    let mut wrong = Vec::new();
    let mut retired = BTreeMap::<&str, usize>::new();
    for (name, input, former) in fixtures() {
        *retired.entry(former.name()).or_default() += 1;
        let taken = decode_with_route(&input, &options).map(|(_, route)| route);
        if taken != Ok(DecodeRoute::GeneralPart1) {
            wrong.push(format!("{name}: {taken:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(retired["ht-lossy-full"] > 0 && retired["ht-lossless-native"] > 0);
}

/// Findings grouped by request, layout, endpoint and difference, for a
/// readable failure.
fn grouped(findings: &BTreeSet<Finding>) -> Vec<String> {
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

/// Every form in `served`, in both layouts.
fn both_layouts(served: &[&str]) -> BTreeSet<String> {
    served
        .iter()
        .flat_map(|form| [format!("{form} Planar"), format!("{form} Interleaved")])
        .collect()
}

/// The full-decode forms that R8 served: rendered output, the whole image,
/// the identity selection, component subsets and parallel decodes.
const R8_FORMS: &[&str] = &[
    "rendered",
    "whole",
    "identity",
    "component",
    "components",
    "whole-8-workers",
    "rendered-8-workers",
];

/// The partial forms that R14 served: whole-image, interior, edge and
/// one-sample windows, a window grid, windows and whole images at reduced
/// resolutions, and codestream-domain requests.
const R14_FORMS: &[&str] = &[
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
];

/// The dispatch answers every full-decode request form on the fixtures of
/// R7 and R8 as the general path does: samples, `ImageInfo`, descriptors,
/// caller-owned writes and refusals, through `decode`, `decode_shape`,
/// `decode_component_info`, `decode_into` and the HTJ2K workspace entry.
#[test]
fn ht_full_decode_requests_equal_the_general_path() {
    let mut survey = Survey::default();
    let mut workspaces = (Part1DecodeWorkspace::new(), Htj2kDecodeWorkspace::new());
    for (name, input, former) in fixtures() {
        survey_full((name, &input, former), &mut workspaces, &mut survey);
    }
    // Every form that R7 and R8 served is served, in both layouts.
    assert!(survey.forms["ht-lossy-full"].is_superset(&both_layouts(&["whole"])));
    assert!(survey.forms["ht-lossless-native"].is_superset(&both_layouts(R8_FORMS)));
    assert!(
        survey.findings.is_empty(),
        "{:#?}",
        grouped(&survey.findings)
    );
}

/// The dispatch answers every partial request form on the fixtures of R7 as
/// the general path does, through a window sequence that reuses one
/// workspace: samples, `ImageInfo`, descriptors, caller-owned writes and
/// refusals, through `decode_partial`, `decode_partial_info`,
/// `decode_partial_component_info` and `decode_partial_into`.
#[test]
fn ht_partial_requests_equal_the_general_path() {
    let mut survey = Survey::default();
    let mut workspace = Part1DecodeWorkspace::new();
    for (name, input, former) in fixtures() {
        survey_partial((name, &input, former), &mut workspace, &mut survey);
    }
    let r14 = R14_FORMS
        .iter()
        .map(ToString::to_string)
        .collect::<BTreeSet<_>>();
    assert!(survey.forms["ht-lossy-full"].is_superset(&r14));
    assert!(
        survey.findings.is_empty(),
        "{:#?}",
        grouped(&survey.findings)
    );
}

/// One fixture's answers from R7, R8 and R14 before they retired: the
/// fixture; the full-decode forms that R7 or R8 served, as a mask over
/// [`full_forms`], and the SHA-256 digest of their answers; and the same for
/// the partial forms that R14 served, over [`partial_forms`]. The component
/// subsets of a three-component image that R8 served are left out: R8
/// answered each with the whole image (emuella-j2k#219), which settled
/// decision 11 corrects.
type Recorded = (&'static str, u32, &'static str, u32, &'static str);

/// The fixtures whose descriptors settled decision 20 corrects. Their
/// digests omit the descriptors.
const ORIGIN_FIXTURES: &[&str] = &["grey8-origin", "rgb8-origin-tiles"];

/// The full-decode request forms of an input, in both layouts.
pub(super) fn full_forms(input: &[u8]) -> Vec<(String, DecodeOptions)> {
    requests(image_of(input).components)
        .into_iter()
        .flat_map(|(label, options)| {
            [ComponentLayout::Planar, ComponentLayout::Interleaved].map(|layout| {
                (
                    format!("{label} {layout:?}"),
                    options.clone().with_target_layout(layout),
                )
            })
        })
        .collect()
}

/// The partial request forms of an input.
pub(super) fn partial_forms(input: &[u8]) -> Vec<(String, PartialDecodeOptions)> {
    let image = image_of(input);
    partial_requests(image.width, image.height, image.components)
}

/// The SHA-256 digest of the answers to the forms that `mask` names, in
/// order, and the route of each: `ImageInfo`, the descriptors unless `name`
/// is one of [`ORIGIN_FIXTURES`], and the samples.
pub(super) fn answers_digest<T>(
    name: &str,
    mask: u32,
    forms: &[(String, T)],
    decode: impl Fn(&T) -> Result<(Image, DecodeRoute)>,
) -> (String, Vec<DecodeRoute>) {
    assert_eq!(
        mask.checked_shr(forms.len() as u32).unwrap_or(0),
        0,
        "{name}: a recorded form"
    );
    let mut answers = Vec::new();
    let mut routes = Vec::new();
    for (bit, (label, options)) in forms.iter().enumerate() {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let (image, route) =
            decode(options).unwrap_or_else(|error| panic!("{name} {label}: {error:?}"));
        routes.push(route);
        answers.extend_from_slice(format!("{:?}", image.info).as_bytes());
        if !ORIGIN_FIXTURES.contains(&name) {
            answers.extend_from_slice(format!("{:?}", image.component_info).as_bytes());
        }
        match &image.data {
            ImageData::Planes(planes) => {
                planes
                    .iter()
                    .for_each(|plane| answers.extend_from_slice(plane));
            }
            ImageData::Interleaved(samples) => answers.extend_from_slice(samples),
        }
    }
    (sha256_hex(&answers), routes)
}

/// The answers of R7, R8 and R14 before they retired, recorded with
/// [`answers_digest`].
const RECORDED: &[Recorded] = &[
    (
        "grey8-l0",
        0xf00ff,
        "7d9b0bbf05a8b19abc28b81b089ddeece2a9ef75e18794b658766dd20fbb6343",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l1",
        0xf00ff,
        "7d9b0bbf05a8b19abc28b81b089ddeece2a9ef75e18794b658766dd20fbb6343",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey16-l0",
        0x300fc,
        "2692c232e27b64416693a430321d2089a0d1747cad9878bc07e0f1636cb9f2b8",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey16-l1",
        0x300fc,
        "2692c232e27b64416693a430321d2089a0d1747cad9878bc07e0f1636cb9f2b8",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-l0",
        0xf003f,
        "c4d3fcd173f6ead502d8148fc094510bd1447078730e5da7eb5ceedd37261a12",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-l1",
        0xf003f,
        "c4d3fcd173f6ead502d8148fc094510bd1447078730e5da7eb5ceedd37261a12",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb16-l0",
        0x3003c,
        "768a9e4740f2faa02be21a6c6cd7a602aff448179fcdf8b163ea5d4038dfc0d3",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-l1-large",
        0xf003f,
        "1ce338d942ca7273626e255f1c0bdfa9bde1b3ff9c28bdc9b2cb2d2935194af6",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l1-jph",
        0xf00ff,
        "7d9b0bbf05a8b19abc28b81b089ddeece2a9ef75e18794b658766dd20fbb6343",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-l0-jph",
        0xf003f,
        "c4d3fcd173f6ead502d8148fc094510bd1447078730e5da7eb5ceedd37261a12",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb16-l1-jph",
        0x3003c,
        "768a9e4740f2faa02be21a6c6cd7a602aff448179fcdf8b163ea5d4038dfc0d3",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rct-l1",
        0xf003f,
        "e0527e3d646aede4a5ca3a50a2ce4504d9a67fb6155954d31ad7f1f80da7efc9",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey12-l0",
        0x300fc,
        "178bab9406d598578ee3dab3756ba503af377bc3349cb42e871ef92de0ddf36d",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-tiles",
        0xf00ff,
        "c1928ea55535f56b91fc5e545740c879a64ef0b9f3ece194b42e5c83598a6a08",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-tiles",
        0xf003f,
        "38acdaf5279554bcf1be74ecb857f9d6e91a47adc99fa9b8158f9cf18f08a1c2",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l2",
        0xf00ff,
        "c1928ea55535f56b91fc5e545740c879a64ef0b9f3ece194b42e5c83598a6a08",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l3-cb64",
        0xf00ff,
        "c1928ea55535f56b91fc5e545740c879a64ef0b9f3ece194b42e5c83598a6a08",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-l1-layers",
        0xf003f,
        "38acdaf5279554bcf1be74ecb857f9d6e91a47adc99fa9b8158f9cf18f08a1c2",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l1-rpcl",
        0xf00ff,
        "c1928ea55535f56b91fc5e545740c879a64ef0b9f3ece194b42e5c83598a6a08",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l1-cb32",
        0xf00ff,
        "c1928ea55535f56b91fc5e545740c879a64ef0b9f3ece194b42e5c83598a6a08",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-sop",
        0xf003f,
        "38acdaf5279554bcf1be74ecb857f9d6e91a47adc99fa9b8158f9cf18f08a1c2",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey12-l1",
        0x300fc,
        "168ea4d4cd532e91f2b57ff58d553ca95461e3179e923cd27504974f55b0db9e",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8s-l0",
        0x300fc,
        "7c837aa6dc73e67f6f914cae4dce0b718d867fc11a132b43cf339fa8b8c7d0e2",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey16s-l1",
        0x300fc,
        "ff90c986b5595aa666c77c84d59d0cbaf848fc2e512dded70aca60b420e2d3f8",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8s-l0",
        0x3003c,
        "11a2dd0608be5de9f522e7fa7a36da8ad57c4b2f4beea8b7ab993544e99a2362",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8s-l1",
        0x3003c,
        "11a2dd0608be5de9f522e7fa7a36da8ad57c4b2f4beea8b7ab993544e99a2362",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rct8s-l1",
        0x3003c,
        "11a2dd0608be5de9f522e7fa7a36da8ad57c4b2f4beea8b7ab993544e99a2362",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rct15-l1",
        0x3003c,
        "465bcb69ce605a5a7fbea88d9d997ca368d1a914a994a4c9b59500a76cb8197d",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rct16s-l0",
        0x3003c,
        "cb4c109bc2c026f0854f753d678ca066cb29af1c9632fdb9ae874f8cb0d216d8",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rct8-l0",
        0xf003f,
        "38acdaf5279554bcf1be74ecb857f9d6e91a47adc99fa9b8158f9cf18f08a1c2",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-origin",
        0xf00ff,
        "79569f608521aa78691f363d4430c2c9316c2bd0cf60d6c0257346600caf691d",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "rgb8-origin-tiles",
        0xf003f,
        "a4709fc95fbd5aec4cf37653331bfc066bcbd45785bd16a744c4493ab24ed397",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey8-l1-cb-wide",
        0xf00ff,
        "c1928ea55535f56b91fc5e545740c879a64ef0b9f3ece194b42e5c83598a6a08",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "grey10-l1",
        0x300fc,
        "0933f25a5d869151e69397eabf8e3812b42f4276f50ed8ed75cca4d8cb98233a",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "lossy-grey8",
        0x3000c,
        "1dea59c9fbb601ca27ae5a09b74c60f6d21405010355644eb823cd60f4857c6d",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "lossy-rgb8",
        0x3000c,
        "a30445aa8e338c0b6ad41a9f6309c61622fa11bc06688450a95c81d338119c9a",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "lossy-grey16",
        0x3000c,
        "668190e50d44e2fd34a72da7f46d2d8e7e5a5bc5fd499fbed9d4381d13137e07",
        0x183fff,
        "8841f905248a7cb46dc4a62b7533039762fc1f2163aa12826075134a31b1be56",
    ),
    (
        "lossy-rgb16",
        0x3000c,
        "932ff9aad10eebb382152824ae5a5c8562119c580398dacf37593100cfc06f8b",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "lossy-grey16-large",
        0x3000c,
        "568a395a34d3415e56fd887a7972359caf929b1f4c9d944266dec73da8043daf",
        0x183fff,
        "ff895a635a3e213095faaf6fa63a936784ffb13a5f6226ff18633f652058c66e",
    ),
    (
        "lossy-rgb8-large",
        0x3000c,
        "41bf83060b852f74117bbe846bef558f05e2727e34aa81aba203025bbcb22ed8",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "lossy-grey16-jph",
        0x3000c,
        "668190e50d44e2fd34a72da7f46d2d8e7e5a5bc5fd499fbed9d4381d13137e07",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
    (
        "lossy-rgb8-jph",
        0x3000c,
        "a30445aa8e338c0b6ad41a9f6309c61622fa11bc06688450a95c81d338119c9a",
        0x0,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ),
];

/// The dispatch gives every answer that R7, R8 and R14 gave, on the general
/// Part 1 path: samples, `ImageInfo` and component descriptors, for full and
/// partial requests, except where settled decisions 11 and 20 correct them.
#[test]
fn general_path_reproduces_the_retired_ht_route_answers() {
    let fixtures = fixtures();
    let (mut full_served, mut partial_served) = (0, 0);
    for (name, full, full_digest, partial, partial_digest) in RECORDED {
        let (_, input, _) = fixtures
            .iter()
            .find(|(fixture, _, _)| fixture == name)
            .unwrap_or_else(|| panic!("{name}: a recorded fixture"));
        let (digest, routes) = answers_digest(name, *full, &full_forms(input), |options| {
            decode_with_route(input, options)
        });
        assert_eq!(digest, *full_digest, "{name}: full-decode answers");
        assert!(
            routes
                .iter()
                .all(|route| *route == DecodeRoute::GeneralPart1)
        );
        let (digest, routes) = answers_digest(name, *partial, &partial_forms(input), |options| {
            decode_partial_with_route(input, options)
        });
        assert_eq!(digest, *partial_digest, "{name}: partial answers");
        assert!(
            routes
                .iter()
                .all(|route| *route == DecodeRoute::GeneralPart1)
        );
        full_served += full.count_ones();
        partial_served += partial.count_ones();
    }
    // Every fixture of R7 and R8 is recorded.
    for (name, _, former) in &fixtures {
        assert_eq!(
            *former != FormerRoute::GeneralPart1,
            RECORDED.iter().any(|(recorded, ..)| recorded == name),
            "{name}"
        );
    }
    assert_eq!((full_served, partial_served), (350, 32));
}

/// Settled decision 11 (emuella-j2k#219): a component subset of a
/// three-component image that R8 served is that subset, on the general Part 1
/// path, where R8 answered with every component.
#[test]
fn component_subsets_of_retired_lossless_images_are_the_subsets() {
    let mut checked = 0;
    for (name, input, former) in fixtures() {
        if former != FormerRoute::HtLosslessNative || image_of(&input).components != 3 {
            continue;
        }
        let whole = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Planar);
        let whole_image = decode(&input, &whole).unwrap();
        let ImageData::Planes(planes) = &whole_image.data else {
            unreachable!()
        };
        for indices in [vec![2_u16], vec![2, 0]] {
            let options = whole
                .clone()
                .with_requested_components(ComponentSelection::Indices(indices.clone()));
            let (image, route) = decode_with_route(&input, &options).unwrap();
            assert_eq!(route, DecodeRoute::GeneralPart1, "{name} {indices:?}");
            let selected = |index: &u16| usize::from(*index);
            assert_eq!(
                image.info.components,
                u16::try_from(indices.len()).unwrap(),
                "{name} {indices:?}"
            );
            assert_eq!(
                image.data,
                ImageData::Planes(
                    indices
                        .iter()
                        .map(|i| planes[selected(i)].clone())
                        .collect()
                ),
                "{name} {indices:?}"
            );
            assert_eq!(
                image.component_info,
                indices
                    .iter()
                    .map(|i| whole_image.component_info[selected(i)].clone())
                    .collect::<Vec<_>>(),
                "{name} {indices:?}"
            );
            // A caller-owned write sized for the subset takes it.
            let (written, untouched) = write_padded(&image.info, &planes_of(&image), |target| {
                decode_into(&input, target, &options)
            });
            assert_eq!(written, Ok(image.data.clone()), "{name} {indices:?}");
            assert!(untouched, "{name} {indices:?}");
            checked += 1;
        }
    }
    assert!(checked >= 30, "{checked}");
}

/// Settled decision 20: the descriptors of an image that R8 served place
/// each component at the image origin on its grid, where R8 placed each at
/// zero. Samples and `ImageInfo` are R8's, as the recorded digests show.
#[test]
fn retired_lossless_descriptors_take_the_image_origin() {
    let fixtures = fixtures();
    for (name, components) in [("grey8-origin", 1), ("rgb8-origin-tiles", 3)] {
        let (_, input, former) = fixtures
            .iter()
            .find(|(fixture, _, _)| *fixture == name)
            .unwrap();
        assert_eq!(*former, FormerRoute::HtLosslessNative);
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Planar);
        let expected = origin_descriptors(components, (5, 3));
        let (image, route) = decode_with_route(input, &options).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        assert_eq!(image.component_info, expected, "{name}");
        assert_eq!(decode_component_info(input, &options).unwrap(), expected);
        let htj2k = decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new())
            .unwrap()
            .unwrap();
        assert_eq!(htj2k.component_info, expected, "{name}");
    }
}

/// A single-tile lossless HTJ2K codestream of 8448 by 8192 8-bit samples at
/// `levels` levels, above the general path's whole-image bound of 64 Mi
/// samples per component, whose packets are all empty: every sample is the
/// level shift, 128.
fn above_the_component_bound(levels: u8) -> Vec<u8> {
    let (width, height) = (8448_u32, 8192_u32);
    let info = ImageInfo::new(
        64,
        64,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        ComponentLayout::Planar,
    )
    .unwrap();
    let samples = vec![128_u8; 64 * 64];
    let planes = [Plane::new(&samples, 64, 64, 64, SampleFormat::U8).unwrap()];
    let mut bytes = encode_htj2k(
        ImageView::Planar {
            info: &info,
            planes: &planes,
        },
        &Htj2kEncodeOptions::default().with_decomposition_levels(levels),
    )
    .unwrap();
    let find = |bytes: &[u8], marker: [u8; 2]| {
        bytes
            .windows(2)
            .position(|window| window == marker)
            .unwrap()
    };
    // Xsiz, Ysiz, XTsiz and YTsiz follow Lsiz and Rsiz.
    let siz = find(&bytes, [0xff, 0x51]);
    for (offset, value) in [(6, width), (10, height), (22, width), (26, height)] {
        bytes[siz + offset..siz + offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    // One empty packet per resolution, then the tile-part length.
    let sot = find(&bytes, [0xff, 0x90]);
    let sod = find(&bytes, [0xff, 0x93]);
    bytes.truncate(sod + 2);
    bytes.extend(core::iter::repeat_n(0_u8, usize::from(levels) + 1));
    let psot = u32::try_from(bytes.len() - sot).unwrap();
    bytes[sot + 6..sot + 10].copy_from_slice(&psot.to_be_bytes());
    bytes.extend_from_slice(&[0xff, 0xd9]);
    bytes
}

/// Settled decision 10: R8 decoded the whole image of a single-tile lossless
/// codestream at any size, above the general path's whole-image bound of
/// 64 Mi samples per component, and the general Part 1 path keeps R8's
/// admission predicate for that bound alone, so it decodes such an image as
/// R8 did, within the request's decode limits.
#[test]
fn single_tile_lossless_images_above_the_component_bound_decode() {
    for levels in [0, 1] {
        let input = above_the_component_bound(levels);
        let parsed = codestream::parse(&input).unwrap();
        assert!(!codestream::general_part1_components_are_bounded(
            &parsed.siz
        ));
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Planar);
        let (image, route) = decode_with_route(&input, &options).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1, "level {levels}");
        assert_eq!((image.info.width, image.info.height), (8448, 8192));
        let ImageData::Planes(planes) = &image.data else {
            unreachable!()
        };
        assert!(
            planes[0].iter().all(|sample| *sample == 128),
            "level {levels}"
        );
        assert_eq!(
            decode_shape(&input, &options)
                .unwrap()
                .image_info()
                .unwrap(),
            image.info
        );
        assert_eq!(
            decode_component_info(&input, &options).unwrap(),
            image.component_info
        );
        let mut storage = vec![0_u8; 8448 * 8192];
        {
            let mut planes =
                [PlaneMut::new(&mut storage, 8448, 8192, 8448, SampleFormat::U8).unwrap()];
            decode_into(
                &input,
                &mut ImageViewMut::Planar {
                    info: &image.info,
                    planes: &mut planes,
                },
                &options,
            )
            .unwrap();
        }
        assert!(
            storage.iter().all(|sample| *sample == 128),
            "level {levels}"
        );
        // The request's decode limits still bound the decode.
        let limited = options
            .clone()
            .with_limits(DecodeLimits::default().with_max_output_samples(8448 * 8192 - 1));
        assert!(decode(&input, &limited).is_err(), "level {levels}");
    }
}

/// A single-tile lossless HTJ2K codestream of `components` unsigned 8-bit
/// components of `width` by `height` samples, without decomposition levels,
/// with the reversible component transform when `transform`, whose packets
/// are all empty: every sample is the level shift, 128. The retired R8 route
/// admitted it.
fn empty_single_tile_lossless(
    width: u32,
    height: u32,
    components: u16,
    transform: bool,
) -> Vec<u8> {
    // The transformed chroma components need one more bit than the samples.
    let exponent: u8 = if transform { 9 } else { 8 };
    let mut bytes = vec![0xff, 0x4f, 0xff, 0x51];
    bytes.extend_from_slice(&(38 + 3 * components).to_be_bytes());
    // Rsiz signals Part 15 capabilities.
    bytes.extend_from_slice(&0x4000_u16.to_be_bytes());
    for value in [width, height, 0, 0, width, height, 0, 0] {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes.extend_from_slice(&components.to_be_bytes());
    for _ in 0..components {
        bytes.extend_from_slice(&[7, 1, 1]);
    }
    // CAP with Ccap^15 bounding the magnitude bits by the exponent.
    bytes.extend_from_slice(&[0xff, 0x50, 0, 8]);
    bytes.extend_from_slice(&0x0002_0000_u32.to_be_bytes());
    bytes.extend_from_slice(&u16::from(exponent.saturating_sub(8)).to_be_bytes());
    // COD: LRCP, one layer, the transform, no levels, 64 by 64 code-blocks
    // of the HT code-block style, the reversible 5/3 filter.
    bytes.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, u8::from(transform)]);
    bytes.extend_from_slice(&[0, 4, 4, 0x40, 1]);
    // QCD: one guard bit, no quantisation, one subband.
    bytes.extend_from_slice(&[0xff, 0x5c, 0, 4, 0x20, exponent << 3]);
    let sot = bytes.len();
    bytes.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0x93]);
    // One empty packet per component.
    bytes.extend(core::iter::repeat_n(0_u8, usize::from(components)));
    let psot = u32::try_from(bytes.len() - sot).unwrap();
    bytes[sot + 6..sot + 10].copy_from_slice(&psot.to_be_bytes());
    bytes.extend_from_slice(&[0xff, 0xd9]);
    bytes
}

/// Settled decisions 31 and 32: R8 decoded whole images of single-tile
/// lossless codestreams above the general path's 256 Mi decoded samples per
/// request, and, returning every component (emuella-j2k#219), component
/// subsets of such images with the reversible component transform, whose
/// inverse needs every transformed component. The general Part 1 path
/// refuses them with a typed error before it allocates any sample storage,
/// for rendered and component requests, through `decode`,
/// `decode_htj2k_with_workspace` and the caller-owned writes, which leave
/// the caller's storage unwritten; `decode_shape` and
/// `decode_component_info` refuse them too. Subsets within the bound, and
/// every subset of an image without the transform, decode to the subset.
#[test]
fn single_tile_lossless_requests_above_the_decoded_sample_bound_are_refused() {
    let bound = || {
        unsupported(
            UnsupportedFeature::MarkerSegment,
            "the general Part 1 path is bounded to 256 Mi decoded samples per request",
        )
    };
    let rendered_bound = |requested| J2kError::LimitExceeded {
        limit: "max_output_samples",
        requested,
        maximum: 256 * 1024 * 1024,
    };
    let raised = |options: DecodeOptions| {
        options.with_limits(DecodeLimits::default().with_max_output_samples(1 << 31))
    };
    let components = |indices: &[u16], layout| {
        DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(layout)
            .with_requested_components(if indices.is_empty() {
                ComponentSelection::All
            } else {
                ComponentSelection::Indices(indices.to_vec())
            })
    };
    // Every endpoint refuses `options` on `input` with `refusal`, and a
    // caller-owned write of the request's size leaves its storage unwritten.
    let assert_refused = |name: &str, input: &[u8], options: &DecodeOptions, refusal: J2kError| {
        let place = format!("{name} {options:?}");
        assert_eq!(
            decode_with_route(input, options),
            Err(refusal.clone()),
            "{place}"
        );
        assert_eq!(
            decode_shape(input, options),
            Err(refusal.clone()),
            "{place}"
        );
        if options.mode == DecodeMode::Components
            && options.target_layout == ComponentLayout::Planar
        {
            assert_eq!(
                decode_component_info(input, options),
                Err(refusal.clone()),
                "{place}"
            );
        }
        // The HTJ2K workspace entry refuses subsets and layer limits itself.
        let entry = decode_htj2k_with_workspace(input, options, &mut Htj2kDecodeWorkspace::new());
        if matches!(options.requested_components, ComponentSelection::All)
            && options.max_quality_layers.is_none()
        {
            assert_eq!(entry, Err(refusal.clone()), "{place}");
        } else {
            assert!(entry.is_err(), "{place}");
        }
        let parsed = codestream::parse(input).unwrap();
        let (width, height) = (parsed.image_width(), parsed.image_height());
        let count = match &options.requested_components {
            ComponentSelection::Indices(indices) => indices.len(),
            ComponentSelection::All => usize::from(parsed.siz.component_count()),
        };
        let plane = width as usize * height as usize;
        let color_model = if options.mode == DecodeMode::Rendered && count == 3 {
            ColorModel::Rgb
        } else {
            component_decode_color_model(
                &options.requested_components,
                u16::try_from(count).unwrap(),
            )
        };
        let info = ImageInfo::new(
            width,
            height,
            u16::try_from(count).unwrap(),
            SampleFormat::U8,
            color_model,
            options.target_layout,
        )
        .unwrap();
        // Zeroed storage that the refusal leaves unwritten, so untouched.
        let mut storage = vec![0_u8; plane * count];
        for workspace in [false, true] {
            let result = match options.target_layout {
                ComponentLayout::Planar => {
                    let mut planes = storage
                        .chunks_mut(plane)
                        .map(|samples| {
                            PlaneMut::new(samples, width, height, width as usize, SampleFormat::U8)
                                .unwrap()
                        })
                        .collect::<Vec<_>>();
                    let mut target = ImageViewMut::Planar {
                        info: &info,
                        planes: &mut planes,
                    };
                    if workspace {
                        decode_into_with_workspace(
                            input,
                            &mut target,
                            options,
                            &mut Part1DecodeWorkspace::new(),
                        )
                    } else {
                        decode_into(input, &mut target, options)
                    }
                }
                ComponentLayout::Interleaved => {
                    let mut target = ImageViewMut::Interleaved {
                        info: &info,
                        samples: &mut storage,
                        stride_bytes: width as usize * count,
                    };
                    if workspace {
                        decode_into_with_workspace(
                            input,
                            &mut target,
                            options,
                            &mut Part1DecodeWorkspace::new(),
                        )
                    } else {
                        decode_into(input, &mut target, options)
                    }
                }
            };
            assert_eq!(
                result,
                Err(refusal.clone()),
                "{place} workspace {workspace}"
            );
        }
        assert!(storage.iter().all(|sample| *sample == 0), "{place}");
    };

    // Decision 31: a whole image of one component above 256 Mi samples.
    let grey = empty_single_tile_lossless(17408, 17408, 1, false);
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        for indices in [&[][..], &[0]] {
            assert_refused("grey 17408", &grey, &components(indices, layout), bound());
        }
        let rendered = DecodeOptions::default().with_target_layout(layout);
        assert_refused(
            "grey 17408",
            &grey,
            &rendered,
            rendered_bound(17408 * 17408),
        );
        let layers = components(&[], layout).with_max_quality_layers(Some(1));
        assert_refused("grey 17408", &grey, &layers, bound());
        // A caller's raised limit does not lift the general path's bound,
        // which every endpoint then names, for rendered output too.
        for options in [rendered, components(&[], layout), components(&[0], layout)] {
            assert_refused("grey 17408", &grey, &raised(options), bound());
        }
    }
    // The bound is exact: 256 Mi samples are described, one row more is
    // refused.
    let planar = components(&[], ComponentLayout::Planar);
    let at_bound = empty_single_tile_lossless(16384, 16384, 1, false);
    assert_eq!(
        decode_shape(&at_bound, &planar)
            .unwrap()
            .image_info()
            .unwrap()
            .width,
        16384
    );
    assert_eq!(decode_component_info(&at_bound, &planar).unwrap().len(), 1);
    let rendered = raised(DecodeOptions::default());
    assert_eq!(
        decode_shape(&at_bound, &rendered)
            .unwrap()
            .output_components,
        1
    );
    let above = empty_single_tile_lossless(16384, 16385, 1, false);
    assert_refused("grey 16384x16385", &above, &planar, bound());
    assert_refused("grey 16384x16385", &above, &rendered, bound());

    // Decisions 31 and 32: three transformed components of 9472 by 9472
    // samples, 269,156,352 in all. Every request needs the three.
    let rct = empty_single_tile_lossless(9472, 9472, 3, true);
    assert!(
        codestream::signals_component_transform(&rct, &codestream::parse(&rct).unwrap()).unwrap()
    );
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        for indices in [&[][..], &[0, 1, 2], &[0], &[2], &[0, 1]] {
            assert_refused("rct 9472", &rct, &components(indices, layout), bound());
        }
        let rendered = DecodeOptions::default().with_target_layout(layout);
        assert_refused("rct 9472", &rct, &rendered, rendered_bound(3 * 9472 * 9472));
        for options in [rendered, components(&[], layout), components(&[0], layout)] {
            assert_refused("rct 9472", &rct, &raised(options), bound());
        }
    }

    // Without the transform, the whole image is refused, and every subset
    // within the bound decodes to the subset (decision 11).
    let plain = empty_single_tile_lossless(9472, 9472, 3, false);
    assert_refused("plain 9472", &plain, &planar, bound());
    assert_refused(
        "plain 9472",
        &plain,
        &raised(DecodeOptions::default()),
        bound(),
    );
    assert_refused("plain 9472", &plain, &raised(planar.clone()), bound());
    for indices in [&[0][..], &[2], &[0, 1]] {
        let options = components(indices, ComponentLayout::Planar);
        let shape = decode_shape(&plain, &options).unwrap();
        assert_eq!(usize::from(shape.output_components), indices.len());
        assert_eq!(
            decode_component_info(&plain, &options).unwrap().len(),
            indices.len()
        );
    }
    let options = components(&[2], ComponentLayout::Planar);
    let (image, route) = decode_with_route(&plain, &options).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    assert_eq!(image.info.components, 1);
    let ImageData::Planes(planes) = &image.data else {
        unreachable!()
    };
    assert_eq!(planes.len(), 1);
    assert!(planes[0].iter().all(|sample| *sample == 128));
}

/// Crop the `region` of a planar component of `width` samples of
/// `bytes_per_sample` bytes.
fn crop(plane: &[u8], width: u32, bytes_per_sample: usize, region: Region) -> Vec<u8> {
    let row = width as usize * bytes_per_sample;
    (region.y..region.y + region.height)
        .flat_map(|y| {
            let start = y as usize * row + region.x as usize * bytes_per_sample;
            plane[start..start + region.width as usize * bytes_per_sample]
                .iter()
                .copied()
        })
        .collect()
}

/// Every window of a sequence over a lossy 16-bit greyscale image, which R14
/// served through one reused workspace, takes the general Part 1 path and is
/// the window of the whole image at its resolution, through `decode_partial`
/// and through `decode_partial_into` with the reused workspace.
#[test]
fn every_window_of_a_retired_partial_sequence_takes_the_general_path() {
    let fixtures = fixtures();
    let (_, input, _) = fixtures
        .iter()
        .find(|(name, _, _)| *name == "lossy-grey16-large")
        .unwrap();
    let image = image_of(input);
    assert_eq!((image.width, image.height), (300, 260));
    let component_zero = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_components(ComponentSelection::Indices(vec![0]));
    let mut workspace = Part1DecodeWorkspace::new();
    let mut windows = 0;
    for discard_levels in [0_u8, 1, 2] {
        let resolution = if discard_levels == 0 {
            ResolutionLevel::Full
        } else {
            ResolutionLevel::Reduced { discard_levels }
        };
        let whole =
            decode_partial(input, &component_zero.clone().with_resolution(resolution)).unwrap();
        let ImageData::Planes(planes) = &whole.data else {
            unreachable!()
        };
        // An 8 by 8 grid of windows whose edges fall on multiples of four, so
        // that each projects exactly onto the reduced grid.
        let edge = |extent: u32, index: u32| extent / 4 * index / 8 * 4;
        for row in 0..8 {
            for column in 0..8 {
                let (x0, x1) = (edge(300, column), edge(300, column + 1));
                let (y0, y1) = (edge(260, row), edge(260, row + 1));
                let region = Region {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                };
                let options = component_zero
                    .clone()
                    .with_resolution(resolution)
                    .with_region(Some(region));
                let (window, route) = decode_partial_with_route(input, &options).unwrap();
                assert_eq!(route, DecodeRoute::GeneralPart1, "{options:?}");
                let shift = |value: u32| value >> discard_levels;
                let projected = Region {
                    x: shift(x0),
                    y: shift(y0),
                    width: shift(x1) - shift(x0),
                    height: shift(y1) - shift(y0),
                };
                let expected = crop(&planes[0], whole.info.width, 2, projected);
                assert_eq!(
                    window.data,
                    ImageData::Planes(vec![expected.clone()]),
                    "{options:?}"
                );
                let (written, untouched) =
                    write_padded(&window.info, &planes_of(&window), |target| {
                        decode_partial_into_with_workspace(input, target, &options, &mut workspace)
                    });
                assert_eq!(
                    written,
                    Ok(ImageData::Planes(vec![expected])),
                    "{options:?}"
                );
                assert!(untouched, "{options:?}");
                windows += 1;
            }
        }
    }
    assert_eq!(windows, 192);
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

/// R7, R8 and R14 counted no work: the facade calls that reached them
/// returned no `Part1DecodeWork`, which only `SourceDecoder` reports. The
/// general path, which now serves their requests, counts each with the
/// request's components and layer limit and the samples the dispatch
/// returns, so the counts follow the work done (decision 9). A full decode
/// synthesises no tile-component in part; a window that R14 served short of
/// the whole image synthesises some in part wherever it synthesises.
#[test]
fn retired_ht_route_requests_are_counted_by_the_general_path() {
    let (mut counted, mut windowed) = (0, 0);
    for (name, input, former) in fixtures() {
        if former == FormerRoute::GeneralPart1 {
            continue;
        }
        let image = image_of(&input);
        for (label, options) in requests(image.components) {
            if options.mode != DecodeMode::Components {
                continue;
            }
            let options = options.with_target_layout(ComponentLayout::Planar);
            let Ok((routed, route)) = decode_with_route(&input, &options) else {
                continue;
            };
            assert_eq!(route, DecodeRoute::GeneralPart1, "{name} {label}");
            let request = PartialDecodeOptions::default()
                .with_components(options.requested_components.clone())
                .with_max_quality_layers(options.max_quality_layers);
            let (image, work) = general_work(&input, &request);
            assert_eq!(image.data, routed.data, "{name} {label}");
            // A request for no layers decodes no code-block.
            assert_eq!(
                work.code_blocks_decoded > 0 && work.tier1_coefficients > 0,
                options.max_quality_layers != Some(0),
                "{name} {label}"
            );
            assert_eq!(work.windowed_synthesis_component_tiles, 0, "{name} {label}");
            counted += 1;
        }
        // The windows that R14 served.
        let served = RECORDED
            .iter()
            .find(|(recorded, ..)| *recorded == name)
            .map_or(0, |(.., partial, _)| *partial);
        for (bit, (label, options)) in partial_forms(&input).into_iter().enumerate() {
            if served & (1 << bit) == 0 {
                continue;
            }
            let (routed, route) = decode_partial_with_route(&input, &options).unwrap();
            assert_eq!(route, DecodeRoute::GeneralPart1, "{name} {label}");
            let (decoded, work) = general_work(&input, &options);
            assert_eq!(decoded, routed, "{name} {label}");
            assert!(
                work.code_blocks_decoded > 0 && work.tier1_coefficients > 0,
                "{name} {label}"
            );
            let whole = Region {
                x: 0,
                y: 0,
                width: image.width,
                height: image.height,
            };
            // A window at the lowest resolution, which no synthesis reaches,
            // synthesises nothing in part.
            let strict = options.region.is_some_and(|region| region != whole)
                && work.synthesis_lifting_updates > 0;
            assert_eq!(
                work.windowed_synthesis_component_tiles > 0,
                strict,
                "{name} {label}: {work:?}"
            );
            windowed += usize::from(strict);
            counted += 1;
        }
    }
    assert_eq!((counted, windowed), (263, 22));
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

/// The local, read-only realistic-input probe of the general path on the
/// inputs that R7, R8 and R14 served. It reads the Part 4 HTJ2K profile 0
/// and 1 codestreams, the high-fidelity HT codestream, the JPH files and the
/// HT Vegas candidate under the artefact root that
/// `EMUELLA_HT_ROUTE_PROBE_ROOT` names into memory, answers each request as
/// the dispatch does and as the general path does, writes nothing, and
/// prints one JSON line per input carrying only its identity, size, the
/// route of each request, the number of requests compared and the verdict.
/// It fails on any difference.
#[test]
#[ignore = "reads the local approved stores named by EMUELLA_HT_ROUTE_PROBE_ROOT"]
fn realistic_input_ht_route_probe() {
    let root = std::path::PathBuf::from(
        std::env::var_os("EMUELLA_HT_ROUTE_PROBE_ROOT")
            .expect("EMUELLA_HT_ROUTE_PROBE_ROOT names the artefact root"),
    );
    let mut different = Vec::new();
    for path in probe_paths(&root) {
        let input = std::fs::read(root.join(&path)).unwrap();
        let digest = sha256_hex(&input);
        let image = image_of(&input);
        let mut routes = Vec::new();
        let mut taken = 0;
        let mut differences = Vec::<String>::new();
        let mut note = |label: &str, difference: Option<Difference>| {
            if let Some(difference) = difference {
                differences.push(format!("{label}: {difference:?}"));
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
            let general_route = matches!(&routed, Ok((_, DecodeRoute::GeneralPart1)));
            let refused = routed.is_err();
            if !general_route && !refused {
                continue;
            }
            let general = general_answer(&input, &options);
            if refused && general.is_err() {
                continue;
            }
            taken += 1;
            let routed = routed.map(|(image, _)| image);
            note(&label, outcome_difference(&routed, &general));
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
            let general_route = matches!(&routed, Ok((_, DecodeRoute::GeneralPart1)));
            let general = decode_partial_general_part1(&input, &options);
            if !general_route && !(routed.is_err() && general.is_ok()) {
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
        let verdict = if taken == 0 {
            "not-taken"
        } else if differences.is_empty() {
            "bit-identical"
        } else {
            different.push(path.clone());
            "differs"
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
            list(&mut differences.iter()),
        );
    }
    assert!(different.is_empty(), "{different:?}");
}
