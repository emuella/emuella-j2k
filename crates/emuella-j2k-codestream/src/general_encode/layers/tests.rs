//! Layer tests: orders and fields worked out by hand from Annexes A and B, and
//! what the decoder's packet parser finds of layers cut at random. Decoded
//! images are in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;

use super::super::{
    Execution, GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeComponent,
    GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodeTileParts, GeneralEncodeVolume, MAX_PACKETS, Schedules,
    check_grid, encode, encode_layers_into, encode_with_markers, plan_packets, requirements,
};
use super::*;
use crate::PacketByteSource;
use crate::ProgressionOrder;

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

fn layered(passes: &[u8]) -> GeneralEncodeMarkers<'_> {
    GeneralEncodeMarkers::default().with_quality_layers(GeneralEncodeLayers::Passes(passes))
}

fn refusal(options: &GeneralEncodeOptions, passes: &[u8]) -> Option<(&'static str, Option<u16>)> {
    let components = [GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    match encode_with_markers(&image, options, &layered(passes)) {
        Ok(_) => None,
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component,
            ..
        }) => Some((parameter, component)),
        Err(error) => panic!("{error:?}"),
    }
}

#[test]
fn layers_outside_part_1_are_refused() {
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let refused = Some(("quality_layers", None));
    assert_eq!(refusal(&options, &[]), refused);
    assert_eq!(refusal(&options, &vec![0; 65_536]), refused);
    assert_eq!(refusal(&options, &vec![0; 65_535]), None);
    assert_eq!(refusal(&options, &[3, 2]), refused);
    assert_eq!(refusal(&options, &[0, 2, 2, 255]), None);
    for coder in [
        GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
        GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement),
    ] {
        let options = options.with_block_coder(coder);
        assert_eq!(refusal(&options, &[255]), Some(("quality_layers", Some(0))));
    }
}

/// 65535 layers of 64 precincts are 2^22 - 64 packets, and 65 precincts are
/// too many.
#[test]
fn packets_are_counted_in_every_layer() {
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(0)
        .with_code_block_exponents(2, 2)
        .with_precinct_exponents([(2, 2); 33]);
    let layers = vec![1; 65_535];
    let needed = |width| {
        let component = GeneralEncodeComponent::new(8, false, &[], 260);
        let components = [component];
        let image = GeneralEncodeImage::new(width, 4, &components);
        requirements(&image, &options, &layered(&layers)).map(|needed| needed.code_blocks)
    };
    assert_eq!(needed(4 * 64), Ok(64));
    assert_eq!(
        needed(4 * 65),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "packets",
            requested: 65 * 65_535,
            limit: MAX_PACKETS,
        })
    );
}

/// Layer, resolution level and component of the packets of two components of
/// one decomposition, each resolution level in one precinct.
fn planned(
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    components: usize,
) -> Vec<(u16, u8, u16)> {
    let components = vec![GeneralEncodeComponent::new(8, false, &[], 8); components];
    let image = GeneralEncodeImage::new(8, 8, &components);
    let layers = markers.quality_layers.checked().unwrap();
    let tile = check_grid(&image, options).unwrap().tiles().next().unwrap();
    let execution = Execution::unlimited();
    let mut schedules =
        Schedules::new(markers, &image, options, layers.count(), &execution).unwrap();
    let schedule = schedules.tile(0).unwrap();
    plan_packets(&image, options, &layers, schedule, tile, &execution)
        .unwrap()
        .iter()
        .map(|packet| (packet.layer, packet.resolution, packet.component))
        .collect()
}

/// The loops of B.12.1 (PDF pages 96 to 98) run by hand over two layers.
#[test]
fn layers_take_their_place_in_every_progression() {
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let markers = layered(&[1, 2]);
    let order = |progression| planned(&options.with_progression(progression), &markers, 2);
    assert_eq!(
        order(ProgressionOrder::Lrcp),
        [
            (0, 0, 0),
            (0, 0, 1),
            (0, 1, 0),
            (0, 1, 1),
            (1, 0, 0),
            (1, 0, 1),
            (1, 1, 0),
            (1, 1, 1),
        ]
    );
    assert_eq!(
        order(ProgressionOrder::Rlcp),
        [
            (0, 0, 0),
            (0, 0, 1),
            (1, 0, 0),
            (1, 0, 1),
            (0, 1, 0),
            (0, 1, 1),
            (1, 1, 0),
            (1, 1, 1),
        ]
    );
    assert_eq!(
        order(ProgressionOrder::Rpcl),
        [
            (0, 0, 0),
            (1, 0, 0),
            (0, 0, 1),
            (1, 0, 1),
            (0, 1, 0),
            (1, 1, 0),
            (0, 1, 1),
            (1, 1, 1),
        ]
    );
    // Every precinct is at the corner of the grid.
    let by_component = [
        (0, 0, 0),
        (1, 0, 0),
        (0, 1, 0),
        (1, 1, 0),
        (0, 0, 1),
        (1, 0, 1),
        (0, 1, 1),
        (1, 1, 1),
    ];
    assert_eq!(order(ProgressionOrder::Pcrl), by_component);
    assert_eq!(order(ProgressionOrder::Cprl), by_component);
}

/// Three volumes over three layers of one component. The first places layer 0
/// of level 0; the second, what is left of layers 0 and 1; and the last,
/// layer 2 of each level.
#[test]
fn volumes_go_on_from_the_layer_where_others_ended() {
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp)
            .with_resolutions(0, 1)
            .with_end_layer(1),
        GeneralEncodeVolume::new(ProgressionOrder::Lrcp).with_end_layer(2),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl),
    ];
    let markers = layered(&[1, 2, 3]).with_progression_volumes(&volumes);
    assert_eq!(
        planned(&options, &markers, 1),
        [
            (0, 0, 0),
            (0, 1, 0),
            (1, 0, 0),
            (1, 1, 0),
            (2, 0, 0),
            (2, 1, 0),
        ]
    );

    let samples = [7; 64];
    let components = [GeneralEncodeComponent::new(8, false, &samples, 8)];
    let image = GeneralEncodeImage::new(8, 8, &components);
    let codestream = encode_with_markers(&image, &options, &markers).unwrap();
    let marker = |code: u8| {
        let place = codestream.windows(2).position(|pair| pair == [0xff, code]);
        &codestream[place.unwrap() + 2..]
    };
    // SGcod: LRCP, three layers and no component transform (Table A.14, PDF
    // page 48).
    assert_eq!(marker(0x52)[3..7], [0, 0, 3, 0]);
    // First level and component, end of the layers, of the levels and of the
    // components, and progression, for each volume (Table A.32, PDF page 55).
    #[rustfmt::skip]
    assert_eq!(marker(0x5f)[..23], [
        0, 23,
        0, 0, 0, 1, 1, 1, 1,
        0, 0, 0, 2, 33, 1, 0,
        0, 0, 0, 3, 33, 1, 4,
    ]);

    // Two volumes leave layer 2 out.
    let short = markers.with_progression_volumes(&volumes[..2]);
    assert!(matches!(
        encode_with_markers(&image, &options, &short),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "volumes",
            component: Some(0),
            ..
        })
    ));
    let none = [volumes[0].with_end_layer(0)];
    assert!(matches!(
        encode_with_markers(&image, &options, &markers.with_progression_volumes(&none)),
        Err(GeneralEncodeError::InvalidParameter {
            parameter: "volume",
            ..
        })
    ));
}

/// Passes that differ from block to block in where they start, how many a
/// layer adds and which layers add none.
fn uneven(block: &CodedBlock, layer: u16) -> u8 {
    uneven_passes(block.length as usize, block.passes, layer)
}

fn uneven_passes(length: usize, passes: u8, layer: u16) -> u8 {
    let seed = length * 31 + usize::from(passes);
    let layer = usize::from(layer) / (1 + seed % 2) * (1 + seed % 2);
    let step = 1 + seed / 2 % 6;
    let layers = (layer + 1).saturating_sub(seed / 12 % 5);
    (step * layers).min(255) as u8
}

type Block = (crate::PacketCodeBlockContribution, Vec<u8>);

/// The code-blocks that the first `layers` layers of a one-tile codestream
/// hold, by the decoder's packet parser.
fn parsed(codestream: &[u8], layers: u16) -> Vec<Block> {
    let parsed = crate::parse(codestream).unwrap();
    let scope = crate::CodestreamPacketScope::new(codestream, &parsed, None);
    let [tile] = crate::tile_rects(&parsed).unwrap()[..] else {
        panic!("one tile was coded");
    };
    let payload = scope.tile_payload_spans(tile).unwrap();
    let packets = crate::parse_default_precinct_packets_in_scope(
        &scope,
        tile,
        &payload,
        Some(layers),
        None,
        None,
        crate::PacketOrganisationConfig::GENERAL_PART1,
        crate::HtCodingSetRetention::Complete,
    )
    .unwrap();
    let mut blocks: Vec<_> = packets
        .contributions
        .into_iter()
        .map(|block| {
            let mut bytes = Vec::new();
            if block.segment_ranges.is_empty() {
                let own = payload.contiguous_slice(block.payload_offset, block.codeword_len);
                bytes.extend(own.unwrap().iter());
            }
            for range in &block.segment_ranges {
                let own = payload.contiguous_slice(range.payload_offset, range.codeword_len);
                bytes.extend(own.unwrap().iter());
            }
            assert_eq!(bytes.len(), block.codeword_len);
            (block, bytes)
        })
        .collect();
    blocks.sort_by_key(|(block, _)| {
        (
            block.component_index,
            block.resolution,
            block.subband_index,
            block.code_block_y,
            block.code_block_x,
        )
    });
    blocks
}

/// Blocks cut unlike one another, in every style and progression, with the
/// layers of a precinct far apart or together. The parser must find in every
/// prefix of the layers the passes that were chosen, and the bytes that one
/// layer has, up to a length that grows with the passes.
#[test]
fn every_block_may_be_cut_alone() {
    const LAYERS: u16 = 12;
    let (width, height) = (45, 38);
    let mut state = 1_u32;
    let samples: Vec<_> = (0..width * height)
        .flat_map(|index| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            // Rows of full noise, of less and less, and of none.
            let row = index / width;
            ((state & 0xfff) >> (row / 3))
                .to_le_bytes()
                .into_iter()
                .take(2)
        })
        .collect();
    let component = GeneralEncodeComponent::new(12, false, &samples, 2 * width as usize);
    let components = [component, component];
    let image = GeneralEncodeImage::new(width, height, &components);
    let mut cuts = 0;
    for style in 0..64_u8 {
        let turn = usize::from(style);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(3, 2 + style % 3)
            .with_code_block_style(GeneralEncodeCodeBlockStyle(style))
            .with_precinct_exponents([(4, 5); 33])
            .with_progression(PROGRESSIONS[turn % 5]);
        let whole = parsed(&encode(&image, &options).unwrap(), 1);
        let layers = Layers::Each {
            passes: uneven,
            count: LAYERS,
        };
        let mut codestream = Vec::new();
        encode_layers_into(
            &image,
            &options,
            &GeneralEncodeMarkers::default(),
            Ok(layers),
            &GeneralEncodeControl::default(),
            &mut codestream,
        )
        .unwrap();
        for count in 1..=LAYERS {
            let mut blocks = parsed(&codestream, count).into_iter().peekable();
            for (block, bytes) in &whole {
                let all = block.coding_passes as u8;
                let passes = uneven_passes(bytes.len(), all, count - 1).min(all);
                let place = |block: &crate::PacketCodeBlockContribution| {
                    (block.component_index, block.subband_index, block.x, block.y)
                };
                let own = blocks.next_if(|(own, _)| {
                    own.resolution == block.resolution && place(own) == place(block)
                });
                let Some((own, held)) = own else {
                    assert_eq!(passes, 0);
                    continue;
                };
                assert_eq!(own.coding_passes, passes.into());
                assert_eq!(
                    own.missing_most_significant_bitplanes,
                    block.missing_most_significant_bitplanes
                );
                // Terminated segments keep their bytes and any other is cut
                // short, so the bytes held are the first of the whole.
                assert_eq!(held[..], bytes[..held.len()]);
                if passes == all {
                    assert_eq!(held.len(), bytes.len());
                } else {
                    cuts += 1;
                }
            }
            assert_eq!(blocks.next().map(|(block, _)| block), None);
        }
    }
    assert!(cuts > 10_000, "{cuts}");
}

/// A block whose lower bit-planes the last layer leaves out is written as the
/// block without them is, with the termination of its style. Without a wavelet
/// transform the samples are the block's coefficients.
#[test]
fn a_block_cut_for_good_ends_as_a_whole_one_does() {
    const SIDE: u32 = 24;
    let samples: Vec<_> = (0..SIDE * SIDE)
        .map(|index| (index.wrapping_mul(0x9e37_79b9) >> 20) as i16 - 0x800)
        .map(|sample| sample.max(-0x7ff))
        .collect();
    let encode_layers = |style, passes: &[u8], below: u8| {
        let bytes: Vec<_> = samples
            .iter()
            .map(|sample| sample.signum() * ((sample.unsigned_abs() >> below) as i16))
            .flat_map(i16::to_le_bytes)
            .collect();
        let components = [GeneralEncodeComponent::new(
            12,
            true,
            &bytes,
            2 * SIDE as usize,
        )];
        let image = GeneralEncodeImage::new(SIDE, SIDE, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(0)
            .with_code_block_style(GeneralEncodeCodeBlockStyle(style));
        let codestream = encode_with_markers(&image, &options, &layered(passes)).unwrap();
        let mut blocks = parsed(&codestream, passes.len() as u16);
        assert_eq!(blocks.len(), 1);
        let (block, bytes) = blocks.remove(0);
        (block.coding_passes, bytes)
    };
    for style in 0..64 {
        for below in 0..11 {
            let kept = 31 - 3 * below;
            let whole = encode_layers(style, &[255], below);
            assert_eq!(whole.0, kept.into());
            for passes in [&[kept][..], &[kept / 2, kept], &[0, kept - 1, kept]] {
                assert_eq!(encode_layers(style, passes, 0), whole, "{style} {passes:?}");
            }
        }
    }
}

/// Tile-parts divide where the resolution level or component changes, which
/// layers bring about again and again.
#[test]
fn layers_add_tile_parts() {
    let samples = [9; 64];
    let components = [GeneralEncodeComponent::new(8, false, &samples, 8)];
    let image = GeneralEncodeImage::new(8, 8, &components);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_tile_parts(GeneralEncodeTileParts::ByResolution);
    let tile_parts = |progression, passes| {
        let options = options.with_progression(progression);
        encode_with_markers(&image, &options, &layered(passes)).map(|codestream| {
            let marker = |pair: &&[u8]| **pair == [0xff, 0x90];
            codestream.windows(2).filter(marker).count()
        })
    };
    assert_eq!(tile_parts(ProgressionOrder::Lrcp, &[1, 2, 3]), Ok(9));
    assert_eq!(tile_parts(ProgressionOrder::Rlcp, &[1, 2, 3]), Ok(3));
    assert_eq!(
        tile_parts(ProgressionOrder::Lrcp, &[1; 86]),
        Err(GeneralEncodeError::LimitExceeded {
            resource: "tile-parts",
            requested: 258,
            limit: 255,
        })
    );
}
