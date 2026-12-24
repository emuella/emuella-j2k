//! HTJ2K codestreams that the general Part 1 path decodes and that lie
//! outside the resource limits of the retired HT routes: the two-level
//! irreversible full-image route (emuella-j2k#247) and the native component
//! grid. Every entry point serves them. Hostile headers beyond the same
//! limits stay bounded.
//!
//! The streams are project-authored: the general encoder writes them from
//! patterned planes, against which the decoded samples are compared.
use super::*;
use codestream::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeOptions, GeneralEncodeQuantization, GeneralEncodeStep, encode,
};
use codestream::source::SliceSource;

/// A smooth gradient with some texture, different in each component.
fn plane(width: u32, height: u32, seed: u32) -> Vec<u8> {
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| ((x * 3 + y * 5 + (x * y) % 7 + seed * 40) % 200 + 20) as u8)
        .collect()
}

struct Stream {
    bytes: Vec<u8>,
    planes: Vec<Vec<u8>>,
    size: (u32, u32),
    /// Largest difference that the quantisation allows.
    tolerance: u8,
}

/// A single-tile 9-7 stream of high-throughput code-blocks in two
/// decomposition levels, quantised finely enough to restore each sample
/// within one.
fn irreversible((width, height): (u32, u32), components: u32) -> Stream {
    let planes = (0..components)
        .map(|seed| plane(width, height, seed))
        .collect::<Vec<_>>();
    let step = GeneralEncodeStep::new(12, 0).unwrap();
    let parts = planes
        .iter()
        .map(|samples| {
            GeneralEncodeComponent::new(8, false, samples, width as usize)
                .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
        })
        .collect::<Vec<_>>();
    let bytes = encode(
        &GeneralEncodeImage::new(width, height, &parts),
        &GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_component_transform(false)
            .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            )),
    )
    .unwrap();
    Stream {
        bytes,
        planes,
        size: (width, height),
        tolerance: 1,
    }
}

/// A reversible stream of high-throughput code-blocks in `components`
/// components, all but the first at half the resolution in both directions,
/// and tiles of `tile_side`.
fn subsampled(side: u32, tile_side: u32, components: u32) -> Stream {
    let planes = (0..components)
        .map(|index| {
            let side = if index == 0 { side } else { side.div_ceil(2) };
            plane(side, side, index)
        })
        .collect::<Vec<_>>();
    let parts = planes
        .iter()
        .zip([1].into_iter().chain(core::iter::repeat(2)))
        .map(|(samples, separation)| {
            GeneralEncodeComponent::new(
                8,
                false,
                samples,
                side.div_ceil(u32::from(separation)) as usize,
            )
            .with_separation(separation, separation)
        })
        .collect::<Vec<_>>();
    let bytes = encode(
        &GeneralEncodeImage::new(side, side, &parts),
        &GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_component_transform(false)
            .with_tile_size(tile_side, tile_side)
            .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            )),
    )
    .unwrap();
    Stream {
        bytes,
        planes,
        size: (side, side),
        tolerance: 0,
    }
}

fn component_request() -> DecodeOptions {
    DecodeOptions {
        mode: DecodeMode::Components,
        target_layout: ComponentLayout::Planar,
        ..DecodeOptions::default()
    }
}

fn partial_request(components: ComponentSelection) -> PartialDecodeOptions {
    PartialDecodeOptions {
        components,
        target_layout: ComponentLayout::Planar,
        ..PartialDecodeOptions::default()
    }
}

fn planes_of(image: &Image) -> &[Vec<u8>] {
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar");
    };
    planes
}

#[track_caller]
fn assert_close(name: &str, decoded: &[Vec<u8>], expected: &[Vec<u8>], tolerance: u8) {
    assert_eq!(decoded.len(), expected.len(), "{name}");
    for (decoded, expected) in decoded.iter().zip(expected) {
        assert_eq!(decoded.len(), expected.len(), "{name}");
        assert!(
            decoded
                .iter()
                .zip(expected)
                .all(|(decoded, expected)| decoded.abs_diff(*expected) <= tolerance),
            "{name}"
        );
    }
}

/// Serve `stream` through every entry point that inspects or decodes a raw
/// codestream, checking the samples against the source planes.
fn assert_served(name: &str, stream: &Stream) {
    let input = stream.bytes.as_slice();
    let metadata = inspect(input, &InspectOptions::default()).expect(name);
    assert_eq!(metadata.support, SupportStatus::Supported, "{name}");

    // Whole-image requests.
    let options = component_request();
    let image = decode(input, &options).expect(name);
    assert_close(name, planes_of(&image), &stream.planes, stream.tolerance);
    decode_shape(input, &options).expect(name);
    let descriptors = decode_component_info(input, &options).expect(name);
    assert_eq!(descriptors, image.component_info, "{name}");
    let mut workspace = Htj2kDecodeWorkspace::default();
    let reused = decode_htj2k_with_workspace(input, &options, &mut workspace).expect(name);
    if let Some(reused) = reused {
        assert_eq!(reused.data, image.data, "{name}");
    }
    let mut owned = planes_of(&image)
        .iter()
        .map(|plane| vec![0_u8; plane.len()])
        .collect::<Vec<_>>();
    let mut views = owned
        .iter_mut()
        .zip(&descriptors)
        .map(|(plane, info)| {
            PlaneMut::new(
                plane,
                info.width,
                info.height,
                info.width as usize,
                info.sample_format,
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    decode_into(
        input,
        &mut ImageViewMut::Planar {
            info: &image.info,
            planes: &mut views,
        },
        &options,
    )
    .expect(name);
    assert_eq!(owned, planes_of(&image), "{name}");

    // Partial requests, those included whose form a retired route's
    // admission predicate still examines first.
    let all = partial_request(ComponentSelection::All);
    let first = partial_request(ComponentSelection::Indices(vec![0]));
    let limits = Part1SourceIndexLimits::default().with_header_bytes(input.len());
    let decoder = SourceDecoder::open_with_limits(SliceSource::new(input), limits).expect(name);
    let region = Region {
        x: stream.size.0 / 3,
        y: stream.size.1 / 3,
        width: stream.size.0.div_ceil(3),
        height: stream.size.1.div_ceil(3),
    };
    for (label, options) in [
        ("whole", all.clone()),
        ("first", first.clone()),
        (
            "first before the component transform",
            PartialDecodeOptions {
                component_domain: ComponentDomain::Codestream,
                ..first.clone()
            },
        ),
        (
            "region",
            PartialDecodeOptions {
                region: Some(region),
                ..all.clone()
            },
        ),
        (
            "first reduced by one",
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..first.clone()
            },
        ),
        (
            "first reduced by two",
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 2 },
                ..first
            },
        ),
        (
            "reduced by one",
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..all
            },
        ),
    ] {
        let place = format!("{name}: {label}");
        let partial = decode_partial(input, &options).expect(&place);
        match label {
            "whole" => assert_eq!(partial.data, image.data, "{place}"),
            "first" => assert_eq!(planes_of(&partial), &planes_of(&image)[..1], "{place}"),
            _ => {}
        }
        let info = decode_partial_info(input, &options).expect(&place);
        assert_eq!(info, partial.info, "{place}");
        assert_eq!(
            decode_partial_component_info(input, &options).expect(&place),
            partial.component_info,
            "{place}"
        );
        assert_eq!(decoder.decode(&options).expect(&place), partial, "{place}");
    }
}

#[test]
fn irreversible_two_level_streams_of_any_component_count_are_served() {
    for components in [2, 4, 5] {
        assert_served(
            &format!("{components} components"),
            &irreversible((40, 30), components),
        );
    }
}

#[test]
fn irreversible_two_level_streams_with_a_short_or_long_side_are_served() {
    for size in [(3, 40), (40, 3), (1, 1), (8193, 4), (4, 8193)] {
        assert_served(&format!("{size:?}"), &irreversible(size, 1));
    }
}

#[test]
fn irreversible_two_level_streams_above_one_mebipixel_are_served() {
    assert_served("1201 by 900", &irreversible((1201, 900), 1));
}

/// Comment marker segments take the codestream past the encoder's bound of
/// 32 MiB on its own output.
#[test]
fn irreversible_two_level_streams_longer_than_the_encoder_writes_are_served() {
    let mut stream = irreversible((40, 30), 1);
    let start = stream
        .bytes
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x90, 0, 10])
        .unwrap();
    let comments = [[0xff, 0x64, 0xff, 0xff].as_slice(), &[0; 0xfffd]]
        .concat()
        .repeat(513);
    stream.bytes.splice(start..start, comments);
    assert!(stream.bytes.len() > codestream::ht_lossy::MAX_CODESTREAM_BYTES);
    let input = stream.bytes.as_slice();
    let metadata = inspect(input, &InspectOptions::default()).unwrap();
    assert_eq!(metadata.support, SupportStatus::Supported);
    let image = decode(input, &component_request()).unwrap();
    assert_close("commented", planes_of(&image), &stream.planes, 1);
    let partial = decode_partial(input, &partial_request(ComponentSelection::All)).unwrap();
    assert_eq!(partial.data, image.data);
}

/// The native component grid served subsampled codestreams of at most 64
/// tiles and 16 Mi samples.
#[test]
fn subsampled_streams_outside_the_native_component_grid_are_served() {
    assert_served("81 tiles", &subsampled(72, 8, 3));
    assert_served("four components", &subsampled(72, 72, 4));
}

#[test]
fn jph_files_of_two_level_streams_outside_the_limits_are_served() {
    for (size, components) in [((3, 40), 1), ((8193, 4), 3)] {
        let stream = irreversible(size, components);
        let info = ImageInfo::new(
            size.0,
            size.1,
            u16::try_from(components).unwrap(),
            SampleFormat::U8,
            if components == 1 {
                ColorModel::Grayscale
            } else {
                ColorModel::Rgb
            },
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut file = Vec::new();
        write_jph_encode_output(&info, &stream.bytes, &mut file).unwrap();
        let metadata = inspect(&file, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jph);
        assert_eq!(metadata.support, SupportStatus::Supported, "{size:?}");
        for mode in [DecodeMode::Components, DecodeMode::Rendered] {
            let options = DecodeOptions {
                mode,
                target_layout: ComponentLayout::Planar,
                ..DecodeOptions::default()
            };
            let place = format!("{size:?} {mode:?}");
            let image = decode(&file, &options).expect(&place);
            assert_close(&place, planes_of(&image), &stream.planes, 1);
            decode_shape(&file, &options).expect(&place);
            let partial = PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..partial_request(ComponentSelection::All)
            };
            decode_partial(&file, &partial).expect(&place);
        }
    }
}

/// Side of a tile whose sub-bands have one precinct each.
const SIDE: u32 = 1 << 15;

/// A 9-7 codestream of unit-sampled 8-bit components in two layers, whose
/// tiles hold the packet bytes that `payload` gives for each. The header
/// declares HTONLY, SINGLEHT and 64 by 64 code-blocks.
fn declared(
    (width, height): (u32, u32),
    (tile_width, tile_height): (u32, u32),
    components: u16,
    levels: u8,
    payload: impl Fn(u32) -> Vec<u8>,
) -> Vec<u8> {
    let mut bytes = vec![0xff, 0x4f, 0xff, 0x51];
    bytes.extend_from_slice(&(38 + 3 * components).to_be_bytes());
    bytes.extend_from_slice(&0x4000_u16.to_be_bytes());
    for field in [width, height, 0, 0, tile_width, tile_height, 0, 0] {
        bytes.extend_from_slice(&field.to_be_bytes());
    }
    bytes.extend_from_slice(&components.to_be_bytes());
    bytes.extend_from_slice(&[7, 1, 1].repeat(usize::from(components)));
    bytes.extend_from_slice(&[0xff, 0x50, 0, 8, 0, 2, 0, 0, 0, 0x2a]);
    bytes.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 2, 0, levels, 4, 4, 0x40, 0]);
    bytes.extend_from_slice(&[0xff, 0x5c, 0, 5, 0x41, 12 << 3, 0]);
    let tiles = width.div_ceil(tile_width) * height.div_ceil(tile_height);
    for tile in 0..tiles {
        let payload = payload(tile);
        bytes.extend_from_slice(&[0xff, 0x90, 0, 10]);
        bytes.extend_from_slice(&u16::try_from(tile).unwrap().to_be_bytes());
        bytes.extend_from_slice(&u32::try_from(14 + payload.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(&[0, 1, 0xff, 0x93]);
        bytes.extend_from_slice(&payload);
    }
    bytes.extend_from_slice(&[0xff, 0xd9]);
    bytes
}

/// The packets of a tile without any coded data, in two layers.
fn empty_packets(components: u16, levels: u8) -> Vec<u8> {
    vec![0; 2 * usize::from(components) * (usize::from(levels) + 1)]
}

/// [`empty_packets`], but the first component's LL sub-band, which has one
/// code-block, receives an HT set in each layer.
fn two_set_packets(components: u16, levels: u8) -> Vec<u8> {
    let tile_data = |input: &[u8]| {
        let parsed = codestream::parse(input).unwrap();
        let start = parsed.tiles[0].payload_offset.unwrap();
        input[start..start + parsed.tiles[0].payload_len.unwrap()].to_vec()
    };
    let both =
        tile_data(&codestream::encode_htj2k_two_layer_empty_second_set_test_fixture().unwrap());
    let samples = (0_u8..64).collect::<Vec<_>>();
    let first = tile_data(
        &codestream::encode_htj2k_grayscale_u8_no_decomp(codestream::GrayscaleU8Encode {
            width: 8,
            height: 8,
            samples: &samples,
            stride_bytes: 8,
        })
        .unwrap(),
    );
    let second = both.strip_prefix(first.as_slice()).unwrap();
    let rest = vec![0; empty_packets(components, levels).len() / 2 - 1];
    [&first, rest.as_slice(), second, &rest].concat()
}

#[track_caller]
fn assert_contradiction<T: core::fmt::Debug>(name: &str, result: Result<T>) {
    assert!(
        matches!(&result, Err(J2kError::InvalidInput { message, .. })
            if message.contains("SINGLEHT")),
        "{name}: {result:?}"
    );
}

#[test]
fn a_contradicted_single_set_declaration_is_refused_outside_the_limits() {
    let last_of = |tiles: u32, components, levels| {
        move |tile| {
            if tile + 1 == tiles {
                two_set_packets(components, levels)
            } else {
                empty_packets(components, levels)
            }
        }
    };
    for (name, input) in [
        (
            "two components",
            declared((32, 32), (32, 32), 2, 2, last_of(1, 2, 2)),
        ),
        (
            "four components",
            declared((32, 32), (32, 32), 4, 2, last_of(1, 4, 2)),
        ),
        (
            "a side of three",
            declared((32, 3), (32, 3), 1, 2, last_of(1, 1, 2)),
        ),
        (
            "the last tile of a large image",
            declared((8192, 256), (32, 32), 1, 2, last_of(2048, 1, 2)),
        ),
        (
            "three levels",
            declared((64, 64), (64, 64), 2, 3, last_of(1, 2, 3)),
        ),
    ] {
        assert_contradiction(name, inspect(&input, &InspectOptions::default()));
        assert_contradiction(name, decode(&input, &component_request()));
        assert_contradiction(name, decode_shape(&input, &component_request()));
        assert_contradiction(
            name,
            decode_partial(&input, &partial_request(ComponentSelection::All)),
        );
        assert_contradiction(
            name,
            SourceDecoder::open(SliceSource::new(&input))
                .and_then(|decoder| decoder.decode(&partial_request(ComponentSelection::All))),
        );
    }
}

/// Inspection stops looking for contradictions where the declared geometry
/// outgrows the codestream. A decode of the contradictory tile finds it.
#[test]
fn a_contradiction_beyond_the_inspection_bound_is_refused_by_the_decode_of_its_tile() {
    // Two rows of tiles, the last column and row of them 32 samples wide.
    let input = |columns: u32| {
        let last = 2 * columns + 1;
        declared(
            (columns * SIDE + 32, SIDE + 32),
            (SIDE, SIDE),
            1,
            2,
            |tile| {
                if tile == last {
                    two_set_packets(1, 2)
                } else {
                    empty_packets(1, 2)
                }
            },
        )
    };
    assert_contradiction("four tiles", inspect(&input(1), &InspectOptions::default()));
    let input = input(20);
    let metadata = inspect(&input, &InspectOptions::default()).unwrap();
    assert_eq!(metadata.support, SupportStatus::Supported);
    let region = |x, y| PartialDecodeOptions {
        region: Some(Region {
            x,
            y,
            width: 32,
            height: 32,
        }),
        ..partial_request(ComponentSelection::All)
    };
    assert_contradiction(
        "last tile",
        decode_partial(&input, &region(20 * SIDE, SIDE)),
    );
    // Every coefficient of an empty tile is zero, which is mid-grey.
    let first = decode_partial(&input, &region(0, 0)).unwrap();
    assert_eq!(planes_of(&first), [vec![128; 32 * 32]]);
}

/// Inspection does not read the packets of an HTJ2K codestream with a DFS or
/// ADS marker segment. A decode of the contradictory tile finds it.
#[test]
fn a_contradiction_beside_an_arbitrary_decomposition_is_refused_by_the_decode() {
    // Two levels, the first split across. A tile's ADS then splits the high
    // part both ways, for eight sub-bands in place of five.
    let input = |contradictory: bool, ads: bool| {
        let mut input = declared((32, 32), (32, 32), 2, 2, |_| {
            if contradictory {
                two_set_packets(2, 2)
            } else {
                empty_packets(2, 2)
            }
        });
        let at = |input: &[u8], code: u8| {
            input
                .windows(2)
                .position(|marker| marker == [0xff, code])
                .unwrap()
        };
        input[6..8].copy_from_slice(&0xc020_u16.to_be_bytes());
        let cod = at(&input, 0x52);
        let sot = at(&input, 0x90);
        input[cod + 9] = 0x81;
        if ads {
            // Ccap^15 declares tile headers that differ from the main one.
            let cap = at(&input, 0x50);
            input[cap + 8] |= 0x08;
            let mut tile = vec![0xff, 0x73, 0, 7, 2, 2, 0x90, 1, 0x40];
            tile.extend_from_slice(&input[cod..cod + 14]);
            tile[9 + 9] = 0x82;
            let length = u32::from_be_bytes(input[sot + 6..sot + 10].try_into().unwrap());
            let length = length + tile.len() as u32;
            input[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
            input.splice(sot + 12..sot + 12, tile);
        }
        let qcd = at(&input, 0x5c);
        let steps = if ads { 8 } else { 5 };
        let mut main = vec![0xff, 0x5c, 0, 3 + 2 * steps, 0x42];
        main.extend_from_slice(&[12 << 3, 0].repeat(usize::from(steps)));
        main.extend_from_slice(&[0xff, 0x72, 0, 5, 1, 2, 0x90]);
        input.splice(qcd..qcd + 7, main);
        input
    };
    let partial = partial_request(ComponentSelection::All);
    for ads in [false, true] {
        let plain = decode(&input(false, ads), &component_request()).unwrap();
        assert_eq!(planes_of(&plain), [vec![128; 32 * 32], vec![128; 32 * 32]]);
        let input = input(true, ads);
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        assert_contradiction("whole", decode(&input, &component_request()));
        assert_contradiction("partial", decode_partial(&input, &partial));
        assert_contradiction(
            "source",
            SourceDecoder::open(SliceSource::new(&input))
                .and_then(|decoder| decoder.decode(&partial)),
        );
    }
    // The segment means nothing to a codestream of Part 1.
    let mut input = declared((32, 32), (32, 32), 2, 2, |_| two_set_packets(2, 2));
    let sot = input
        .windows(2)
        .position(|marker| marker == [0xff, 0x90])
        .unwrap();
    input.splice(sot..sot, [0xff, 0x72, 0, 5, 1, 2, 0x90]);
    assert_contradiction("unused", inspect(&input, &InspectOptions::default()));
}

/// Headers of a few kilobytes that declare gigabytes of packet state. Every
/// packet is present and empty, so nothing but the bounds stops them.
#[test]
fn packet_state_is_bounded_before_allocation() {
    for levels in [2, 3] {
        // One tile declares 4.3 billion code-blocks.
        let components = 16_384;
        let input = declared((SIDE, SIDE), (SIDE, SIDE), components, levels, |_| {
            empty_packets(components, levels)
        });
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported, "{levels}");
        let request = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 2 },
            ..partial_request(ComponentSelection::Indices(vec![1]))
        };
        let refused = |result: Result<Image>| {
            assert!(
                matches!(&result, Err(J2kError::Unsupported { detail, .. })
                    if detail.contains("packet state")),
                "{levels}: {result:?}"
            );
        };
        refused(decode_partial(&input, &request));
        refused(
            SourceDecoder::open(SliceSource::new(&input))
                .and_then(|decoder| decoder.decode(&request)),
        );

        // Each of 65 025 tiles declares 260 000 code-blocks in 14 bytes and
        // its packets. One tile decodes.
        let input = declared((255 * SIDE, 255 * SIDE), (SIDE, SIDE), 1, levels, |_| {
            empty_packets(1, levels)
        });
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported, "{levels}");
        let request = PartialDecodeOptions {
            region: Some(Region {
                x: 100 * SIDE + 5,
                y: 100 * SIDE + 9,
                width: 20,
                height: 10,
            }),
            ..partial_request(ComponentSelection::All)
        };
        let window = decode_partial(&input, &request).unwrap();
        assert_eq!(planes_of(&window), [vec![128; 200]], "{levels}");
        let whole = decode(&input, &component_request());
        assert!(
            matches!(
                whole,
                Err(J2kError::Unsupported { .. } | J2kError::LimitExceeded { .. })
            ),
            "{levels}: {whole:?}"
        );
    }
}

/// The codestreams of one file share the bound of [`inspect`] on packet state.
/// Each of these declares 2.4 million code-blocks in few bytes, so that the
/// packets of few are walked.
#[test]
fn the_codestreams_of_a_file_share_the_bound_on_packet_state() {
    const LARGE: u32 = 3 * SIDE;
    let codestream = declared((LARGE, LARGE), (LARGE, LARGE), 1, 2, |_| {
        empty_packets(1, 2)
    });
    let boxed = |box_type: &[u8; 4], contents: &[u8]| {
        let length = (contents.len() as u32 + 8).to_be_bytes();
        [&length[..], box_type, contents].concat()
    };
    let header = [
        &LARGE.to_be_bytes()[..],
        &LARGE.to_be_bytes(),
        &[0, 1, 7, 7, 0, 0],
    ]
    .concat();
    let header = [
        boxed(b"ihdr", &header),
        boxed(b"colr", &[1, 0, 0, 0, 0, 0, 17]),
    ];
    let file = |codestreams| {
        [
            boxed(b"jP  ", b"\r\n\x87\n"),
            boxed(b"ftyp", b"jph \0\0\0\0jph "),
            boxed(b"jp2h", &header.concat()),
            boxed(b"jp2c", &codestream).repeat(codestreams),
        ]
        .concat()
    };
    let support = |codestreams| {
        inspect(&file(codestreams), &InspectOptions::default())
            .unwrap()
            .support
    };
    assert_eq!(support(1), SupportStatus::Supported);
    assert!(matches!(
        support(5000),
        SupportStatus::Unsupported {
            feature: UnsupportedFeature::ContainerBox,
            ..
        }
    ));
}
