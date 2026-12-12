// SPDX-License-Identifier: Apache-2.0
//! Tiled codestreams with PLT segments decode exactly as the same
//! codestreams without them. A PLT series that does
//! not describe its tile-part's packets is refused.

use emuella_j2k::{
    ImageData, ImageViewMut, Part1ComponentDecodeRequest, Part1DecodeWorkspace,
    Part1ExecutionOptions, PartialDecodeOptions, PlaneMut, PreparedPart1Decode, Region,
    SliceSource, TileRegionRequest, TileSelection, decode_partial, decode_partial_info,
    execute_prepared_part1_decode, prepare_part1_decode, prepare_part1_decode_from_source,
};
use emuella_j2k_codestream::{
    GrayscaleU8Encode, Marker, TileRect, TileSize, encode_grayscale_u8_two_decomp_multitile, parse,
    parse_default_precinct_lrcp_packets,
};

const WIDTH: u32 = 131;
const HEIGHT: u32 = 99;
const TILE_WIDTH: u32 = 64;
const TILE_HEIGHT: u32 = 48;

fn samples() -> Vec<u8> {
    (0..WIDTH * HEIGHT)
        .map(|i| ((i * 37 + i / WIDTH * 19 + 11) % 251) as u8)
        .collect()
}

/// The route's profile: grey, 8 bits, two levels, tiles of 64 by 48, one LRCP
/// layer and default precincts, from the project's own encoder.
fn without_plt() -> Vec<u8> {
    let samples = samples();
    encode_grayscale_u8_two_decomp_multitile(
        GrayscaleU8Encode {
            width: WIDTH,
            height: HEIGHT,
            samples: &samples,
            stride_bytes: WIDTH as usize,
        },
        TileSize {
            width: TILE_WIDTH,
            height: TILE_HEIGHT,
        },
    )
    .unwrap()
}

fn tile_rect(tile_index: u16) -> TileRect {
    let tiles_x = WIDTH.div_ceil(TILE_WIDTH);
    let tile_x = u32::from(tile_index) % tiles_x;
    let tile_y = u32::from(tile_index) / tiles_x;
    let x = tile_x * TILE_WIDTH;
    let y = tile_y * TILE_HEIGHT;
    TileRect {
        tile_index,
        tile_x,
        tile_y,
        x,
        y,
        width: TILE_WIDTH.min(WIDTH - x),
        height: TILE_HEIGHT.min(HEIGHT - y),
    }
}

/// Each tile's packet lengths, in codestream order. With one layer, one
/// component and one precinct per resolution, packet `r` ends where the last
/// code-block body of resolution `r` ends.
fn packet_lengths(codestream: &[u8]) -> Vec<Vec<usize>> {
    let parsed = parse(codestream).unwrap();
    parsed
        .tiles
        .iter()
        .map(|tile| {
            let start = tile.payload_offset.unwrap();
            let payload = &codestream[start..start + tile.payload_len.unwrap()];
            let contributions = parse_default_precinct_lrcp_packets(
                codestream,
                &parsed,
                tile_rect(tile.tile_index),
                payload,
            )
            .unwrap();
            let mut ends = [0_usize; 3];
            for contribution in &contributions {
                let end = if contribution.segment_ranges.is_empty() {
                    contribution.payload_offset + contribution.codeword_len
                } else {
                    contribution
                        .segment_ranges
                        .iter()
                        .map(|range| range.payload_offset + range.codeword_len)
                        .max()
                        .unwrap()
                };
                let resolution = usize::from(contribution.resolution);
                ends[resolution] = ends[resolution].max(end);
            }
            assert!(ends.windows(2).all(|pair| pair[0] < pair[1]), "{ends:?}");
            assert_eq!(ends[2], payload.len(), "packets must span the payload");
            let mut previous = 0;
            ends.iter()
                .map(|&end| {
                    let length = end - previous;
                    previous = end;
                    length
                })
                .collect()
        })
        .collect()
}

/// Packet lengths, seven bits a byte, most significant group first.
fn encoded(lengths: &[usize]) -> Vec<u8> {
    let mut out = Vec::new();
    for &length in lengths {
        let mut groups = vec![(length & 0x7f) as u8];
        let mut rest = length >> 7;
        while rest > 0 {
            groups.push((rest & 0x7f) as u8 | 0x80);
            rest >>= 7;
        }
        out.extend(groups.iter().rev());
    }
    out
}

/// Insert one PLT segment before each tile-part's SOD, adjusting its Psot.
fn with_plt(codestream: &[u8], lengths: &[Vec<usize>]) -> Vec<u8> {
    let parsed = parse(codestream).unwrap();
    let sots = parsed
        .markers
        .iter()
        .filter(|segment| segment.marker == Marker::Sot)
        .map(|segment| segment.offset)
        .collect::<Vec<_>>();
    assert_eq!(sots.len(), parsed.tiles.len());
    let mut out = codestream.to_vec();
    for ((tile, sot), lengths) in parsed.tiles.iter().zip(&sots).zip(lengths).rev() {
        let body = encoded(lengths);
        let segment_len = u16::try_from(3 + body.len()).unwrap();
        let mut segment = vec![0xff, 0x58];
        segment.extend(segment_len.to_be_bytes());
        segment.push(0); // Zplt: the first PLT of this tile-part.
        segment.extend(body);
        let sod = tile.payload_offset.unwrap() - 2;
        assert_eq!(out[sod..sod + 2], [0xff, 0x93]);
        let psot = u32::from_be_bytes(out[sot + 6..sot + 10].try_into().unwrap());
        let grown = psot + u32::try_from(segment.len()).unwrap();
        out[sot + 6..sot + 10].copy_from_slice(&grown.to_be_bytes());
        out.splice(sod..sod, segment);
    }
    out
}

fn planes(input: &[u8], options: &PartialDecodeOptions) -> Vec<Vec<u8>> {
    match decode_partial(input, options).unwrap().data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(samples) => vec![samples],
    }
}

/// The prepared route, from bytes and from a positioned source, over `region`.
fn prepared(input: &[u8], region: Region) -> (Vec<u8>, Vec<u8>) {
    let execute = |prepared: &PreparedPart1Decode<'_>| {
        let info = prepared.info().clone();
        let component = &prepared.component_info()[0];
        let stride = component.width as usize;
        let mut samples = vec![0_u8; stride * component.height as usize];
        {
            let plane = PlaneMut::new(
                &mut samples,
                component.width,
                component.height,
                stride,
                component.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            execute_prepared_part1_decode(
                prepared,
                &mut target,
                &mut Part1DecodeWorkspace::new(),
                &Part1ExecutionOptions::default(),
            )
            .unwrap();
        }
        samples
    };
    let mut options = PartialDecodeOptions::default();
    options.region = Some(region);
    let from_bytes = execute(&prepare_part1_decode(input, &options).unwrap());
    let source = SliceSource::new(input);
    let from_source = execute(
        &prepare_part1_decode_from_source(
            &source,
            Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: TileRegionRequest {
                    x: region.x,
                    y: region.y,
                    width: region.width,
                    height: region.height,
                },
                discard_levels: 0,
                max_layers: Some(1),
            },
        )
        .unwrap(),
    );
    (from_bytes, from_source)
}

#[test]
fn plt_leaves_tiled_partial_decodes_unchanged() {
    let without = without_plt();
    let with = with_plt(&without, &packet_lengths(&without));
    let tile_count = (WIDTH.div_ceil(TILE_WIDTH) * HEIGHT.div_ceil(TILE_HEIGHT)) as usize;
    assert_eq!(
        parse(&with)
            .unwrap()
            .markers
            .iter()
            .filter(|segment| segment.marker == Marker::Plt)
            .count(),
        tile_count
    );
    let all = samples();
    for region in [
        Region {
            x: 37,
            y: 21,
            width: 60,
            height: 50,
        },
        Region {
            x: 0,
            y: 0,
            width: WIDTH,
            height: HEIGHT,
        },
        Region {
            x: 120,
            y: 90,
            width: 11,
            height: 9,
        },
    ] {
        let mut options = PartialDecodeOptions::default();
        options.region = Some(region);
        let expected = planes(&without, &options);
        assert_eq!(planes(&with, &options), expected, "{region:?}");
        // Lossless: the region of the input.
        let crop = (region.y..region.y + region.height)
            .flat_map(|y| {
                let row = (y * WIDTH) as usize;
                all[row + region.x as usize..row + (region.x + region.width) as usize]
                    .iter()
                    .copied()
            })
            .collect::<Vec<_>>();
        assert_eq!(expected[0], crop, "{region:?}");
        assert_eq!(
            decode_partial_info(&with, &options).unwrap(),
            decode_partial_info(&without, &options).unwrap()
        );
        let (from_bytes, from_source) = prepared(&with, region);
        assert_eq!(from_bytes, crop, "{region:?}");
        assert_eq!(from_source, crop, "{region:?}");
    }
    let mut tile = PartialDecodeOptions::default();
    tile.tile = Some(TileSelection {
        tile_x: 1,
        tile_y: 1,
    });
    assert_eq!(planes(&with, &tile), planes(&without, &tile));
}

#[test]
fn a_plt_that_does_not_fit_its_packets_is_refused() {
    let without = without_plt();
    let lengths = packet_lengths(&without);
    let mut options = PartialDecodeOptions::default();
    options.region = Some(Region {
        x: 0,
        y: 0,
        width: WIDTH,
        height: HEIGHT,
    });
    // In the last tile: lengths that stop short of the payload, and lengths
    // that sum to it but split the packets elsewhere.
    let last = lengths.len() - 1;
    let mut short = lengths.clone();
    short[last][0] -= 1;
    let mut moved = lengths.clone();
    moved[last][0] += 1;
    moved[last][1] -= 1;
    for changed in [short, moved] {
        let damaged = with_plt(&without, &changed);
        assert!(
            decode_partial(&damaged, &options).is_err(),
            "{:?}",
            changed[last]
        );
        // A prepared item reads packets when it executes: it is refused
        // there if not before.
        if let Ok(prepared) = prepare_part1_decode(&damaged, &options) {
            let info = prepared.info().clone();
            let component = &prepared.component_info()[0];
            let stride = component.width as usize;
            let mut samples = vec![0xa5_u8; stride * component.height as usize];
            {
                let mut planes = [PlaneMut::new(
                    &mut samples,
                    component.width,
                    component.height,
                    stride,
                    component.sample_format,
                )
                .unwrap()];
                assert!(
                    execute_prepared_part1_decode(
                        &prepared,
                        &mut ImageViewMut::Planar {
                            info: &info,
                            planes: &mut planes,
                        },
                        &mut Part1DecodeWorkspace::new(),
                        &Part1ExecutionOptions::default(),
                    )
                    .is_err(),
                    "{:?}",
                    changed[last]
                );
            }
            assert!(samples.iter().all(|&sample| sample == 0xa5));
        }
    }
}
