//! Tests of the forward trellis against the paths that the decoder can follow,
//! and against values worked by hand from ISO/IEC 15444-2:2021 Annex D. None is
//! one of the standard's examples.

use alloc::vec;

use super::*;
use crate::general_part1_fixture::trellis_indices;
use crate::part2::trellis::reconstruct;

/// Half steps are the unit of `values`.
fn block(values: &[f64], width: usize, bitplanes: u8) -> Coefficients<'_> {
    Coefficients {
        values,
        marks: None,
        stride: width,
        width,
        height: values.len() / width,
        step: 2.0,
        bitplanes,
        region_shift: 0,
        measured: true,
    }
}

fn quantised(values: &[f64], width: usize, bitplanes: u8) -> Block {
    let mut found = Block::default();
    assert!(found.quantise(&block(values, width, bitplanes)).unwrap());
    found
}

/// What the decoder makes of whole indices, in eighths of half a step.
fn decoded(indices: &[i32], width: usize) -> Vec<i64> {
    // As the Tier-1 decoders give an index.
    let mut found: Vec<_> = indices.iter().map(|q| 2 * q + q.signum()).collect();
    reconstruct(&mut found, width, indices.len() / width);
    found
        .into_iter()
        .map(|value| offset_eighths(value).map_or(8 * i64::from(value), i64::from))
        .collect()
}

/// Evenly spread over `-end..end`.
fn random(seed: u32, end: f64) -> impl Iterator<Item = f64> {
    let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
    core::iter::repeat_with(move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f64::from(state as i32) / f64::from(1_u32 << 31) * end
    })
}

/// Values that a quantiser has cost nothing, so the way through the states is
/// theirs: 0, 4, 2, 1, 4, 6 and 3, of which 2, 6 and 3 use A1.
#[test]
fn values_of_the_quantisers_have_their_own_indices() {
    let found = quantised(&[5.0, 5.0, 4.0, 7.0, -8.0, 10.0, -5.0], 1, 4);
    assert_eq!(found.indices(), [3, 3, 2, 4, -4, 5, -3]);
    let found = quantised(&[-6.0, -6.0, -3.0, -8.0, 7.0, -9.0, 6.0], 1, 4);
    assert_eq!(found.indices(), [-3, -3, -2, -4, 4, -5, 3]);
    // States 0, 4 and 2, whose A1 swaps the signs of 1 and -1.
    assert_eq!(quantised(&[1.0, 1.0, -1.0], 1, 4).indices(), [1, 1, 1]);
    assert_eq!(quantised(&[-2.0, 1.0, 2.0], 1, 4).indices(), [-1, 1, -1]);
}

/// One coefficient alone starts from state 0, so A0 codes it: -4, -2, 0, 1, 3
/// and 5 are its values nearest to zero, and the bounds between them lie
/// halfway.
#[test]
fn the_first_coefficient_has_the_first_quantiser() {
    for (value, index) in [
        (0.0, 0),
        (0.49, 0),
        (0.51, 1),
        (1.99, 1),
        (2.01, 2),
        (3.99, 2),
        (4.01, 3),
        (-0.99, 0),
        (-1.01, -1),
        (-2.99, -1),
        (-3.01, -2),
        (-5.01, -3),
    ] {
        assert_eq!(quantised(&[value], 1, 5).indices(), [index], "{value}");
    }
}

/// Two bit-planes leave seven indices, and every way of coding five
/// coefficients with them is tried through the decoder's own walk. None is
/// nearer than the one found, where the indices reach and where they do not.
#[test]
fn no_other_path_is_nearer() {
    const COUNT: usize = 5;
    let paths = 7_i32.pow(COUNT as u32);
    let all: Vec<[i32; COUNT]> = (0..paths)
        .map(|path| {
            let indices = core::array::from_fn(|place| path / 7_i32.pow(place as u32) % 7 - 3);
            let mut found = indices.map(|index| 2 * index + index.signum());
            reconstruct(&mut found, 1, COUNT);
            found
        })
        .collect();
    for (seed, end) in (1..=60).zip([1.0, 3.0, 5.0, 7.99].into_iter().cycle()) {
        let values: Vec<_> = random(seed, end).take(COUNT).collect();
        let error = |path: &[i32; COUNT]| -> f64 {
            let pairs = values.iter().zip(path);
            pairs
                .map(|(value, near)| (value - f64::from(*near)).powi(2))
                .sum()
        };
        let least = all.iter().map(error).fold(f64::INFINITY, f64::min);
        let mut own: Vec<_> = quantised(&values, 1, 2).indices().to_vec();
        assert!(own.iter().all(|index| index.abs() <= 3));
        own.iter_mut()
            .for_each(|index| *index = 2 * *index + index.signum());
        reconstruct(&mut own, 1, COUNT);
        let own = error(&own.try_into().unwrap());
        assert!((own - least).abs() < 1e-9, "{values:?}: {own} {least}");
    }
}

/// A trellis written on its own, which tries more indices of each state, finds
/// the same path through blocks of every shape. It has no scan and no limit.
#[test]
fn another_trellis_agrees_in_the_scan_of_the_block() {
    for (seed, (width, height)) in
        (1..).zip([(1, 1), (1, 9), (9, 1), (4, 4), (5, 7), (64, 64), (4, 1024)])
    {
        for end in [2.0, 30.0, 4000.0] {
            let stride = width + 3;
            let values: Vec<_> = random(seed, end).take(stride * height).collect();
            let scan: Vec<_> = (0..height)
                .step_by(4)
                .flat_map(|top| {
                    (0..width).flat_map(move |x| (top..height.min(top + 4)).map(move |y| (x, y)))
                })
                .collect();
            let scanned: Vec<_> = scan.iter().map(|(x, y)| values[y * stride + x]).collect();
            let mut found = Block::default();
            let block = Coefficients {
                stride,
                width,
                height,
                ..block(&values, stride, 14)
            };
            assert!(found.quantise(&block).unwrap());
            let own: Vec<_> = scan
                .iter()
                .map(|(x, y)| found.indices()[y * width + x])
                .collect();
            assert!(own == trellis_indices(&scanned), "{width} {height} {end}");
        }
    }
}

/// No coefficient is further than 17/16 of a signalled step from what the
/// decoder gives, unless its index is the largest: values of one parity lie
/// four half steps apart, and those of small indices an eighth of one nearer
/// to zero. The mean is that of the trellis, 1 dB below a step's 1/12.
#[test]
fn errors_have_their_bound() {
    let mut worst = 0.0_f64;
    for (seed, end) in (1..).zip([1.5, 3.0, 6.0, 12.0, 100.0, 4000.0]) {
        let values: Vec<_> = random(seed, end).take(4096).collect();
        let found = quantised(&values, 64, 13);
        let errors: Vec<_> = decoded(found.indices(), 64)
            .into_iter()
            .zip(&values)
            .map(|(decoded, value)| (value - decoded as f64 / 8.0).abs())
            .collect();
        let most = errors.iter().copied().fold(0.0, f64::max);
        assert!(most <= 2.125, "{end}: {most}");
        worst = worst.max(most);
        let squares: f64 = errors.iter().map(|error| error * error).sum();
        assert!(squares / 4096.0 < 0.28, "{end}: {squares}");
        // Rounding the coefficients moves the error that is counted by little.
        let counted = found.complete_error() as f64 / f64::from(1 << SQUARE_BITS);
        assert!(
            (counted / squares - 1.0).abs() < 1e-3,
            "{counted} {squares}"
        );
    }
    assert!(worst > 1.5, "{worst}");
}

/// Coefficients at the ends of what the bit-planes hold have indices that fit,
/// and those beyond are refused, by the bound of the scalar quantiser.
#[test]
fn the_ends_of_the_bit_planes_hold() {
    for bitplanes in [1, 2, 7, 13, 30] {
        let largest = (1_i64 << bitplanes) as f64;
        // In half steps, just under the first index that needs more.
        let end = 2.0 * largest * (1.0 - f64::EPSILON);
        for signs in [[1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]] {
            let values: Vec<_> = signs
                .into_iter()
                .cycle()
                .take(64)
                .map(|sign| sign * end)
                .collect();
            let found = quantised(&values, 8, bitplanes);
            let indices = found.indices();
            let fits = |index: &i32| f64::from(index.unsigned_abs()) < largest;
            assert!(indices.iter().all(fits), "{bitplanes}: {indices:?}");
            for decoded in decoded(indices, 8).into_iter().zip(&values) {
                let error = decoded.1 - decoded.0 as f64 / 8.0;
                assert!(error.abs() <= 5.125, "{bitplanes}: {error}");
            }
        }
        for beyond in [2.0 * largest, -2.0 * largest, f64::INFINITY] {
            let mut values = [0.0; 16];
            values[13] = beyond;
            let fits = Block::default().quantise(&block(&values, 4, bitplanes));
            assert_eq!(fits, Ok(false), "{bitplanes} {beyond}");
        }
    }
}

/// Without every pass, an index known down to bit-plane 0 has no last bit, and
/// one known further up is in the middle of what it may be.
#[test]
fn errors_of_fewer_passes_are_those_of_the_approximation() {
    // States 0, 4, 2, 1, 4, 6 and 3.
    let values = [5.0, 5.0, 4.0, 7.0, -8.0, 10.0, -5.0];
    let found = quantised(&values, 1, 4);
    assert_eq!(found.indices(), [3, 3, 2, 4, -4, 5, -3]);
    let error =
        |place, plane| found.squared_error(place, plane) as f64 / f64::from(1 << SQUARE_BITS);
    // Index 3 as 2, which is 5 half steps, and as 1xb, which is 6.
    assert_eq!(error(0, Some(0)), 0.0);
    assert_eq!(error(0, Some(1)), 1.0);
    // The indices 4 and 5 are 9 half steps, 10 without their last bit, and 12
    // without the last two.
    assert_eq!(error(3, Some(0)), 4.0);
    assert_eq!(error(4, Some(1)), 4.0);
    assert_eq!(error(5, Some(0)), 1.0);
    assert_eq!(error(5, Some(2)), 4.0);
    // Nothing known, or only zeros.
    assert_eq!(error(6, None), 25.0);
    assert_eq!(error(6, Some(3)), 25.0);
    // An index of one is its last bit.
    let found = quantised(&[1.0], 1, 4);
    assert_eq!(found.squared_error(0, Some(0)), 1 << SQUARE_BITS);
}

/// The marked coefficients go up past the rest, and their errors are the same.
#[test]
fn a_region_is_scaled_after_the_trellis() {
    let values: Vec<_> = random(5, 25.0).take(64).collect();
    let marks: Vec<_> = (0..64).map(|place| u8::from(place % 3 == 0)).collect();
    let plain = quantised(&values, 8, 5);
    let mut found = Block::default();
    let scaled = Coefficients {
        marks: Some(&marks),
        region_shift: 5,
        ..block(&values, 8, 5)
    };
    assert!(found.quantise(&scaled).unwrap());
    assert_eq!(found.complete_error(), plain.complete_error());
    for (place, mark) in marks.iter().enumerate() {
        let shift = 5 * u32::from(*mark);
        assert_eq!(found.indices()[place], plain.indices()[place] << shift);
        for plane in 0..5 {
            assert_eq!(
                found.squared_error(place, Some(plane + shift)),
                plain.squared_error(place, Some(plane))
            );
        }
    }
}

/// The storage of one block serves the next, larger or smaller.
#[test]
fn a_block_can_be_used_again() {
    let mut used = Block::default();
    for (seed, side) in (1..).zip([64, 3, 16]) {
        let values: Vec<_> = random(seed, 50.0).take(side * side).collect();
        let block = block(&values, side, 8);
        assert!(used.quantise(&block).unwrap());
        let fresh = quantised(&values, side, 8);
        assert!(used.indices() == fresh.indices());
        assert_eq!(used.complete_error(), fresh.complete_error());
        let measured = false;
        assert!(used.quantise(&Coefficients { measured, ..block }).unwrap());
        assert!(used.indices() == fresh.indices());
        assert_eq!(used.complete_error(), 0);
    }
    assert!(used.quantise(&block(&vec![0.0; 4096], 64, 8)).unwrap());
    assert!(used.indices().iter().all(|index| *index == 0));
    assert_eq!(used.complete_error(), 0);
}
