//! Tests of the search for layers of a target quality. Decoded images are in
//! `emuella-j2k-test-support`.

use core::sync::atomic::Ordering;

use super::*;
use crate::general_encode::layers::Layers;
use crate::general_encode::rate::code_tiles;
use crate::general_encode::rate::tests::{CODERS, with_encoder, with_turn};
use crate::general_encode::{Demand, GeneralEncodeBlockCoder, GeneralEncodeLayers};

#[test]
fn errors_are_powers_of_ten() {
    let near = |one: f64, other: f64| (one / other - 1.0).abs() < 1e-10;
    assert_eq!(mean_error(0), 1.0);
    assert!(near(mean_error(10_000), 0.1));
    assert!(near(mean_error(30_000), 0.001));
    assert!(near(mean_error(96_000), 10.0_f64.powf(-9.6)));
    assert!(near(mean_error(1), 10.0_f64.powf(-0.0001)));
    assert_eq!(mean_error(EVERY_PASS - 1), 0.0);
    assert_eq!(millidecibels(1.0), 0);
    assert_eq!(millidecibels(3.0), 0);
    assert_eq!(millidecibels(0.0), EVERY_PASS - 1);
    for target in [1, 2, 9_999, 45_678, 150_000] {
        assert_eq!(millidecibels(mean_error(target)), target);
    }
}

#[test]
fn rounding_adds_up_to_its_most() {
    let whole = Rounding::new(false, 5, true);
    assert_eq!(whole.of(0.0), 0.0);
    assert!((whole.of(1e9) - 1.0 / 12.0).abs() < 1e-9);
    let most = |levels, transformed| Rounding::new(true, levels, transformed).most;
    assert_eq!(most(0, false), 0.0);
    assert_eq!(most(0, true), 0.17);
    assert_eq!(most(1, false), 0.4);
    // The sum over endless levels is 0.4 / (1 - 9/16).
    assert!((most(32, false) - 0.4 * 16.0 / 7.0).abs() < 1e-7);
}

/// Encoder, demand and coded tiles of a turn.
fn with_search(
    coder: GeneralEncodeBlockCoder,
    turn: usize,
    each: impl FnOnce(Encoder<'_>, &Demand),
) {
    with_turn(coder, turn, |image, options, markers| {
        let layers = GeneralEncodeLayers::PsnrMillidecibels(&[9000, 21_000, 21_000, 30_000]);
        let markers = markers.with_quality_layers(layers);
        with_encoder(image, options, &markers, each);
    });
}

/// The errors of all slopes, and of one more code-block at a time, fall, and
/// each choice is the first in that order to reach its target.
#[test]
fn a_choice_is_the_least_that_reaches_its_target() {
    let turns = (0..8).zip([CODERS[0]; 8]);
    for (turn, coder) in turns.chain((0..8).zip(CODERS[1..].iter().copied().cycle())) {
        with_search(coder, turn, |encoder, demand| {
            let mut tiles = code_tiles(encoder, demand).unwrap();
            let mut search = Search::new(encoder, &mut tiles).unwrap();
            let mut slopes: Vec<_> = search
                .tiles
                .iter()
                .flat_map(|tile| tile.cuts.iter().map(|pass| pass.slope))
                .filter(|slope| *slope > 0)
                .collect();
            slopes.sort_unstable();
            slopes.dedup();
            let blocks = search.blocks;
            let step = blocks as usize / 7;
            let mut before = (Choice::NONE, search.error(Choice::NONE).unwrap());
            for slope in slopes.into_iter().rev().step_by(37) {
                for blocks in (0..blocks).step_by(step).skip(1) {
                    let choice = Choice { slope, blocks };
                    let error = search.error(choice).unwrap();
                    assert!(error <= before.1, "{turn} {slope} {blocks}");
                    if error == before.1 {
                        continue;
                    }
                    let (found, least) = search.least_choice(before, error).unwrap().unwrap();
                    assert_eq!(least, error, "{turn} {slope} {blocks}");
                    // One code-block less misses it.
                    let less = match found.blocks {
                        0 => Choice {
                            slope: found.slope + 1,
                            blocks: search.blocks - 1,
                        },
                        blocks => Choice {
                            blocks: blocks - 1,
                            ..found
                        },
                    };
                    assert!(search.error(less).unwrap() > error);
                    before = (choice, error);
                }
            }
            assert!(search.least_choice(before, -1.0).unwrap().is_none());
        });
    }
}

/// The search meets the stop flag for every code-block of every trial, and
/// wherever it does, the encode ends there.
#[test]
fn a_search_can_be_stopped() {
    for coder in CODERS {
        with_search(coder, 0, |encoder, demand| {
            let checks = &encoder.execution.checks;
            let Layers::Quality { targets, .. } = *encoder.layers else {
                panic!("the layers have targets of quality")
            };
            let search = |allowed| {
                checks.store(usize::MAX, Ordering::Relaxed);
                let mut tiles = code_tiles(encoder, demand).unwrap();
                checks.store(allowed, Ordering::Relaxed);
                let result = choose_layers(encoder, targets, &mut tiles);
                (result, allowed.wrapping_sub(checks.load(Ordering::Relaxed)))
            };
            let (result, made) = search(usize::MAX);
            assert_eq!(result, Ok(()));
            // Three searches of ten trials or more.
            assert!(made as u64 > 30 * demand.code_blocks, "{made}");
            for allowed in [0, 1, made / 7, made / 2, made - 1] {
                assert_eq!(search(allowed).0, Err(GeneralEncodeError::Cancelled));
            }
            assert_eq!(search(made).0, Ok(()));
        });
    }
}
