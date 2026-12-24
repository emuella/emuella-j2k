//! Tests of the HT sets that layers choose from: slopes, packet headers and
//! errors worked out by hand from Part 15 B.1 to B.3 and Annex B of Part 1.
//! Decoded images are in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;

use super::super::layers::{Layers, Targets};
use super::super::packet::{PrecinctBand, PrecinctHeaders};
use super::super::rate::tests::{CODERS, with_encoder, with_turn};
use super::super::rate::{self, code_tiles, slope_level};
use super::super::{
    Encoder, GeneralEncodeLayers, GeneralEncodeMarkers, Store, encode_with_markers,
};
use super::*;

/// The passes of sets of so many bytes and errors, below `unsent`, with one
/// zero bit-plane above the first.
fn passes(unsent: f32, points: &[(u32, f32)]) -> Vec<RatedPass> {
    (0..)
        .zip(points)
        .map(|(number, &(length, error))| {
            let pass = SetPass {
                length,
                error,
                unsent,
                zero_planes: 1 + number / 3,
                of_region: None,
            };
            RatedPass::new(Cut::HighThroughput(pass), [0.0; 2])
        })
        .collect()
}

fn unassigned(count: usize) -> Vec<Segment> {
    (0..count)
        .map(|number| Segment {
            length: 0,
            passes: 1,
            terminated: number % SET != 1,
            layer: NO_LAYER,
        })
        .collect()
}

/// A set of 10, 10 and 10 bytes that leave 600, 500 and 300 of an error of
/// 1000, and one of 40 bytes that leaves 200.
#[test]
fn a_set_is_worth_what_it_saves_after_the_layer_before() {
    let mut passes = passes(
        1000.0,
        &[(10, 600.0), (10, 500.0), (10, 300.0), (40, 200.0)],
    );
    let mut slopes = |held: usize| {
        let mut segments = unassigned(4);
        segments[..held].iter_mut().for_each(|pass| pass.layer = 0);
        rate(&segments, &mut passes, &mut Slopes::default());
        passes[held..]
            .iter()
            .map(|pass| pass.slope)
            .collect::<Vec<_>>()
    };
    let levels = |slopes: &[f64]| -> Vec<_> { slopes.iter().copied().map(slope_level).collect() };
    // From nothing, the second set adds 10 bytes to the first.
    assert_eq!(slopes(0), levels(&[40.0, 15.0, 15.0, 10.0]));
    // From the first pass, those of its set cost what they add, and the other
    // set costs all of its bytes: 300 less in 20, and 100 less in 20 more.
    assert_eq!(slopes(1), levels(&[15.0, 15.0, 5.0]));
    // 100 less in 40.
    assert_eq!(slopes(3), levels(&[2.5]));
    assert_eq!(slopes(4), []);
}

/// A finer set that is no better than a longer one before it takes its place,
/// and one that is no better than a shorter one is worth nothing.
#[test]
fn sets_that_save_nothing_are_passed_by() {
    let points = [
        (10, 4.0),
        (0, 4.0),
        (0, 4.0),
        (30, 2.0),
        (0, 2.0),
        (0, 2.0),
        (25, 2.0),
    ];
    let slopes = |points: &[(u32, f32)]| {
        let mut passes = passes(24.0, points);
        rate(
            &unassigned(points.len()),
            &mut passes,
            &mut Slopes::default(),
        );
        passes.iter().map(|pass| pass.slope).collect::<Vec<_>>()
    };
    let [first, second] = [2.0, 2.0 / 15.0].map(slope_level);
    let hull = [first, second, second, second, second, second, second];
    assert_eq!(slopes(&points), hull);
    let points = [(10, 4.0), (0, 4.0), (0, 4.0), (30, 4.0)];
    assert_eq!(slopes(&points), [first, 0, 0, 0]);
}

/// The passes, by slopes that fall by one a layer, of a block of four sets.
struct Case {
    block: CodedBlock,
    segments: Vec<Segment>,
    passes: Vec<RatedPass>,
}

/// Sets of 5 + 1 + 1, 6 + 1 + 1, 9 + 2 + 3 and 20 bytes. A layer has every
/// pass up to the one that it is given with.
fn case(ends: &[(u16, usize)]) -> Case {
    let lengths = [5, 1, 1, 6, 1, 1, 9, 2, 3, 20];
    let mut passes = passes(0.0, &lengths.map(|length| (length, 0.0)));
    let mut segments = unassigned(passes.len());
    let mut block = CodedBlock {
        offset: 0,
        length: lengths.iter().sum(),
        first_segment: 0,
        segments: 10,
        passes: 10,
        zero_planes: 1,
        told_apart: false,
    };
    for &(layer, end) in ends {
        for (number, pass) in passes.iter_mut().enumerate() {
            pass.slope = if number < end { 2 } else { 1 };
        }
        assign(&mut block, &mut segments, &passes, layer, |slope| slope > 1);
    }
    Case {
        block,
        segments,
        passes,
    }
}

fn headers(case: &Case, count: u16) -> Vec<Vec<u8>> {
    let band = PrecinctBand {
        columns: 1,
        blocks: core::slice::from_ref(&case.block),
    };
    let targets = vec![0; count.into()];
    let layers = Layers::Rated {
        targets: Targets::Bytes(&targets),
        count,
    };
    let mut headers = PrecinctHeaders::new(&[band], &case.segments, &layers).unwrap();
    let execution = Execution::unlimited();
    (0..count)
        .map(|layer| {
            let mut output = Store::new(&execution);
            headers.write(layer, &mut output).unwrap();
            output.to_vec()
        })
        .collect()
}

/// Four layers with nothing, the cleanup pass of the third set, its
/// significance propagation pass and the fourth set, by hand from B.10:
///
/// - Layer 0: `0`.
/// - Layer 1: `1`. Not in layer 0 but in layer 1, `01`; one zero bit-plane,
///   `01`, as packets before might have told; seven passes `111100001`, of
///   which six are placeholders for the first two sets. The seven share a
///   codeword segment, whose 9 bytes take 3 + 2 bits, `0` `01001`.
/// - Layer 2: `1` `1`; one pass `0`; 2 bytes `0` `010`.
/// - Layer 3: `1` `1`; two passes `10`, the magnitude refinement pass of no
///   bytes that ends the third set and the cleanup pass of the fourth;
///   `110` `00000` `10100`.
#[test]
fn a_block_first_in_a_later_layer_has_placeholder_passes() {
    let case = case(&[(0, 0), (1, 7), (2, 8), (3, 10)]);
    assert_eq!(
        headers(&case, 4),
        [
            vec![0],
            vec![0b1010_1111, 0b1000_0100, 0b1001_0000],
            vec![0b1100_0100],
            vec![0b1110_1100, 0b0000_1010, 0],
        ]
    );
}

/// Two layers with the third set and the fourth. The first counts the bit-
/// planes of the sets before as zero bit-planes and has no trace of these:
///
/// - Layer 0: `1`; inclusion `1`; three zero bit-planes `0001`; three passes
///   `1100`; 9 bytes, and 5 of two passes, `10` `1001` `00101`.
/// - Layer 1: `1` `1`; one pass `0`; 20 bytes `10` `10100`.
#[test]
fn a_block_in_the_first_layer_counts_skipped_sets_as_zero_bit_planes() {
    let case = case(&[(0, 9), (1, 10)]);
    assert_eq!(
        headers(&case, 2),
        [
            vec![0b1100_0111, 0b0010_1001, 0b0010_1000],
            vec![0b1101_0101, 0],
        ]
    );
}

/// A layer that is given anew has nothing left of what it was given before.
#[test]
fn a_layer_may_be_given_again() {
    let again = case(&[(0, 9), (1, 10), (0, 0), (1, 7), (2, 10), (2, 8), (3, 10)]);
    let once = case(&[(0, 0), (1, 7), (2, 8), (3, 10)]);
    assert_eq!(headers(&again, 4), headers(&once, 4));
}

/// The bytes that no layer has go, wherever they are.
#[test]
fn chosen_bytes_are_moved_together() {
    let mut case = case(&[(0, 4), (1, 8), (2, 10)]);
    let execution = Execution::unlimited();
    let mut tile = CodedTile::new(&execution, Detail::Cuts);
    let data: Vec<u8> = (0..60).collect();
    case.block.offset = 7;
    tile.data.append(&data).unwrap();
    tile.segments.append(&case.segments).unwrap();
    tile.cuts.append(&case.passes).unwrap();
    tile.blocks.append(&[case.block]).unwrap();
    let mut tiles = [tile];
    close_up(&execution, &mut tiles).unwrap();
    let block = &tiles[0].blocks[0];
    // Of 7, 8, 14 and 20 bytes from 7 on: 6 after 7, 11 after 15 and 20 after
    // 29.
    let expected: Vec<u8> = (14..20).chain(22..33).chain(36..56).collect();
    assert_eq!(block.length as usize, expected.len());
    assert_eq!(tiles[0].data[7..][..expected.len()], expected);
    assert_eq!(tiles[0].data[..7], data[..7]);
}

/// Coefficients 5, 1, 0 and -2 in a row, reversible, with their squared
/// errors by hand:
///
/// - No pass: 25 + 1 + 0 + 4.
/// - Bit-plane 2 and up: 5 is from 4 to 7 and decodes to 6, 1 + 1 + 4. The
///   significance propagation pass for bit-plane 1 looks for the 2, but it has
///   no significant neighbour. The magnitude refinement pass finds 5 to be 4 or
///   5, which it is by our reckoning in half steps, 0 + 1 + 4.
/// - Bit-plane 1 and up: 2 is 2 or 3 and decodes to 3, 0 + 1 + 1. The
///   significance propagation pass reaches the 1, beside the 5, and the
///   magnitude refinement pass settles the 2.
/// - Bit-plane 0 and up: nothing.
#[test]
fn a_set_leaves_the_error_of_its_bit_planes() {
    let execution = Execution::unlimited();
    let mut coded = CodedTile::new(&execution, Detail::CutsAndErrors);
    coded.blocks.room(1).unwrap();
    let block = Coefficients {
        values: &[5, 1, 0, -2],
        stride: 4,
        width: 4,
        height: 1,
        bitplanes: 8,
        refined: true,
        vertically_causal: false,
        trellis: None,
    };
    let weight = Weight::unit(true);
    let (mut shifted, mut slopes) = Default::default();
    code(&block, weight, &mut shifted, &mut slopes, &mut coded).unwrap();
    // Weights are those of a quarter.
    let errors: Vec<_> = coded.errors.iter().map(|error| error / 4.0).collect();
    assert_eq!(errors, [30.0, 6.0, 6.0, 5.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(coded.blocks[0].zero_planes, 5);
    assert_eq!(coded.blocks[0].segments, 9);
}

/// A reader finds in each prefix of the layers what it finds in a codestream
/// of one layer whose code-blocks have one HT set each, that which the prefix
/// ended with, and so what readers that take no more than one set also read.
#[test]
fn a_prefix_decodes_as_its_last_sets_alone_do() {
    let targets = [2600, 3500, 5000, 8000];
    let (mut sets, mut placeholders) = (0, 0);
    let turns = (0..60).flat_map(|turn| [turn; 2]);
    for (coder, turn) in CODERS[1..].iter().copied().cycle().zip(turns) {
        with_turn(coder, turn, |image, options, markers| {
            // Volumes that end at a layer do not suit one alone.
            let markers = GeneralEncodeMarkers {
                progression_volumes: &[],
                quality_layers: GeneralEncodeLayers::Bytes(&targets),
                ..markers
            };
            let layered = encode_with_markers(image, options, &markers).unwrap();
            with_encoder(image, options, &markers, |encoder, demand| {
                let chosen = || {
                    let (_, _, sizes) = encoder.plan(demand).unwrap();
                    let mut tiles = code_tiles(encoder, demand).unwrap();
                    rate::choose_layers(encoder, &sizes.unwrap(), &mut tiles).unwrap();
                    close_up(encoder.execution, &mut tiles).unwrap();
                    tiles
                };
                for count in 1..=targets.len() {
                    let mut tiles = chosen();
                    for tile in &mut tiles {
                        for block in tile.blocks.iter_mut() {
                            let own = own_passes(block);
                            let passes = &tile.cuts[own.clone()];
                            let segments = &mut tile.segments[own];
                            let end = segments
                                .partition_point(|segment| usize::from(segment.layer) < count);
                            for segment in &mut segments[..end] {
                                segment.layer = 0;
                            }
                            segments[end..].iter_mut().for_each(|pass| pass.layer = 1);
                            if !is_high_throughput(passes) || end == 0 {
                                continue;
                            }
                            let set = (end - 1) / SET * SET;
                            block.zero_planes = set_pass(&passes[set]).zero_planes;
                            for segment in &mut segments[..set] {
                                sets += usize::from(segment.length > 0);
                                block.offset += segment.length as usize;
                                segment.passes = 0;
                            }
                            placeholders += usize::from(segments[set].passes > 1);
                            segments[set].passes = 1;
                        }
                    }
                    let layers = Layers::Rated {
                        targets: Targets::Bytes(&targets),
                        count: 1,
                    };
                    let encoder = Encoder {
                        layers: &layers,
                        coded: Some(&tiles),
                        ..encoder
                    };
                    let (schedules, header, _) = encoder.plan(demand).unwrap();
                    let mut alone = Store::new(encoder.execution);
                    encoder
                        .write_planned(demand, schedules, &header, &mut alone)
                        .unwrap();
                    let decode = |codestream: &[u8], layers| {
                        crate::decode_general_part1(codestream, None, layers)
                            .unwrap()
                            .components
                            .iter()
                            .map(|component| component.samples.to_vec())
                            .collect::<Vec<_>>()
                    };
                    assert!(
                        decode(&layered, Some(count as u16)) == decode(&alone, None),
                        "{coder:?} {turn} {count}"
                    );
                }
            });
        });
    }
    assert!(sets > 1000 && placeholders > 1000, "{sets} {placeholders}");
}

/// A region that two sets leave 5 and then nothing of an error of 100, and a
/// background whose error is so large that the region's is lost in it.
#[test]
fn sets_of_a_region_come_first_however_little_they_take() {
    let of_region = [(10, 5.0), (0, 5.0), (0, 5.0), (20, 0.0)];
    let background = [(0, 1e12), (0, 1e12), (40, 1e11), (0, 1e11), (0, 1e11)];
    let mut passes = [passes(100.0, &of_region), passes(1e12, &background)].concat();
    for (number, pass) in passes.iter_mut().enumerate() {
        if let Cut::HighThroughput(pass) = &mut pass.cut {
            pass.of_region = Some(number < 4);
        }
    }
    let region = |slope| 0x8000 | (slope_level(slope) / 2);
    let background = |slope| slope_level(slope) / 2;
    let slopes = |segments: &[Segment]| -> Vec<u16> {
        let mut passes = passes.clone();
        rate(segments, &mut passes, &mut Slopes::default());
        passes.iter().map(|pass| pass.slope).collect()
    };
    let mut segments = unassigned(9);
    let expected = [
        [region(9.5), region(0.5), region(0.5)],
        [region(0.5), background(4.5e10), background(4.5e10)],
        [background(4.5e10), 0, 0],
    ];
    assert_eq!(slopes(&segments), expected.concat());
    // After a layer that ends with the region, the next set costs all of its
    // bytes.
    for segment in &mut segments[..4] {
        segment.layer = 0;
    }
    let left = [background(2.25e10); 3];
    assert_eq!(slopes(&segments)[4..], [&left[..], &[0; 2]].concat());
}
