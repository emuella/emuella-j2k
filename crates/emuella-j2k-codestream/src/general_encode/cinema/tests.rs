//! Tests of the profiles' limits in bytes and of the search that keeps them.
//! Each constraint, and whole frames, are in `emuella-j2k-test-support`.

use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use super::super::rate::{self, tests::with_encoder};
use super::super::{
    CodedTile, Demand, GeneralEncodeComponent, GeneralEncodeLayers, GeneralEncodeQuantization,
    GeneralEncodeStep, Sizes, Store, sets,
};
use super::*;

/// Equation A-8 by hand, for rates that divide it and rates that do not.
#[test]
fn limits_are_those_of_equation_a_8() {
    let limits = |frames, seconds| {
        let rate = GeneralEncodeFrameRate::new(frames, seconds);
        let profile = GeneralEncodeProfile::Cinema2k(rate);
        let same = GeneralEncodeProfile::Cinema4k(rate);
        assert_eq!(profile.max_frame_bytes(), same.max_frame_bytes());
        assert_eq!(profile.max_component_bytes(), same.max_component_bytes());
        profile.max_frame_bytes().zip(profile.max_component_bytes())
    };
    assert_eq!(limits(40, 1), Some((781_250, 625_000)));
    // 1077586.2 and 862068.9.
    assert_eq!(limits(29, 1), Some((1_077_586, 862_068)));
    // 1303385.4 and 1042708.3.
    assert_eq!(limits(24_000, 1001), Some((1_303_385, 1_042_708)));
    assert_eq!(limits(1, 7), Some((218_750_000, 175_000_000)));
    assert_eq!(
        limits(1, u32::MAX),
        Some((134_217_727_968_750_000, 107_374_182_375_000_000))
    );
    assert_eq!(limits(u32::MAX, 1), Some((0, 0)));
    for (frames, seconds) in [(0, 1), (1, 0), (0, 0)] {
        assert_eq!(limits(frames, seconds), None);
    }
    assert_eq!(GeneralEncodeProfile::Unrestricted.max_frame_bytes(), None);
    assert_eq!(
        GeneralEncodeProfile::Unrestricted.max_component_bytes(),
        None
    );
}

#[test]
fn a_finished_frame_has_two_limits() {
    let rate = GeneralEncodeFrameRate::new(40, 1);
    let refusal = |resource, requested, limit| {
        Err(GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        })
    };
    for profile in [
        GeneralEncodeProfile::Cinema2k(rate),
        GeneralEncodeProfile::Cinema4k(rate),
    ] {
        let check = |bytes, parts: &[u32]| {
            let parts: Vec<_> = parts.iter().map(|length| (0, *length)).collect();
            check_written(profile, bytes, &parts)
        };
        assert_eq!(check(781_250, &[625_000, 100, 100]), Ok(()));
        assert_eq!(
            check(781_251, &[1, 1, 1]),
            refusal("cinema frame bytes", 781_251, 781_250)
        );
        for component in 0..3 {
            let mut parts = [100; 6];
            parts[component] = 625_001;
            assert_eq!(
                check(700_000, &parts),
                refusal("cinema component bytes", 625_001, 625_000)
            );
        }
        // What 4K adds to a component has no limit of its own.
        assert_eq!(check(700_000, &[1, 1, 1, 650_000, 1, 1]), Ok(()));
    }
    let unrestricted = GeneralEncodeProfile::Unrestricted;
    assert_eq!(check_written(unrestricted, usize::MAX, &[]), Ok(()));
}

const SIZE: (usize, usize) = (290, 170);
const LEVELS: u8 = 3;
/// More bytes than any coding pass of these frames adds: a bit and a half for
/// each sample of a code-block.
const PASS: u64 = 192;

/// Noise that is stronger in each component than in the one before.
fn planes() -> [Vec<u8>; COMPONENTS] {
    [100, 900, 4096].map(|spread| {
        let mut state = 0x2545_f491_u32 ^ spread;
        (0..SIZE.0 * SIZE.1)
            .flat_map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (((state >> 8) % spread) as u16).to_le_bytes()
            })
            .collect()
    })
}

/// Encode a frame of either profile to `target` bytes, with every pass that a
/// profile of another limit for a component would allow.
fn with_frame(
    divided: bool,
    packet_lengths: bool,
    target: u64,
    each: impl FnOnce(Encoder<'_>, &Demand),
) {
    let planes = planes();
    let step = GeneralEncodeStep::new(11, 700).unwrap();
    let components = planes.each_ref().map(|plane| {
        GeneralEncodeComponent::new(12, false, plane, 2 * SIZE.0)
            .with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
    });
    let image = GeneralEncodeImage::new(SIZE.0 as u32, SIZE.1 as u32, &components);
    let rate = GeneralEncodeFrameRate::new(24, 1);
    let mut precincts = [(8, 8); 33];
    precincts[0] = (7, 7);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(LEVELS)
        .with_code_block_exponents(5, 5)
        .with_precinct_exponents(precincts)
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent)
        .with_profile(match divided {
            true => GeneralEncodeProfile::Cinema4k(rate),
            false => GeneralEncodeProfile::Cinema2k(rate),
        });
    let volume = GeneralEncodeVolume::new(ProgressionOrder::Cprl);
    let volumes = [
        volume.with_resolutions(0, LEVELS),
        volume.with_resolutions(LEVELS, LEVELS + 1),
    ];
    let targets = [target];
    let markers = GeneralEncodeMarkers::default()
        .with_tile_part_lengths(true)
        .with_packet_lengths(packet_lengths)
        .with_progression_volumes(if divided { &volumes } else { &[] })
        .with_quality_layers(GeneralEncodeLayers::Bytes(&targets));
    super::super::check_image(&image, &options, &markers).unwrap();
    with_encoder(&image, &options, &markers, each);
}

/// The frame's sizes, with another limit for a component's tile-part.
fn sizes(encoder: Encoder<'_>, demand: &Demand, part: u64, packet_lengths: bool) -> Sizes {
    let (_, _, sizes) = encoder.plan(demand).unwrap();
    let mut sizes = sizes.unwrap();
    // SOT, SOD and the rest of PLT.
    let overhead = 14 + 5 * u64::from(packet_lengths);
    sizes.limit.as_mut().unwrap().most = part - overhead;
    sizes
}

/// Choose the passes, and return the coded frame, its bytes and those of its
/// tile-parts.
fn chosen<'e>(
    encoder: Encoder<'e>,
    demand: &Demand,
    sizes: &Sizes,
) -> (Vec<CodedTile<'e>>, usize, Vec<u64>) {
    let mut tiles = rate::code_tiles(encoder, demand).unwrap();
    rate::choose_layers(encoder, sizes, &mut tiles).unwrap();
    sets::close_up(encoder.execution, &mut tiles).unwrap();
    let (schedules, header, _) = encoder.plan(demand).unwrap();
    let mut stream = Store::new(encoder.execution);
    let written = Encoder {
        coded: Some(&tiles),
        ..encoder
    };
    written
        .write_planned(demand, schedules, &header, &mut stream)
        .unwrap();
    // TLM comes last in the main header, before the first SOT.
    let mut start = header.len();
    start += 2 + usize::from(u16::from_be_bytes([stream[start + 2], stream[start + 3]]));
    let mut parts = Vec::new();
    while stream[start + 1] == 0x90 {
        let length = u32::from_be_bytes(*stream[start + 6..].first_chunk().unwrap());
        parts.push(u64::from(length));
        start += length as usize;
    }
    assert_eq!(start + 2, stream.len());
    let length = stream.len();
    (tiles, length, parts)
}

/// The slopes that `component` keeps the lowest and leaves out the highest, in
/// the tile-part with a limit or in the other.
fn slopes(
    encoder: Encoder<'_>,
    whole: &[CodedTile<'_>],
    kept: &[CodedTile<'_>],
    component: usize,
    limited: bool,
) -> (u16, u16) {
    let end = match encoder.options.profile {
        GeneralEncodeProfile::Cinema4k(_) => LEVELS,
        _ => LEVELS + 1,
    };
    let (mut lowest, mut highest) = (u16::MAX, 0);
    let mut blocks = whole[0].blocks.iter().zip(kept[0].blocks.iter());
    for_each_precinct(
        encoder.image,
        encoder.options,
        encoder.grid.image,
        |packet| {
            let bands = super::super::tile_component(
                encoder.grid.image,
                encoder.options,
                &encoder.image.components[usize::from(packet.component)],
            );
            let count: u64 = bands
                .bands(packet.resolution)
                .map(|band| {
                    let cells = bands
                        .code_blocks(packet.resolution, packet.precinct, &band)
                        .cells;
                    cells.width() * cells.height()
                })
                .sum();
            for (whole_block, kept_block) in blocks.by_ref().take(count as usize) {
                if usize::from(packet.component) != component
                    || (packet.resolution < end) != limited
                {
                    continue;
                }
                let passes = &whole[0].cuts[own_passes(whole_block)];
                let (kept, left) = passes.split_at(usize::from(kept_block.passes));
                let of = |passes: &[rate::RatedPass]| passes.first().map(|pass| pass.slope);
                lowest = lowest.min(kept.last().map_or(u16::MAX, |pass| pass.slope));
                highest = highest.max(of(left).unwrap_or(0));
            }
            Ok(())
        },
    )
    .unwrap();
    (lowest, highest)
}

/// Each component fills its own limit with the passes that are worth most
/// there, and one that has room keeps all of them. A target for the frame then
/// takes away what is worth least of the rest.
#[test]
fn a_component_keeps_what_is_worth_most_within_its_limit() {
    for (divided, packet_lengths) in [(false, false), (false, true), (true, false), (true, true)] {
        with_frame(divided, packet_lengths, u64::MAX, |encoder, demand| {
            let unlimited = sizes(encoder, demand, 1 << 40, packet_lengths);
            let (whole, length, parts) = chosen(encoder, demand, &unlimited);
            assert_eq!(parts.len(), if divided { 6 } else { 3 });
            assert!(parts[0] < parts[1] && parts[1] < parts[2]);

            // More than the first, more than two, less than any.
            for limit in [parts[1] - 1, parts[1] + 1, parts[0] / 2, 300] {
                let sizes = sizes(encoder, demand, limit, packet_lengths);
                let (tiles, _, kept) = chosen(encoder, demand, &sizes);
                for component in 0..COMPONENTS {
                    let (whole_part, part) = (parts[component], kept[component]);
                    if whole_part <= limit {
                        assert_eq!(part, whole_part);
                    } else {
                        assert!(part <= limit && limit - part < PASS, "{limit}: {part}");
                        let (lowest, highest) = slopes(encoder, &whole, &tiles, component, true);
                        assert!(lowest >= highest, "{lowest} {highest}");
                    }
                }
                assert_eq!(kept[COMPONENTS..], parts[COMPONENTS..]);
            }

            // A target as well. Only the last component is limited, and still
            // is at the slope that the target leaves the others.
            let limit = parts[1].midpoint(parts[2]);
            let excess = parts[2] - limit;
            let target = (length as u64 - excess) * 9 / 10;
            with_frame(divided, packet_lengths, target, |encoder, demand| {
                let mut targeted = sizes(encoder, demand, limit, packet_lengths);
                let (tiles, length, kept) = chosen(encoder, demand, &targeted);
                assert!(length as u64 <= target && target - (length as u64) < PASS);
                assert!(kept[2] <= limit && limit - kept[2] < PASS);
                let mut common = None;
                for component in 0..COMPONENTS {
                    for limited in [true, false] {
                        if (component == 2 && limited) || (!limited && !divided) {
                            continue;
                        }
                        let (lowest, highest) = slopes(encoder, &whole, &tiles, component, limited);
                        let (low, high) = common.get_or_insert((lowest, highest));
                        (*low, *high) = ((*low).min(lowest), (*high).max(highest));
                    }
                }
                let (lowest, highest) = common.unwrap();
                assert!(lowest >= highest, "{lowest} {highest}");
                let (_, limited) = slopes(encoder, &whole, &tiles, 2, true);
                assert!(limited > highest, "{limited} {highest}");

                // Without the limit the target would give it more.
                targeted.limit = None;
                let (_, _, kept) = chosen(encoder, demand, &targeted);
                assert!(kept[2] > limit);
            });
        });
    }
}

/// The search for a component's passes meets the stop flag like any other.
#[test]
fn a_limited_search_can_be_stopped() {
    with_frame(true, true, u64::MAX, |encoder, demand| {
        let sizes = sizes(encoder, demand, 2000, true);
        let checks = &encoder.execution.checks;
        let search = |allowed| {
            checks.store(usize::MAX, Ordering::Relaxed);
            let mut tiles = rate::code_tiles(encoder, demand).unwrap();
            checks.store(allowed, Ordering::Relaxed);
            let result = rate::choose_layers(encoder, &sizes, &mut tiles);
            (result, allowed.wrapping_sub(checks.load(Ordering::Relaxed)))
        };
        let (result, made) = search(usize::MAX);
        assert_eq!(result, Ok(()));
        // Ten trials or more for each component.
        assert!(made as u64 > 30 * demand.precincts, "{made}");
        for allowed in [0, 1, made / 7, made / 2, made - 1] {
            assert_eq!(search(allowed).0, Err(GeneralEncodeError::Cancelled));
        }
        assert_eq!(search(made).0, Ok(()));
    });
}
