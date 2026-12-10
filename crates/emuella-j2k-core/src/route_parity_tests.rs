//! Synthetic parity of the retirement-candidate decode routes with the
//! general path.
//!
//! Each test reaches one bounded route on a project-authored fixture and
//! compares it, in the route's component domain, with the general Part 1
//! path or the general presentation: samples, `ImageInfo`, component
//! descriptors, the shape and component descriptions, and caller-owned
//! output. Each also checks a neighbouring request that the route does not
//! serve. Where the route differs from the general path, the test asserts the
//! exact difference and names it, rather than skipping the route. Only the
//! structure of a fixture follows its route; every sample is synthetic.
//!
//! When a route is retired, its comparison is replaced by a regression test
//! that the general path, or the domain adapter, reproduces the SHA-256
//! digests of the outputs the route returned on its fixtures.
use super::general_part1_tests as part1;
use super::jp2_header_validation_tests as jp2;
use super::*;
use codestream::general_part1_fixture::{
    SyntheticComponent, SyntheticPoc, SyntheticRoi, SyntheticSpec, encode, synthetic_component,
    synthetic_component_around_centre,
};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

/// Which parts of a routed decode agree with a general decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Agreement {
    samples: bool,
    info: bool,
    component_info: bool,
}

/// Samples, `ImageInfo` and component descriptors all agree.
const EQUAL: Agreement = Agreement {
    samples: true,
    info: true,
    component_info: true,
};

/// Only the samples differ.
const SAMPLES_DIFFER: Agreement = Agreement {
    samples: false,
    ..EQUAL
};

fn agreement(routed: &Image, general: &Image) -> Agreement {
    Agreement {
        samples: routed.data == general.data,
        info: routed.info == general.info,
        component_info: routed.component_info == general.component_info,
    }
}

fn as_partial(options: &DecodeOptions) -> PartialDecodeOptions {
    PartialDecodeOptions {
        components: options.requested_components.clone(),
        target_layout: options.target_layout,
        max_quality_layers: options.max_quality_layers,
        ..PartialDecodeOptions::default()
    }
}

/// The general Part 1 decode of a partial request in `domain`.
fn general_partial(
    input: &[u8],
    request: &PartialDecodeOptions,
    domain: ComponentDomain,
) -> Result<Image> {
    decode_partial_general_part1(input, &request.clone().with_component_domain(domain))
}

/// The general Part 1 decode of a whole-image component request in `domain`.
fn general_components(
    input: &[u8],
    options: &DecodeOptions,
    domain: ComponentDomain,
) -> Result<Image> {
    general_partial(input, &as_partial(options), domain)
}

/// How a routed component decode agrees with the general Part 1 path in the
/// image and the codestream domain.
fn domains(routed: &Image, general: [Result<Image>; 2]) -> [Agreement; 2] {
    general.map(|general| agreement(routed, &general.unwrap()))
}

fn full_domains(input: &[u8], options: &DecodeOptions, routed: &Image) -> [Agreement; 2] {
    domains(
        routed,
        [ComponentDomain::Image, ComponentDomain::Codestream]
            .map(|domain| general_components(input, options, domain)),
    )
}

fn partial_domains(input: &[u8], request: &PartialDecodeOptions, routed: &Image) -> [Agreement; 2] {
    domains(
        routed,
        [ComponentDomain::Image, ComponentDomain::Codestream]
            .map(|domain| general_partial(input, request, domain)),
    )
}

/// The decode of a whole-image request, which `route` must serve.
fn routed(input: &[u8], options: &DecodeOptions, route: DecodeRoute) -> Image {
    let (image, served) = decode_with_route(input, options).unwrap();
    assert_eq!(served, route, "{options:?}");
    image
}

/// The decode of a partial request, which `route` must serve.
fn routed_partial(input: &[u8], request: &PartialDecodeOptions, route: DecodeRoute) -> Image {
    let (image, served) = decode_partial_with_route(input, request).unwrap();
    assert_eq!(served, route, "{request:?}");
    image
}

fn bytes_per_sample(format: SampleFormat) -> usize {
    usize::from(format.bits_per_sample.div_ceil(8))
}

fn sample_value(bytes: &[u8], format: SampleFormat) -> i64 {
    let value = match format.byte_order {
        Some(SampleEndian::Little) => bytes
            .iter()
            .rev()
            .fold(0_u64, |value, byte| value << 8 | u64::from(*byte)),
        _ => bytes
            .iter()
            .fold(0_u64, |value, byte| value << 8 | u64::from(*byte)),
    };
    let unused = 64 - 8 * bytes.len() as u32;
    if format.signed {
        ((value << unused) as i64) >> unused
    } else {
        value as i64
    }
}

/// The samples of a decode, one vector per output component.
fn samples(image: &Image) -> Vec<Vec<i64>> {
    match &image.data {
        ImageData::Planes(planes) => planes
            .iter()
            .zip(&image.component_info)
            .map(|(plane, component)| {
                plane
                    .chunks(bytes_per_sample(component.sample_format))
                    .map(|sample| sample_value(sample, component.sample_format))
                    .collect()
            })
            .collect(),
        ImageData::Interleaved(bytes) => {
            let format = image.info.sample_format;
            let values = bytes
                .chunks(bytes_per_sample(format))
                .map(|sample| sample_value(sample, format))
                .collect::<Vec<_>>();
            let count = usize::from(image.info.components);
            (0..count)
                .map(|channel| {
                    values
                        .iter()
                        .skip(channel)
                        .step_by(count)
                        .copied()
                        .collect()
                })
                .collect()
        }
    }
}

/// How many samples differ between two decodes of one shape, and the largest
/// absolute difference.
fn sample_difference(routed: &Image, general: &Image) -> (usize, i64) {
    let (routed, general) = (samples(routed), samples(general));
    assert_eq!(
        routed.iter().map(Vec::len).collect::<Vec<_>>(),
        general.iter().map(Vec::len).collect::<Vec<_>>()
    );
    routed
        .iter()
        .flatten()
        .zip(general.iter().flatten())
        .filter(|(routed, general)| routed != general)
        .fold((0, 0), |(count, peak), (routed, general)| {
            (count + 1, peak.max((routed - general).abs()))
        })
}

/// The value every caller-owned byte holds before a decode.
const SENTINEL: u8 = 0x5c;
/// The bytes after each caller-owned row, which a decode must not write.
const PADDING: usize = 3;

/// The active bytes of padded rows, checking that each row's padding still
/// holds the sentinel.
fn unpad(buffer: &[u8], row: usize) -> Vec<u8> {
    buffer
        .chunks(row + PADDING)
        .flat_map(|chunk| {
            assert!(
                chunk[row..].iter().all(|byte| *byte == SENTINEL),
                "a caller-owned decode wrote row padding"
            );
            chunk[..row].to_vec()
        })
        .collect()
}

/// The samples that a caller-owned decode writes into padded rows, filled
/// with a sentinel first, for the description and layout of `image`.
fn caller_owned(
    image: &Image,
    decode_into_target: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> Result<ImageData> {
    match image.info.layout {
        ComponentLayout::Planar => {
            let rows = image
                .component_info
                .iter()
                .map(|component| {
                    component.width as usize * bytes_per_sample(component.sample_format)
                })
                .collect::<Vec<_>>();
            let mut buffers = image
                .component_info
                .iter()
                .zip(&rows)
                .map(|(component, row)| vec![SENTINEL; (row + PADDING) * component.height as usize])
                .collect::<Vec<_>>();
            {
                let mut planes = buffers
                    .iter_mut()
                    .zip(image.component_info.iter().zip(&rows))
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
                let mut target = ImageViewMut::Planar {
                    info: &image.info,
                    planes: &mut planes,
                };
                decode_into_target(&mut target)?;
            }
            Ok(ImageData::Planes(
                buffers
                    .iter()
                    .zip(&rows)
                    .map(|(buffer, row)| unpad(buffer, *row))
                    .collect(),
            ))
        }
        ComponentLayout::Interleaved => {
            let row = image.info.width as usize
                * usize::from(image.info.components)
                * bytes_per_sample(image.info.sample_format);
            let mut samples = vec![SENTINEL; (row + PADDING) * image.info.height as usize];
            {
                let mut target = ImageViewMut::Interleaved {
                    info: &image.info,
                    samples: &mut samples,
                    stride_bytes: row + PADDING,
                };
                decode_into_target(&mut target)?;
            }
            Ok(ImageData::Interleaved(unpad(&samples, row)))
        }
    }
}

/// The shape description and caller-owned output of a whole-image request
/// follow its decode. Component descriptors are checked separately, since
/// some routes refuse them.
fn assert_full_shape_and_caller_output(input: &[u8], options: &DecodeOptions, image: &Image) {
    assert_eq!(
        decode_shape(input, options).and_then(|shape| shape.image_info()),
        Ok(image.info.clone()),
        "{options:?}"
    );
    assert_eq!(
        caller_owned(image, |target| decode_into(input, target, options)),
        Ok(image.data.clone()),
        "{options:?}"
    );
}

/// Every description and the caller-owned output of a whole-image request
/// follow its decode.
fn assert_full_descriptions(input: &[u8], options: &DecodeOptions, image: &Image) {
    assert_full_shape_and_caller_output(input, options, image);
    assert_eq!(
        decode_component_info(input, options),
        Ok(image.component_info.clone()),
        "{options:?}"
    );
}

/// Every description and the caller-owned output of a partial request follow
/// its decode.
fn assert_partial_descriptions(input: &[u8], request: &PartialDecodeOptions, image: &Image) {
    assert_eq!(
        decode_partial_info(input, request),
        Ok(image.info.clone()),
        "{request:?}"
    );
    assert_eq!(
        decode_partial_component_info(input, request),
        Ok(image.component_info.clone()),
        "{request:?}"
    );
    assert_eq!(
        caller_owned(image, |target| decode_partial_into(input, target, request)),
        Ok(image.data.clone()),
        "{request:?}"
    );
}

/// The refusal of component descriptors by the named whole-image routes R5,
/// R9 and R10, which serve the decode itself.
fn is_native_component_descriptor_refusal(refusal: &Result<Vec<ComponentInfo>>) -> bool {
    matches!(
        refusal,
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::ComponentLayout,
            detail,
        }) if detail.starts_with("native component descriptors are resolved for the general Part 1 path")
    )
}

/// A neighbouring component request: the general Part 1 path serves it as in
/// the image domain, with descriptions and caller-owned output that follow.
/// Component descriptors of interleaved output are refused on every route.
fn assert_full_neighbour_on_general_path(input: &[u8], options: &DecodeOptions) {
    let image = routed(input, options, DecodeRoute::GeneralPart1);
    assert_eq!(
        Ok(&image),
        general_components(input, options, ComponentDomain::Image).as_ref(),
        "{options:?}"
    );
    match options.target_layout {
        ComponentLayout::Planar => assert_full_descriptions(input, options, &image),
        ComponentLayout::Interleaved => {
            assert_full_shape_and_caller_output(input, options, &image);
            assert_eq!(
                decode_component_info(input, options),
                Err(unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "native component descriptors require planar component output",
                )),
                "{options:?}"
            );
        }
    }
}

/// A neighbouring partial request: the general Part 1 path serves it as in
/// the image domain, with descriptions and caller-owned output that follow.
fn assert_partial_neighbour_on_general_path(input: &[u8], request: &PartialDecodeOptions) {
    let image = routed_partial(input, request, DecodeRoute::GeneralPart1);
    assert_eq!(
        Ok(&image),
        general_partial(input, request, ComponentDomain::Image).as_ref(),
        "{request:?}"
    );
    assert_partial_descriptions(input, request, &image);
}

// ---------------------------------------------------------------- codestream surgery

fn segment(marker: u16, payload: &[u8]) -> Vec<u8> {
    let mut bytes = marker.to_be_bytes().to_vec();
    bytes.extend_from_slice(&u16::try_from(payload.len() + 2).unwrap().to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// The main-header marker segments of a codestream, as marker and payload,
/// and the offset of its first SOT.
fn main_header(bytes: &[u8]) -> (Vec<(u16, Vec<u8>)>, usize) {
    let mut offset = 2;
    let mut segments = Vec::new();
    loop {
        let marker = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]);
        if marker == 0xff90 {
            return (segments, offset);
        }
        let len = usize::from(u16::from_be_bytes([bytes[offset + 2], bytes[offset + 3]]));
        segments.push((marker, bytes[offset + 4..offset + 2 + len].to_vec()));
        offset += 2 + len;
    }
}

fn with_main_header(bytes: &[u8], segments: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let (_, sot) = main_header(bytes);
    let mut output = vec![0xff, 0x4f];
    for (marker, payload) in segments {
        output.extend(segment(*marker, payload));
    }
    output.extend_from_slice(&bytes[sot..]);
    output
}

/// Each tile-part: tile index, header segments after SOT and body after SOD.
fn tile_parts(bytes: &[u8]) -> Vec<(u16, Vec<u8>, Vec<u8>)> {
    let (_, mut offset) = main_header(bytes);
    let mut parts = Vec::new();
    while u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) == 0xff90 {
        let tile = u16::from_be_bytes([bytes[offset + 4], bytes[offset + 5]]);
        let psot = u32::from_be_bytes(bytes[offset + 6..offset + 10].try_into().unwrap()) as usize;
        assert_ne!(psot, 0);
        let part = &bytes[offset..offset + psot];
        let sod = (12..part.len() - 1)
            .find(|&i| part[i] == 0xff && part[i + 1] == 0x93)
            .unwrap();
        parts.push((tile, part[12..sod].to_vec(), part[sod + 2..].to_vec()));
        offset += psot;
    }
    parts
}

fn tile_part(tile: u16, part: u8, count: u8, header: &[u8], body: &[u8]) -> Vec<u8> {
    let mut sot = tile.to_be_bytes().to_vec();
    sot.extend_from_slice(
        &u32::try_from(14 + header.len() + body.len())
            .unwrap()
            .to_be_bytes(),
    );
    sot.extend_from_slice(&[part, count]);
    let mut bytes = segment(0xff90, &sot);
    bytes.extend_from_slice(header);
    bytes.extend_from_slice(&[0xff, 0x93]);
    bytes.extend_from_slice(body);
    bytes
}

/// The codestream with every tile-part of its one tile joined into one
/// tile-part that declares `count` tile-parts. The synthetic encoder sizes
/// one PLM series of at most 255 bytes per tile-part, so a single-tile-part
/// fixture with many packets is encoded over several and joined here.
fn join_tile_parts(bytes: &[u8], count: u8) -> Vec<u8> {
    let parts = tile_parts(bytes);
    assert!(parts.iter().all(|(tile, _, _)| *tile == 0));
    assert!(parts[1..].iter().all(|(_, header, _)| header.is_empty()));
    let body = parts
        .iter()
        .flat_map(|(_, _, body)| body.clone())
        .collect::<Vec<_>>();
    let (_, sot) = main_header(bytes);
    let mut output = bytes[..sot].to_vec();
    output.extend(tile_part(0, 0, count, &parts[0].1, &body));
    output.extend_from_slice(&[0xff, 0xd9]);
    output
}

fn find(segments: &[(u16, Vec<u8>)], marker: u16) -> Vec<u8> {
    segments
        .iter()
        .find(|(m, _)| *m == marker)
        .unwrap()
        .1
        .clone()
}

fn components(spec: &SyntheticSpec, count: usize, bits: u8, seed: u32) -> Vec<SyntheticComponent> {
    (0..count)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component(bits, false, width, height, seed + index as u32)
        })
        .collect()
}

// ---------------------------------------------------------------- fixtures

/// P0.10 shape: 256 by 256 on four 128 by 128 tiles, three 4x4-sampled
/// 8-bit components, three-level reversible 5-3 with the component
/// transform over two LRCP layers, and nine tile-parts in the route's order.
fn p0_10_fixture() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(256, 256);
    spec.tile_size = Some((128, 128));
    spec.sampling = vec![(4, 4); 3];
    spec.decomposition_levels = 3;
    spec.code_block_exponents = (6, 6);
    spec.layers = 2;
    spec.component_transform = true;
    spec.guard_bits = 0;
    let encoded = encode(&spec, &components(&spec, 3, 8, 41));
    let (header, _) = main_header(&encoded);
    let mut siz = find(&header, 0xff51);
    siz[0..2].copy_from_slice(&1_u16.to_be_bytes());
    let qcd = core::iter::once(0)
        .chain((0..10).map(|band| {
            (if band == 0 {
                11_u8
            } else if band % 3 == 0 {
                13
            } else {
                12
            }) << 3
        }))
        .collect::<Vec<_>>();
    let mut bytes = with_main_header(
        &encoded,
        &[
            (0xff51, siz),
            (
                0xff52,
                vec![0x00, 0x00, 0x00, 0x02, 0x01, 0x03, 0x04, 0x04, 0x00, 0x01],
            ),
            (0xff5c, qcd),
        ],
    );
    let parts = tile_parts(&encoded);
    assert_eq!(parts.len(), 4);
    let (_, sot) = main_header(&bytes);
    bytes.truncate(sot);
    for (tile, part, count) in [
        (0_u16, 0_u8, 0_u8),
        (1, 0, 0),
        (2, 0, 0),
        (3, 0, 0),
        (0, 1, 2),
        (1, 1, 2),
        (3, 1, 2),
        (2, 1, 0),
        (2, 2, 0),
    ] {
        let (index, header, body) = &parts[usize::from(tile)];
        assert_eq!(*index, tile);
        assert!(header.is_empty());
        let body: &[u8] = if part == 0 { body } else { &[] };
        bytes.extend(tile_part(tile, part, count, &[], body));
    }
    bytes.extend_from_slice(&[0xff, 0xd9]);
    bytes
}

/// P0.13 shape: one sample in each of 257 8-bit components, one-level
/// reversible 5-3 with the component transform, and the route's exact main
/// header: COD, COC, QCD, two QCC, RGN, two-volume POC and COM.
fn p0_13_fixture() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(1, 1);
    spec.decomposition_levels = 1;
    spec.code_block_exponents = (5, 5);
    spec.code_block_style = 0x10;
    spec.progression = codestream::ProgressionOrder::Rlcp;
    spec.component_transform = true;
    spec.pocs = vec![
        SyntheticPoc {
            resolution_start: 0,
            component_start: 0,
            layer_end: 1,
            resolution_end: 2,
            component_end: 128,
            progression: codestream::ProgressionOrder::Rlcp,
        },
        SyntheticPoc {
            resolution_start: 0,
            component_start: 128,
            layer_end: 1,
            resolution_end: 2,
            component_end: 257,
            progression: codestream::ProgressionOrder::Cprl,
        },
    ];
    let mut wide = spec.clone();
    wide.pocs.clear();
    wide.code_block_exponents = (6, 6);
    wide.code_block_style = 0;
    spec.component_coding = vec![(2, wide)];
    spec.tile_parts = 3;
    let mut planes = components(&spec, 257, 8, 7);
    // Component three carries the ROI declaration; its one sample sits at
    // the level-shift point so that it codes no magnitude.
    planes[3].samples = vec![128];
    // Components zero to two give codestream component zero 20, one 2 and
    // two 0 after the reversible transform, and component four's -128 sets
    // the QCD sub-band's magnitude bit-planes to eight, so that the route's
    // QCD and QCC scale them without clipping and the inverse transform
    // changes component zero.
    planes[0].samples = vec![148];
    planes[1].samples = vec![148];
    planes[2].samples = vec![150];
    planes[4].samples = vec![0];
    let encoded = encode(&spec, &planes);
    let (header, _) = main_header(&encoded);
    let mut siz = find(&header, 0xff51);
    siz[0..2].copy_from_slice(&1_u16.to_be_bytes());
    let mut comment = vec![0_u8; 43];
    comment[1] = 1;
    let bytes = with_main_header(
        &encoded,
        &[
            (0xff51, siz),
            (
                0xff52,
                vec![0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x03, 0x03, 0x10, 0x01],
            ),
            (0xff53, vec![0x00, 0x02, 0x00, 0x01, 0x04, 0x04, 0x00, 0x01]),
            (0xff5c, vec![0x40, 0x40, 0x48, 0x48, 0x50]),
            (0xff5d, vec![0x00, 0x01, 0x60, 0x48, 0x50, 0x50, 0x58]),
            (0xff5d, vec![0x00, 0x02, 0x40, 0x48, 0x50, 0x50, 0x58]),
            (0xff5e, vec![0x00, 0x03, 0x00, 0x0b]),
            (
                0xff5f,
                vec![
                    0x00, 0x00, 0x00, 0x00, 0x01, 0x21, 0x00, 0x80, 0x01, 0x00, 0x00, 0x80, 0x00,
                    0x01, 0x21, 0x01, 0x01, 0x04,
                ],
            ),
            (0xff64, comment),
        ],
    );
    join_tile_parts(&bytes, 1)
}

fn drop_segments(bytes: &[u8], drop: &[(u16, u8)]) -> Vec<u8> {
    let (header, _) = main_header(bytes);
    let kept = header
        .into_iter()
        .filter(|(marker, payload)| !drop.contains(&(*marker, payload[0])))
        .collect::<Vec<_>>();
    with_main_header(bytes, &kept)
}

/// P0.14 shape: 64 by 64 three-component 8-bit one-layer LRCP five-level
/// reversible 5-3 with the component transform.
fn p0_14_fixture() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(64, 64);
    spec.decomposition_levels = 5;
    spec.component_transform = true;
    encode(&spec, &components(&spec, 3, 8, 3))
}

/// P0.04 shape: 128 by 128 three-component 8-bit 20-layer RLCP six-level
/// irreversible 9-7 with the component transform, 128 by 128 precincts and
/// termination on every coding pass.
fn p0_04_fixture() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(128, 128);
    spec.irreversible = true;
    spec.component_transform = true;
    spec.decomposition_levels = 6;
    spec.progression = codestream::ProgressionOrder::Rlcp;
    spec.layers = 20;
    spec.precincts = Some(vec![(7, 7); 7]);
    spec.code_block_style = 4;
    spec.tile_parts = 12;
    join_tile_parts(&encode(&spec, &components(&spec, 3, 8, 5)), 1)
}

/// P0.05 shape: one 1024 by 1024 tile, four 8-bit components sampled
/// 1x1/1x1/2x2/2x2, seven-layer PCRL six-level 9-7 with 32 by 32
/// code-blocks, COC for component one (three levels) and three (5-3), and
/// QCC for components zero and three.
fn p0_05_fixture() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(1024, 1024);
    spec.sampling = vec![(1, 1), (1, 1), (2, 2), (2, 2)];
    spec.irreversible = true;
    spec.decomposition_levels = 6;
    spec.code_block_exponents = (5, 5);
    spec.progression = codestream::ProgressionOrder::Pcrl;
    spec.layers = 7;
    let mut three_level = spec.clone();
    three_level.decomposition_levels = 3;
    let mut reversible = spec.clone();
    reversible.irreversible = false;
    spec.component_coding = vec![(0, spec.clone()), (1, three_level), (3, reversible)];
    spec.tile_parts = 12;
    let encoded = encode(&spec, &components(&spec, 4, 8, 11));
    join_tile_parts(&drop_segments(&encoded, &[(0xff53, 0), (0xff5d, 1)]), 1)
}

/// P0.06 shape: Rsiz 2, one 513 by 129 tile, four unsigned 12-bit
/// components sampled 1x1/2x1/1x2/2x2, four-layer RPCL six-level 9-7 with
/// 64 by 64 code-blocks, COC for component three (5-3), QCC for components
/// one to three, and component-zero Maxshift 11 in the main header
/// overridden by 9 in tile zero.
fn p0_06_fixture() -> Vec<u8> {
    let mut spec = SyntheticSpec::new(513, 129);
    spec.sampling = vec![(1, 1), (2, 1), (1, 2), (2, 2)];
    spec.irreversible = true;
    spec.decomposition_levels = 6;
    spec.code_block_exponents = (6, 6);
    spec.progression = codestream::ProgressionOrder::Rpcl;
    spec.layers = 4;
    let mut reversible = spec.clone();
    reversible.irreversible = false;
    spec.component_coding = vec![(1, spec.clone()), (2, spec.clone()), (3, reversible)];
    spec.rois = vec![
        SyntheticRoi {
            tile: None,
            component: 0,
            shift: 11,
        },
        SyntheticRoi {
            tile: Some(0),
            component: 0,
            shift: 9,
        },
    ];
    spec.tile_parts = 12;
    // Maxshift 9 must exceed every background magnitude, so the samples
    // span five bits about the level-shift point.
    let planes = (0..4)
        .map(|index| {
            let (width, height) = spec.component_dimensions(index);
            synthetic_component_around_centre(12, false, 5, width, height, 13 + index as u32)
        })
        .collect::<Vec<_>>();
    let encoded = join_tile_parts(&encode(&spec, &planes), 1);
    let bytes = drop_segments(&encoded, &[(0xff53, 1), (0xff53, 2)]);
    let (header, _) = main_header(&bytes);
    let header = header
        .into_iter()
        .map(|(marker, mut payload)| {
            if marker == 0xff51 {
                payload[0..2].copy_from_slice(&2_u16.to_be_bytes());
            }
            (marker, payload)
        })
        .collect::<Vec<_>>();
    with_main_header(&bytes, &header)
}

fn reduced(discard_levels: u8) -> PartialDecodeOptions {
    PartialDecodeOptions {
        resolution: ResolutionLevel::Reduced { discard_levels },
        components: ComponentSelection::Indices(vec![0]),
        ..PartialDecodeOptions::default()
    }
}

fn component_zero() -> DecodeOptions {
    DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_requested_components(ComponentSelection::Indices(vec![0]))
}

fn rendered(layout: ComponentLayout) -> DecodeOptions {
    DecodeOptions::default().with_target_layout(layout)
}

/// A JP2 file of one 8-bit greyscale codestream mapped through a palette of
/// `entries` RGB entries.
fn palette_jp2(entries: u16) -> Vec<u8> {
    let mut file = jp2::wrap_jp2(&jp2::codestream(1), 5, 3, 1, 7, None);
    jp2::set_first_colour(&mut file, 1, Some(16));
    let mut pclr = entries.to_be_bytes().to_vec();
    pclr.extend_from_slice(&[3, 7, 7, 7]);
    for index in 0..entries {
        pclr.extend_from_slice(&[(index * 3) as u8, (255 - index) as u8, (index * 7) as u8]);
    }
    jp2::append_jp2_header_child(
        &mut file,
        jp2::presentation_box(container::boxes::PALETTE, &pclr),
    );
    let cmap = (0..3_u8)
        .flat_map(|column| [0, 0, 1, column])
        .collect::<Vec<_>>();
    jp2::append_jp2_header_child(
        &mut file,
        jp2::presentation_box(container::boxes::COMPONENT_MAPPING, &cmap),
    );
    file
}

/// A JP2 file of four 8-bit components whose channel definition makes the
/// fourth an alpha channel of `alpha_type` (1 straight, 2 premultiplied).
fn alpha_jp2(alpha_type: u16) -> Vec<u8> {
    let mut file = jp2::wrap_jp2(&jp2::codestream(4), 5, 3, 4, 7, None);
    let mut cdef = 4_u16.to_be_bytes().to_vec();
    for (channel, kind, association) in [
        (0_u16, 0_u16, 1_u16),
        (1, 0, 2),
        (2, 0, 3),
        (3, alpha_type, 0),
    ] {
        for value in [channel, kind, association] {
            cdef.extend_from_slice(&value.to_be_bytes());
        }
    }
    jp2::append_jp2_header_child(
        &mut file,
        jp2::presentation_box(container::boxes::CHANNEL_DEFINITION, &cdef),
    );
    file
}

/// A rendered route's decode equals the general presentation, and its shape
/// description and caller-owned output follow it. Component descriptors of
/// a rendered request are refused whichever route serves it; `general` is a
/// rendered request that the general presentation serves.
fn assert_rendered_parity(
    input: &[u8],
    options: &DecodeOptions,
    route: DecodeRoute,
    general: (&[u8], &DecodeOptions),
) -> Image {
    let image = routed(input, options, route);
    assert_eq!(
        Ok(&image),
        decode_general_presentation(input, options).as_ref(),
        "{options:?}"
    );
    assert_full_shape_and_caller_output(input, options, &image);
    let refusal = decode_component_info(input, options);
    assert!(refusal.is_err(), "{refusal:?}");
    assert_eq!(refusal, decode_component_info(general.0, general.1));
    image
}

/// R1: the bounded JP2 presentation route renders a palette and a straight
/// alpha channel as the general presentation does. The general presentation
/// serves premultiplied alpha. Both refuse an out-of-table palette index.
#[test]
fn jp2_presentation_matches_the_general_presentation() {
    let premultiplied = alpha_jp2(2);
    let general = rendered(ComponentLayout::Planar);
    let image = routed(&premultiplied, &general, DecodeRoute::GeneralPart1);
    assert_eq!(image.info.color_model, ColorModel::RgbaPremultiplied);
    assert_eq!(
        Ok(&image),
        decode_general_presentation(&premultiplied, &general).as_ref()
    );
    assert_full_shape_and_caller_output(&premultiplied, &general, &image);

    let palette = palette_jp2(256);
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        let image = assert_rendered_parity(
            &palette,
            &rendered(layout),
            DecodeRoute::Jp2Presentation,
            (&premultiplied, &general),
        );
        assert_eq!(image.info.color_model, ColorModel::Rgb);
    }
    let straight = alpha_jp2(1);
    let image = assert_rendered_parity(
        &straight,
        &general,
        DecodeRoute::Jp2Presentation,
        (&premultiplied, &general),
    );
    assert_eq!(image.info.color_model, ColorModel::Rgba);

    // Neighbour: indices of the 8-bit codestream lie outside a 100-entry
    // table.
    let short = palette_jp2(100);
    let refusal = decode_with_route(&short, &general).map(|(_, route)| route);
    assert!(
        matches!(
            &refusal,
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ContainerBox,
                detail,
            }) if detail.starts_with("palette index is outside the table")
        ),
        "{refusal:?}"
    );
    assert_eq!(
        decode_general_presentation(&short, &general).map(drop),
        refusal.map(drop)
    );
}

/// R2: the direct high-precision JP2 greyscale route renders 9-, 12- and
/// 16-bit greyscale as the general presentation does.
#[test]
fn jp2_high_precision_greyscale_matches_the_general_presentation() {
    let premultiplied = alpha_jp2(2);
    let general = rendered(ComponentLayout::Planar);
    for bits in [9_u8, 12, 16] {
        let (raw, _, _) = jp2::high_precision_greyscale_codestream(bits);
        let file = jp2::wrap_jp2(&raw, 7, 3, 1, bits - 1, None);
        let image = assert_rendered_parity(
            &file,
            &general,
            DecodeRoute::Jp2HighPrecisionGreyscale,
            (&premultiplied, &general),
        );
        assert_eq!(image.info.sample_format.bits_per_sample, bits);

        // Neighbour: a horizontally subsampled component, which rendered
        // output does not upsample outside sYCC.
        let mut sampled = raw.clone();
        let siz = sampled
            .windows(2)
            .position(|marker| marker == [0xff, 0x51])
            .unwrap();
        sampled[siz + 41] = 2;
        let file = jp2::wrap_jp2(&sampled, 7, 3, 1, bits - 1, None);
        let refusal = decode(&file, &general);
        assert!(
            matches!(
                &refusal,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    detail,
                }) if detail.starts_with("rendered output upsamples subsampled components only for sYCC")
            ),
            "{refusal:?}"
        );
        assert_eq!(decode_general_presentation(&file, &general), refusal);
    }
}

/// R3: the sYCC 4:2:0 route renders as the general presentation does, in
/// both layouts. Both refuse nonzero component registration.
#[test]
fn jp2_sycc_420_matches_the_general_presentation() {
    let premultiplied = alpha_jp2(2);
    let general = rendered(ComponentLayout::Planar);
    let luma = core::array::from_fn::<u8, 15, _>(|index| (index * 17) as u8);
    let cb = [10_u8, 60, 110, 160, 210, 250];
    let cr = [250_u8, 200, 150, 100, 50, 0];
    let raw = jp2::sycc_codestream(5, 3, &luma, &cb, &cr);
    let file = jp2::wrap_sycc_jp2(&raw, 5, 3);
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        assert_rendered_parity(
            &file,
            &rendered(layout),
            DecodeRoute::Jp2Sycc420,
            (&premultiplied, &general),
        );
    }

    // Neighbour: a nonzero component registration offset.
    let mut registered = raw;
    jp2::insert_crg(&mut registered, [0, 0, 0, 1, 0, 0]);
    let file = jp2::wrap_sycc_jp2(&registered, 5, 3);
    let refusal = decode(&file, &general);
    assert!(
        matches!(
            &refusal,
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ),
        "{refusal:?}"
    );
    assert_eq!(decode_general_presentation(&file, &general), refusal);
}

/// R5: the HT high-component route decodes component zero in the codestream
/// domain, as the general path does there. Named differences: its samples
/// are codestream component zero, before the inverse component transform,
/// where the general path's whole-image component decode gives the image
/// domain; and it refuses component descriptors.
#[test]
fn ht_high_component_matches_the_general_path_in_the_codestream_domain() {
    let input = codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap();
    let options = component_zero();
    let image = routed(&input, &options, DecodeRoute::HtHighComponent);
    assert_eq!(
        full_domains(&input, &options, &image),
        [SAMPLES_DIFFER, EQUAL]
    );
    assert_full_shape_and_caller_output(&input, &options, &image);
    assert!(is_native_component_descriptor_refusal(
        &decode_component_info(&input, &options)
    ));

    // Neighbours: another component, and interleaved output.
    assert_full_neighbour_on_general_path(
        &input,
        &options
            .clone()
            .with_requested_components(ComponentSelection::Indices(vec![1])),
    );
    assert_full_neighbour_on_general_path(
        &input,
        &options.with_target_layout(ComponentLayout::Interleaved),
    );
}

/// R6: the HT native component grid decodes component zero in the
/// codestream domain, as the general path does there. Named difference: its
/// samples are codestream component zero, before the inverse component
/// transform. Both refuse interleaved output of unequal component grids.
#[test]
fn ht_native_component_grid_matches_the_general_path_in_the_codestream_domain() {
    let input =
        codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3)).unwrap();
    let options = component_zero();
    let image = routed(&input, &options, DecodeRoute::HtNativeComponentGrid);
    assert_eq!(
        full_domains(&input, &options, &image),
        [SAMPLES_DIFFER, EQUAL]
    );
    assert_full_descriptions(&input, &options, &image);

    // Neighbours: another component, and interleaved output.
    assert_full_neighbour_on_general_path(
        &input,
        &options
            .clone()
            .with_requested_components(ComponentSelection::Indices(vec![1])),
    );
    let interleaved = options.with_target_layout(ComponentLayout::Interleaved);
    let refusal = decode(&input, &interleaved);
    assert!(
        matches!(
            &refusal,
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ),
        "{refusal:?}"
    );
    assert_eq!(
        general_components(&input, &interleaved, ComponentDomain::Image),
        refusal
    );
}

/// R9, reached directly: the classic P0.13 route decodes component zero of
/// its 1 by 1 by 257 shape in the codestream domain, as the general path
/// does there. Named differences: its samples are codestream component zero,
/// before the inverse component transform, and it refuses component
/// descriptors.
#[test]
fn part1_p0_13_matches_the_general_path_in_the_codestream_domain() {
    let input = p0_13_fixture();
    let options = component_zero();
    let image = routed(
        &input,
        &options,
        DecodeRoute::Part1P0_13HighComponentProgression,
    );
    assert_eq!(
        full_domains(&input, &options, &image),
        [SAMPLES_DIFFER, EQUAL]
    );
    assert_eq!(
        decode_shape(&input, &options).map(|shape| (
            shape.width,
            shape.height,
            shape.codestream_components,
            shape.output_components
        )),
        Ok((1, 1, 257, 1))
    );
    assert_full_shape_and_caller_output(&input, &options, &image);
    assert!(is_native_component_descriptor_refusal(
        &decode_component_info(&input, &options)
    ));

    // Neighbour: another component.
    assert_full_neighbour_on_general_path(
        &input,
        &options.with_requested_components(ComponentSelection::Indices(vec![1])),
    );
}

/// R10, reached directly: the classic P0.10 route decodes component zero
/// with the general path's codestream-domain samples. Named differences: its
/// `ImageInfo` and shape describe the 64 by 64 native component plane, not
/// the 256 by 256 reference grid; its samples are codestream component zero,
/// before the inverse component transform; and it refuses component
/// descriptors.
#[test]
fn part1_p0_10_matches_the_general_path_samples_in_the_codestream_domain() {
    let input = p0_10_fixture();
    let options = component_zero();
    let image = routed(
        &input,
        &options,
        DecodeRoute::Part1P0_10SubsampledReversibleMct,
    );
    let native_plane = Agreement {
        info: false,
        ..EQUAL
    };
    assert_eq!(
        full_domains(&input, &options, &image),
        [
            Agreement {
                samples: false,
                ..native_plane
            },
            native_plane
        ]
    );
    let general = general_components(&input, &options, ComponentDomain::Codestream).unwrap();
    assert_eq!((image.info.width, image.info.height), (64, 64));
    assert_eq!((general.info.width, general.info.height), (256, 256));
    assert_eq!(
        ImageInfo {
            width: 256,
            height: 256,
            ..image.info.clone()
        },
        general.info
    );
    assert_full_shape_and_caller_output(&input, &options, &image);
    assert!(is_native_component_descriptor_refusal(
        &decode_component_info(&input, &options)
    ));

    // Neighbour: another component.
    assert_full_neighbour_on_general_path(
        &input,
        &options.with_requested_components(ComponentSelection::Indices(vec![1])),
    );
}

/// The SHA-256 digests, in lowercase hexadecimal, of a decode's samples
/// (each plane in turn, or the interleaved buffer), of the `Debug` form of
/// its `ImageInfo`, and of the `Debug` form of its component descriptors.
/// A retired route's outputs are pinned by these digests, recorded from the
/// route before it was deleted.
fn output_digests(image: &Image) -> [String; 3] {
    let hex = |bytes: &[u8]| {
        let mut encoded = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            write!(encoded, "{byte:02x}").unwrap();
        }
        encoded
    };
    let samples = match &image.data {
        ImageData::Planes(planes) => planes.concat(),
        ImageData::Interleaved(samples) => samples.clone(),
    };
    [
        hex(&samples),
        hex(format!("{:?}", image.info).as_bytes()),
        hex(format!("{:?}", image.component_info).as_bytes()),
    ]
}

/// The two fixtures of the retired HT ROI and tile window route (R13): the
/// three-tile progression fixture with 32-sample tiles, and the 259×263 ROI
/// fixture with 128-sample tiles.
fn retired_ht_window_fixtures() -> [(Vec<u8>, u32); 2] {
    [
        (
            codestream::encode_htj2k_tile_window_test_fixture(3, false).unwrap(),
            32,
        ),
        (
            codestream::encode_htj2k_roi_window_test_fixture(259, 263, 4, true, 7, 4).unwrap(),
            128,
        ),
    ]
}

/// A planar component-zero window request.
fn component_zero_window(x: u32, y: u32, width: u32, height: u32) -> PartialDecodeOptions {
    PartialDecodeOptions::default()
        .with_region(Some(Region {
            x,
            y,
            width,
            height,
        }))
        .with_components(ComponentSelection::Indices(vec![0]))
}

/// R13, retired: the general path reproduces the outputs that the HT ROI and
/// tile window route returned for component-zero windows inside tile zero of
/// its fixtures, pinned by the digests of samples, `ImageInfo` and component
/// descriptors recorded from that route before it was deleted. Descriptions
/// and caller-owned output follow the decode.
#[test]
fn retired_ht_roi_window_outputs_are_reproduced() {
    let [tile_progression, roi] = retired_ht_window_fixtures();
    for ((input, _), window, digests) in [
        (
            &tile_progression,
            component_zero_window(3, 5, 17, 19),
            [
                "dc770de9de33c7c85325b5be34612988aeb5bd7326e914ad0cdf892cc904ddbe",
                "2578256dc75979e086aaaa637b21add9e5c99f4236788be6ac6df3ff560949cc",
                "949b22a270f293210d8ab0bd67ce71504477c288f98b1c1d3ae873f4f570236f",
            ],
        ),
        (
            &tile_progression,
            component_zero_window(0, 0, 32, 32),
            [
                "33f0459f555472f415e3f2edcdd74bc675b7e6c6b90f5d0edfc2a422cb03a6f3",
                "f18ad402d9419a069797b8bc2bbeb8138b4d6e42a2e1329b503cf06c3b40b861",
                "f29fe2315d51296f8622b5110d592cd8f20bc336d85b5d05bf59c45326af1b16",
            ],
        ),
        (
            &roi,
            component_zero_window(3, 5, 17, 19),
            [
                "777123047805cb0949abecda38a76234c8182fb6e103b41cb1b38647b3d17da7",
                "d0129dc128af5617072c6d177eea9ad755bbbbb753ba1bd9c33ed0ff92300355",
                "dff983af2b232f1c91fc862d991d61691865a03878ef1a44a7447d02c8360b65",
            ],
        ),
        (
            &roi,
            component_zero_window(0, 0, 128, 128),
            [
                "739f5692961f841c94d30caa84afc9aa8beddc982e4d04e18150445517cee0e8",
                "9c024d7db9388a14155c2b7a8cce6656844ec4e6a0501f9916d932d0f405c739",
                "dfc2b8ba9f508ebb6403f120bac213847e8b49dc86b6817eda2ecb2987efd237",
            ],
        ),
    ] {
        let image = routed_partial(input, &window, DecodeRoute::GeneralPart1);
        assert_eq!(output_digests(&image), digests, "{window:?}");
        assert_eq!(partial_domains(input, &window, &image), [EQUAL, EQUAL]);
        assert_partial_descriptions(input, &window, &image);
    }
}

/// A component-zero window that crosses the right edge of tile zero lay
/// outside the retired R13, which refused it as unsupported before the
/// general path served it; the general path serves it, on both of that
/// route's fixtures.
#[test]
fn window_crossing_tile_zero_is_served_by_the_general_path() {
    for (input, tile) in retired_ht_window_fixtures() {
        assert_partial_neighbour_on_general_path(
            &input,
            &component_zero_window(tile - 1, 5, 17, 19),
        );
    }
}

fn rgb_u8_reversible_mct(levels: u8) -> Vec<u8> {
    let (width, height) = (49_u32, 49_u32);
    let samples = (0..width * height)
        .flat_map(|index| {
            let value = ((index % width) * 17 + (index / width) * 23 + 11) % 251;
            [value as u8, (value / 2) as u8, (255 - value) as u8]
        })
        .collect::<Vec<_>>();
    codestream::encode_htj2k_rgb_u8_reversible_mct_decomp_test_fixture(
        codestream::RgbU8Encode {
            width,
            height,
            samples: &samples,
            stride_bytes: width as usize * 3,
        },
        levels,
    )
    .unwrap()
}

/// A retired R15 fixture: the input, the discarded levels of the request its
/// branch served, the neighbouring reduction that it did not serve, whether
/// it served the request before the inverse component transformation, and
/// the digests of its output.
type RetiredReducedFixture = (Vec<u8>, u8, u8, bool, [&'static str; 3]);

/// The fixtures of the retired R15 branches other than the reduced ROI
/// branch, with the discarded levels of the request each served, the
/// neighbouring reduction that it did not serve, whether it served the
/// request before the inverse component transformation (the six-level and
/// two-level reversible MCT branches, now behind the domain adapter), and the
/// SHA-256 digests of its output, recorded from the branch before it was
/// deleted. Each branch gave the same output in both component domains.
fn retired_ht_reduced_component_fixtures() -> [RetiredReducedFixture; 5] {
    [
        (
            codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap(),
            5,
            4,
            false,
            [
                "b1ac98eecad6d558b64e076149c3deffa99bd11e782c14fc4ffd6cde2404575f",
                "ac10770c168baae70c6cdf9458ef9d46a6f4c586400a14688fcb9120f507dd5d",
                "72f817cdc6a93c6c86d08bb66ce1524ba58790e0afd5beea6007ed3621a2fbe6",
            ],
        ),
        (
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(65, 97).unwrap(),
            3,
            2,
            false,
            [
                "930c10327630d48c8fe617cd1a52c5535c5d6701c334612b83cbe25d03a851a0",
                "9189f420e838492e9640b354678dcc0797d2b29fa56ccf57c447d0f22208bc61",
                "f69fc5e59f42dc39a347f7b43aac23e6f5702f7384f8ba84788e6c2fc8b30dc4",
            ],
        ),
        (
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(145, 137).unwrap(),
            3,
            2,
            true,
            [
                "72c0a91ea5c1369ae55ebbd58e94342748f4e882437abe9c76801b4cacabc16b",
                "85e1fcf1b8aa50c0fecd15ddb2945bd1f3c1fd9534a872c6304446125f6a2ac7",
                "ae7868cff67b2f885b898036a8d4fd11b790f59cf1c516893284ecbbe1702600",
            ],
        ),
        (
            rgb_u8_reversible_mct(5),
            2,
            1,
            true,
            [
                "9efc6ce863bfa78be8b356b27407cbb489113734353847b0932442279a43964c",
                "333f30d7d28da3ef3bbc8f20b3a6dc4c51759c6e690e32ec7cb784915dc1a813",
                "5c70d6126547b2699941108579da92ca30d7181402f734e19805a3930c93f6f6",
            ],
        ),
        (
            codestream::encode_htj2k_irreversible_reduced_component_test_fixture().unwrap(),
            2,
            1,
            false,
            [
                "9e0cda7b8a91118bf8991c13eaa1b3fa0df3129ad987098787280f67cec83d90",
                "82cef83bc54a1ab534d8ed2ea7ca291e87886956fa5f12ef553bbc212967da50",
                "58dd774ce3dd192e5d927ea298f827902e0a2599d1a6e15f0df2d100cdb6032e",
            ],
        ),
    ]
}

/// R15 apart from its reduced ROI branch, retired: in both component domains
/// the general path reproduces the outputs of the branches that equalled it,
/// and the domain adapter those of the two MCT branches, which answered an
/// image-domain request in the codestream domain. Each output is pinned by
/// the digests recorded from its branch; descriptions and caller-owned output
/// follow the decode. A neighbouring reduction stays on the general path in
/// the image domain.
#[test]
fn retired_ht_reduced_component_outputs_are_reproduced() {
    for (input, discard_levels, neighbour, codestream_domain, digests) in
        retired_ht_reduced_component_fixtures()
    {
        let (route, expected) = if codestream_domain {
            (
                DecodeRoute::GeneralPart1DomainAdapter,
                [SAMPLES_DIFFER, EQUAL],
            )
        } else {
            (DecodeRoute::GeneralPart1, [EQUAL, EQUAL])
        };
        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
            let request = reduced(discard_levels).with_component_domain(domain);
            let image = routed_partial(&input, &request, route);
            assert_eq!(output_digests(&image), digests, "{request:?}");
            assert_eq!(
                partial_domains(&input, &request, &image),
                expected,
                "{request:?}"
            );
            assert_partial_descriptions(&input, &request, &image);
        }
        assert_partial_neighbour_on_general_path(&input, &reduced(neighbour));
    }
}

/// The fixture shapes on which the retired R15 branches were checked against
/// independent coefficient oracles before they were deleted: larger and odd
/// grids, and every precision and signedness of the heterogeneous component
/// zero. The general path, or the domain adapter for the six-level branch,
/// reproduces the SHA-256 digests recorded from each branch in both component
/// domains.
#[test]
fn retired_ht_reduced_component_oracle_shapes_are_reproduced() {
    let heterogeneous =
        codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap();
    let siz = codestream::parse(&heterogeneous)
        .unwrap()
        .markers
        .iter()
        .find(|segment| segment.marker == codestream::Marker::Siz)
        .unwrap()
        .offset;
    let with_component_zero_format = |bits: u8, signed: bool| {
        let mut input = heterogeneous.clone();
        input[siz + 40] = (bits - 1) | if signed { 0x80 } else { 0 };
        input
    };
    let cases: [(Vec<u8>, u8, DecodeRoute, [&str; 3]); 14] = [
        (
            codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(513, 257)
                .unwrap(),
            5,
            DecodeRoute::GeneralPart1,
            [
                "8e59498e387bbc1044d6890bf23a303ae3a57479746f4ecf6bdda3f98fcfc33a",
                "3602551ef0c0c594007b78651976467d088a9ea9fbf964d00a0a81fc1ae6dde2",
                "0aaacefc9a0c067062497d97ac8cbc9df7093b2a95c0f290a5826869d05fcf8a",
            ],
        ),
        (
            codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(4129, 65)
                .unwrap(),
            5,
            DecodeRoute::GeneralPart1,
            [
                "d0a54afcd6ac113ff7c1d5d62fd7133f5b7f36a86e7b5be8ed6cc66e23af6b33",
                "b11d0865e561c3956aa784432601173860d368529174396469f7abfa66afc95b",
                "8d0b82840d3b126d573cd45800833da3764a456c86e7129bf51eff69d0e2ca6f",
            ],
        ),
        (
            with_component_zero_format(8, false),
            5,
            DecodeRoute::GeneralPart1,
            [
                "823fb0210a975af4830ef40000fd3a339ef0d448e3221e0b2d16d5242aa19a76",
                "fc223e4b24562133a7bbbb4b1717ab2674e14dfc3ed862d322356d820cd54255",
                "46b3a7d2ba728b87214a323885acb199a408dcc0b6c018bd054020159c35ba2d",
            ],
        ),
        (
            with_component_zero_format(8, true),
            5,
            DecodeRoute::GeneralPart1,
            [
                "10a7c987a6429b01d9a877b3264250c20102f830877f67d8f81018eeef3f465f",
                "ef173c96cec607c12a9986b940f44d8bddb35b78d9b8c2ad3194d41a2b627dfa",
                "8e3e2dd91b95bf962f26829e2d41ec3e4207dcbe6c542a749348a9d8fbaa3e1d",
            ],
        ),
        (
            with_component_zero_format(12, false),
            5,
            DecodeRoute::GeneralPart1,
            [
                "9d4aa12d960f06a481fde79b96737c143053a3450e7879831645526711a922d7",
                "fc1c5738f1cd27847550d1980091581754ad6cd23fe4f552d7c449db8c025afe",
                "4eb2ccf7e69f340f8fa8405c300bf1cb0412af941dcb5a7f11d3a6db9923619a",
            ],
        ),
        (
            with_component_zero_format(12, true),
            5,
            DecodeRoute::GeneralPart1,
            [
                "b1ac98eecad6d558b64e076149c3deffa99bd11e782c14fc4ffd6cde2404575f",
                "ac10770c168baae70c6cdf9458ef9d46a6f4c586400a14688fcb9120f507dd5d",
                "72f817cdc6a93c6c86d08bb66ce1524ba58790e0afd5beea6007ed3621a2fbe6",
            ],
        ),
        (
            with_component_zero_format(16, false),
            5,
            DecodeRoute::GeneralPart1,
            [
                "1bdbdffd7b085eba004f00ef4b2d7535d31bda53431bd285e6bfc01f82d53480",
                "f2cf88b1abf6c49fb7a70a34587d62ef8fc11f63aeff3c8f73d79a4fdeded479",
                "de1c53a56439e5da4b3112c355b2ba062b93ec27a1c26643dd07eb7e942bd29e",
            ],
        ),
        (
            with_component_zero_format(16, true),
            5,
            DecodeRoute::GeneralPart1,
            [
                "b1ac98eecad6d558b64e076149c3deffa99bd11e782c14fc4ffd6cde2404575f",
                "f555a95e48a93baa0a8e9df0de71f89fd2cdf8e17bdfd2a0a38ebc917715ef60",
                "12ccca3151ff163cd97575fc5b3e9932f6f184a7cdb21dcbf50284743037b2b9",
            ],
        ),
        (
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(529, 401)
                .unwrap(),
            3,
            DecodeRoute::GeneralPart1,
            [
                "9c5d68da8fa5e520c8072a7210e48b4a2f7a84dc226bb9a756ccacd19027bf55",
                "ee3705ac935b5b2a64b58753d1eddbf24c639d041aec51a3ef61055eb3a6b96d",
                "ef8e0c968d230cf96bf02f1343378267d74c436425f5b4fde512f173240c4581",
            ],
        ),
        (
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(2057, 65)
                .unwrap(),
            3,
            DecodeRoute::GeneralPart1,
            [
                "e96dc2842e582a146dab837c3104d77efb96645fe706dcf82bfbbd106e0318eb",
                "f40f4a06eda1876c72fd516fba52d3121122387b3dcc37370e7e1d5c466e9be1",
                "1e57769c9629603a629c843cb5223ae81e8f6e8eb03a027117fe6e5dcd3af7fb",
            ],
        ),
        (
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(1033, 65)
                .unwrap(),
            3,
            DecodeRoute::GeneralPart1,
            [
                "253eadd71fefa1d65f4c72c9d550cf59c22b53744afd969beecd792e5ef188f9",
                "0b7cc552a8c7323fe08a536b5acbcb2760d26f0b28ad87a9548184767e882913",
                "2681174ac43a6578bd48c1ab2b4b7815a6b808be9b243cb82b8c038cbaac7f0b",
            ],
        ),
        (
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(17, 37).unwrap(),
            3,
            DecodeRoute::GeneralPart1DomainAdapter,
            [
                "e0e072425cf7838642099c1cfb8ff39a00fecb5d9b78f18b0da09694a7b49a78",
                "537b0e12c4b56457000b9b82d2bced165efea278578fd21b2a19286d05a2e0ab",
                "2805debe65301c3158be1ba06f1798b28c0aedc66b12540a7aba272001bbd55c",
            ],
        ),
        (
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(529, 401).unwrap(),
            3,
            DecodeRoute::GeneralPart1DomainAdapter,
            [
                "dc578c32210cea84bc1fc1e90f2ec5d4fb46c033dd034c2d2164cdde4891d18b",
                "ee3705ac935b5b2a64b58753d1eddbf24c639d041aec51a3ef61055eb3a6b96d",
                "ef8e0c968d230cf96bf02f1343378267d74c436425f5b4fde512f173240c4581",
            ],
        ),
        (
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(1025, 769).unwrap(),
            3,
            DecodeRoute::GeneralPart1DomainAdapter,
            [
                "7e9c652d653a18e66ae120fddc302aece96fc967209824a0cb0c4a17b86604a1",
                "7a456e7efff9919b20cb9e74bf32959247242db84f1f18ce91205daa8704de10",
                "b5745d6a647c4503c2d798f3009ad693c7f0839dcc52fce75b0470e27b7ef35a",
            ],
        ),
    ];
    for (input, discard_levels, route, digests) in cases {
        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
            let request = reduced(discard_levels).with_component_domain(domain);
            let image = routed_partial(&input, &request, route);
            assert_eq!(output_digests(&image), digests, "{request:?}");
        }
    }
}

/// A damaged final byte in the packet data of a retired branch's fixture: the
/// general path describes the request from its headers, where the retired
/// branch walked every packet first and refused the description, and its
/// decode fails as the retired branch's did, leaving caller storage unchanged.
#[test]
fn retired_ht_reduced_component_damage_is_refused_by_the_decode() {
    for (input, discard_levels, _, codestream_domain, _) in retired_ht_reduced_component_fixtures()
    {
        if codestream_domain {
            continue;
        }
        let parsed = codestream::parse(&input).unwrap();
        let tile = parsed.tiles[0];
        let mut damaged = input.clone();
        damaged[tile.payload_offset.unwrap() + tile.payload_len.unwrap() - 1] = 0xff;
        let request = reduced(discard_levels);
        assert_eq!(
            decode_partial_info(&damaged, &request).unwrap(),
            decode_partial_info(&input, &request).unwrap(),
        );
        assert!(general_part1_refuses_partial_data_atomically(
            &damaged, &request
        ));
    }
}

/// The codestream with a component registration (CRG) segment of zero
/// offsets added to its main header: a valid input outside the admission
/// predicates of the domain adapter, which admit no CRG segment.
fn with_component_registration(input: &[u8]) -> Vec<u8> {
    let (mut header, _) = main_header(input);
    let components = usize::from(u16::from_be_bytes(
        find(&header, 0xff51)[34..36].try_into().unwrap(),
    ));
    header.push((0xff63, vec![0; 4 * components]));
    with_main_header(input, &header)
}

/// Inputs and requests just outside each admission predicate of the domain
/// adapter keep their present answer: the general path in the image domain,
/// with descriptions and caller-owned output that follow. The six-level
/// predicate refuses a CRG segment and any quality-layer limit; the two-level
/// reversible predicate refuses four decomposition levels, a CRG segment and
/// any quality-layer limit.
#[test]
fn inputs_just_outside_the_domain_adapter_keep_their_image_domain_answer() {
    let six_level =
        codestream::encode_htj2k_six_level_reduced_component_test_fixture(145, 137).unwrap();
    let two_level = rgb_u8_reversible_mct(5);
    let limited = |discard_levels, layers| PartialDecodeOptions {
        max_quality_layers: Some(layers),
        ..reduced(discard_levels)
    };
    for (input, request) in [
        (with_component_registration(&six_level), reduced(3)),
        (six_level.clone(), limited(3, 20)),
        (rgb_u8_reversible_mct(4), reduced(2)),
        (with_component_registration(&two_level), reduced(2)),
        (two_level.clone(), limited(2, 1)),
    ] {
        assert_partial_neighbour_on_general_path(&input, &request);
        let image = general_partial(&input, &request, ComponentDomain::Image).unwrap();
        assert_eq!(
            agreement(
                &image,
                &general_partial(&input, &request, ComponentDomain::Codestream).unwrap()
            ),
            SAMPLES_DIFFER,
            "{request:?}"
        );
    }
}

/// R15's reduced ROI branch reconstructs region-of-interest coefficients
/// with a zero reconstruction parameter where the general path uses one
/// half, both values the decoder may choose (ISO/IEC 15444-1:2024 E.1.1.2,
/// PDF page 130), so its samples differ in both domains.
#[test]
fn ht_reduced_roi_branch_differs_from_the_general_path_in_reconstruction() {
    let input = codestream::encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap();
    let request = reduced(3);
    let image = routed_partial(&input, &request, DecodeRoute::HtReducedRoi);
    assert_eq!(
        partial_domains(&input, &request, &image),
        [SAMPLES_DIFFER, SAMPLES_DIFFER]
    );
    // The ROI reconstruction difference: 115 of the 117 12-bit samples
    // differ, by at most 132.
    assert_eq!(image.info.sample_format.bits_per_sample, 12);
    for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
        let general = general_partial(&input, &request, domain).unwrap();
        assert_eq!(
            sample_difference(&image, &general),
            (115, 132),
            "{domain:?}"
        );
    }
    assert_partial_descriptions(&input, &request, &image);

    // Neighbour: one fewer discarded level.
    assert_partial_neighbour_on_general_path(&input, &reduced(2));
}

/// R16: the HT codestream-component-zero dispatch serves component zero in
/// the codestream domain as the general path does there, and its samples
/// are those of the whole-image route that serves it underneath: R5 for the
/// high-component fixture and R6 for the native grid.
#[test]
fn ht_codestream_component_zero_matches_the_general_path_and_names_its_route() {
    let request = PartialDecodeOptions::default()
        .with_components(ComponentSelection::Indices(vec![0]))
        .with_component_domain(ComponentDomain::Codestream);
    for (input, underlying) in [
        (
            codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap(),
            DecodeRoute::HtHighComponent,
        ),
        (
            codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3))
                .unwrap(),
            DecodeRoute::HtNativeComponentGrid,
        ),
    ] {
        let image = routed_partial(&input, &request, DecodeRoute::HtCodestreamComponentZero);
        assert_eq!(
            Ok(&image),
            general_partial(&input, &request, ComponentDomain::Codestream).as_ref()
        );
        assert_eq!(
            agreement(
                &image,
                &general_partial(&input, &request, ComponentDomain::Image).unwrap()
            ),
            SAMPLES_DIFFER
        );
        assert_eq!(routed(&input, &component_zero(), underlying), image);
        assert_partial_descriptions(&input, &request, &image);

        // Neighbour: the image domain.
        assert_partial_neighbour_on_general_path(
            &input,
            &request
                .clone()
                .with_component_domain(ComponentDomain::Image),
        );
    }
}

/// R17: the classic P0.08 reduced route serves its request as the general
/// path does, in both domains.
#[test]
fn part1_p0_08_matches_the_general_path() {
    let input = part1::p0_08_shaped_fixture(false);
    let request = part1::p0_08_request();
    let image = routed_partial(
        &input,
        &request,
        DecodeRoute::Part1P0_08HeterogeneousReversible,
    );
    assert_eq!(partial_domains(&input, &request, &image), [EQUAL, EQUAL]);
    assert_partial_descriptions(&input, &request, &image);

    // Neighbour: one fewer discarded level.
    assert_partial_neighbour_on_general_path(&input, &reduced(4));
}

/// R18: the classic P0.07 window route serves its window as the general
/// path does, in both domains.
#[test]
fn part1_p0_07_matches_the_general_path() {
    let input = part1::p0_07_shaped_fixture();
    let window = |height| PartialDecodeOptions {
        region: Some(Region {
            x: 0,
            y: 0,
            width: 128,
            height,
        }),
        components: ComponentSelection::Indices(vec![0]),
        ..PartialDecodeOptions::default()
    };
    let request = window(128);
    let image = routed_partial(&input, &request, DecodeRoute::Part1P0_07ProgressionChange);
    assert_eq!(partial_domains(&input, &request, &image), [EQUAL, EQUAL]);
    assert_partial_descriptions(&input, &request, &image);

    // Neighbour: a shorter window.
    assert_partial_neighbour_on_general_path(&input, &window(64));
}

/// R19: each classic reduced route serves its reduced component-zero
/// request. Named differences: the P0.14 and P0.04 routes give codestream
/// component zero for an image-domain request; the P0.06 route
/// reconstructs region-of-interest coefficients with a zero reconstruction
/// parameter where the general path uses one half (ISO/IEC 15444-1:2024
/// E.1.1.2, PDF page 130), so its samples differ in both domains.
#[test]
fn part1_reduced_routes_match_the_general_path_in_their_domain() {
    for (input, discard_levels, route, expected) in [
        (
            p0_14_fixture(),
            2,
            DecodeRoute::Part1ReducedReversibleMct,
            [SAMPLES_DIFFER, EQUAL],
        ),
        (
            p0_04_fixture(),
            3,
            DecodeRoute::Part1ReducedIrreversibleMct,
            [SAMPLES_DIFFER, EQUAL],
        ),
        (
            p0_05_fixture(),
            3,
            DecodeRoute::Part1ReducedHeterogeneousIrreversible,
            [EQUAL, EQUAL],
        ),
        (
            p0_06_fixture(),
            3,
            DecodeRoute::Part1ReducedRoiIrreversible,
            [SAMPLES_DIFFER, SAMPLES_DIFFER],
        ),
    ] {
        let request = reduced(discard_levels);
        let image = routed_partial(&input, &request, route);
        assert_eq!(
            partial_domains(&input, &request, &image),
            expected,
            "{route:?}"
        );
        if route == DecodeRoute::Part1ReducedRoiIrreversible {
            // The ROI reconstruction difference: 154 of the 1105 12-bit
            // samples differ, each by one.
            assert_eq!(image.info.sample_format.bits_per_sample, 12);
            let general = general_partial(&input, &request, ComponentDomain::Image).unwrap();
            assert_eq!(sample_difference(&image, &general), (154, 1));
        }
        assert_partial_descriptions(&input, &request, &image);

        // Neighbours: one fewer discarded level, and every component.
        assert_partial_neighbour_on_general_path(&input, &reduced(discard_levels - 1));
        assert_partial_neighbour_on_general_path(
            &input,
            &request.with_components(ComponentSelection::All),
        );
    }
}

/// R21, reached directly: the multi-tile greyscale region route decodes the
/// two-by-two region of its 4 by 2 two-tile profile as the general path
/// does. The route serves only inputs that inspection classifies as needing
/// a partial decode mode, so the test reclassifies the synthetic input, as
/// `two_by_two_region_description_follows_its_decode` does. Named
/// difference: the public dispatch does not reach the route on this input,
/// because the selective Part 1 route refuses its spatial request first and
/// the general path then serves it; caller-owned output therefore follows
/// the general path.
#[test]
fn multitile_grey_region_matches_the_general_path() {
    let mut spec = SyntheticSpec::new(4, 2);
    spec.tile_size = Some((2, 2));
    spec.decomposition_levels = 0;
    let input = encode(&spec, &components(&spec, 1, 8, 19));
    let (mut metadata, _) = inspect_with_general_part1(&input, &InspectOptions::default()).unwrap();
    metadata.support = SupportStatus::Unsupported {
        feature: UnsupportedFeature::PartialDecodeMode,
        detail: "multi-tile region".into(),
    };
    let request = PartialDecodeOptions::default().with_region(Some(Region {
        x: 2,
        y: 0,
        width: 2,
        height: 2,
    }));
    let image = decode_owned_multitile_partial_region(&input, &metadata, &request)
        .unwrap()
        .unwrap();
    let positioned = Agreement {
        component_info: false,
        ..EQUAL
    };
    assert_eq!(
        partial_domains(&input, &request, &image),
        [positioned, positioned]
    );
    let general = general_partial(&input, &request, ComponentDomain::Image).unwrap();
    assert_eq!(
        image.component_info,
        general
            .component_info
            .iter()
            .map(|component| ComponentInfo {
                x_origin: 0,
                ..component.clone()
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(general.component_info[0].x_origin, 2);
    assert_eq!(
        multitile_partial_region_target_info(&input, &metadata, &request),
        Ok(Some(image.info.clone()))
    );
    let public = routed_partial(&input, &request, DecodeRoute::GeneralPart1);
    assert_eq!(public, general);
    assert_partial_descriptions(&input, &request, &public);

    // Neighbour: a one-column region, which the route declines.
    let narrow = request.with_region(Some(Region {
        x: 2,
        y: 0,
        width: 1,
        height: 2,
    }));
    assert_eq!(
        decode_owned_multitile_partial_region(&input, &metadata, &narrow),
        Ok(None)
    );
    assert_partial_neighbour_on_general_path(&input, &narrow);
}

/// A raw HTJ2K codestream or JPH file of three project-authored 8-bit
/// planes, losslessly coded with one 5-3 level.
fn ht_rgb(jph: bool) -> Vec<u8> {
    let (width, height) = (67_u32, 45_u32);
    let planes = (0..3_u32)
        .map(|component| {
            (0..width * height)
                .map(|index| ((index * (component + 3) + index / width * 7) % 251) as u8)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let info = ImageInfo::new(
        width,
        height,
        3,
        SampleFormat::U8,
        ColorModel::Rgb,
        ComponentLayout::Planar,
    )
    .unwrap();
    let views = planes
        .iter()
        .map(|plane| Plane::new(plane, width, height, width as usize, SampleFormat::U8).unwrap())
        .collect::<Vec<_>>();
    let view = ImageView::Planar {
        info: &info,
        planes: &views,
    };
    let options = Htj2kEncodeOptions::default().with_decomposition_levels(1);
    if jph {
        encode_htj2k_jph(view, &options)
    } else {
        encode_htj2k(view, &options)
    }
    .unwrap()
}

/// R22: the compatibility crop serves a whole-image request and a region of
/// two components as the general path does, for classic Part 1 input.
/// Named differences for HTJ2K and JPH input, which it crops from a
/// rendered decode: its component descriptors carry no source component,
/// and the partial component description is refused.
#[test]
fn compatibility_crop_matches_the_general_path() {
    let mut spec = SyntheticSpec::new(64, 64);
    spec.irreversible = true;
    spec.component_transform = true;
    spec.layers = 2;
    let classic = encode(&spec, &components(&spec, 3, 8, 17));
    let region = PartialDecodeOptions {
        region: Some(Region {
            x: 5,
            y: 9,
            width: 17,
            height: 11,
        }),
        components: ComponentSelection::Indices(vec![2, 0]),
        ..PartialDecodeOptions::default()
    };
    for request in [PartialDecodeOptions::default(), region.clone()] {
        let image = routed_partial(&classic, &request, DecodeRoute::CompatibilityCrop);
        assert_eq!(
            Ok(&image),
            general_partial(&classic, &request, ComponentDomain::Image).as_ref()
        );
        assert_partial_descriptions(&classic, &request, &image);
    }
    // Neighbours: a layer limit, and the codestream domain.
    assert_partial_neighbour_on_general_path(
        &classic,
        &region.clone().with_max_quality_layers(Some(1)),
    );
    let codestream_domain = region
        .clone()
        .with_component_domain(ComponentDomain::Codestream);
    let refusal = decode_partial(&classic, &codestream_domain);
    assert!(
        matches!(
            &refusal,
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::PartialDecodeMode,
                detail,
            }) if detail.contains("under a component transform")
        ),
        "{refusal:?}"
    );
    assert_eq!(
        decode_partial_general_part1(&classic, &codestream_domain),
        refusal
    );

    let window = PartialDecodeOptions::default()
        .with_region(Some(Region {
            x: 3,
            y: 5,
            width: 17,
            height: 19,
        }))
        .with_components(ComponentSelection::Indices(vec![0]));
    for jph in [false, true] {
        let input = ht_rgb(jph);
        for request in [PartialDecodeOptions::default(), window.clone()] {
            let image = routed_partial(&input, &request, DecodeRoute::CompatibilityCrop);
            let general = general_partial(&input, &request, ComponentDomain::Image).unwrap();
            assert_eq!(
                agreement(&image, &general),
                Agreement {
                    component_info: false,
                    ..EQUAL
                }
            );
            assert!(
                general
                    .component_info
                    .iter()
                    .all(|component| component.source_component.is_some())
            );
            assert_eq!(
                image.component_info,
                general
                    .component_info
                    .iter()
                    .map(|component| ComponentInfo {
                        source_component: None,
                        ..component.clone()
                    })
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                decode_partial_info(&input, &request),
                Ok(image.info.clone())
            );
            let refusal = decode_partial_component_info(&input, &request);
            assert!(
                matches!(
                    &refusal,
                    Err(J2kError::Unsupported {
                        feature: UnsupportedFeature::PartialDecodeMode,
                        detail,
                    }) if detail == "prepared Part 1 decode requires a Part 1 codestream"
                ),
                "{refusal:?}"
            );
            assert_eq!(
                caller_owned(&image, |target| decode_partial_into(
                    &input, target, &request
                )),
                Ok(image.data.clone())
            );
        }
    }
    // Neighbour: a layer limit on raw HTJ2K.
    let input = ht_rgb(false);
    let image = routed_partial(
        &input,
        &window.clone().with_max_quality_layers(Some(1)),
        DecodeRoute::GeneralPart1,
    );
    assert_eq!(
        Ok(&image),
        general_partial(
            &input,
            &window.with_max_quality_layers(Some(1)),
            ComponentDomain::Image
        )
        .as_ref()
    );
}

/// The result of the native HTJ2K routes alone, without the general
/// fallback of [`decode_htj2k_with_workspace`].
fn native_only(input: &[u8], options: &DecodeOptions) -> Result<Option<Image>> {
    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    enforce_decode_limits(input, &metadata, options)?;
    decode_native_htj2k_with_workspace(
        input,
        &metadata,
        options,
        &general,
        &mut Htj2kDecodeWorkspace::new(),
    )
}

/// The Python binding's request: every component in component mode. The
/// native routes refuse it for the scalar-derived fixture and the native
/// grid in planar layout, and [`decode_htj2k_with_workspace`] serves both as
/// [`decode`] and the general path do. Every other input keeps the native
/// result, including the two interleaved refusals that `decode` also
/// refuses.
#[test]
fn python_all_component_requests_follow_the_general_path() {
    let inputs = [
        (
            "tile window",
            codestream::encode_htj2k_tile_window_test_fixture(3, false).unwrap(),
        ),
        (
            "ROI window",
            codestream::encode_htj2k_roi_window_test_fixture(259, 263, 4, true, 7, 4).unwrap(),
        ),
        (
            "reduced ROI",
            codestream::encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap(),
        ),
        (
            "heterogeneous",
            codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap(),
        ),
        (
            "scalar derived",
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(65, 97).unwrap(),
        ),
        (
            "six level",
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(145, 137).unwrap(),
        ),
        ("reversible MCT", rgb_u8_reversible_mct(5)),
        (
            "irreversible",
            codestream::encode_htj2k_irreversible_reduced_component_test_fixture().unwrap(),
        ),
        (
            "native grid",
            codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3))
                .unwrap(),
        ),
        (
            "high component",
            codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap(),
        ),
        ("lossless raw", ht_rgb(false)),
        ("lossless JPH", ht_rgb(true)),
    ];
    let mut served = Vec::new();
    for (name, input) in &inputs {
        for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
            let options = DecodeOptions::default()
                .with_mode(DecodeMode::Components)
                .with_target_layout(layout);
            let workspace =
                decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new());
            match native_only(input, &options) {
                Err(refusal @ J2kError::Unsupported { .. }) => {
                    match decode_with_route(input, &options) {
                        Ok((image, DecodeRoute::GeneralPart1)) => {
                            assert_eq!(
                                Ok(&image),
                                general_components(input, &options, ComponentDomain::Image)
                                    .as_ref(),
                                "{name} {layout:?}"
                            );
                            assert_eq!(workspace, Ok(Some(image)), "{name} {layout:?}");
                            served.push((*name, layout));
                        }
                        _ => assert_eq!(workspace, Err(refusal), "{name} {layout:?}"),
                    }
                }
                native => assert_eq!(workspace, native, "{name} {layout:?}"),
            }
        }
    }
    assert_eq!(
        served,
        [
            ("scalar derived", ComponentLayout::Planar),
            ("native grid", ComponentLayout::Planar)
        ]
    );
}
