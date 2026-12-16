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

/// The refusal of component descriptors that the retired R5, R9 and R10 gave
/// and the domain adapter keeps for their shapes.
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

/// The project-authored fixtures of the retired bounded JP2 presentation
/// route (R1): one 8-bit component through a 256-entry RGB palette, and four
/// 8-bit components whose channel definition makes the fourth a straight
/// alpha channel.
fn retired_jp2_presentation_fixtures() -> [(&'static str, Vec<u8>); 2] {
    [
        ("palette", palette_jp2(256)),
        ("straight alpha", alpha_jp2(1)),
    ]
}

/// `file` with `bytes` written at `at` within the payload of its first box
/// of type `box_type`.
fn with_box_bytes(
    mut file: Vec<u8>,
    box_type: container::FourCc,
    at: usize,
    bytes: &[u8],
) -> Vec<u8> {
    let payload = file
        .windows(4)
        .position(|window| window == box_type.0)
        .unwrap()
        + 4;
    file[payload + at..payload + at + bytes.len()].copy_from_slice(bytes);
    file
}

/// Mutations of R1's fixtures: the out-of-table neighbour that its deleted
/// test checked, truncated and damaged data, and damaged palette, component
/// mapping and channel definition boxes.
fn retired_jp2_presentation_mutations() -> Vec<(&'static str, Vec<u8>)> {
    let truncated = |input: Vec<u8>| input[..input.len() - 1].to_vec();
    let flipped = |mut input: Vec<u8>| {
        let at = input.len() - 3;
        input[at] ^= 0xff;
        input
    };
    let palette = palette_jp2(256);
    let alpha = alpha_jp2(1);
    let pclr = container::boxes::PALETTE;
    let cmap = container::boxes::COMPONENT_MAPPING;
    let cdef = container::boxes::CHANNEL_DEFINITION;
    vec![
        ("100-entry palette", palette_jp2(100)),
        ("1-entry palette", palette_jp2(1)),
        ("palette truncated by one byte", truncated(palette.clone())),
        (
            "palette with its third-last byte flipped",
            flipped(palette.clone()),
        ),
        (
            "straight alpha truncated by one byte",
            truncated(alpha.clone()),
        ),
        (
            "straight alpha with its third-last byte flipped",
            flipped(alpha.clone()),
        ),
        (
            "palette with a signed first column",
            with_box_bytes(palette.clone(), pclr, 3, &[0x87]),
        ),
        (
            "palette with a 9-bit first column",
            with_box_bytes(palette.clone(), pclr, 3, &[8]),
        ),
        (
            "palette with no entries",
            with_box_bytes(palette.clone(), pclr, 0, &[0, 0]),
        ),
        (
            "palette mapping to column 3",
            with_box_bytes(palette.clone(), cmap, 11, &[3]),
        ),
        (
            "palette mapping of component 1",
            with_box_bytes(palette.clone(), cmap, 0, &[0, 1]),
        ),
        (
            "palette mapping used directly",
            with_box_bytes(
                palette.clone(),
                cmap,
                0,
                &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
        ),
        (
            "alpha associated with colour 1",
            with_box_bytes(alpha.clone(), cdef, 24, &[0, 1]),
        ),
        (
            "alpha of unspecified type",
            with_box_bytes(alpha.clone(), cdef, 22, &[0xff, 0xff]),
        ),
        (
            "definition naming channel 4",
            with_box_bytes(alpha.clone(), cdef, 20, &[0, 4]),
        ),
        (
            "two definitions of colour 1",
            with_box_bytes(alpha, cdef, 12, &[0, 1]),
        ),
    ]
}

/// R1, retired: the general presentation reproduces the outputs that the
/// bounded JP2 presentation route returned for its fixtures, in both
/// layouts, pinned by the SHA-256 digests of samples, `ImageInfo` and
/// component descriptors recorded from that route before it was deleted:
/// U8 RGB from the palette and U8 RGBA with straight alpha. The shape
/// description and caller-owned output follow the decode, and component
/// descriptors keep the refusal that every rendered request gives. The
/// general presentation serves premultiplied alpha, which the route did not
/// admit, as before.
#[test]
fn retired_jp2_presentation_outputs_are_reproduced() {
    let premultiplied = alpha_jp2(2);
    let general = rendered(ComponentLayout::Planar);
    let image = routed(&premultiplied, &general, DecodeRoute::GeneralPart1);
    assert_eq!(image.info.color_model, ColorModel::RgbaPremultiplied);
    assert_eq!(
        Ok(&image),
        decode_general_presentation(&premultiplied, &general).as_ref()
    );
    assert_full_shape_and_caller_output(&premultiplied, &general, &image);

    let fixtures = retired_jp2_presentation_fixtures();
    let expected = [
        (
            "palette",
            ComponentLayout::Planar,
            [
                "776665241583a7950f9418abb634274f1e2ffcb32cc641238b886fd3608a7e9a",
                "5b45b0cead613c69fcf5f5556ca95feae544ad671343a45048697ee81ab3a9ed",
                "e876f7f738456b9685612cc0b267ca47b0296e16669cb4dd5d02bf2aeecb2266",
            ],
        ),
        (
            "palette",
            ComponentLayout::Interleaved,
            [
                "7a016af3b86b2f38697287b9e41d1de91f8360cc28370317dcebc921e1c86e4c",
                "3f91a8e5c723a17194fe4c4a1c566dbfb14b71393ae6ce72e49f192d9bb3c0f5",
                "e876f7f738456b9685612cc0b267ca47b0296e16669cb4dd5d02bf2aeecb2266",
            ],
        ),
        (
            "straight alpha",
            ComponentLayout::Planar,
            [
                "5b3c90006d26792e9c688df4d80821dfafea4f44c26e5a0cbc52b75bab30b3fb",
                "6d91a7fd5da49a2c88ba079359f61befb632d8026f8ea6eab364c84c64ae9c4e",
                "56b0d1ef574e1e96bc6d3697cd70812e19c5fa29ec53ebea92c058648429827a",
            ],
        ),
        (
            "straight alpha",
            ComponentLayout::Interleaved,
            [
                "e33445a73b33f58a3facc0887dd7d6148444b454e944fcb0790e2e169976f134",
                "a29dd3508f0ee37d787ab6e8bbe88457106f697e49835d8763166f742438444a",
                "56b0d1ef574e1e96bc6d3697cd70812e19c5fa29ec53ebea92c058648429827a",
            ],
        ),
    ];
    assert_eq!(expected.len(), 2 * fixtures.len());
    let mut mismatches = Vec::new();
    for (name, layout, digests) in expected {
        let input = &fixtures
            .iter()
            .find(|(fixture, _)| *fixture == name)
            .unwrap()
            .1;
        let options = rendered(layout);
        let image = routed(input, &options, DecodeRoute::GeneralPart1);
        if output_digests(&image) != digests.map(String::from) {
            mismatches.push(format!("{name} {layout:?}: {:?}", output_digests(&image)));
        }
        assert_eq!(image.info.sample_format, SampleFormat::U8, "{name}");
        assert_eq!(
            Ok(&image),
            decode_general_presentation(input, &options).as_ref(),
            "{name} {layout:?}"
        );
        assert_full_shape_and_caller_output(input, &options, &image);
        let refusal = decode_component_info(input, &options);
        assert!(refusal.is_err(), "{name} {layout:?}: {refusal:?}");
        assert_eq!(refusal, decode_component_info(&premultiplied, &general));
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The neighbour of the deleted R1 test and further mutations of its
/// fixtures keep their answers to a rendered request: indices outside a
/// 100-entry or one-entry table are refused, as the route refused them,
/// truncated files and damaged palette, component mapping and channel
/// definition boxes keep their refusals, and a flipped byte and a mapping
/// that uses the palette's component directly render as the route rendered
/// them. Each answer is the route and the first output digest, or the
/// refusal, recorded before the route was deleted, with the route name now
/// `general-part1`. An opacity channel of unspecified type was already
/// rendered by the general presentation.
#[test]
fn retired_jp2_presentation_mutations_keep_their_answers() {
    let answer = |input: &[u8]| match decode_with_route(input, &rendered(ComponentLayout::Planar)) {
        Ok((image, route)) => format!("{} {}", route.name(), output_digests(&image)[0]),
        Err(error) => format!("{error:?}"),
    };
    let expected = [
        (
            "100-entry palette",
            "Unsupported { feature: ContainerBox, detail: \"palette index is outside the table; rendered sample is indeterminate (no clamping or substitution)\" }",
        ),
        (
            "1-entry palette",
            "Unsupported { feature: ContainerBox, detail: \"palette index is outside the table; rendered sample is indeterminate (no clamping or substitution)\" }",
        ),
        (
            "palette truncated by one byte",
            "TruncatedInput { needed: 1, remaining: 106 }",
        ),
        (
            "palette with its third-last byte flipped",
            "general-part1 5c63320e92000bfad250c8d32747f666a6ad7d397eaf484abec08aa25d535673",
        ),
        (
            "straight alpha truncated by one byte",
            "TruncatedInput { needed: 1, remaining: 169 }",
        ),
        (
            "straight alpha with its third-last byte flipped",
            "general-part1 991dd7be525d6a4a0d967d7b4d27853750611e5f0a7adfbee75633496800ee1e",
        ),
        (
            "palette with a signed first column",
            "InvalidInput { offset: Some(32), message: \"mapped greyscale and sRGB colour channels require unsigned samples\" }",
        ),
        (
            "palette with a 9-bit first column",
            "InvalidInput { offset: Some(77), message: \"palette payload length must be 1030 bytes for its declared table\" }",
        ),
        (
            "palette with no entries",
            "InvalidInput { offset: Some(85), message: \"palette entry count must be in 1..=1024\" }",
        ),
        (
            "palette mapping to column 3",
            "InvalidInput { offset: Some(878), message: \"palette-column selector is outside the palette column domain\" }",
        ),
        (
            "palette mapping of component 1",
            "InvalidInput { offset: Some(867), message: \"component-mapping component selector is outside the image component domain\" }",
        ),
        (
            "palette mapping used directly",
            "general-part1 4fe185cb4fc4bcd671a1f0343441f2fe3877c67ad76c60b4541a918512933d1d",
        ),
        (
            "alpha associated with colour 1",
            "Unsupported { feature: ContainerBox, detail: \"mapped JP2 presentation supports colour roles and one whole-image straight opacity channel only\" }",
        ),
        (
            "alpha of unspecified type",
            "general-part1 4fe185cb4fc4bcd671a1f0343441f2fe3877c67ad76c60b4541a918512933d1d",
        ),
        (
            "definition naming channel 4",
            "InvalidInput { offset: Some(105), message: \"channel-definition index is outside the channel domain\" }",
        ),
        (
            "two definitions of colour 1",
            "InvalidInput { offset: Some(95), message: \"different JP2 channels cannot claim the same type and association\" }",
        ),
    ];
    let mutations = retired_jp2_presentation_mutations();
    assert_eq!(mutations.len(), expected.len());
    let mut mismatches = Vec::new();
    for ((name, input), (expected_name, expected)) in mutations.iter().zip(expected) {
        assert_eq!(*name, expected_name);
        let actual = answer(input);
        if actual != expected {
            mismatches.push(format!("{name}: {actual}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The project-authored fixtures of the retired direct high-precision JP2
/// greyscale route (R2) and sYCC 4:2:0 route (R3): 9-, 12- and 16-bit
/// greyscale, a varied 5 by 3 sYCC 4:2:0 file without decomposition, one
/// whose conversion clips, and a 129 by 65 file of two reversible
/// decomposition levels.
fn retired_presentation_fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let mut fixtures = Vec::new();
    for (name, bits) in [
        ("9-bit greyscale", 9_u8),
        ("12-bit greyscale", 12),
        ("16-bit greyscale", 16),
    ] {
        let (raw, _, _) = jp2::high_precision_greyscale_codestream(bits);
        fixtures.push((name, jp2::wrap_jp2(&raw, 7, 3, 1, bits - 1, None)));
    }
    let varied = core::array::from_fn::<u8, 15, _>(|index| (index * 17) as u8);
    let clipping = [
        0_u8, 32, 64, 96, 128, 160, 192, 224, 255, 1, 127, 200, 250, 80, 40,
    ];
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
        fixtures.push((name, jp2::wrap_sycc_jp2(&raw, 5, 3)));
    }
    fixtures.push(("two-level sYCC", jp2::rendered_partial_fixture().0));
    fixtures
}

/// A JP2 sYCC file of three 8-bit components whose chroma is subsampled by
/// two in both directions, coded with the irreversible 9/7 transform at
/// `levels` decomposition levels.
fn irreversible_sycc_420(width: u32, height: u32, levels: u8) -> Vec<u8> {
    let mut spec = SyntheticSpec::new(width, height);
    spec.sampling = vec![(1, 1), (2, 2), (2, 2)];
    spec.decomposition_levels = levels;
    spec.irreversible = true;
    let components = (0..3_u32)
        .map(|index| {
            let (component_width, component_height) = spec.component_dimensions(index as usize);
            synthetic_component(8, false, component_width, component_height, 91 + index)
        })
        .collect::<Vec<_>>();
    let mut file = jp2::wrap_jp2(&encode(&spec, &components), width, height, 3, 7, None);
    jp2::set_first_colour(&mut file, 1, Some(18));
    file
}

/// Mutations of the retired routes' fixtures and of the neighbours that
/// their deleted tests checked, with irreversible sYCC 4:2:0 files.
fn retired_presentation_mutations() -> Vec<(String, Vec<u8>)> {
    let fixtures = retired_presentation_fixtures();
    let fixture = |name: &str| {
        fixtures
            .iter()
            .find(|(fixture, _)| *fixture == name)
            .unwrap()
            .1
            .clone()
    };
    let truncated = |input: Vec<u8>| input[..input.len() - 1].to_vec();
    let flipped = |mut input: Vec<u8>| {
        let at = input.len() - 3;
        input[at] ^= 0xff;
        input
    };
    let mut mutations = Vec::new();
    for bits in [9_u8, 12, 16] {
        let (mut raw, _, _) = jp2::high_precision_greyscale_codestream(bits);
        let siz = raw
            .windows(2)
            .position(|marker| marker == [0xff, 0x51])
            .unwrap();
        raw[siz + 41] = 2;
        mutations.push((
            format!("{bits}-bit greyscale subsampled horizontally"),
            jp2::wrap_jp2(&raw, 7, 3, 1, bits - 1, None),
        ));
    }
    let (raw, _, _) = jp2::high_precision_greyscale_codestream(12);
    mutations.push((
        "12-bit greyscale with agreeing BPCC".into(),
        jp2::wrap_jp2(&raw, 7, 3, 1, 255, Some(&[11])),
    ));
    for name in ["12-bit greyscale", "varied sYCC", "two-level sYCC"] {
        mutations.push((
            format!("{name} truncated by one byte"),
            truncated(fixture(name)),
        ));
        mutations.push((
            format!("{name} with its third-last byte flipped"),
            flipped(fixture(name)),
        ));
    }
    let varied = core::array::from_fn::<u8, 15, _>(|index| (index * 17) as u8);
    let raw = jp2::sycc_codestream(
        5,
        3,
        &varied,
        &[10, 60, 110, 160, 210, 250],
        &[250, 200, 150, 100, 50, 0],
    );
    for (name, offsets) in [
        ("zero", [0; 6]),
        ("nonzero", [0, 0, 0, 1, 0, 0]),
        ("half-sample", [0, 0, 32768, 32768, 32768, 32768]),
    ] {
        let mut registered = raw.clone();
        jp2::insert_crg(&mut registered, offsets);
        mutations.push((
            format!("varied sYCC with {name} component registration"),
            jp2::wrap_sycc_jp2(&registered, 5, 3),
        ));
    }
    for (width, height, levels) in [(1, 1, 0), (5, 3, 0), (9, 7, 1), (33, 18, 2)] {
        mutations.push((
            format!("irreversible {width} by {height} sYCC, {levels} levels"),
            irreversible_sycc_420(width, height, levels),
        ));
    }
    mutations
}

/// R2 and R3, retired: the general presentation reproduces the outputs that
/// the direct high-precision JP2 greyscale and sYCC 4:2:0 routes returned
/// for their fixtures, in both layouts, pinned by the SHA-256 digests of
/// samples, `ImageInfo` and component descriptors recorded from those
/// routes before they were deleted. The shape description and caller-owned
/// output follow the decode, and component descriptors keep the refusal
/// that every rendered request gives.
#[test]
fn retired_high_precision_greyscale_and_sycc_420_outputs_are_reproduced() {
    let premultiplied = alpha_jp2(2);
    let general = rendered(ComponentLayout::Planar);
    let fixtures = retired_presentation_fixtures();
    let expected = [
        (
            "9-bit greyscale",
            ComponentLayout::Planar,
            [
                "84751993cd0e5e1b572cbe6bcda6cb818e026d28bd20bd1914181cb2c419faaf",
                "cddfa046dd4c231f3066089c1a28084e8419ecb807f063c112c76bc5aa41eebb",
                "0bda23110dab8025898c10517c604ee93d9da473e9c4da3eec8bd5755b1a7db1",
            ],
        ),
        (
            "9-bit greyscale",
            ComponentLayout::Interleaved,
            [
                "84751993cd0e5e1b572cbe6bcda6cb818e026d28bd20bd1914181cb2c419faaf",
                "58c137678e3cad529d15003ffc3e31274ff45f83530a548b4ded085826046e72",
                "0bda23110dab8025898c10517c604ee93d9da473e9c4da3eec8bd5755b1a7db1",
            ],
        ),
        (
            "12-bit greyscale",
            ComponentLayout::Planar,
            [
                "1b51b51970ac9d78c6d02e5345f455daf13cd2ee5c8803fc0e7990a5563360cc",
                "e48ca12f93c331b7e5170cdcdb31ae4d29e19640104b93f9676753b1043de500",
                "513951df756c0a1db5c315e49fc65f6227eb6ac80dfb32293406c57f47e3242f",
            ],
        ),
        (
            "12-bit greyscale",
            ComponentLayout::Interleaved,
            [
                "1b51b51970ac9d78c6d02e5345f455daf13cd2ee5c8803fc0e7990a5563360cc",
                "7d57a948beafef5081e5c97f16eaa05013253f4df9fb4ec1c2b67060299d61bd",
                "513951df756c0a1db5c315e49fc65f6227eb6ac80dfb32293406c57f47e3242f",
            ],
        ),
        (
            "16-bit greyscale",
            ComponentLayout::Planar,
            [
                "3c701ea76f20084adf7176f0bfe266c836a4c5612632d977a697a78dcc81d6b6",
                "c72d659d6c4fb20dc427baab487697fb89cfdb53999edc9115edda402c087dfa",
                "260c87dd373a00e1339a02fd6cef4d3f25e6d3c27e58a147051c360727240346",
            ],
        ),
        (
            "16-bit greyscale",
            ComponentLayout::Interleaved,
            [
                "3c701ea76f20084adf7176f0bfe266c836a4c5612632d977a697a78dcc81d6b6",
                "b18664eda952c1c443d055d40255e88d599bda5a722170329e5ab7d075dad36b",
                "260c87dd373a00e1339a02fd6cef4d3f25e6d3c27e58a147051c360727240346",
            ],
        ),
        (
            "varied sYCC",
            ComponentLayout::Planar,
            [
                "37bbe1d7a38902b629ea8cd4031a80a6fb842a5d48df324aca29ceb1adcb28f7",
                "5b45b0cead613c69fcf5f5556ca95feae544ad671343a45048697ee81ab3a9ed",
                "e876f7f738456b9685612cc0b267ca47b0296e16669cb4dd5d02bf2aeecb2266",
            ],
        ),
        (
            "varied sYCC",
            ComponentLayout::Interleaved,
            [
                "a801607e013cc8d2ada0a4a919238870b1904852812b13421e1f1028d75cc7ec",
                "3f91a8e5c723a17194fe4c4a1c566dbfb14b71393ae6ce72e49f192d9bb3c0f5",
                "e876f7f738456b9685612cc0b267ca47b0296e16669cb4dd5d02bf2aeecb2266",
            ],
        ),
        (
            "clipping sYCC",
            ComponentLayout::Planar,
            [
                "751e5daf4eba4da95e945cf512096c1675e94205de6260fdf6dcad7cac3cf2e1",
                "5b45b0cead613c69fcf5f5556ca95feae544ad671343a45048697ee81ab3a9ed",
                "e876f7f738456b9685612cc0b267ca47b0296e16669cb4dd5d02bf2aeecb2266",
            ],
        ),
        (
            "clipping sYCC",
            ComponentLayout::Interleaved,
            [
                "eef0b786f8c015e645dc6b4d024fb739aa3e3106e4ff28ed35a1929984e6622a",
                "3f91a8e5c723a17194fe4c4a1c566dbfb14b71393ae6ce72e49f192d9bb3c0f5",
                "e876f7f738456b9685612cc0b267ca47b0296e16669cb4dd5d02bf2aeecb2266",
            ],
        ),
        (
            "two-level sYCC",
            ComponentLayout::Planar,
            [
                "daf75b431f79a7a80b15182e7f1a366dfd0d6e8ba7c7191701029338cd3feffa",
                "2729572713af2ee4b7aebbc3ca2ff151496b39df68548f2e250d4ae342b29b6c",
                "63dde7cb983712d967df0a8d95d530d810b59c54b5864180d5f693ff4fd2c0fd",
            ],
        ),
        (
            "two-level sYCC",
            ComponentLayout::Interleaved,
            [
                "620a6c644c485a729910131bd03ea93f45726207d01e4b4efb18dba7a838a48e",
                "66e1760c2c2918cefe98527fb66d41b8bf55acaf97c43a2d574750f71cfa2a02",
                "63dde7cb983712d967df0a8d95d530d810b59c54b5864180d5f693ff4fd2c0fd",
            ],
        ),
    ];
    assert_eq!(expected.len(), 2 * fixtures.len());
    let mut mismatches = Vec::new();
    for (name, layout, digests) in expected {
        let input = &fixtures
            .iter()
            .find(|(fixture, _)| *fixture == name)
            .unwrap()
            .1;
        let options = rendered(layout);
        let image = routed(input, &options, DecodeRoute::GeneralPart1);
        if output_digests(&image) != digests.map(String::from) {
            mismatches.push(format!("{name} {layout:?}: {:?}", output_digests(&image)));
        }
        assert_eq!(
            Ok(&image),
            decode_general_presentation(input, &options).as_ref(),
            "{name} {layout:?}"
        );
        assert_full_shape_and_caller_output(input, &options, &image);
        let refusal = decode_component_info(input, &options);
        assert!(refusal.is_err(), "{name} {layout:?}: {refusal:?}");
        assert_eq!(refusal, decode_component_info(&premultiplied, &general));
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The neighbours of the deleted R2 and R3 tests, and further mutations of
/// their fixtures, keep their answers to a rendered request: a horizontally
/// subsampled greyscale component and a nonzero component registration
/// offset are refused, a truncated file is refused, and a flipped byte,
/// agreeing bits-per-component metadata and a zero registration offset
/// render as the routes rendered them. Each answer is the route and the
/// first output digest, or the refusal, recorded before the routes were
/// deleted. The exception is irreversible sYCC 4:2:0 larger than one
/// sample: R3 admitted it but failed with an internal invariant, and the
/// general presentation now renders it (see the compatibility notes in
/// `docs/decoding-profiles.md`).
#[test]
fn retired_high_precision_greyscale_and_sycc_420_mutations_keep_their_answers() {
    let answer = |input: &[u8]| match decode_with_route(input, &rendered(ComponentLayout::Planar)) {
        Ok((image, route)) => format!("{} {}", route.name(), output_digests(&image)[0]),
        Err(error) => format!("{error:?}"),
    };
    let expected = [
        (
            "9-bit greyscale subsampled horizontally",
            "Unsupported { feature: ComponentLayout, detail: \"rendered output upsamples subsampled components only for sYCC; request component mode\" }",
        ),
        (
            "12-bit greyscale subsampled horizontally",
            "Unsupported { feature: ComponentLayout, detail: \"rendered output upsamples subsampled components only for sYCC; request component mode\" }",
        ),
        (
            "16-bit greyscale subsampled horizontally",
            "Unsupported { feature: ComponentLayout, detail: \"rendered output upsamples subsampled components only for sYCC; request component mode\" }",
        ),
        (
            "12-bit greyscale with agreeing BPCC",
            "general-part1 1b51b51970ac9d78c6d02e5345f455daf13cd2ee5c8803fc0e7990a5563360cc",
        ),
        (
            "12-bit greyscale truncated by one byte",
            "TruncatedInput { needed: 1, remaining: 114 }",
        ),
        (
            "12-bit greyscale with its third-last byte flipped",
            "general-part1 bc9d3597659accffe5bfe649dbcf3609213fc890154e2160460a0c9344dbdd79",
        ),
        (
            "varied sYCC truncated by one byte",
            "TruncatedInput { needed: 1, remaining: 135 }",
        ),
        (
            "varied sYCC with its third-last byte flipped",
            "general-part1 37bbe1d7a38902b629ea8cd4031a80a6fb842a5d48df324aca29ceb1adcb28f7",
        ),
        (
            "two-level sYCC truncated by one byte",
            "TruncatedInput { needed: 1, remaining: 10354 }",
        ),
        (
            "two-level sYCC with its third-last byte flipped",
            "general-part1 e5b969d80aa32b9e53e2602737b206e8e92b19586ecbc52effb0e77a73bdb836",
        ),
        (
            "varied sYCC with zero component registration",
            "general-part1 37bbe1d7a38902b629ea8cd4031a80a6fb842a5d48df324aca29ceb1adcb28f7",
        ),
        (
            "varied sYCC with nonzero component registration",
            "Unsupported { feature: ComponentLayout, detail: \"rendered output does not apply nonzero component registration; request component mode\" }",
        ),
        (
            "varied sYCC with half-sample component registration",
            "Unsupported { feature: ComponentLayout, detail: \"rendered output does not apply nonzero component registration; request component mode\" }",
        ),
        (
            "irreversible 1 by 1 sYCC, 0 levels",
            "general-part1 e5134ecefd6e703de2408fe9b77aa90d519f41c43dce5230544ab7290748465a",
        ),
        (
            "irreversible 5 by 3 sYCC, 0 levels",
            "general-part1 f8ab415333bbc28d4858b74c9ec3de175014b662bdbe2a3d9b733eb7e8588554",
        ),
        (
            "irreversible 9 by 7 sYCC, 1 levels",
            "general-part1 63082071bc253f5ac4bc9e96f5c901cebcb64efc81dc0553031ebbb7fdb71d1f",
        ),
        (
            "irreversible 33 by 18 sYCC, 2 levels",
            "general-part1 80f7c41b505bff50ce6a6eb3d8ee9828cbc4147dff55d1a859a518d717a5cb9e",
        ),
    ];
    let mutations = retired_presentation_mutations();
    assert_eq!(mutations.len(), expected.len());
    let mut mismatches = Vec::new();
    for ((name, input), (expected_name, expected)) in mutations.iter().zip(expected) {
        assert_eq!(name, expected_name);
        let actual = answer(input);
        if actual != expected {
            mismatches.push(format!("{name}: {actual}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The HTJ2K workspace entry points declined a rendered request for a file of
/// the retired direct high-precision greyscale profile with `Ok(None)`, as for
/// any input without an HTJ2K codestream, and still do. A neighbour outside
/// that profile keeps the rendered-projection refusal that it had.
#[test]
fn htj2k_workspace_entry_points_still_decline_retired_high_precision_greyscale() {
    let options = DecodeOptions::default();
    let fixtures = retired_presentation_fixtures();
    let mutations = retired_presentation_mutations();
    let declined = fixtures
        .iter()
        .map(|(name, input)| ((*name).to_string(), input))
        .chain(
            mutations
                .iter()
                .filter(|(name, _)| {
                    name == "12-bit greyscale with agreeing BPCC"
                        || name == "12-bit greyscale with its third-last byte flipped"
                })
                .map(|(name, input)| (name.clone(), input)),
        );
    for (name, input) in declined {
        assert!(
            matches!(
                decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new()),
                Ok(None)
            ),
            "{name}"
        );
        assert!(
            matches!(
                decode_htj2k_cleanup_vlc_output_probe_with_workspace(
                    input,
                    &options,
                    &mut Htj2kDecodeWorkspace::new()
                ),
                Ok(None)
            ),
            "{name}"
        );
    }

    // Neighbours outside the profile keep the rendered-projection refusal. The
    // irreversible one shares the profile's container, sample format and
    // component grid, so a check of those alone would decline it instead.
    let (_, subsampled) = mutations
        .iter()
        .find(|(name, _)| name == "12-bit greyscale subsampled horizontally")
        .unwrap();
    let (raw, _, _) = jp2::high_precision_greyscale_codestream(12);
    let mut irreversible = jp2::wrap_jp2(&raw, 7, 3, 1, 11, None);
    let cod = irreversible
        .windows(2)
        .position(|marker| marker == [0xff, 0x52])
        .unwrap();
    assert_eq!(irreversible[cod + 13], 1);
    irreversible[cod + 13] = 0;
    for input in [subsampled, &irreversible] {
        for refusal in [
            decode_htj2k_with_workspace(input, &options, &mut Htj2kDecodeWorkspace::new())
                .map(|_| ()),
            decode_htj2k_cleanup_vlc_output_probe_with_workspace(
                input,
                &options,
                &mut Htj2kDecodeWorkspace::new(),
            )
            .map(|_| ()),
        ] {
            assert!(matches!(
                refusal,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ColorModel,
                    ref detail,
                }) if detail.contains("high-bit-depth or signed")
            ));
        }
    }
}

/// The planar codestream-domain component-zero request that the retired HT
/// codestream-component-zero dispatch (R16) answered.
fn codestream_component_zero() -> PartialDecodeOptions {
    PartialDecodeOptions::default()
        .with_components(ComponentSelection::Indices(vec![0]))
        .with_component_domain(ComponentDomain::Codestream)
}

/// A whole-image component-zero request that a retired route answered in the
/// codestream domain, now served by the domain adapter: its outputs match
/// the digests recorded from the route before it was deleted and those of the
/// general path in the codestream domain, its shape and caller-owned output
/// follow the decode, and the codestream-domain partial
/// request that the retired R16 answered is served by the adapter with the
/// same image. The component descriptors of the request follow the decode,
/// or, for the high-component shapes, keep the refusal that R5 gave.
fn assert_adapter_reproduces_component_zero(
    input: &[u8],
    digests: [&str; 3],
    descriptors_refused: bool,
    context: &str,
) {
    let options = component_zero();
    let image = routed(input, &options, DecodeRoute::GeneralPart1DomainAdapter);
    assert_eq!(output_digests(&image), digests, "{context}");
    assert_eq!(full_domains(input, &options, &image)[1], EQUAL, "{context}");
    assert_full_shape_and_caller_output(input, &options, &image);
    let descriptors = decode_component_info(input, &options);
    if descriptors_refused {
        assert!(
            is_native_component_descriptor_refusal(&descriptors),
            "{context}: {descriptors:?}"
        );
    } else {
        assert_eq!(descriptors, Ok(image.component_info.clone()), "{context}");
    }
    let request = codestream_component_zero();
    let partial = routed_partial(input, &request, DecodeRoute::GeneralPart1DomainAdapter);
    assert_eq!(partial, image, "{context}");
    assert_partial_descriptions(input, &request, &partial);
}

/// R5 and R16, retired: the domain adapter reproduces the outputs that the
/// HT high-component route returned for component zero of its fixtures,
/// before the inverse component transform, pinned by the SHA-256 digests of
/// samples, `ImageInfo` and component descriptors recorded from that route
/// before it was deleted. The codestream-domain partial request that R16
/// served through R5 gives the same image.
#[test]
fn retired_ht_high_component_outputs_are_reproduced() {
    let eight_bit = [
        "308fcda19eaf8c5767184b404e0e48f3362f5241816932a1cf20e37f39b7c206",
        "faf55f380bae5d06eb980dc4fc40ff7c60b6343edfa5874077660133b763ca85",
        "32cec2fb7f978ff3c9a5f8865ffc1af061ec4ea012c568de6e998dd37cb8c211",
    ];
    let square = [
        "76274b2a0c2502142323db931ca45fadfdf77de82d6a671e1c6626c6314c4adc",
        "14d4222228b062caf48d07c2f12d82f7946596a5353164fd54fdbbc98693288a",
        "2cd036974870b79b41f56980b3ab4a2fcf9f56801aea6af9daa7f4ddfd17df9a",
    ];
    assert_adapter_reproduces_component_zero(
        &codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap(),
        eight_bit,
        true,
        "17x29x257",
    );
    for ((width, height, count, bits, signed), digests) in [
        ((17, 29, 257, 8, false), eight_bit),
        ((64, 64, 4, 8, false), square),
        (
            (33, 17, 100, 8, false),
            [
                "2008e32170c674d935e69a3af5f30121e85350343837993491b2a19c399b4635",
                "d97e98a4ad73b3739ee5ba6c6461a611ec7be083225ad6383807d9024da59ec3",
                "f6fdaf8bbe7ea430b5a442e81a6531276c5ba03210f68587a4b28876b3c72802",
            ],
        ),
        ((64, 64, 257, 8, false), square),
        (
            (17, 29, 257, 12, true),
            [
                "4dce367439cf285d4d896414128d9678cf58767d7815ef163038892c8ee81072",
                "27ba54ab8f5891785bb21b32ac80a766a0bfba11b5343c0c0634e7d00d664166",
                "88147c476ceb3e60bdd6f8e4a2f205ae93dd7d43fa6bcfd168829e227d60c514",
            ],
        ),
        (
            (17, 29, 257, 16, false),
            [
                "4c6114417ab5ef8c17bb34e5a35fdc322e633a0543b783e2fd437420a89f862e",
                "7a9076c14d7d78a714176f006d1bbafcf620106862253f9b22641e66919de6a3",
                "9458a252d740531cde5951bc4708d06fdab9ea14539f75bcb5bd23e2f172c7a2",
            ],
        ),
        (
            (17, 29, 257, 16, true),
            [
                "4dce367439cf285d4d896414128d9678cf58767d7815ef163038892c8ee81072",
                "6f74dcb2b39f37e91d6395b98e56d3eb976e00738b1ede3b71983ac11ce8b67b",
                "44ecda515d6e6d50744d2e7c5782351fed5e955e65e021b6f49afaddbb26436e",
            ],
        ),
    ] {
        assert_adapter_reproduces_component_zero(
            &codestream::encode_htj2k_high_component_precision_test_fixture(
                width, height, count, bits, signed,
            )
            .unwrap(),
            digests,
            true,
            &format!("precision {width}x{height}x{count} {bits} {signed}"),
        );
    }
    for ((count, split, roi, shift, width, height, bits, signed), digests) in [
        (
            (4_u16, 2_u16, 3_u16, 1_u8, 17_u32, 29_u32, 8_u8, false),
            eight_bit,
        ),
        (
            (255, 127, 254, 3, 1, 1, 12, true),
            [
                "1a2f6d609ce7efe5eaf0edb904df64fec5cf81ad873d5a39a1850c9b28022b0f",
                "ae608945c49897d75147ebd8900d6280e87d7d408ce22e8f34870b268b949827",
                "dc0917e7bc90446de25e4946dc5c3f042f605d0cb9cad4a7d5b8d4562d5b4428",
            ],
        ),
        (
            (256, 255, 255, 11, 3, 5, 16, false),
            [
                "7297e9d7f7721c3e7f9f138d32da860c5992ccf98f691ede13a43c5d192d980c",
                "9cf7f829e9a0b6daa19bf66662a4481d07c0d5ead0049fb80bbb0c8da50499e1",
                "9e11b473202c90c2936940d5ff38f1a24fbce1477b069835aba03c9e718b7e72",
            ],
        ),
        (
            (257, 256, 256, 15, 7, 3, 16, true),
            [
                "c7bb49e65e03c51bf7a30b9afcd52fecbcc1b36ea0e0c6bc1f934c27e1c483fe",
                "9fc80d3efc6e2475e07dff0a74355d088268dc6c7f38b9aeb23aa8c6c77272fd",
                "7bde8930348b9957c5b7600f4d23a4d9bff19a26e5a41d7663afcc51c8c57ba8",
            ],
        ),
        (
            (257, 128, 3, 11, 1, 1, 8, false),
            [
                "cbe5cfdf7c2118a9c3d78ef1d684f3afa089201352886449a06a6511cfef74a7",
                "5e92d958c6d17e538043043a04cc7a905383a4333df84ae27c7cedb990736044",
                "8ff4698b79fd6c8045c9aaf3c825f09af68cacd00a06d5361d55de5bd523e289",
            ],
        ),
        (
            (9, 4, 8, 7, 64, 64, 8, true),
            [
                "80fe9e879b644f3a33e1b25928528f8cd7a8eaf5c4b900c98f2fd2054b9aa7db",
                "76cc36fd32c64294897a027bb6605293d07417b16e1b13fec024da26e7b0dad6",
                "d59e01bd42d8431b3a52ac8e773a191198d3f8866868f499108239b0b19f26bc",
            ],
        ),
    ] {
        assert_adapter_reproduces_component_zero(
            &codestream::encode_htj2k_high_component_layout_test_fixture(
                width, height, count, bits, signed, roi, shift, split,
            )
            .unwrap(),
            digests,
            true,
            &format!("layout {count} {split} {roi} {shift} {width}x{height} {bits} {signed}"),
        );
    }

    // Neighbours: another component, interleaved output, and the image
    // domain of the partial request.
    let input = codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap();
    assert_full_neighbour_on_general_path(
        &input,
        &component_zero().with_requested_components(ComponentSelection::Indices(vec![1])),
    );
    assert_full_neighbour_on_general_path(
        &input,
        &component_zero().with_target_layout(ComponentLayout::Interleaved),
    );
    assert_partial_neighbour_on_general_path(
        &input,
        &codestream_component_zero().with_component_domain(ComponentDomain::Image),
    );
}

/// The 35 by 41 component-zero samples of the single-component native grid
/// fixtures.
fn native_grid_fixture(origin: (u32, u32), sampling: (u8, u8)) -> Vec<u8> {
    let (width, height) = (35_u32, 41_u32);
    let samples = (0..width * height)
        .map(|index| ((index * 29 + index / width * 17) % 251) as u8)
        .collect::<Vec<_>>();
    codestream::encode_htj2k_grayscale_u8_native_component_grid_test_fixture(
        width * u32::from(sampling.0),
        height * u32::from(sampling.1),
        origin.0,
        origin.1,
        origin.0.saturating_sub(3),
        origin.1.saturating_sub(5),
        sampling.0,
        sampling.1,
        &samples,
    )
    .unwrap()
}

/// R6 and R16, retired: the domain adapter reproduces the outputs that the
/// HT native component grid returned for component zero of its
/// three-component MCT fixtures, before the inverse component transform, and
/// the general path those that it returned for its single-component
/// subsampled fixtures, where the image and codestream domains coincide.
/// Each output is pinned by the SHA-256 digests recorded from the route
/// before it was deleted. The codestream-domain partial request that R16
/// served through R6 gives the same image.
#[test]
fn retired_ht_native_component_grid_outputs_are_reproduced() {
    for ((origin, tile_origin, sampling), digests) in [
        (
            ((0, 0), (0, 0), (4, 4)),
            [
                "fee55259130d3f6abfc03d54b36ca447a49ac586235c57bb2cfce1140b991ec1",
                "8c92843844701b92fa12ed9eb1d1949899b1556d3d9a63d9d8e03789a519ab23",
                "b8353e330501c1466ba0d9e89cd3fff8a4f96863d2d793d7ecf3f89dcdabe433",
            ],
        ),
        (
            ((31, 23), (0, 0), (4, 3)),
            [
                "fee55259130d3f6abfc03d54b36ca447a49ac586235c57bb2cfce1140b991ec1",
                "7f27275e94bc4d0a18515ab40afc8933862a7f84897de75cf5bd9ea31c7f294a",
                "aa6e9801268951db84007ac0f095dac165df767091df1835ad865abbf3e87d3a",
            ],
        ),
        (
            ((63, 47), (32, 24), (4, 3)),
            [
                "fee55259130d3f6abfc03d54b36ca447a49ac586235c57bb2cfce1140b991ec1",
                "7f27275e94bc4d0a18515ab40afc8933862a7f84897de75cf5bd9ea31c7f294a",
                "7a4b579148717da39a66f1d61001bdbf8155c05009b34b86bb75fcd8ba1d060a",
            ],
        ),
    ] {
        assert_adapter_reproduces_component_zero(
            &codestream::encode_htj2k_native_mct_grid_test_fixture(origin, tile_origin, sampling)
                .unwrap(),
            digests,
            false,
            &format!("mct {origin:?} {tile_origin:?} {sampling:?}"),
        );
    }

    let samples = "e31f1d41fd85a5b7bb9a92d6a2565f68f96e4269720bc59f7002f8300f6cbd69";
    for ((origin, sampling), [zero_info, all_info, descriptors]) in [
        (
            ((0, 0), (2, 1)),
            [
                "8413de6a5a570e025200fcfd386cb3e219931e897965e91c220c26bdf5cbff4d",
                "ce1d64ea8730c1229052f45bafddf859ae3c185dff4018e294199b776bfa36ca",
                "853776232d2e1578f9a1fbbd6034594d96eec1ec0743ca569509db6df20799cf",
            ],
        ),
        (
            ((0, 0), (1, 3)),
            [
                "be578585062bcec291a9e8e4b8e0d963594bedc9220160de12298af85081e01d",
                "a171820426eb9ccd604a5eef37366d714debb40102438e5d17568ebfbf929fce",
                "f915333324b3dbc7eb8228d67a0f5ca6893665377149861cc7cabfe0ba97e624",
            ],
        ),
        (
            ((1023, 1534), (2, 3)),
            [
                "3f5b41bacbc6a09ba124582a3bf3736d5d56b941ce2567a6397a7896d8873fdf",
                "9b10edbb34387ce232da5688d270492a404d30d7db68f9430eaf5dda88943e57",
                "f2bb9ef67c440580928596c15f6afb9ff96e62d76de94167f4aa2292345625f7",
            ],
        ),
        (
            ((2047, 1023), (4, 2)),
            [
                "7bf2ad0e1168875293fa1f8fa393b0e2a59f6ff2df44df5d0159094515ac5858",
                "96cd6622dc6e06daef9614811718b45bb07f2b061fbbc64848f6318db536f221",
                "0f65ede20c41dd04041f6a360265eb39a4ac83b0cfcbc1309b51bcac81b98f1f",
            ],
        ),
    ] {
        let input = native_grid_fixture(origin, sampling);
        for (options, info) in [
            (component_zero(), zero_info),
            (
                DecodeOptions::default().with_mode(DecodeMode::Components),
                all_info,
            ),
        ] {
            let image = routed(&input, &options, DecodeRoute::GeneralPart1);
            assert_eq!(
                output_digests(&image),
                [samples, info, descriptors],
                "{origin:?} {sampling:?} {options:?}"
            );
            assert_eq!(full_domains(&input, &options, &image), [EQUAL, EQUAL]);
            assert_full_descriptions(&input, &options, &image);
        }
        let request = codestream_component_zero();
        let partial = routed_partial(&input, &request, DecodeRoute::GeneralPart1);
        assert_eq!(
            partial,
            routed(&input, &component_zero(), DecodeRoute::GeneralPart1)
        );
        assert_partial_descriptions(&input, &request, &partial);
    }

    // Neighbours of the MCT grid: another component, and interleaved output
    // of its unequal component grids, which every path refuses.
    let input =
        codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3)).unwrap();
    assert_full_neighbour_on_general_path(
        &input,
        &component_zero().with_requested_components(ComponentSelection::Indices(vec![1])),
    );
    let interleaved = component_zero().with_target_layout(ComponentLayout::Interleaved);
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

/// The P0.13 fixture in a JP2 file whose channel definition the 257
/// components need: three colour channels and 254 of unspecified type.
fn p0_13_jp2() -> Vec<u8> {
    let mut file = jp2::wrap_jp2(&p0_13_fixture(), 1, 1, 257, 7, None);
    let mut cdef = 257_u16.to_be_bytes().to_vec();
    for channel in 0..257_u16 {
        let (kind, association) = if channel < 3 {
            (0, channel + 1)
        } else {
            (u16::MAX, u16::MAX)
        };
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

/// R9 and R10, retired: the domain adapter reproduces the outputs that the
/// classic P0.13 high-component progression and P0.10 subsampled reversible
/// MCT routes returned for component zero of their fixtures, raw or in a JP2
/// file, pinned by the SHA-256 digests of samples, `ImageInfo` and component
/// descriptors recorded from those routes before they were deleted. The
/// samples and descriptors are the general path's in the codestream domain,
/// before the inverse RCT. The shape adapter keeps the description of
/// component zero's grid: for P0.10, the 64 by 64 native plane rather than
/// the 256 by 256 reference grid that the general path describes. The shape
/// and caller-owned output follow the decode, and component descriptors keep
/// the routes' refusal.
#[test]
fn retired_classic_component_zero_outputs_are_reproduced() {
    let p0_13 = [
        "9e8e8c37a53bac77a653d590b783b2508e8ed2fed040a278bf4f4703bbd5d82d",
        "5e92d958c6d17e538043043a04cc7a905383a4333df84ae27c7cedb990736044",
        "8ff4698b79fd6c8045c9aaf3c825f09af68cacd00a06d5361d55de5bd523e289",
    ];
    let p0_10 = [
        "688e1673ab913ecc9f83355a81ca4dbbedd8768d02fe6dc6c713e1f736cedfe3",
        "14d4222228b062caf48d07c2f12d82f7946596a5353164fd54fdbbc98693288a",
        "bfc2c5b233c9d59b58f56289448cb856080c55240338ebdc4ae9ac9d16506083",
    ];
    let options = component_zero();
    for (input, digests, grid, reference_grid, context) in [
        (p0_13_fixture(), p0_13, (1, 1), (1, 1), "P0.13"),
        (p0_13_jp2(), p0_13, (1, 1), (1, 1), "P0.13 in JP2"),
        (p0_10_fixture(), p0_10, (64, 64), (256, 256), "P0.10"),
        (
            jp2::wrap_jp2(&p0_10_fixture(), 256, 256, 3, 7, None),
            p0_10,
            (64, 64),
            (256, 256),
            "P0.10 in JP2",
        ),
    ] {
        let image = routed(&input, &options, DecodeRoute::GeneralPart1DomainAdapter);
        assert_eq!(output_digests(&image), digests, "{context}");
        assert_eq!((image.info.width, image.info.height), grid, "{context}");
        let codestream = general_components(&input, &options, ComponentDomain::Codestream).unwrap();
        assert_eq!(image.data, codestream.data, "{context}");
        assert_eq!(image.component_info, codestream.component_info, "{context}");
        assert_eq!(
            ImageInfo {
                width: reference_grid.0,
                height: reference_grid.1,
                ..image.info.clone()
            },
            codestream.info,
            "{context}"
        );
        assert!(
            !agreement(
                &image,
                &general_components(&input, &options, ComponentDomain::Image).unwrap()
            )
            .samples,
            "{context}"
        );
        assert_full_shape_and_caller_output(&input, &options, &image);
        assert!(
            is_native_component_descriptor_refusal(&decode_component_info(&input, &options)),
            "{context}"
        );
    }
}

/// Inputs and requests just outside the kept P0.13 and P0.10 admission
/// predicates keep their present answer: the general path in the image
/// domain, with descriptions and caller-owned output that follow. The
/// predicates admit only an explicit planar request for component zero
/// alone, without a quality-layer limit or best-effort decode, and no CRG
/// segment. Interleaved component zero of the subsampled P0.10 fixture keeps
/// its refusal.
#[test]
fn inputs_just_outside_the_classic_component_zero_admissions_keep_their_answer() {
    let zero = component_zero();
    for input in [p0_13_fixture(), p0_10_fixture()] {
        let mut requests = vec![
            zero.clone()
                .with_requested_components(ComponentSelection::Indices(vec![1])),
            zero.clone()
                .with_requested_components(ComponentSelection::Indices(vec![0, 1])),
            zero.clone().with_max_quality_layers(Some(1)),
            zero.clone().with_allow_best_effort_backend_decode(true),
        ];
        if input == p0_13_fixture() {
            requests.push(
                zero.clone()
                    .with_target_layout(ComponentLayout::Interleaved),
            );
        } else {
            let interleaved = zero
                .clone()
                .with_target_layout(ComponentLayout::Interleaved);
            assert_eq!(
                decode_with_route(&input, &interleaved).map(|(_, route)| route),
                Err(unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "interleaved component output requires identical dimensions and sample formats; use planar output for heterogeneous components",
                ))
            );
        }
        for request in requests {
            assert_full_neighbour_on_general_path(&input, &request);
        }
        let registered = with_component_registration(&input);
        assert_full_neighbour_on_general_path(&registered, &zero);
        assert!(
            !agreement(
                &routed(&registered, &zero, DecodeRoute::GeneralPart1),
                &general_components(&registered, &zero, ComponentDomain::Codestream).unwrap()
            )
            .samples
        );
    }
}

/// The input mutations of the deleted codestream tests of R9 and R10 keep
/// their answers to the component-zero request: a P0.10 codestream
/// truncated by one or two bytes, with the first tile-part's Psot one
/// longer, with its TNsot declaring two tile-parts, or with its first packet
/// header byte removed and Psot one shorter, and a P0.13 codestream whose
/// RGN shift is ten rather than eleven. Each answer is the route and the
/// first output digest, or the refusal, recorded before the routes were
/// deleted.
#[test]
fn retired_classic_component_zero_mutations_keep_their_answers() {
    let answer = |input: &[u8]| match decode_with_route(input, &component_zero()) {
        Ok((image, route)) => format!("{} {}", route.name(), output_digests(&image)[0]),
        Err(error) => format!("{error:?}"),
    };
    let p0_10 = p0_10_fixture();
    let (_, sot) = main_header(&p0_10);
    let sod = sot
        + p0_10[sot..]
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x93])
            .unwrap();
    let psot = u32::from_be_bytes(p0_10[sot + 6..sot + 10].try_into().unwrap());
    let with_psot = |input: &[u8], psot: u32| {
        let mut output = input.to_vec();
        output[sot + 6..sot + 10].copy_from_slice(&psot.to_be_bytes());
        output
    };
    let mut two_tile_parts = p0_10.clone();
    two_tile_parts[sot + 11] = 2;
    let mut missing_packet_header = with_psot(&p0_10, psot - 1);
    missing_packet_header.remove(sod + 2);

    let mut p0_13 = p0_13_fixture();
    let (header, _) = main_header(&p0_13);
    let rgn = find(&header, 0xff5e);
    let shift = p0_13
        .windows(rgn.len())
        .position(|bytes| bytes == rgn.as_slice())
        .unwrap()
        + rgn.len()
        - 1;
    assert_eq!(p0_13[shift], 11);
    p0_13[shift] = 10;

    let mut mismatches = Vec::new();
    for (name, input, expected) in [
        (
            "P0.10 truncated by one byte",
            p0_10[..p0_10.len() - 1].to_vec(),
            "TruncatedInput { needed: 1, remaining: 1 }",
        ),
        (
            "P0.10 truncated by two bytes",
            p0_10[..p0_10.len() - 2].to_vec(),
            "general-part1 d76e2ff802e1fd728c8889689348fea650f765a7d45f088488dc865fca2c56be",
        ),
        (
            "P0.10 Psot one longer",
            with_psot(&p0_10, psot + 1),
            "InvalidInput { offset: Some(2920), message: \"expected a marker prefix byte\" }",
        ),
        (
            "P0.10 TNsot of two",
            two_tile_parts,
            "general-part1 d76e2ff802e1fd728c8889689348fea650f765a7d45f088488dc865fca2c56be",
        ),
        (
            "P0.10 missing packet header byte",
            missing_packet_header,
            "InvalidInput { offset: None, message: \"default-precinct LRCP packets did not consume the tile-part payload\" }",
        ),
        (
            "P0.13 RGN shift of ten",
            p0_13,
            "general-part1 88aa3e3b1f22c616b1817981215e7d1e75fa32b22233ebb8477f64600a5ace1f",
        ),
    ] {
        let actual = answer(&input);
        if actual != expected {
            mismatches.push(format!("{name}: {actual}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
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

/// The public answer to a partial request: the route that serves it and the
/// SHA-256 digests of its samples, `ImageInfo` and component descriptors, or
/// its refusal.
fn partial_answer(input: &[u8], request: &PartialDecodeOptions) -> String {
    match decode_partial_with_route(input, request) {
        Ok((image, route)) => {
            assert_eq!(decode_partial(input, request), Ok(image.clone()));
            let [samples, info, descriptors] = output_digests(&image);
            format!("{route:?} {samples} {info} {descriptors}")
        }
        Err(refusal) => {
            assert_eq!(decode_partial(input, request), Err(refusal.clone()));
            format!("{refusal:?}")
        }
    }
}

/// The main-header quantisation segments of a codestream: QCD, then each QCC
/// in order.
fn quantisation_segments(
    input: &[u8],
) -> (codestream::MarkerSegment, Vec<codestream::MarkerSegment>) {
    let parsed = codestream::parse(input).unwrap();
    let qcd = *parsed
        .markers
        .iter()
        .find(|segment| segment.marker == codestream::Marker::Qcd)
        .unwrap();
    let qccs = parsed
        .markers
        .iter()
        .filter(|segment| segment.marker == codestream::Marker::Qcc)
        .copied()
        .collect();
    (qcd, qccs)
}

/// The input with each `(offset, value)` byte written.
fn with_bytes(input: &[u8], bytes: &[(usize, u8)]) -> Vec<u8> {
    let mut changed = input.to_vec();
    for &(offset, value) in bytes {
        changed[offset] = value;
    }
    changed
}

/// The quantisation mutations that the deleted R15 codestream tests held,
/// with the public answers of the general path and the domain adapter
/// pinned as they stood when R15 retired: the route, and the digests of the
/// output or the refusal. The
/// scalar-derived fixture with the derived exponent of its selected
/// component collapsed, QCC and QCD styles 0x63 and a QCC exponent of 31;
/// the heterogeneous fixture with QCC style 0x43 and a QCC exponent of 31;
/// and the six-level fixture with its unused QCD and unselected QCC
/// changed, which leave component zero unchanged, and its selected QCC
/// changed, which does not.
#[test]
fn retired_ht_reduced_component_quantiser_mutations_keep_their_answers() {
    let mut mismatches = Vec::new();
    let mut check = |name: &str, input: &[u8], request: &PartialDecodeOptions, expected: &str| {
        let answer = partial_answer(input, request);
        if answer != expected {
            mismatches.push(format!("{name}: {answer}"));
        }
    };

    let scalar =
        codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(65, 97).unwrap();
    let (qcd, qccs) = quantisation_segments(&scalar);
    let qcc = |component: u8| {
        *qccs
            .iter()
            .find(|segment| scalar[segment.data_offset] == component)
            .unwrap()
    };
    for (name, bytes, expected) in [
        (
            "scalar QCC(0) exponent collapse",
            (qcc(0).data_offset + 2, 0),
            "InvalidInput { offset: None, message: \"HT cleanup pass lies below the sub-band's least significant bit-plane\" }",
        ),
        (
            "scalar QCC(1) style 0x63",
            (qcc(1).data_offset + 1, 0x63),
            "InvalidInput { offset: Some(162), message: \"quantization marker declares a reserved style\" }",
        ),
        (
            "scalar QCC(3) exponent 31",
            (qcc(3).data_offset + 2, 31 << 3),
            "Unsupported { feature: WaveletTransform, detail: \"HT reduction three requires the bounded six-level, twenty-layer RLCP irreversible MCT envelope\" }",
        ),
        (
            "scalar QCD style 0x63",
            (qcd.data_offset, 0x63),
            "InvalidInput { offset: Some(78), message: \"quantization marker declares a reserved style\" }",
        ),
    ] {
        check(name, &with_bytes(&scalar, &[bytes]), &reduced(3), expected);
    }

    let heterogeneous =
        codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap();
    let (_, qccs) = quantisation_segments(&heterogeneous);
    for (name, bytes, expected) in [
        (
            "heterogeneous QCC[2] style 0x43",
            (qccs[2].data_offset + 1, 0x43),
            "InvalidInput { offset: Some(212), message: \"quantization marker declares a reserved style\" }",
        ),
        (
            "heterogeneous QCC[2] exponent 31",
            (qccs[2].data_offset + 2, 31 << 3),
            "Unsupported { feature: ComponentLayout, detail: \"bounded reduced HTJ2K component admission selects component zero at two or three discarded resolution levels\" }",
        ),
    ] {
        check(
            name,
            &with_bytes(&heterogeneous, &[bytes]),
            &reduced(5),
            expected,
        );
    }

    let six_level =
        codestream::encode_htj2k_six_level_reduced_component_test_fixture(145, 137).unwrap();
    let original = partial_answer(&six_level, &reduced(3));
    let (qcd, qccs) = quantisation_segments(&six_level);
    let flipped = |offsets: &mut dyn Iterator<Item = usize>| {
        let mut changed = six_level.clone();
        for offset in offsets {
            changed[offset] ^= 0x7f;
        }
        changed
    };
    let unused = flipped(&mut [qcd.offset + 6, qccs[1].offset + 7, qccs[2].offset + 7].into_iter());
    assert_eq!(partial_answer(&unused, &reduced(3)), original);
    let selected = flipped(&mut (qccs[0].offset + 7..qccs[0].offset + 43).step_by(2));
    let answer = partial_answer(&selected, &reduced(3));
    assert_ne!(answer, original);
    check(
        "six-level selected QCC",
        &selected,
        &reduced(3),
        "GeneralPart1DomainAdapter 524878b7b68fa3fe9084fd2e4e5c01a79a8ad06b3cc3e9ab368a4abc40a0b03f 85e1fcf1b8aa50c0fecd15ddb2945bd1f3c1fd9534a872c6304446125f6a2ac7 ae7868cff67b2f885b898036a8d4fd11b790f59cf1c516893284ecbbe1702600",
    );

    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The heterogeneous fixture coded with one and with seven quality layers,
/// as the deleted R15 codestream tests held it, at every precision and
/// signedness of component zero: the general path decodes the same output as
/// for the thirty-layer fixture, whose digests the retired R15 oracle shapes
/// pin.
#[test]
fn heterogeneous_reduced_layer_counts_keep_their_answers() {
    let with_component_zero_format = |mut input: Vec<u8>, bits: u8, signed: bool| {
        let siz = codestream::parse(&input)
            .unwrap()
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Siz)
            .unwrap()
            .offset;
        input[siz + 40] = (bits - 1) | if signed { 0x80 } else { 0 };
        input
    };
    let thirty =
        codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap();
    for layers in [1, 7] {
        let input = codestream::encode_htj2k_heterogeneous_reduced_component_layers_test_fixture(
            65, 97, layers,
        )
        .unwrap();
        for bits in [8, 12, 16] {
            for signed in [false, true] {
                let expected = with_component_zero_format(thirty.clone(), bits, signed);
                let input = with_component_zero_format(input.clone(), bits, signed);
                let image = routed_partial(&input, &reduced(5), DecodeRoute::GeneralPart1);
                assert_eq!(
                    image,
                    routed_partial(&expected, &reduced(5), DecodeRoute::GeneralPart1),
                    "{layers} {bits} {signed}"
                );
                assert_partial_descriptions(&input, &reduced(5), &image);
            }
        }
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

/// While alive, the domain adapter's general decode refuses every plan as
/// unsupported, as the general path may refuse a plan it admitted.
struct AdapterDecodeRefuses;

impl AdapterDecodeRefuses {
    fn new() -> Self {
        DOMAIN_ADAPTER_DECODE_REFUSES.with(|refuses| refuses.set(true));
        Self
    }
}

impl Drop for AdapterDecodeRefuses {
    fn drop(&mut self) {
        DOMAIN_ADAPTER_DECODE_REFUSES.with(|refuses| refuses.set(false));
    }
}

/// The refusal that [`AdapterDecodeRefuses`] injects.
fn injected_adapter_refusal() -> J2kError {
    unsupported(
        UnsupportedFeature::PartialDecodeMode,
        "injected domain adapter decode refusal",
    )
}

/// A caller-owned decode, into buffers shaped as `image` and filled with
/// the sentinel, refuses as `expected` and leaves every byte unwritten.
fn assert_caller_owned_refusal(
    image: &Image,
    expected: &J2kError,
    decode_into_target: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) {
    let mut refusal = None;
    let written = caller_owned(image, |target| {
        refusal = Some(decode_into_target(target));
        Ok(())
    })
    .unwrap();
    assert_eq!(refusal, Some(Err(expected.clone())));
    let untouched = match written {
        ImageData::Planes(planes) => planes.iter().flatten().all(|byte| *byte == SENTINEL),
        ImageData::Interleaved(samples) => samples.iter().all(|byte| *byte == SENTINEL),
    };
    assert!(untouched, "a refused caller-owned decode wrote samples");
}

/// Inputs, each with a whole-image or a partial request.
type Requests<T> = Vec<(Vec<u8>, T)>;

/// The whole-image and partial requests that the domain adapter serves: R5's
/// and R6's component zero before the inverse component transform, R16's
/// codestream-domain component zero, and R15's six-level and two-level MCT
/// reductions in both component domains.
fn domain_adapter_requests() -> (Requests<DecodeOptions>, Requests<PartialDecodeOptions>) {
    let high_component = codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap();
    let native_grid =
        codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3)).unwrap();
    let six_level =
        codestream::encode_htj2k_six_level_reduced_component_test_fixture(145, 137).unwrap();
    let two_level = rgb_u8_reversible_mct(5);
    let full = vec![
        (high_component.clone(), component_zero()),
        (native_grid.clone(), component_zero()),
    ];
    let mut partial = vec![
        (high_component, codestream_component_zero()),
        (native_grid, codestream_component_zero()),
    ];
    for (input, discard_levels) in [(six_level, 3), (two_level, 2)] {
        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
            partial.push((
                input.clone(),
                reduced(discard_levels).with_component_domain(domain),
            ));
        }
    }
    (full, partial)
}

/// When the domain adapter's general decode refuses a plan as unsupported,
/// the request that an adapter predicate admitted is refused through every
/// decode entry point, with caller storage unwritten, and is never answered
/// in the image domain, although the general path answers it there.
#[test]
fn domain_adapter_refusal_is_never_answered_in_the_image_domain() {
    let refusal = injected_adapter_refusal();
    let (full, partial) = domain_adapter_requests();
    for (input, options) in &full {
        let image = routed(input, options, DecodeRoute::GeneralPart1DomainAdapter);
        assert!(general_components(input, options, ComponentDomain::Image).is_ok());
        let _refuses = AdapterDecodeRefuses::new();
        assert_eq!(decode(input, options), Err(refusal.clone()), "{options:?}");
        assert_eq!(
            decode_with_route(input, options),
            Err(refusal.clone()),
            "{options:?}"
        );
        assert_eq!(
            decode_htj2k_with_workspace(input, options, &mut Htj2kDecodeWorkspace::new()),
            Err(refusal.clone()),
            "{options:?}"
        );
        assert_caller_owned_refusal(&image, &refusal, |target| {
            decode_into(input, target, options)
        });
    }
    for (input, request) in &partial {
        let image = routed_partial(input, request, DecodeRoute::GeneralPart1DomainAdapter);
        assert!(general_partial(input, request, ComponentDomain::Image).is_ok());
        let _refuses = AdapterDecodeRefuses::new();
        assert_eq!(
            decode_partial(input, request),
            Err(refusal.clone()),
            "{request:?}"
        );
        assert_eq!(
            decode_partial_with_route(input, request),
            Err(refusal.clone()),
            "{request:?}"
        );
        assert_caller_owned_refusal(&image, &refusal, |target| {
            decode_partial_into(input, target, request)
        });
    }
}

/// The classic domain adapter's requests: component zero of the P0.14 shape
/// at two discarded levels and of the P0.04 shape at three, raw and in a JP2
/// file, in both component domains.
fn classic_domain_adapter_requests() -> Requests<PartialDecodeOptions> {
    let mut requests = Vec::new();
    for (input, (width, height, count, bpc), discard_levels) in [
        (p0_14_fixture(), (64, 64, 3, 7), 2),
        (p0_04_fixture(), (128, 128, 3, 7), 3),
    ] {
        let file = jp2_with_channel_definitions(&input, width, height, count, bpc);
        for input in [input, file] {
            for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
                requests.push((
                    input.clone(),
                    reduced(discard_levels).with_component_domain(domain),
                ));
            }
        }
    }
    requests
}

/// When the classic domain adapter's general decode refuses a plan as
/// unsupported, the request that its predicate admitted is refused through
/// every partial decode entry point, with caller storage unwritten, and is
/// never answered in the image domain, although the general path answers it
/// there, as for the HT domain adapter.
#[test]
fn classic_domain_adapter_refusal_is_never_answered_in_the_image_domain() {
    let refusal = injected_adapter_refusal();
    for (input, request) in &classic_domain_adapter_requests() {
        let image = routed_partial(input, request, DecodeRoute::GeneralPart1DomainAdapter);
        assert!(general_partial(input, request, ComponentDomain::Image).is_ok());
        let _refuses = AdapterDecodeRefuses::new();
        assert_eq!(
            decode_partial(input, request),
            Err(refusal.clone()),
            "{request:?}"
        );
        assert_eq!(
            decode_partial_with_route(input, request),
            Err(refusal.clone()),
            "{request:?}"
        );
        assert_caller_owned_refusal(&image, &refusal, |target| {
            decode_partial_into(input, target, request)
        });
    }
}

/// The inputs with damaged tile data: the first byte of the first tile
/// part's payload changed, and its last byte set to 0xff.
fn with_damaged_tile_data(input: &[u8]) -> [Vec<u8>; 2] {
    let tile = codestream::parse(input).unwrap().tiles[0];
    let (offset, len) = (tile.payload_offset.unwrap(), tile.payload_len.unwrap());
    let mut first = input.to_vec();
    first[offset] ^= 0x5a;
    let mut last = input.to_vec();
    last[offset + len - 1] = 0xff;
    [first, last]
}

/// Damaged tile data in the domain adapter's inputs, and the high-component
/// entropy-failure fixture, whose selected code-block fails to decode after
/// its packets are admitted. Where an adapter predicate refuses the damaged
/// input, the request is refused as the predicate refuses it; where the
/// predicate admits it, the request is answered as the general path answers
/// it in the codestream domain. A refusal leaves caller storage unwritten,
/// and no request is answered in the image domain.
#[test]
fn domain_adapter_damaged_data_is_never_answered_in_the_image_domain() {
    let (mut full, mut partial) = domain_adapter_requests();
    let mut damaged_full = Vec::new();
    let mut damaged_partial = Vec::new();
    let entropy = codestream::encode_htj2k_high_component_entropy_failure_test_fixture().unwrap();
    let one_sample = codestream::encode_htj2k_high_component_test_fixture(1, 1, 257).unwrap();
    full.push((one_sample.clone(), component_zero()));
    partial.push((one_sample, codestream_component_zero()));
    damaged_full.push((full.len() - 1, entropy.clone()));
    damaged_partial.push((partial.len() - 1, entropy));
    for (index, (input, _)) in full.iter().enumerate().take(full.len() - 1) {
        for damaged in with_damaged_tile_data(input) {
            damaged_full.push((index, damaged));
        }
    }
    for (index, (input, _)) in partial.iter().enumerate().take(partial.len() - 1) {
        for damaged in with_damaged_tile_data(input) {
            damaged_partial.push((index, damaged));
        }
    }

    let mut admitted_and_refused = 0;
    for (index, damaged) in &damaged_full {
        let (input, options) = &full[*index];
        let image = routed(input, options, DecodeRoute::GeneralPart1DomainAdapter);
        let admitted = inspect_with_general_part1(damaged, &InspectOptions::default()).and_then(
            |(metadata, general)| {
                htj2k_full_decode_adapter_admits(damaged, &metadata, options, &general)
            },
        );
        let expected = match &admitted {
            Ok(false) => continue,
            Ok(true) => general_components(damaged, options, ComponentDomain::Codestream),
            Err(refusal) => Err(refusal.clone()),
        };
        assert_eq!(decode(damaged, options), expected, "{options:?}");
        assert_eq!(
            decode_htj2k_with_workspace(damaged, options, &mut Htj2kDecodeWorkspace::new()),
            expected.clone().map(Some),
            "{options:?}"
        );
        if let Err(refusal) = &expected {
            admitted_and_refused += usize::from(admitted.is_ok());
            assert_caller_owned_refusal(&image, refusal, |target| {
                decode_into(damaged, target, options)
            });
        }
    }
    for (index, damaged) in &damaged_partial {
        let (input, request) = &partial[*index];
        let image = routed_partial(input, request, DecodeRoute::GeneralPart1DomainAdapter);
        let admitted = htj2k_partial_adapter_admits(damaged, request);
        let expected = match &admitted {
            Ok(false) => continue,
            Ok(true) => general_partial(damaged, request, ComponentDomain::Codestream),
            Err(refusal) => Err(refusal.clone()),
        };
        assert_eq!(decode_partial(damaged, request), expected, "{request:?}");
        if let Err(refusal) = &expected {
            admitted_and_refused += usize::from(admitted.is_ok());
            assert_caller_owned_refusal(&image, refusal, |target| {
                decode_partial_into(damaged, target, request)
            });
        }
    }
    // The entropy-failure fixture reaches the adapter's general decode on
    // both the whole-image and the partial request.
    assert!(admitted_and_refused >= 2, "{admitted_and_refused}");
}

/// R15's reduced ROI branch, retired under settled decision 11 of the
/// bounded-route retirement programme. It reconstructed region-of-interest
/// coefficients with a zero reconstruction parameter where the general path
/// uses one half, both values the decoder may choose (ISO/IEC 15444-1:2024
/// E.1.1.2, PDF page 130). The general path serves its request in both
/// component domains; its output is pinned by its digests. The branch's
/// output, recorded before it was deleted, differed only in its samples: its
/// `ImageInfo` and component descriptors are the general path's. The codestream
/// crate's reduced ROI oracle test shows that the sample difference is wholly
/// the reconstruction parameter.
#[test]
fn retired_ht_reduced_roi_output_differs_only_in_its_samples() {
    const RETIRED_BRANCH: [&str; 3] = [
        "ea536c40dae1e976b11659a9256ef935de1c590614fa22e120b8b343e2e0b42a",
        "0bfee68305e9cc809e6b74debc786e384eb854fa30a9cc0d885dd9949d550d61",
        "3a1ebd3b9dce365e9e59b0771c586fa523f4960d46b1f37bf8c3bc4cfa16f99d",
    ];
    const GENERAL_SAMPLES: &str =
        "a14034438255908feafb6c093dd806fdc2020571b966edef402e6fc78383f75c";
    let input = codestream::encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap();
    for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
        let request = reduced(3).with_component_domain(domain);
        let image = routed_partial(&input, &request, DecodeRoute::GeneralPart1);
        assert_eq!(
            output_digests(&image),
            [GENERAL_SAMPLES, RETIRED_BRANCH[1], RETIRED_BRANCH[2]],
            "{request:?}"
        );
        assert_eq!(
            partial_domains(&input, &request, &image),
            [EQUAL, EQUAL],
            "{request:?}"
        );
        assert_partial_descriptions(&input, &request, &image);
    }
    assert_partial_neighbour_on_general_path(&input, &reduced(2));
}

/// The header mutations of the deleted R15 reduced ROI codestream test keep
/// the general path's current answers to the branch's request, component
/// zero at three discarded levels, in both component domains. Each mutation
/// sets one byte at an offset from the start of the first marker segment of
/// its kind; each answer is the route and the first output digest, or the
/// refusal.
#[test]
fn retired_ht_reduced_roi_header_mutations_keep_their_answers() {
    use codestream::Marker::{Cap, Coc, Cod, Qcc, Rgn, Siz};
    let input = codestream::encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap();
    let parsed = codestream::parse(&input).unwrap();
    let at = |kind| {
        parsed
            .markers
            .iter()
            .find(|segment| segment.marker == kind)
            .unwrap()
            .offset
    };
    let answer = |input: &[u8], request: &PartialDecodeOptions| match decode_partial_with_route(
        input, request,
    ) {
        Ok((image, route)) => format!("{} {}", route.name(), output_digests(&image)[0]),
        Err(error) => format!("{error:?}"),
    };
    let mut mismatches = Vec::new();
    for (name, kind, offset, value, expected) in [
        (
            "RGN byte 4",
            Rgn,
            4,
            1,
            "general-part1 a14034438255908feafb6c093dd806fdc2020571b966edef402e6fc78383f75c",
        ),
        (
            "RGN byte 5",
            Rgn,
            5,
            1,
            r#"InvalidInput { offset: Some(128), message: "Part 15 inherits only the Part 1 Maxshift ROI style Srgn=0" }"#,
        ),
        (
            "RGN byte 6",
            Rgn,
            6,
            16,
            "general-part1 a14034438255908feafb6c093dd806fdc2020571b966edef402e6fc78383f75c",
        ),
        (
            "QCC byte 5",
            Qcc,
            5,
            0x63,
            r#"InvalidInput { offset: Some(171), message: "quantization marker declares a reserved style" }"#,
        ),
        (
            "QCC byte 6",
            Qcc,
            6,
            0,
            "general-part1 a14034438255908feafb6c093dd806fdc2020571b966edef402e6fc78383f75c",
        ),
        (
            "COD byte 5",
            Cod,
            5,
            3,
            r#"InvalidInput { offset: Some(54), message: "Ccap^15 declares SINGLEHT but packet data contains multiple HT coding sets for one code-block" }"#,
        ),
        (
            "COD byte 9",
            Cod,
            9,
            5,
            r#"InvalidInput { offset: Some(64), message: "COD marker length does not match Scod and the decomposition count" }"#,
        ),
        (
            "COC byte 7",
            Coc,
            7,
            3,
            r#"InvalidInput { offset: Some(54), message: "Ccap^15 declares SINGLEHT but packet data contains multiple HT coding sets for one code-block" }"#,
        ),
        (
            "COD byte 4",
            Cod,
            4,
            3,
            "general-part1 a14034438255908feafb6c093dd806fdc2020571b966edef402e6fc78383f75c",
        ),
        (
            "CAP byte 8",
            Cap,
            8,
            0x08,
            r#"InvalidInput { offset: Some(128), message: "Ccap^15 declares an RGN-free codestream" }"#,
        ),
        (
            "CAP byte 9",
            Cap,
            9,
            11,
            r#"InvalidInput { offset: None, message: "Ccap^15 declares HT reversible coding but an HT SPcod/SPcoc uses an irreversible transform" }"#,
        ),
        (
            "SIZ byte 44",
            Siz,
            44,
            3,
            r#"Unsupported { feature: WaveletTransform, detail: "HT reduction three requires the bounded six-level, twenty-layer RLCP irreversible MCT envelope" }"#,
        ),
    ] {
        let mut mutated = input.clone();
        mutated[at(kind) + offset] = value;
        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
            let observed = answer(&mutated, &reduced(3).with_component_domain(domain));
            if observed != expected {
                mismatches.push(format!("{name} {domain:?}: {observed}"));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The P0.07 window request: component zero of the upper-left 128 by 128
/// tile, or a window of it `height` rows high.
fn p0_07_window(height: u32) -> PartialDecodeOptions {
    PartialDecodeOptions {
        region: Some(Region {
            x: 0,
            y: 0,
            width: 128,
            height,
        }),
        components: ComponentSelection::Indices(vec![0]),
        ..PartialDecodeOptions::default()
    }
}

/// The P0.08 fixture in a JP2 file: three signed 12-bit components.
fn p0_08_jp2() -> Vec<u8> {
    jp2::wrap_jp2(p0_08_fixture(), 513, 3072, 3, 0x8b, None)
}

/// The P0.07 fixture in a JP2 file: three signed 12-bit components.
fn p0_07_jp2() -> Vec<u8> {
    jp2::wrap_jp2(&part1::p0_07_shaped_fixture(), 2048, 2048, 3, 0x8b, None)
}

/// R17 and R18, retired: the general path reproduces the outputs that the
/// classic P0.08 heterogeneous reversible route and the P0.07
/// progression-change window route returned for their requests, raw or in a
/// JP2 file and in both component domains, pinned by the SHA-256 digests of
/// samples, `ImageInfo` and component descriptors recorded from those routes
/// before they were deleted. The P0.08 fixture's samples are non-zero, so
/// its digest pins decoded data. Descriptions and caller-owned output follow
/// the decode, and the neighbouring requests stay on the general path.
#[test]
fn retired_part1_p0_08_and_p0_07_outputs_are_reproduced() {
    let p0_08 = [
        "c95846aca1d765d124f5f6cc40b8d6a3d143371144c2cf029c92cea58eaeb1f3",
        "b4da4e1b59eb1e5be0247e7f2101f83398786440347e0abd4e3b7d8dc24c0092",
        "537b96acc9f4146242d25ef85c2c7713da7fb9418ebf4ba4aa4cd445b6089a46",
    ];
    let p0_07 = [
        "8fb7e567d500863444cad78e32e7ac4192c20c6b0bca120f6fbe4fe4f479a9de",
        "26753acbbddbaaa161e9c2fac578b8ec63d3ef03fdb4beb41437307390ee12fd",
        "a6cb2dec1db7c9c9eda099f0565805cb62adf3bab89a0fc2cb795dcd456c0671",
    ];
    for (input, request, digests, context) in [
        (
            p0_08_fixture().to_vec(),
            part1::p0_08_request(),
            p0_08,
            "P0.08",
        ),
        (p0_08_jp2(), part1::p0_08_request(), p0_08, "P0.08 in JP2"),
        (
            part1::p0_07_shaped_fixture(),
            p0_07_window(128),
            p0_07,
            "P0.07",
        ),
        (p0_07_jp2(), p0_07_window(128), p0_07, "P0.07 in JP2"),
    ] {
        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
            let request = request.clone().with_component_domain(domain);
            let image = routed_partial(&input, &request, DecodeRoute::GeneralPart1);
            assert_eq!(output_digests(&image), digests, "{context} {domain:?}");
            assert_eq!(
                partial_domains(&input, &request, &image),
                [EQUAL, EQUAL],
                "{context} {domain:?}"
            );
            assert_partial_descriptions(&input, &request, &image);
        }
    }
    let image = routed_partial(
        p0_08_fixture(),
        &part1::p0_08_request(),
        DecodeRoute::GeneralPart1,
    );
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar output expected");
    };
    let distinct = planes[0]
        .as_chunks::<2>()
        .0
        .iter()
        .collect::<std::collections::BTreeSet<_>>();
    assert!(distinct.len() > 100, "{}", distinct.len());

    // Neighbours: one fewer discarded level, and a shorter window.
    assert_partial_neighbour_on_general_path(p0_08_fixture(), &reduced(4));
    assert_partial_neighbour_on_general_path(&part1::p0_07_shaped_fixture(), &p0_07_window(64));
}

/// The input mutations of the deleted codestream and admission tests of R17
/// and R18 keep their answers to the routes' requests: marker payloads with
/// a reserved coding-style bit or a trailing byte, a reserved quantisation
/// bit, a QCC for another component, a missing COM segment and truncated
/// codestreams. Each answer is the route and the first output digest, or
/// the refusal; the answers before the routes were deleted were the same,
/// apart from the route name.
#[test]
fn retired_part1_p0_08_and_p0_07_mutations_keep_their_answers() {
    let answer = |input: &[u8], request: &PartialDecodeOptions| match decode_partial_with_route(
        input, request,
    ) {
        Ok((image, route)) => format!("{} {}", route.name(), output_digests(&image)[0]),
        Err(error) => format!("{error:?}"),
    };
    let edited = |input: &[u8], marker: u16, edit: &dyn Fn(&mut Vec<u8>)| {
        let (mut segments, _) = main_header(input);
        let payload = &mut segments.iter_mut().find(|(m, _)| *m == marker).unwrap().1;
        edit(payload);
        with_main_header(input, &segments)
    };
    let without_comment = |input: &[u8]| {
        let (segments, _) = main_header(input);
        let kept = segments
            .into_iter()
            .filter(|(marker, _)| *marker != 0xff64)
            .collect::<Vec<_>>();
        with_main_header(input, &kept)
    };
    let p0_08 = p0_08_fixture();
    let p0_07 = part1::p0_07_shaped_fixture();
    let p0_08_request = part1::p0_08_request();
    let p0_07_request = p0_07_window(128);

    let mut mismatches = Vec::new();
    for (name, input, request, expected) in [
        (
            "P0.08 reserved Scod bit",
            edited(p0_08, 0xff52, &|cod| cod[0] |= 0x08),
            &p0_08_request,
            "Unsupported { feature: MarkerSegment, detail: \"COD Scod uses reserved coding-style bits\" }",
        ),
        (
            "P0.08 COD trailing byte",
            edited(p0_08, 0xff52, &|cod| cod.push(0)),
            &p0_08_request,
            "InvalidInput { offset: Some(51), message: \"COD marker length does not match Scod and the decomposition count\" }",
        ),
        (
            "P0.08 COC reserved Scoc bit",
            edited(p0_08, 0xff53, &|coc| coc[1] = 1),
            &p0_08_request,
            "InvalidInput { offset: Some(65), message: \"COC marker length does not match Scoc and the decomposition count\" }",
        ),
        (
            "P0.08 COC trailing byte",
            edited(p0_08, 0xff53, &|coc| coc.push(0)),
            &p0_08_request,
            "InvalidInput { offset: Some(65), message: \"COC marker length does not match Scoc and the decomposition count\" }",
        ),
        (
            "P0.08 QCD reserved bit",
            edited(p0_08, 0xff5c, &|qcd| qcd[1] |= 1),
            &p0_08_request,
            "general-part1 c95846aca1d765d124f5f6cc40b8d6a3d143371144c2cf029c92cea58eaeb1f3",
        ),
        (
            "P0.08 QCD trailing byte",
            edited(p0_08, 0xff5c, &|qcd| qcd.push(0)),
            &p0_08_request,
            "InvalidInput { offset: Some(98), message: \"no-quantization marker must contain one exponent byte per subband\" }",
        ),
        (
            "P0.08 QCC for component one",
            edited(p0_08, 0xff5d, &|qcc| qcc[0] = 1),
            &p0_08_request,
            "InvalidInput { offset: Some(125), message: \"no-quantization marker must contain one exponent byte per subband\" }",
        ),
        (
            "P0.08 COM removed",
            without_comment(p0_08),
            &p0_08_request,
            "general-part1 c95846aca1d765d124f5f6cc40b8d6a3d143371144c2cf029c92cea58eaeb1f3",
        ),
        (
            "P0.08 truncated by one byte",
            p0_08[..p0_08.len() - 1].to_vec(),
            &p0_08_request,
            "TruncatedInput { needed: 1, remaining: 1 }",
        ),
        (
            "P0.07 reserved Scod bit",
            edited(&p0_07, 0xff52, &|cod| cod[0] |= 0x08),
            &p0_07_request,
            "Unsupported { feature: MarkerSegment, detail: \"COD Scod uses reserved coding-style bits\" }",
        ),
        (
            "P0.07 COD trailing byte",
            edited(&p0_07, 0xff52, &|cod| cod.push(0)),
            &p0_07_request,
            "InvalidInput { offset: Some(51), message: \"COD marker length does not match Scod and the decomposition count\" }",
        ),
        (
            "P0.07 truncated by one byte",
            p0_07[..p0_07.len() - 1].to_vec(),
            &p0_07_request,
            "TruncatedInput { needed: 1, remaining: 1 }",
        ),
        (
            "P0.07 truncated by two bytes",
            p0_07[..p0_07.len() - 2].to_vec(),
            &p0_07_request,
            "general-part1 8fb7e567d500863444cad78e32e7ac4192c20c6b0bca120f6fbe4fe4f479a9de",
        ),
    ] {
        let actual = answer(&input, request);
        if actual != expected {
            mismatches.push(format!("{name}: {actual}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// The P0.08 fixture, encoded once for the tests that share it.
fn p0_08_fixture() -> &'static [u8] {
    static FIXTURE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    FIXTURE.get_or_init(|| part1::p0_08_shaped_fixture(false))
}

/// `input` in a JP2 file of `components` channels at `bpc` (the BPC box
/// convention), with a channel-definition box marking channels after the
/// third as unspecified, which a four-component file requires.
fn jp2_with_channel_definitions(
    input: &[u8],
    width: u32,
    height: u32,
    components: u16,
    bpc: u8,
) -> Vec<u8> {
    let mut file = jp2::wrap_jp2(input, width, height, components, bpc, None);
    if components > 3 {
        let mut cdef = components.to_be_bytes().to_vec();
        for channel in 0..components {
            let (kind, association) = if channel < 3 {
                (0, channel + 1)
            } else {
                (u16::MAX, u16::MAX)
            };
            for value in [channel, kind, association] {
                cdef.extend_from_slice(&value.to_be_bytes());
            }
        }
        jp2::append_jp2_header_child(
            &mut file,
            jp2::presentation_box(container::boxes::CHANNEL_DEFINITION, &cdef),
        );
    }
    file
}

/// R19, retired: the classic reduced component routes. Their requests,
/// raw or in a JP2 file and in both component domains, keep the outputs
/// recorded from the routes before they were deleted, pinned by SHA-256
/// digests of samples, `ImageInfo` and component descriptors: the domain
/// adapter reproduces the P0.14 and P0.04 routes, which answered an
/// image-domain request in the codestream domain, and the general path the
/// P0.05 route. The P0.06 route reconstructed realigned region-of-interest
/// coefficients with r = 0 in equation E-6, where the general path uses
/// r = 1/2, a parameter the decoder chooses (ISO/IEC 15444-1:2024 E.1.1.2,
/// PDF page 130, and H.1, PDF page 156). Its samples digest was
/// `7927e30a4b2c5f9e3b85fe533143016f1eb185d5aa926e2e3e8876c95fd8980a`; the
/// general path's differs in 154 of 1105 samples, each by one, which the
/// codestream crate's `p0_06_outputs_differ_only_in_the_reconstruction_parameter`
/// shows is that parameter alone, on this same fixture. Its `ImageInfo` and
/// descriptors are unchanged. Descriptions and caller-owned output follow
/// the decode, and the neighbouring requests stay on the general path.
#[test]
fn retired_part1_reduced_component_outputs_are_reproduced() {
    let mct = |samples| {
        [
            samples,
            "09324afbb5dc36c1c0aaa572b2b2d5c1069204644fe9dd986021fc5be7e1d1fa",
            "92bc28e5b72e08abb9c8d5a6aa6ba2e058f118b9b8411548fc26f796f11cd821",
        ]
    };
    let adapter = (
        DecodeRoute::GeneralPart1DomainAdapter,
        [SAMPLES_DIFFER, EQUAL],
    );
    let general = (DecodeRoute::GeneralPart1, [EQUAL, EQUAL]);
    let cases = [
        (
            "P0.14",
            p0_14_fixture(),
            (64, 64, 3, 7),
            2,
            adapter,
            mct("86a5ac38061abda51cac3a3d0879a61cff5d360fed5eddd03688e9cccd04ac54"),
        ),
        (
            "P0.04",
            p0_04_fixture(),
            (128, 128, 3, 7),
            3,
            adapter,
            mct("9861cfd0c8e233bd60c181a4eb44058402c423d0e802295dfd83254f22405fa4"),
        ),
        (
            "P0.05",
            p0_05_fixture(),
            (1024, 1024, 4, 7),
            3,
            general,
            [
                "4921de2b5a149bab848f26be43e7fd8e7e528c6cb33d62a23ba0e15f8c10543b",
                "9719474c640a70a63a70e64eaa9478056f95bda5bd559ed0db6c4d48bb0ce5e9",
                "995211712db45a0965c137df3a11f4719ed4d93c1de9efe21434ef6dfffe6da5",
            ],
        ),
        (
            "P0.06",
            p0_06_fixture(),
            (513, 129, 4, 11),
            3,
            general,
            [
                "9fd0e714823cde3394e7b447cf2a698860e27b597259d62699cf8fec8aa31439",
                "b566bc4460a5e8e6a1238dd77d3b182a37455c99bd9e49161c6f12dcdb729abc",
                "051f1c91c5ac1c7067a0f415120a8b348e37859d10b4123f9b61cf0f48a0125a",
            ],
        ),
    ];
    // The codestream crate's P0.06 test decodes this same codestream.
    assert_eq!(
        Sha256::digest(&cases[3].1)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
        "dfe4c0b5e7a38d0a641a129c2dd60d6a6aabd494b929c96a1bd178aa1f14bc20"
    );
    for (context, input, (width, height, count, bpc), discard_levels, (route, expected), digests) in
        cases
    {
        let file = jp2_with_channel_definitions(&input, width, height, count, bpc);
        for (input, container) in [(&input, "raw"), (&file, "JP2")] {
            for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
                let request = reduced(discard_levels).with_component_domain(domain);
                let image = routed_partial(input, &request, route);
                assert_eq!(
                    output_digests(&image),
                    digests,
                    "{context} {container} {domain:?}"
                );
                assert_eq!(
                    partial_domains(input, &request, &image),
                    expected,
                    "{context} {container} {domain:?}"
                );
                assert_partial_descriptions(input, &request, &image);
            }
        }
        // Neighbours: one fewer discarded level, and every component.
        assert_partial_neighbour_on_general_path(&input, &reduced(discard_levels - 1));
        assert_partial_neighbour_on_general_path(
            &input,
            &reduced(discard_levels).with_components(ComponentSelection::All),
        );
    }
}

/// The input mutations of the deleted R19 codestream tests keep their
/// answers to the routes' requests at three discarded levels, in the image
/// and the codestream domain. Each answer is the route and the first output
/// digest, or the refusal. The answers before the routes were deleted were
/// the same apart from the route name, with one exception: an image and
/// tile of 131200 by 131200 in the P0.04 shape, which the retired route
/// refused because its precinct count exceeded the bounded packet parser
/// state, is now refused with the general Part 1 path's sample bound.
#[test]
fn retired_part1_reduced_component_mutations_keep_their_answers() {
    use r19_surgery::{
        edited, main_offset, multiple_precincts, tile_edited, with_main, with_tile, without,
    };
    let answer = |input: &[u8], request: &PartialDecodeOptions| match decode_partial_with_route(
        input, request,
    ) {
        Ok((image, route)) => format!("{} {}", route.name(), output_digests(&image)[0]),
        Err(error) => format!("{error:?}"),
    };
    let same = |answer| [answer, answer];
    let p0_04 = p0_04_fixture();
    let p0_05 = p0_05_fixture();
    let p0_06 = p0_06_fixture();
    let p0_06_digest =
        "general-part1 9fd0e714823cde3394e7b447cf2a698860e27b597259d62699cf8fec8aa31439";
    let p0_05_digest =
        "general-part1 4921de2b5a149bab848f26be43e7fd8e7e528c6cb33d62a23ba0e15f8c10543b";
    let mut mismatches = Vec::new();
    for (name, input, expected) in [
        (
            "P0.04 COD precinct size byte 0x66",
            edited(&p0_04, 0xff52, 0, &|cod| cod[10] = 0x66),
            [
                "general-part1 c2778dc1aa3b6e9d9c63a664f6dfd506c942a7543d1d87179586daee885280b3",
                "general-part1 9861cfd0c8e233bd60c181a4eb44058402c423d0e802295dfd83254f22405fa4",
            ],
        ),
        (
            "P0.04 image and tile 131200 square",
            edited(&p0_04, 0xff51, 0, &|siz| {
                for offset in [2, 6, 18, 22] {
                    siz[offset..offset + 4].copy_from_slice(&131_200_u32.to_be_bytes());
                }
            }),
            same(
                r#"Unsupported { feature: MarkerSegment, detail: "the general Part 1 path is bounded to 256 Mi decoded samples per request" }"#,
            ),
        ),
        (
            "P0.05 component-one COC four levels",
            edited(&p0_05, 0xff53, 0, &|coc| coc[2] = 4),
            same(
                r#"InvalidInput { offset: None, message: "packet header contains a non-zero stuffing bit" }"#,
            ),
        ),
        (
            "P0.05 component-zero QCC no quantisation",
            edited(&p0_05, 0xff5d, 0, &|qcc| qcc[1] = 2 << 5),
            same(
                r#"InvalidInput { offset: Some(133), message: "no-quantization marker must contain one exponent byte per subband" }"#,
            ),
        ),
        (
            "P0.05 image and tile 2048 wide",
            edited(&p0_05, 0xff51, 0, &|siz| {
                for offset in [2, 18] {
                    siz[offset..offset + 4].copy_from_slice(&2048_u32.to_be_bytes());
                }
            }),
            same(
                r#"InvalidInput { offset: None, message: "packet header contains a non-zero stuffing bit" }"#,
            ),
        ),
        (
            "P0.05 duplicate main-header SIZ",
            with_main(&p0_05, 0xff51, find(&main_header(&p0_05).0, 0xff51)),
            same(
                r#"InvalidInput { offset: Some(2), message: "SIZ must occur exactly once immediately after SOC" }"#,
            ),
        ),
        (
            "P0.05 tile-header SIZ",
            with_tile(&p0_05, 0xff51, &find(&main_header(&p0_05).0, 0xff51)),
            same(
                r#"InvalidInput { offset: Some(2), message: "SIZ must occur exactly once immediately after SOC" }"#,
            ),
        ),
        (
            "P0.05 main-header RGN",
            with_main(&p0_05, 0xff5e, vec![0, 0, 1]),
            same(p0_05_digest),
        ),
        (
            "P0.05 RPCL progression",
            edited(&p0_05, 0xff52, 0, &|cod| cod[1] = 2),
            same(
                r#"InvalidInput { offset: None, message: "packet header contains a non-zero stuffing bit" }"#,
            ),
        ),
        (
            "P0.05 multiple precincts",
            edited(&p0_05, 0xff52, 0, &multiple_precincts),
            same("TruncatedInput { needed: 1244207, remaining: 2306980 }"),
        ),
        (
            "P0.05 component-three QCC for component two",
            edited(&p0_05, 0xff5d, 1, &|qcc| qcc[0] = 2),
            same(
                r#"Unsupported { feature: PartialDecodeMode, detail: "reduced-resolution decode is not implemented for this profile" }"#,
            ),
        ),
        (
            "P0.05 tile-header QCC",
            with_tile(&p0_05, 0xff5d, &find(&main_header(&p0_05).0, 0xff5d)),
            same(p0_05_digest),
        ),
        (
            "P0.05 truncated in the first QCC",
            p0_05[..main_offset(&p0_05, 0xff5d) + 5].to_vec(),
            same("TruncatedInput { needed: 39, remaining: 1 }"),
        ),
        (
            "P0.05 component-three QCC removed",
            without(&p0_05, 0xff5d, 1),
            same(
                r#"Unsupported { feature: PartialDecodeMode, detail: "reduced-resolution decode is not implemented for this profile" }"#,
            ),
        ),
        (
            "P0.05 component-three COC seven levels",
            edited(
                &edited(&p0_05, 0xff53, 1, &|coc| coc[2] = 7),
                0xff5d,
                1,
                &|qcc| {
                    qcc.truncate(2);
                    qcc.extend(std::iter::repeat_n(qcc[1], 21));
                },
            ),
            same(
                r#"InvalidInput { offset: Some(177), message: "no-quantization marker must contain one exponent byte per subband" }"#,
            ),
        ),
        (
            "P0.06 component-zero precision 8 bits",
            edited(&p0_06, 0xff51, 0, &|siz| siz[36] = 7),
            same("general-part1 1591ca2e290a8bd88047512c88fd8e3ff950a7ca7363db40e910670b66541d9c"),
        ),
        (
            "P0.06 component-one sampling 1x2",
            edited(&p0_06, 0xff51, 0, &|siz| siz[40] = 1),
            same(
                r#"InvalidInput { offset: None, message: "default-precinct LRCP packets did not consume the tile-part payload" }"#,
            ),
        ),
        (
            "P0.06 component-one QCC for component zero",
            edited(&p0_06, 0xff5d, 0, &|qcc| qcc[0] = 0),
            same(p0_06_digest),
        ),
        (
            "P0.06 component-one QCC removed",
            without(&p0_06, 0xff5d, 0),
            same(p0_06_digest),
        ),
        (
            "P0.06 main-header RGN removed",
            without(&p0_06, 0xff5e, 0),
            same(p0_06_digest),
        ),
        (
            "P0.06 main-header Maxshift 10",
            edited(&p0_06, 0xff5e, 0, &|rgn| rgn[2] = 10),
            same(p0_06_digest),
        ),
        (
            "P0.06 tile-header Maxshift 8",
            tile_edited(&p0_06, 0xff5e, &|rgn| rgn[2] = 8),
            same(
                r#"Unsupported { feature: EntropyCoder, detail: "classic tier-1 block reconstruction failed in owned baseline decode" }"#,
            ),
        ),
        (
            "P0.06 Maxshift 9 main and 11 tile",
            tile_edited(
                &edited(&p0_06, 0xff5e, 0, &|rgn| rgn[2] = 9),
                0xff5e,
                &|rgn| rgn[2] = 11,
            ),
            same("general-part1 a1ea208be7f92fe01868e7d4b84ed6f2c7bac985ce8de87be0ab49c93d3f22b4"),
        ),
        (
            "P0.06 PCRL progression",
            edited(&p0_06, 0xff52, 0, &|cod| cod[1] = 3),
            same(
                r#"InvalidInput { offset: None, message: "default-precinct LRCP packets did not consume the tile-part payload" }"#,
            ),
        ),
        (
            "P0.06 three layers",
            edited(&p0_06, 0xff52, 0, &|cod| cod[3] = 3),
            same(
                r#"InvalidInput { offset: None, message: "default-precinct LRCP packets did not consume the tile-part payload" }"#,
            ),
        ),
        (
            "P0.06 five decomposition levels",
            edited(&p0_06, 0xff52, 0, &|cod| cod[5] = 5),
            same(
                r#"InvalidInput { offset: Some(122), message: "scalar-expounded marker must contain one exponent/mantissa pair per subband" }"#,
            ),
        ),
        (
            "P0.06 multiple precincts",
            edited(&p0_06, 0xff52, 0, &multiple_precincts),
            same(
                r#"InvalidInput { offset: None, message: "packet header field value exceeds 32 bits" }"#,
            ),
        ),
        (
            "P0.06 component-three COC for component two",
            edited(&p0_06, 0xff53, 0, &|coc| coc[0] = 2),
            same(
                r#"Unsupported { feature: PartialDecodeMode, detail: "reduced-resolution decode is not implemented for this profile" }"#,
            ),
        ),
        (
            "P0.06 image origin one",
            edited(&p0_06, 0xff51, 0, &|siz| {
                siz[10..14].copy_from_slice(&1_u32.to_be_bytes());
            }),
            same("general-part1 4c1c0623dcff76abe04e8729f76f561681a1c6ac877d6ef6116e0425d6e72d86"),
        ),
        (
            "P0.06 two tile-parts declared",
            {
                let mut input = p0_06.clone();
                input[main_header(&p0_06).1 + 11] = 2;
                input
            },
            same(
                r#"InvalidInput { offset: None, message: "SOT TNsot must match the observed tile-part count" }"#,
            ),
        ),
        (
            "P0.06 truncated in the tile-header RGN",
            {
                let sot = main_header(&p0_06).1;
                let rgn = sot
                    + p0_06[sot..]
                        .windows(2)
                        .position(|pair| pair == [0xff, 0x5e])
                        .unwrap();
                p0_06[..rgn + 6].to_vec()
            },
            same("TruncatedInput { needed: 1, remaining: 2 }"),
        ),
    ] {
        for (domain, expected) in [ComponentDomain::Image, ComponentDomain::Codestream]
            .into_iter()
            .zip(expected)
        {
            let actual = answer(&input, &reduced(3).with_component_domain(domain));
            if actual != expected {
                mismatches.push(format!("{name} {domain:?}: {actual}"));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

/// Main-header marker surgery for the R19 mutation cases.
mod r19_surgery {
    use super::*;

    /// Marker segments in order: each marker and its payload.
    type Segments = Vec<(u16, Vec<u8>)>;

    /// `input` with the `nth` main-header `marker` payload edited.
    pub(super) fn edited(
        input: &[u8],
        marker: u16,
        nth: usize,
        edit: &dyn Fn(&mut Vec<u8>),
    ) -> Vec<u8> {
        let (mut segments, _) = main_header(input);
        let payload = &mut segments
            .iter_mut()
            .filter(|(m, _)| *m == marker)
            .nth(nth)
            .unwrap()
            .1;
        edit(payload);
        with_main_header(input, &segments)
    }

    /// `input` without the `nth` main-header `marker` segment.
    pub(super) fn without(input: &[u8], marker: u16, nth: usize) -> Vec<u8> {
        let (mut segments, _) = main_header(input);
        let index = segments
            .iter()
            .enumerate()
            .filter(|(_, (m, _))| *m == marker)
            .nth(nth)
            .unwrap()
            .0;
        segments.remove(index);
        with_main_header(input, &segments)
    }

    /// `input` with a `marker` segment appended to its main header.
    pub(super) fn with_main(input: &[u8], marker: u16, payload: Vec<u8>) -> Vec<u8> {
        let (mut segments, _) = main_header(input);
        segments.push((marker, payload));
        with_main_header(input, &segments)
    }

    /// `input`, whose one tile-part is rewritten from its header segments
    /// after `edit`.
    fn with_tile_header(input: &[u8], edit: &dyn Fn(&mut Segments)) -> Vec<u8> {
        let parts = tile_parts(input);
        assert_eq!(parts.len(), 1);
        let (tile, header, body) = &parts[0];
        let mut segments = Vec::new();
        let mut offset = 0;
        while offset < header.len() {
            let marker = u16::from_be_bytes([header[offset], header[offset + 1]]);
            let length = usize::from(u16::from_be_bytes([header[offset + 2], header[offset + 3]]));
            segments.push((marker, header[offset + 4..offset + 2 + length].to_vec()));
            offset += 2 + length;
        }
        edit(&mut segments);
        let header = segments
            .iter()
            .flat_map(|(marker, payload)| segment(*marker, payload))
            .collect::<Vec<_>>();
        let (_, sot) = main_header(input);
        let mut output = input[..sot].to_vec();
        output.extend(tile_part(*tile, 0, 1, &header, body));
        output.extend_from_slice(&[0xff, 0xd9]);
        output
    }

    /// `input` with a `marker` segment first in its tile-part header.
    pub(super) fn with_tile(input: &[u8], marker: u16, payload: &[u8]) -> Vec<u8> {
        with_tile_header(input, &|segments| {
            segments.insert(0, (marker, payload.to_vec()));
        })
    }

    /// `input` with its tile-part header's `marker` payloads edited.
    pub(super) fn tile_edited(input: &[u8], marker: u16, edit: &dyn Fn(&mut Vec<u8>)) -> Vec<u8> {
        with_tile_header(input, &|segments| {
            for (_, payload) in segments.iter_mut().filter(|(m, _)| *m == marker) {
                edit(payload);
            }
        })
    }

    /// The offset of the first main-header `marker`.
    pub(super) fn main_offset(input: &[u8], marker: u16) -> usize {
        let mut offset = 2;
        while u16::from_be_bytes([input[offset], input[offset + 1]]) != marker {
            offset += 2 + usize::from(u16::from_be_bytes([input[offset + 2], input[offset + 3]]));
        }
        offset
    }

    /// COD or COC style payload edited to declare one 16 by 16 precinct
    /// per resolution.
    pub(super) fn multiple_precincts(cod: &mut Vec<u8>) {
        cod[0] |= 1;
        cod.truncate(10);
        let levels = usize::from(cod[5]);
        cod.extend(std::iter::repeat_n(0x44, levels + 1));
    }
}

/// R21, retired: the multi-tile greyscale region route, which the public
/// dispatch never reached. On its 4 by 2 two-tile fixture, the selective
/// Part 1 route refuses the two-by-two region of tile one first and the
/// general path serves it, so the public answer is unchanged: its samples,
/// `ImageInfo` and component descriptors, whose `x_origin` is 2, keep the
/// digests recorded before the route was deleted, raw and in a JP2 file.
/// The route itself, reached directly, returned the same samples and
/// `ImageInfo` but an `x_origin` of 0. A one-column region, which the route
/// declined, stays on the general path.
#[test]
fn retired_multitile_region_public_answer_is_unchanged() {
    let mut spec = SyntheticSpec::new(4, 2);
    spec.tile_size = Some((2, 2));
    spec.decomposition_levels = 0;
    let input = encode(&spec, &components(&spec, 1, 8, 19));
    let request = PartialDecodeOptions::default().with_region(Some(Region {
        x: 2,
        y: 0,
        width: 2,
        height: 2,
    }));
    let digests = [
        "41d75ecedf72687816b7ac82f2405d88e57b7a5ca04359cea8401d650bd8b1fc",
        "2f08702a7976172c83054b5231a16304df4f537cdbe8992d232d09597c1d542d",
        "7225e5d2dcfc7bd54decdd7742e0a08ca5a4ee6f3d578b9f995894dff61ea77e",
    ];
    for (input, context) in [
        (input.clone(), "raw"),
        (jp2::wrap_jp2(&input, 4, 2, 1, 7, None), "JP2"),
    ] {
        let image = routed_partial(&input, &request, DecodeRoute::GeneralPart1);
        assert_eq!(output_digests(&image), digests, "{context}");
        assert_eq!(image.component_info[0].x_origin, 2, "{context}");
        assert_eq!(
            partial_domains(&input, &request, &image),
            [EQUAL, EQUAL],
            "{context}"
        );
        assert_partial_descriptions(&input, &request, &image);
    }

    // Neighbour: a one-column region.
    let narrow = request.with_region(Some(Region {
        x: 2,
        y: 0,
        width: 1,
        height: 2,
    }));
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

/// The digests of the samples, `ImageInfo` and component descriptors that the
/// retired compatibility crop (R22) returned on one of its fixtures.
type RetiredCropDigests = [&'static str; 3];

/// R22, the compatibility crop, decoded the whole image and cropped it. Its
/// outputs on its fixtures, recorded before it was deleted, are reproduced
/// by the general Part 1 path: a whole-image request and a region of
/// components two and zero of a classic Part 1 ICT codestream, each at full
/// resolution and at no discarded level, and a whole-image request and a
/// component-zero window of a raw HTJ2K codestream and its JPH file. On
/// HTJ2K and JPH input the crop cut its planes from a rendered decode, so
/// its descriptors named no source component and
/// `decode_partial_component_info` refused the request. The general path
/// names each plane's source component and describes the request; the
/// descriptors are otherwise those of the crop (settled decision 12). Every
/// description and the caller-owned output follow the decode, and the
/// deleted test's neighbours keep their answers.
#[test]
fn retired_compatibility_crop_outputs_are_reproduced() {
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
    const CLASSIC_WHOLE: RetiredCropDigests = [
        "0e450e20abc71940aa1929ad2d345eb29a05fd8b0d6750212faddb9bfee42526",
        "4d085bb72748e756e8f6ac753279f1e1424e1c8f3294d3ce7550eadd36cbd62a",
        "ce1f63041a20802727c269a59c6ca21b6774477e5d60aa3d0699360070737496",
    ];
    const CLASSIC_REGION: RetiredCropDigests = [
        "a03644e24fa2c866fd0f2ff62048223c38cfe9cff093c6d0728f85f3d9618dfc",
        "99796747a18f9e0fa57daea743c06e49e606b772d553d56f201d7b659f098db0",
        "935392d403d873e9eacfd5c6f2dab4c9e7a5c5a9cf088e43ed2020f0cf507eb0",
    ];
    for resolution in [
        ResolutionLevel::Full,
        ResolutionLevel::Reduced { discard_levels: 0 },
    ] {
        for (request, digests) in [
            (PartialDecodeOptions::default(), CLASSIC_WHOLE),
            (region.clone(), CLASSIC_REGION),
        ] {
            let request = PartialDecodeOptions {
                resolution,
                ..request
            };
            let image = routed_partial(&classic, &request, DecodeRoute::GeneralPart1);
            assert_eq!(output_digests(&image), digests, "{request:?}");
            assert_partial_descriptions(&classic, &request, &image);
        }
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
    // The crop's descriptors had no source component; the general path's
    // name components zero to two, and zero.
    let ht_cases: [(PartialDecodeOptions, &[u16], RetiredCropDigests); 2] = [
        (
            PartialDecodeOptions::default(),
            &[0, 1, 2],
            [
                "407b41defb6c3ebf5f7f775c468ba430f95e51b70089e01f08258b5b171588b6",
                "e5f3530e7b30856eedf6d71d801b162eae41bf2680f67547f19b8f6b03cc40ec",
                "06c48fc7ed2c5dcb58f7ecf79254d952d38bb4054dfcb275974a2f0061eb8ae2",
            ],
        ),
        (
            window.clone(),
            &[0],
            [
                "564f8756ad7b676844afc5e15c4f60fc827a224679265c88e75a00532896d538",
                "8530a327f5c04f23cbc623d1e5fd301ea9e20675dafd87567e6dac34d1a4c3b6",
                "57a82906b65c5671b4dc4358bea0a23a2410540289877d01ee34864ecee8bf66",
            ],
        ),
    ];
    for jph in [false, true] {
        let input = ht_rgb(jph);
        for (request, sources, [samples, info, descriptors]) in &ht_cases {
            let image = routed_partial(&input, request, DecodeRoute::GeneralPart1);
            assert_eq!(
                image
                    .component_info
                    .iter()
                    .map(|component| component.source_component)
                    .collect::<Vec<_>>(),
                sources.iter().copied().map(Some).collect::<Vec<_>>()
            );
            let unnamed = Image {
                component_info: image
                    .component_info
                    .iter()
                    .map(|component| ComponentInfo {
                        source_component: None,
                        ..component.clone()
                    })
                    .collect(),
                ..image.clone()
            };
            assert_eq!(
                output_digests(&unnamed),
                [*samples, *info, *descriptors],
                "{jph} {request:?}"
            );
            assert_partial_descriptions(&input, request, &image);
        }
    }
    // Neighbours: a layer limit on raw HTJ2K, and on the JPH file a layer
    // limit and a reduction, which the crop refused and the general path
    // serves as it does the raw codestream's.
    for (jph, request) in [
        (false, window.clone().with_max_quality_layers(Some(1))),
        (true, window.clone().with_max_quality_layers(Some(1))),
        (
            true,
            window.with_resolution(ResolutionLevel::Reduced { discard_levels: 1 }),
        ),
    ] {
        assert_partial_neighbour_on_general_path(&ht_rgb(jph), &request);
    }
    // A tile outside the grid keeps its invalid-parameter refusal.
    let outside = PartialDecodeOptions::default().with_tile(Some(TileSelection {
        tile_x: 1,
        tile_y: 0,
    }));
    for input in [classic, ht_rgb(true)] {
        let refusal = J2kError::InvalidParameter {
            parameter: "tile",
            message: "requested tile is outside the codestream tile grid",
        };
        assert_eq!(decode_partial(&input, &outside), Err(refusal.clone()));
        assert_eq!(decode_partial_info(&input, &outside), Err(refusal.clone()));
        assert_eq!(
            decode_partial_component_info(&input, &outside),
            Err(refusal)
        );
    }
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
