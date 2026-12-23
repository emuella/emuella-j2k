//! Inverse trellis coded quantisation (ISO/IEC 15444-2:2021 Annex D) of one
//! code-block.
//!
//! The quantiser walks each code-block from state 0 in the scan of Part 1
//! D.1. Two bits of the 3-bit state matter to a decoder: one selects which of
//! two union quantisers coded the index, and the parity of the index then
//! gives the next state. Both union quantisers have a step of half the
//! signalled one, and between them each index names a value once.
//!
//! The readings chosen where the text misprints a value or a rule are recorded
//! in `docs/part2-trellis-quantisation.md`.

/// Whether a state codes its index with the second union quantiser, A1
/// (Figure D.2 and Table D.5).
const fn uses_second_quantiser(state: u32) -> bool {
    state & 2 != 0
}

/// The state after `state` codes an index of this parity (Table D.1). It is
/// a shift register whose new bit is the parity of the index and of the first
/// and last bits of the state.
const fn next_state(state: u32, magnitude: u32) -> u32 {
    let entering = state ^ (state >> 2) ^ magnitude;
    (state >> 1) | ((entering & 1) << 2)
}

/// Reconstruct the coefficients of a code-block of `width` by `height`, whose
/// every bit-plane is decoded, from its indices (D.4.1).
///
/// A coefficient comes as the irreversible Tier-1 decoders give it, in half
/// steps with the reconstruction offset of one half: an index q that is not
/// zero is `2|q| + 1` with its sign. It becomes the value of its union
/// quantiser in the same unit, before the offset of [`offset_eighths`]. The
/// magnitude is at most `2|q|`, so it never grows.
pub(crate) fn reconstruct(coefficients: &mut [i32], width: usize, height: usize) {
    let mut state = 0;
    for stripe in (0..height).step_by(4) {
        for column in 0..width {
            for row in stripe..height.min(stripe + 4) {
                let Some(coefficient) = coefficients.get_mut(row * width + column) else {
                    return;
                };
                let magnitude = coefficient.unsigned_abs() >> 1;
                let second = uses_second_quantiser(state);
                state = next_state(state, magnitude);
                if magnitude == 0 {
                    // The Tier-1 decoders give a zero index as zero.
                    continue;
                }
                // The quantiser swaps the signs of the two smallest indices
                // that A1 codes, and the dequantiser swaps them back.
                let negative = coefficient.is_negative() != (second && magnitude == 1);
                // A0 has its odd values on the positive side and A1 on the
                // negative side.
                let doubled = (magnitude << 1) as i32;
                let value = doubled - i32::from(negative == second);
                *coefficient = if negative { -value } else { value };
            }
        }
    }
}

/// A value of [`reconstruct`] in eighths, moved towards zero by one eighth
/// when its index has a magnitude of at most two (D.4.1).
pub(crate) const fn offset_eighths(value: i32) -> Option<i32> {
    if value.unsigned_abs() <= 4 {
        Some(8 * value - value.signum())
    } else {
        None
    }
}

/// The approximate reconstruction (D.4.2) of a coefficient in half steps with
/// the reconstruction offset of one half, which is odd only when its last
/// bit-plane is decoded. The last bit of such an index only steers the
/// trellis, so it counts as zero. A coefficient that lacks bit-planes stands,
/// since the last bit of its index already does.
pub(crate) const fn approximate(coefficient: i32) -> i32 {
    let magnitude = coefficient.unsigned_abs();
    if magnitude & 1 == 0 {
        return coefficient;
    }
    let index = magnitude >> 1 & !1;
    if index == 0 {
        return 0;
    }
    let value = (index << 1 | 1) as i32;
    if coefficient < 0 { -value } else { value }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::general_part1_fixture::trellis_indices;

    /// The coefficient that a Tier-1 decoder gives for an index.
    fn coefficient(index: i32) -> i32 {
        2 * index + index.signum()
    }

    fn reconstructed(indices: &[i32], width: usize) -> Vec<i32> {
        let mut coefficients = indices.iter().copied().map(coefficient).collect::<Vec<_>>();
        reconstruct(&mut coefficients, width, indices.len() / width);
        coefficients
    }

    /// A walk by hand through states 0, 4, 2, 1, 4, 6 and 3, of which 2, 6 and
    /// 3 use A1.
    #[test]
    fn indices_take_the_quantiser_of_their_state() {
        assert_eq!(
            reconstructed(&[3, 3, 2, 4, -4, 5, -3], 1),
            [5, 5, 4, 7, -8, 10, -5]
        );
        // The same states with each sign changed.
        assert_eq!(
            reconstructed(&[-3, -3, -2, -4, 4, -5, 3], 1),
            [-6, -6, -3, -8, 7, -9, 6]
        );
    }

    /// In a state that uses A1 the indices 1 and -1 stand for each other.
    #[test]
    fn the_smallest_indices_of_the_second_quantiser_swap_signs() {
        // States 0, 4, 2 and 5: only the third uses A1.
        assert_eq!(reconstructed(&[1, 1, 1, 1], 1), [1, 1, -1, 1]);
        assert_eq!(reconstructed(&[-1, -1, -1, -1], 1), [-2, -2, 2, -2]);
        // States 0, 4, 6 and 7.
        assert_eq!(reconstructed(&[1, 0, 0, -1], 1), [1, 0, 0, 2]);
    }

    /// The scan takes stripes of four rows, each column by column. An index of
    /// 1 followed by zeros leads from state 4 through 6, 7, 3, 5, 2 and 1 and
    /// back to 4, and the 2 somewhere after it tells which quantiser it met.
    #[test]
    fn the_state_follows_the_scan_of_the_code_block() {
        let (width, height) = (3, 6);
        // Rows 0 to 3 of each column, then rows 4 and 5.
        let scan = (0..width)
            .flat_map(|x| (0..4).map(move |y| y * width + x))
            .chain((0..width).flat_map(|x| (4..height).map(move |y| y * width + x)))
            .collect::<Vec<_>>();
        for first in 0..scan.len() {
            for second in first + 1..scan.len() {
                let mut indices = [0; 18];
                indices[scan[first]] = 1;
                indices[scan[second]] = 2;
                let expected = match (second - first) % 7 {
                    2 | 3 | 4 | 6 => 4,
                    _ => 3,
                };
                let values = reconstructed(&indices, width);
                assert_eq!(values[scan[first]], 1);
                assert_eq!(values[scan[second]], expected, "{first} {second}");
            }
        }
    }

    /// The two union quantisers name each multiple of their step once, and
    /// the largest index that a coefficient holds does not overflow.
    #[test]
    fn each_quantiser_names_each_of_its_values_once() {
        for prefix in [&[][..], &[1, 0]] {
            let mut values = (-9..=9)
                .map(|index| {
                    let indices = [prefix, &[index]].concat();
                    *reconstructed(&indices, 1).last().unwrap()
                })
                .collect::<Vec<_>>();
            values.sort_unstable();
            let negative = if prefix.is_empty() { 0 } else { 1 };
            let expected = (-9..=9)
                .map(|rank: i32| match rank.signum() {
                    -1 => 2 * rank + negative,
                    1 => 2 * rank - 1 + negative,
                    _ => 0,
                })
                .collect::<Vec<_>>();
            assert_eq!(values, expected);
        }
        const LARGEST: i32 = i32::MAX;
        let mut extremes = [LARGEST, -LARGEST, LARGEST, LARGEST, -LARGEST];
        reconstruct(&mut extremes, 1, 5);
        // States 0, 4, 2, 5 and 6, since each index is odd.
        assert_eq!(
            extremes,
            [
                LARGEST - 2,
                1 - LARGEST,
                LARGEST - 1,
                LARGEST - 2,
                2 - LARGEST
            ]
        );
    }

    #[test]
    fn small_values_move_towards_zero_by_an_eighth() {
        for (value, expected) in [
            (0, Some(0)),
            (1, Some(7)),
            (-1, Some(-7)),
            (-4, Some(-31)),
            (4, Some(31)),
            (5, None),
            (-5, None),
            (i32::MIN, None),
        ] {
            assert_eq!(offset_eighths(value), expected, "{value}");
        }
    }

    /// Trellis coded quantisation has a smaller squared error than a scalar
    /// quantiser of the signalled step, which is two of these units and gives
    /// 4/12. This trellis is known to gain about one decibel over that, which
    /// one with another connection would not.
    #[test]
    fn the_trellis_gains_a_decibel() {
        let mut seed = 0x9e37_79b9_u32;
        let values = (0..60_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f64::from(seed as i32) / f64::from(1 << 23)
            })
            .collect::<Vec<_>>();
        let indices = trellis_indices(&values);
        let error = values
            .iter()
            .zip(reconstructed(&indices, 1))
            .map(|(value, decoded)| (value - f64::from(decoded)).powi(2))
            .sum::<f64>()
            / values.len() as f64;
        assert!((0.25..0.27).contains(&error), "{error}");
    }

    /// Indices 1 to 5 whose last bit is decoded, and coefficients that end
    /// one and two bit-planes higher.
    #[test]
    fn an_approximate_index_has_no_last_bit() {
        for (value, expected) in [
            (0, 0),
            (3, 0),
            (5, 5),
            (7, 5),
            (9, 9),
            (11, 9),
            (6, 6),
            (12, 12),
            (20, 20),
        ] {
            assert_eq!(approximate(value), expected, "{value}");
            assert_eq!(approximate(-value), -expected, "{value}");
        }
    }
}
