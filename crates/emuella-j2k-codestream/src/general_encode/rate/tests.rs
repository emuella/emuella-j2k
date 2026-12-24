//! Tests of the search for layers of a target size. Decoded images are in
//! `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use super::super::Settings;
use super::*;
use crate::general_encode::layers::Targets;
use crate::general_encode::{
    Execution, GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeComponent,
    GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers,
    GeneralEncodeOptions, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeStep, GeneralEncodeTileParts,
    GeneralEncodeVolume, SORT_GRAIN, check_grid, encode_with_control, encode_with_markers,
    requirements,
};
use crate::source::SliceSource;
use crate::{
    DecodedImage, GeneralPart1Request, GeneralPart1Source, Part1SourceIndexLimits, ProgressionOrder,
};

const PROGRESSIONS: [ProgressionOrder; 5] = [
    ProgressionOrder::Lrcp,
    ProgressionOrder::Rlcp,
    ProgressionOrder::Rpcl,
    ProgressionOrder::Pcrl,
    ProgressionOrder::Cprl,
];

/// Noise over a slope, more of it to the right.
fn samples(width: usize, height: usize, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
    (0..width * height)
        .map(|index| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let (x, y) = (index % width, index / width);
            (x + 2 * y) as u8 / 2 + (state % (1 + 2 * x as u32)) as u8 / 2
        })
        .collect()
}

/// Every kind of code-block.
pub(crate) const CODERS: [GeneralEncodeBlockCoder; 5] = [
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
    GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement),
];

/// The styles of `style` that `coder` takes.
fn style_for(coder: GeneralEncodeBlockCoder, style: u8) -> GeneralEncodeCodeBlockStyle {
    GeneralEncodeCodeBlockStyle(match coder {
        GeneralEncodeBlockCoder::Classic => style,
        GeneralEncodeBlockCoder::HighThroughput(_) => {
            style & GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL.0
        }
        GeneralEncodeBlockCoder::Mixed(_) => {
            let neither = GeneralEncodeCodeBlockStyle::BYPASS.0
                | GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS.0;
            style & !neither
        }
    })
}

/// An image of three components, and options and markers that differ from turn
/// to turn: 64 turns have every style, and 60 every progression with every
/// place of headers, of tile-parts and of markers.
pub(crate) fn with_turn(
    coder: GeneralEncodeBlockCoder,
    turn: usize,
    each: impl FnOnce(&GeneralEncodeImage<'_>, &GeneralEncodeOptions, GeneralEncodeMarkers<'_>),
) {
    const SIDE: usize = 60;
    let planes = [1, 2, 3].map(|seed| samples(SIDE, SIDE, seed));
    let steps = GeneralEncodeQuantization::ScalarDerived(GeneralEncodeStep::new(9, 300).unwrap());
    let components = planes.each_ref().map(|plane| {
        let component = GeneralEncodeComponent::new(8, false, plane, SIDE);
        if turn.is_multiple_of(2) {
            component
        } else {
            component.with_quantization(steps)
        }
    });
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
    let mut options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(3, 3)
        .with_precinct_exponents([(4, 5); 33])
        .with_component_transform(!turn.is_multiple_of(3))
        .with_block_coder(coder)
        .with_code_block_style(style_for(coder, (turn * 13 % 64) as u8))
        .with_progression(PROGRESSIONS[turn % 5])
        .with_tile_parts(
            [
                GeneralEncodeTileParts::Single,
                GeneralEncodeTileParts::ByResolution,
                GeneralEncodeTileParts::ByComponent,
            ][turn / 2 % 3],
        );
    if turn % 4 == 1 {
        options = options.with_tile_size(37, 41);
    }
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp)
            .with_resolutions(0, 2)
            .with_end_layer(3),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_components(1, 3),
        GeneralEncodeVolume::new(ProgressionOrder::Lrcp),
    ];
    let mut markers = GeneralEncodeMarkers::default()
        .with_start_of_packet(turn.is_multiple_of(7))
        .with_end_of_packet_header(turn.is_multiple_of(3))
        .with_packet_lengths(turn.is_multiple_of(2))
        .with_tile_part_lengths(turn % 5 < 3)
        .with_packet_headers(
            [
                GeneralEncodePacketHeaders::BitStream,
                GeneralEncodePacketHeaders::MainHeader,
                GeneralEncodePacketHeaders::TilePartHeaders,
            ][turn % 3],
        );
    if turn % 8 == 3 {
        markers = markers.with_progression_volumes(&volumes);
    }
    each(&image, &options, markers);
}

/// Do something with an encoder and what it needs, on one thread.
pub(crate) fn with_encoder<T>(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    each: impl FnOnce(Encoder<'_>, &Demand) -> T,
) -> T {
    let execution = Execution::unlimited();
    let grid = check_grid(image, options).unwrap();
    let layers = markers.quality_layers.checked().unwrap();
    let options = &Settings::plain(options);
    let demand = Demand::new(image, options, markers, None, &layers, &grid, &execution).unwrap();
    let encoder = Encoder {
        image,
        options,
        markers,
        arrays: None,
        layers: &layers,
        grid: &grid,
        execution: &execution,
        threads: 1,
        coded: None,
    };
    each(encoder, &demand)
}

/// Every prefix of the layers, written as a codestream of its own, is as long
/// as the search has measured, no longer than its target and close to it.
#[test]
fn a_prefix_is_as_long_as_measured_and_within_its_target() {
    // The first leaves room for headers alone in some.
    let targets = [2100_u64, 2600, 2600, 4000, 9000];
    let mut whole = 0;
    let turns = CODERS.into_iter().flat_map(|coder| {
        let is_classic = coder == GeneralEncodeBlockCoder::Classic;
        (0..if is_classic { 120 } else { 30 }).map(move |turn| (coder, turn))
    });
    for (coder, turn) in turns {
        with_turn(coder, turn, |image, options, markers| {
            let volumes = turn % 8 == 3;
            // What the empty packets of this turn need goes on top.
            let empty = markers.with_quality_layers(GeneralEncodeLayers::Passes(&[0; 5]));
            let empty = encode_with_markers(image, options, &empty).unwrap().len() as u64;
            let targets = targets.map(|bytes| bytes + empty);
            let markers = markers.with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
            with_encoder(image, options, &markers, |encoder, demand| {
                let (_, _, sizes) = encoder.plan(demand).unwrap();
                let sizes = sizes.unwrap();
                let mut tiles = code_tiles(encoder, demand).unwrap();
                choose_layers(encoder, &sizes, &mut tiles).unwrap();
                sets::close_up(encoder.execution, &mut tiles).unwrap();
                let worthy = |passes: &[RatedPass]| -> usize {
                    passes.iter().filter(|pass| pass.slope > 0).count()
                };
                let coded: usize = tiles.iter().map(|tile| worthy(&tile.cuts)).sum();
                let kept: usize = tiles
                    .iter()
                    .flat_map(|tile| tile.blocks.iter().map(move |block| (tile, block)))
                    .map(|(tile, block)| worthy(&tile.cuts[own_passes(block)]))
                    .sum();
                // HT code-blocks keep the passes that they do without.
                let is_whole = kept == coded
                    && tiles.iter().all(|tile| {
                        let mut passes = tile.segments.iter().zip(tile.cuts.iter());
                        passes.all(|(segment, pass)| segment.layer != NO_LAYER || pass.slope == 0)
                    });
                let mut search = Search::new(encoder, &sizes, &mut tiles).unwrap();
                let measured: Vec<_> = (0..targets.len() as u16)
                    .map(|layer| sizes.size(layer, &search.measure(layer, true).unwrap()))
                    .collect();
                for (count, measured) in (1..).zip(measured) {
                    let layers = Layers::Rated {
                        targets: Targets::Bytes(&targets),
                        count,
                    };
                    let encoder = Encoder {
                        layers: &layers,
                        coded: Some(&tiles),
                        ..encoder
                    };
                    let (schedules, header, _) = encoder.plan(demand).unwrap();
                    let mut prefix = Store::new(encoder.execution);
                    encoder
                        .write_planned(demand, schedules, &header, &mut prefix)
                        .unwrap();
                    let length = prefix.len() as u64;
                    let target = targets[usize::from(count) - 1];
                    if volumes {
                        // Tile-parts may be one that had others between them.
                        assert!(length <= measured, "{turn} {count}");
                    } else {
                        assert_eq!(length, measured, "{turn} {count}");
                    }
                    assert!(measured <= target, "{turn} {count}");
                    // Later layers may need some of it for their headers.
                    let most = sizes.most[usize::from(count) - 1];
                    assert!(most <= target);
                    if is_whole && usize::from(count) == targets.len() {
                        whole += 1;
                    } else {
                        // An HT set is all of a code-block or nothing.
                        let near = if coder == CODERS[0] { 40 } else { 80 };
                        assert!(most - measured < near, "{turn} {count}: {measured} {most}");
                    }
                }
            });
        });
    }
    assert!((100..150).contains(&whole), "{whole}");
}

/// A target that the headers just fill gives layers without a pass, and one
/// byte less is refused with the first layer that lacks it.
#[test]
fn a_target_must_have_room_for_headers() {
    let coders = CODERS.into_iter().cycle();
    for (turn, coder) in (0..60)
        .zip(coders.clone())
        .chain((0..60).zip(coders.skip(2)))
    {
        with_turn(coder, turn, |image, options, markers| {
            let passes = |passes| markers.with_quality_layers(GeneralEncodeLayers::Passes(passes));
            let [one, two] = [&[0][..], &[0, 0]]
                .map(|none| encode_with_markers(image, options, &passes(none)).unwrap());
            let lengths = [&one, &two].map(|stream| stream.len() as u64);
            let encoded = |targets: &[u64]| {
                let markers = markers.with_quality_layers(GeneralEncodeLayers::Bytes(targets));
                let needed = requirements(image, options, &markers).map(|_| ());
                let result = encode_with_markers(image, options, &markers);
                assert_eq!(needed, result.as_ref().map(|_| ()).map_err(Clone::clone));
                result
            };
            assert!(encoded(&lengths[..1]).as_ref() == Ok(&one), "{turn}");
            // Those of a target may have several HT sets, and say so in bit 13
            // of Ccap15.
            let mut both = encoded(&lengths).unwrap();
            if coder != GeneralEncodeBlockCoder::Classic {
                let capability = both.windows(2).position(|pair| pair == [0xff, 0x50]);
                both[capability.unwrap() + 8] ^= 1 << 5;
            }
            assert!(both == two, "{turn}");
            for (targets, layer) in [
                (&[lengths[0] - 1, u64::MAX][..], 0),
                (&[lengths[0], lengths[1] - 1], 1),
                (&[0, 0], 0),
            ] {
                assert_eq!(
                    encoded(targets),
                    Err(GeneralEncodeError::LayerTargetTooSmall {
                        layer,
                        needed: lengths[usize::from(layer)],
                        target: targets[usize::from(layer)],
                    }),
                    "{turn}"
                );
            }
        });
    }
}

/// Many layers a few bytes apart need headers that a single one does not. They
/// must still hold what the first alone would, and fill the last target.
#[test]
fn many_close_layers_leave_no_target_empty() {
    const SIDE: usize = 96;
    let plane = samples(SIDE, SIDE, 9);
    let components = [GeneralEncodeComponent::new(8, false, &plane, SIDE)];
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
    let error = |stream: &[u8]| -> f64 {
        let decoded = crate::decode_general_part1(stream, None, None).unwrap();
        let decoded = &decoded.components[0].samples;
        let errors = plane.iter().zip(decoded.iter());
        errors
            .map(|(before, after)| (f64::from(*before) - f64::from(*after)).powi(2))
            .sum()
    };
    for (exponent, count, last, least) in
        [(2, 100, 2400, 95), (2, 15, 2400, 98), (3, 100, 2400, 98)]
    {
        let name = format!("{exponent} {count} {last}");
        let options = GeneralEncodeOptions::default().with_code_block_exponents(exponent, exponent);
        let first = 600;
        let targets: Vec<_> = (0..count)
            .map(|layer| first + (last - first) * layer / (count - 1))
            .collect();
        let encode = |targets: &[u64]| {
            let layers = GeneralEncodeLayers::Bytes(targets);
            let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
            encode_with_markers(&image, &options, &markers).unwrap()
        };
        let stream = encode(&targets);
        let length = stream.len() as u64;
        assert!(length <= last, "{name}");
        assert!(length * 100 >= last * least, "{name}: {length}");
        // The headers of the later layers are taken from the first too.
        let one = encode(&targets[..1]);
        let empty = encode(&[one.len() as u64 / 2]);
        let [layered, one, empty] = [&stream, &one, &empty].map(|stream| error(stream));
        assert!(layered < one + (empty - one) / 4.0, "{name}");
    }
}

/// Without a limit the one layer is that of an encode without layers.
#[test]
fn an_endless_target_keeps_every_pass() {
    for turn in 0..64 {
        with_turn(
            GeneralEncodeBlockCoder::Classic,
            turn,
            |image, options, markers| {
                let whole = encode_with_markers(image, options, &markers).unwrap();
                for layers in [
                    GeneralEncodeLayers::Bytes(&[u64::MAX]),
                    GeneralEncodeLayers::Bytes(&[whole.len() as u64]),
                    GeneralEncodeLayers::MillibitsPerSample(&[u32::MAX]),
                ] {
                    let markers = markers.with_quality_layers(layers);
                    let layered = encode_with_markers(image, options, &markers);
                    assert!(layered.as_ref() == Ok(&whole), "{turn} {layers:?}");
                }
            },
        );
    }
}

#[test]
fn a_rate_is_a_number_of_bytes() {
    let samples = [5; 100 * 81];
    let components = [
        GeneralEncodeComponent::new(8, false, &samples, 100),
        GeneralEncodeComponent::new(8, false, &samples, 50).with_separation(2, 1),
    ];
    let image = GeneralEncodeImage::new(100, 81, &components);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    // 12150 samples: 0.1 bits each are 151.875 bytes.
    let markers = |layers| GeneralEncodeMarkers::default().with_quality_layers(layers);
    let refused = |layers| encode_with_markers(&image, &options, &markers(layers)).unwrap_err();
    let rates = [10, 100];
    assert_eq!(
        refused(GeneralEncodeLayers::MillibitsPerSample(&rates)),
        refused(GeneralEncodeLayers::Bytes(&[15, 151]))
    );
    let targets = Targets::MillibitsPerSample(&rates);
    assert_eq!([0, 1].map(|layer| targets.bytes(layer, 12_150)), [15, 151]);
    let targets = Targets::MillibitsPerSample(&[u32::MAX]);
    assert_eq!(targets.bytes(0, u64::MAX), u64::MAX);
}

#[test]
fn threads_do_not_change_the_layers() {
    let turns = (0..60).step_by(3);
    for (coder, turn) in CODERS
        .into_iter()
        .flat_map(|coder| turns.clone().map(move |turn| (coder, turn)))
    {
        with_turn(coder, turn, |image, options, markers| {
            let markers = markers
                .with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&[3000, 3500, 5000]));
            let serial = encode_with_markers(image, options, &markers).unwrap();
            for threads in [2, 5, 64] {
                let control = GeneralEncodeControl::default().with_max_threads(threads);
                let shared = encode_with_control(image, options, &markers, &control);
                assert!(shared.as_ref() == Ok(&serial), "{turn} {threads}");
            }
        });
    }
}

/// Lengths and errors after no pass, one and so on, with the slopes worked out
/// by hand.
#[test]
fn slopes_are_those_of_the_convex_hull() {
    let find_in = |points: &[(usize, u128)], shorter, weight, of_region| {
        let mut workspace = Slopes::default();
        workspace.slopes.push(7);
        let fall = |before, after| (before - after) as f64;
        find_slopes(
            points.iter().copied(),
            fall,
            shorter,
            weight,
            of_region,
            &mut workspace,
        );
        workspace.slopes
    };
    let find = |points: &[_], shorter, weight| find_in(points, shorter, weight, None);
    let slopes = |points: &[_], weight| find(points, false, weight);
    let levels = |slopes: &[f64]| -> Vec<_> { slopes.iter().copied().map(slope_level).collect() };
    // 10 a byte and then 40 are 25 together; the fourth pass takes none away.
    let points = [(0, 1000), (10, 900), (20, 500), (30, 480), (31, 490)];
    assert_eq!(
        slopes(&points, 1.0),
        [levels(&[25.0, 25.0, 2.0]), vec![0]].concat()
    );
    assert_eq!(slopes(&points, 0.5)[..3], levels(&[12.5, 12.5, 1.0]));
    // A rise that a later pass more than makes up for goes with it.
    let points = [(0, 1000), (10, 600), (20, 700), (30, 400)];
    assert_eq!(slopes(&points, 1.0), levels(&[40.0, 10.0, 10.0]));
    // A pass of no bytes goes with the one before, or first.
    assert_eq!(slopes(&[(0, 9), (2, 7), (2, 5)], 1.0), levels(&[2.0, 2.0]));
    let first = slopes(&[(0, 9), (0, 7), (2, 5)], 1.0);
    assert!(first[0] > slope_level(1e30) && first[1] == slope_level(1.0));
    assert_eq!(slopes(&[(0, 0), (2, 0)], 1.0), [0]);
    assert!(slopes(&[(0, 9)], 1.0).is_empty());
    // A shorter end that leaves as much error is worth nothing after a classic
    // pass, and takes the place of a longer HT set.
    let points = [(0, 1000), (20, 600), (10, 600), (30, 500)];
    assert_eq!(slopes(&points, 1.0), levels(&[20.0, 10.0, 10.0]));
    assert_eq!(find(&points, true, 1.0), levels(&[40.0, 40.0, 5.0]));

    assert!(slope_level(1e-60) == 1 && slope_level(1e60) < u16::MAX);
    assert_eq!(slope_level(2.0) - slope_level(1.0), 256);
}

/// The region's passes have a hull of their own, whose every slope is above the
/// background's.
#[test]
fn slopes_of_a_region_come_before_all_others() {
    let slopes = |points: &[(usize, u128)], of_region| {
        let mut workspace = Slopes::default();
        find_slopes(
            points.iter().copied(),
            |before, after| (before - after) as f64,
            false,
            1.0,
            Some(of_region),
            &mut workspace,
        );
        workspace.slopes
    };
    let region = |slope| 0x8000 | (slope_level(slope) / 2);
    let background = |slope| slope_level(slope) / 2;
    // 10 a byte, 2 a byte and then 40 a byte.
    let points = [(0, 1000), (10, 900), (20, 880), (30, 480)];
    assert_eq!(slopes(&points, 0), [background(520.0 / 30.0); 3]);
    let two = [region(10.0), region(2.0), background(40.0)];
    assert_eq!(slopes(&points, 2), two);
    let all = [region(520.0 / 30.0); 3];
    assert_eq!(slopes(&points, 3), all);
    // A pass of the region that takes nothing is the region's last.
    let points = [(0, 1000), (10, 900), (20, 910), (30, 480)];
    assert_eq!(slopes(&points, 2), [region(10.0), 0x8000, background(43.0)]);
    // No level is lost, or taken for that of no pass.
    assert!(region(1e-60) >= 0x8000 && region(1e60) < u16::MAX);
    assert_eq!(
        slopes(&[(0, 1), (usize::MAX, 0)], 0),
        [background(1.0 / 2f64.powi(64))]
    );
}

/// What `docs/general-encode.md` says that a coding pass of a kept tile takes,
/// where tests add no fields of their own.
#[test]
fn a_kept_pass_takes_32_bytes() {
    let rated = size_of::<(Cut, u16)>();
    assert_eq!(rated + size_of::<Segment>(), 32);
}

/// The search meets the stop flag for every precinct that it measures, and
/// wherever it does, the encode ends there.
#[test]
fn a_search_can_be_stopped() {
    for coder in CODERS {
        with_turn(coder, 0, |image, options, markers| {
            let markers = markers.with_quality_layers(GeneralEncodeLayers::Bytes(&[4000, 6000]));
            with_encoder(image, options, &markers, |encoder, demand| {
                let (_, _, sizes) = encoder.plan(demand).unwrap();
                let sizes = sizes.unwrap();
                let checks = &encoder.execution.checks;
                let search = |allowed| {
                    checks.store(usize::MAX, Ordering::Relaxed);
                    let mut tiles = code_tiles(encoder, demand).unwrap();
                    checks.store(allowed, Ordering::Relaxed);
                    let result = choose_layers(encoder, &sizes, &mut tiles);
                    (result, allowed.wrapping_sub(checks.load(Ordering::Relaxed)))
                };
                let (result, made) = search(usize::MAX);
                assert_eq!(result, Ok(()));
                // Two searches of ten trials or more.
                assert!(made as u64 > 20 * demand.precincts, "{made}");
                for allowed in [0, 1, made / 7, made / 2, made - 1] {
                    assert_eq!(search(allowed).0, Err(GeneralEncodeError::Cancelled));
                }
                assert_eq!(search(made).0, Ok(()));
            });
        });
    }
}

/// Planning reads the stop flag for every component and resolution level of
/// every volume, every precinct and every few packets to sort, so that no count
/// of layers, volumes or precincts is planned without it.
#[test]
fn planning_can_be_stopped() {
    const COMPONENTS: usize = 4;
    const LAYERS: u16 = 30;
    const LEVELS: u8 = 2;
    let plane = samples(64, 64, 1);
    let components = [GeneralEncodeComponent::new(8, false, &plane, 64); COMPONENTS];
    let image = GeneralEncodeImage::new(64, 64, &components);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(LEVELS)
        .with_precinct_exponents([(3, 3); 33])
        .with_tile_parts(GeneralEncodeTileParts::ByComponent);
    // Each layer in a volume of its own.
    let volumes: Vec<_> = (1..=LAYERS)
        .map(|end| GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_end_layer(end))
        .collect();
    let markers = GeneralEncodeMarkers::default()
        .with_progression_volumes(&volumes)
        .with_quality_layers(GeneralEncodeLayers::Bytes(&[u64::MAX; LAYERS as usize]));
    let execution = Execution::unlimited();
    let layers = markers.quality_layers.checked().unwrap();
    let grid = check_grid(&image, &options).unwrap();
    let options = Settings::plain(&options);
    let plan = |allowed: usize| {
        execution.checks.store(allowed, Ordering::Relaxed);
        let demand = Demand::new(&image, &options, &markers, None, &layers, &grid, &execution)?;
        let encoder = Encoder {
            image: &image,
            options: &options,
            markers: &markers,
            arrays: None,
            layers: &layers,
            grid: &grid,
            execution: &execution,
            threads: 1,
            coded: None,
        };
        encoder.plan(&demand)?;
        Ok((demand, allowed - execution.checks.load(Ordering::Relaxed)))
    };
    let (demand, made) = plan(usize::MAX).unwrap();
    // Levels of 16, 32 and 64 samples a side, in precincts of 8.
    assert_eq!(demand.precincts, 4 * (4 + 16 + 64));
    let packets = demand.precincts * u64::from(LAYERS);
    let sorts = packets as usize / SORT_GRAIN;
    let volumes = volumes.len() * (usize::from(LEVELS) + 1);
    assert!(made > sorts + volumes + demand.precincts as usize, "{made}");
    for allowed in (0..made).step_by(made / 200) {
        let stopped = plan(allowed).map(|_| ());
        assert_eq!(stopped, Err(GeneralEncodeError::Cancelled), "{allowed}");
    }
    assert!(plan(made).is_ok());
}

/// What the errors of the passes left out of each layer add up to, weighed by
/// their sub-bands, as a part of the squares of all samples' ranges.
fn foretold(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Vec<f64> {
    with_encoder(image, options, markers, |encoder, demand| {
        let (_, _, sizes) = encoder.plan(demand).unwrap();
        let mut tiles = code_tiles(encoder, demand).unwrap();
        choose_layers(encoder, &sizes.unwrap(), &mut tiles).unwrap();
        let [tile] = &tiles[..] else {
            panic!("there is one tile")
        };
        let of_layer = |layer| {
            let errors = tile.blocks.iter().filter_map(|block| {
                let own = own_passes(block);
                let held = tile.segments[own.clone()].partition_point(|pass| pass.layer <= layer);
                match held {
                    0 => tile.cuts.get(own.start).map(|pass| pass.errors[0]),
                    _ => Some(tile.cuts[own.start + held - 1].errors[1]),
                }
            });
            errors.sum()
        };
        (0..encoder.layers.count()).map(of_layer).collect()
    })
}

/// The error that the sub-band weights and the errors of the passes left out
/// foretell is that of the decoded image, under each transform and in every
/// layer: what the search goes by is what a reader sees.
#[test]
fn pass_errors_foretell_the_error_of_the_image() {
    const SIDE: usize = 256;
    let planes = [1, 2, 3].map(|seed| samples(SIDE, SIDE, seed));
    let step = GeneralEncodeStep::new(12, 0).unwrap();
    let kinds = [
        (true, false, 0),
        (true, false, 1),
        (true, false, 5),
        (true, true, 3),
        (false, false, 0),
        (false, false, 1),
        (false, false, 5),
        (false, true, 3),
    ];
    for (coder, (reversible, transformed, levels)) in CODERS
        .into_iter()
        .flat_map(|coder| kinds.map(|kind| (coder, kind)))
    {
        let components = planes.each_ref().map(|plane| {
            let component = GeneralEncodeComponent::new(8, false, plane, SIDE);
            if reversible {
                component
            } else {
                component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
            }
        });
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(levels)
            .with_code_block_exponents(4, 4)
            .with_block_coder(coder)
            .with_component_transform(transformed);
        let rates = [250, 500, 1000, 1500, 2000, 3000, 4000];
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&rates));
        let foretold = foretold(&image, &options, &markers);
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        let mut before = f64::INFINITY;
        for (count, foretold) in (1..).zip(foretold) {
            let decoded = crate::decode_general_part1(&codestream, None, Some(count)).unwrap();
            let found: u64 = decoded
                .components
                .iter()
                .zip(&planes)
                .flat_map(|(component, plane)| component.samples.iter().zip(plane))
                .map(|(one, other)| u64::from(one.abs_diff(*other)).pow(2))
                .sum();
            // Errors count in fractions of 8 bits.
            let ratio = foretold * f64::from(1 << 16) / found as f64;
            let mean = found as f64 / (3 * SIDE * SIDE) as f64;
            // The transforms mix large errors, and clipping to the sample
            // range takes some of them away.
            let near = if mean < 280.0 { 0.15 } else { 0.45 };
            assert!(
                (ratio - 1.0).abs() < near,
                "{coder:?} {reversible} {transformed} {levels} {count}: {ratio} of {mean}"
            );
            assert!(mean < before, "{count}: {mean} {before}");
            before = mean;
        }
    }
}

/// Decode a codestream that may use Part 2.
pub(crate) fn decoded(codestream: &[u8], max_layers: Option<u16>) -> DecodedImage {
    let source = SliceSource::new(codestream);
    let source = GeneralPart1Source::open(source, Part1SourceIndexLimits::default()).unwrap();
    let request = GeneralPart1Request {
        max_layers,
        ..Default::default()
    };
    source.decode(request, Default::default()).unwrap().unwrap()
}

/// The error that a trellis leaves in one code-block is that of the image after
/// every pass, the last of which moves every coefficient. Half steps of 32
/// leave no sample to round, and no offset of theirs is a fraction either.
#[test]
fn pass_errors_of_a_trellis_are_those_of_the_samples() {
    const SIDE: usize = 32;
    let samples = {
        let mut state = 77_u32;
        let mut sample = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // Far from the ends of the range, which would clip some.
            let spread = 200 << (state >> 29);
            (32_768 - spread + (state >> 4) % (2 * spread + 1)).clamp(3000, 60_000) as u16
        };
        [(); SIDE * SIDE].map(|()| sample())
    };
    let bytes = samples.map(u16::to_le_bytes).concat();
    let step = GeneralEncodeStep::new(10, 0).unwrap();
    let plain = GeneralEncodeComponent::new(16, false, &bytes, 2 * SIDE)
        .with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
    let region = GeneralEncodeRegion::Rectangle {
        x: 3,
        y: 5,
        width: 9,
        height: 11,
    };
    let trellis = [GeneralEncodePart2Component::default().with_trellis(true)];
    let markers = GeneralEncodeMarkers::default()
        .with_part2(GeneralEncodePart2::default().with_components(&trellis));
    for (coder, component) in CODERS
        .into_iter()
        .flat_map(|coder| [plain, plain.with_region(region)].map(|component| (coder, component)))
    {
        let components = [component];
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(0)
            .with_block_coder(coder);
        let mut rates: Vec<_> = (4..60).map(|step| 250 * step).collect();
        rates.push(100_000);
        let layers = GeneralEncodeLayers::MillibitsPerSample(&rates);
        let markers = markers.with_quality_layers(layers);
        let foretold = foretold(&image, &options, &markers);
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        let mut found: Vec<u64> = (1..=rates.len() as u16)
            .map(|count| {
                let decoded = decoded(&codestream, Some(count));
                let decoded = decoded.components[0].samples.as_chunks::<2>().0;
                let pairs = decoded.iter().zip(&samples);
                pairs
                    .map(|(one, other)| u16::from_le_bytes(*one).abs_diff(*other))
                    .map(|error| u64::from(error).pow(2))
                    .sum()
            })
            .collect();
        for (found, foretold) in found.iter().zip(foretold) {
            let foretold = foretold * f64::from(1 << 16) * f64::from(1 << 16);
            let near = (foretold / *found as f64 - 1.0).abs();
            assert!(near < 1e-9, "{coder:?}: {found} {foretold}");
        }
        // Less than a scalar quantiser of the step leaves.
        let least = *found.last().unwrap() as f64 / (SIDE * SIDE) as f64;
        assert!(least < 0.85 * 64.0 * 64.0 / 12.0, "{least}");
        found.dedup();
        assert!(found.len() > 5, "{coder:?}: {}", found.len());
    }
}

/// The same after the wavelet transform and that of the components, as nearly
/// as those keep errors apart.
#[test]
fn pass_errors_of_a_trellis_foretell_the_error_of_the_image() {
    const SIDE: usize = 128;
    let planes = [1, 2, 3].map(|seed| samples(SIDE, SIDE, seed));
    let step = GeneralEncodeStep::new(6, 0).unwrap();
    let own = [GeneralEncodePart2Component::default().with_trellis(true); 3];
    for (coder, (transformed, levels)) in CODERS
        .into_iter()
        .flat_map(|coder| [(false, 1), (false, 5), (true, 3)].map(|kind| (coder, kind)))
    {
        let components = planes.each_ref().map(|plane| {
            GeneralEncodeComponent::new(8, false, plane, SIDE)
                .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
        });
        let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(levels)
            .with_code_block_exponents(4, 4)
            .with_block_coder(coder)
            .with_component_transform(transformed);
        let markers = GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&[
                250, 500, 1000, 1500, 2000, 100_000,
            ]))
            .with_part2(GeneralEncodePart2::default().with_components(&own));
        let foretold = foretold(&image, &options, &markers);
        let codestream = encode_with_markers(&image, &options, &markers).unwrap();
        for (count, foretold) in (1..).zip(foretold) {
            let decoded = decoded(&codestream, Some(count));
            let found: u64 = decoded
                .components
                .iter()
                .zip(&planes)
                .flat_map(|(component, plane)| component.samples.iter().zip(plane))
                .map(|(one, other)| u64::from(one.abs_diff(*other)).pow(2))
                .sum();
            let count_of_samples = (3 * SIDE * SIDE) as f64;
            // Rounding the samples adds its own error.
            let foretold = foretold * f64::from(1 << 16) + count_of_samples / 12.0;
            let ratio = foretold / found as f64;
            let mean = found as f64 / count_of_samples;
            let near = if mean < 280.0 { 0.15 } else { 0.45 };
            assert!(
                (ratio - 1.0).abs() < near,
                "{coder:?} {transformed} {levels} {count}: {ratio} of {mean}"
            );
        }
    }
}
