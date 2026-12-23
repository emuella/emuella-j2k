//! What an error in one coefficient adds to the squared error of the image:
//! the sub-band weights of ISO/IEC 15444-1:2024 J.13.4.1 (PDF page 214).
//!
//! `code_block_pass_squared_errors` of the Tier-1 crate gives the error of a
//! code-block after each coding pass, in squared steps of its sub-band. Its
//! product with [`Energies::band_weight`] and [`component_weight`] is that error in
//! squared units of the samples, which adds up over code-blocks as far as
//! their errors do not correlate (J.13.3, PDF page 213).
//!
//! Only sums and products of `f64` in a fixed order make a weight, so every
//! machine has the same one.

use emuella_j2k_transform::{
    TransformBand, inverse_irreversible_9_7_f64_line, inverse_irreversible_color_transform_f64,
};

use super::geometry::Orientation;
use super::{MAX_DECOMPOSITION_LEVELS, Result};

/// Samples in a line that holds a whole synthesis filter of either transform.
const LINE: usize = 16;

/// The furthest that two waveforms of the longer low-pass filter, of three
/// samples either side, can start apart and still overlap at the next level.
/// A step of k at one level is one of 2k less at most six at the finer one.
const REACH: usize = 6;

/// One level's synthesis: the samples that a unit low-pass and a unit
/// high-pass coefficient alone give.
struct Synthesis {
    low: [f64; LINE],
    high: [f64; LINE],
}

impl Synthesis {
    fn new(reversible: bool) -> Result<Self> {
        let (mut low, mut high) = ([0.0; LINE], [0.0; LINE]);
        if reversible {
            // Equations F-5 and F-6 (PDF page 142) without their rounding.
            low[..3].copy_from_slice(&[0.5, 1.0, 0.5]);
            high[..5].copy_from_slice(&[-0.125, -0.25, 0.75, -0.25, -0.125]);
        } else {
            // The low-pass half of a line comes first. A coefficient in the
            // middle of either half is out of reach of both ends.
            for (line, at) in [(&mut low, LINE / 4), (&mut high, 3 * LINE / 4 - 1)] {
                line[at] = 1.0;
                inverse_irreversible_9_7_f64_line(
                    line,
                    LINE / 2,
                    TransformBand::Low,
                    &mut [0.0; LINE],
                )?;
            }
        }
        Ok(Self { low, high })
    }
}

/// The squared length of the waveform that a unit coefficient gives along one
/// axis, by how many levels it is below the samples, then low-pass and
/// high-pass.
pub(super) struct Energies {
    levels: u8,
    by_depth: [[f64; 2]; MAX_DECOMPOSITION_LEVELS as usize + 1],
}

impl Energies {
    /// Those of a tile-component of `levels` decompositions.
    pub(super) fn new(reversible: bool, levels: u8) -> Result<Self> {
        let synthesis = Synthesis::new(reversible)?;
        // A coefficient of no level is a sample.
        let mut by_depth = [[1.0; 2]; MAX_DECOMPOSITION_LEVELS as usize + 1];
        // The inner product of two low-pass waveforms, by how many
        // coefficients they start apart: first those of the samples alone.
        let mut products = [0.0; REACH + 1];
        products[0] = 1.0;
        for energies in by_depth.iter_mut().skip(1).take(levels.into()) {
            *energies =
                [&synthesis.low, &synthesis.high].map(|filter| overlap(filter, &products, 0));
            products = core::array::from_fn(|apart| overlap(&synthesis.low, &products, 2 * apart));
        }
        Ok(Self { levels, by_depth })
    }

    /// The squared error that one step in one coefficient of a sub-band gives
    /// in its tile-component, away from the edges. `step` is the sub-band's
    /// step size, one under the reversible transform.
    pub(super) fn band_weight(&self, resolution: u8, orientation: Orientation, step: f64) -> f64 {
        let depth = usize::from(self.levels - resolution.saturating_sub(1));
        let (high_x, high_y) = orientation.high();
        let energy = |high| self.by_depth[depth][usize::from(high)];
        energy(high_x) * energy(high_y) * step * step
    }
}

/// The inner product of two waveforms that `filter` builds from those which
/// `products` describes, when the second starts `apart` of them later.
fn overlap(filter: &[f64; LINE], products: &[f64; REACH + 1], apart: usize) -> f64 {
    let mut sum = 0.0;
    for (first, left) in filter.iter().enumerate() {
        for (second, right) in filter.iter().enumerate() {
            if let Some(product) = products.get((apart + second).abs_diff(first)) {
                sum += left * right * product;
            }
        }
    }
    sum
}

/// The squared error that a unit error in transformed component `index` gives
/// in the first three components together.
pub(super) fn component_weight(reversible: bool, index: usize) -> Result<f64> {
    if reversible {
        // Equations G-6 to G-8 (PDF page 154) without their rounding: the
        // first component adds to all three, and either other one takes a
        // quarter from two of them and adds three quarters to the third.
        return Ok(if index == 0 { 3.0 } else { 11.0 / 16.0 });
    }
    let [first, second, third] =
        &mut core::array::from_fn(|component| [if component == index { 1.0 } else { 0.0 }]);
    inverse_irreversible_color_transform_f64(first, second, third)?;
    Ok([first, second, third]
        .iter()
        .fold(0.0, |sum, sample| sum + sample[0] * sample[0]))
}

#[cfg(test)]
mod tests {
    use std::vec;

    use emuella_j2k_transform::{
        ComponentSampleRange, Irreversible97Config, Irreversible97Edges, Reversible53Config,
        Reversible53Edges, inverse_irreversible_9_7_f64, inverse_reversible_5_3,
        inverse_reversible_color_transform,
    };

    use super::*;

    const SIDE: usize = 128;

    /// The energy of the image that one coefficient of a sub-band synthesises.
    fn synthesised(reversible: bool, levels: u8, resolution: u8, orientation: Orientation) -> f64 {
        let depth = levels - resolution.saturating_sub(1);
        // The middle of the band, which starts at `band` when it is high-pass.
        let band = SIDE >> depth;
        let (high_x, high_y) = orientation.high();
        let at = |high: bool| band / 2 + if high { band } else { 0 };
        let place = at(high_y) * SIDE + at(high_x);
        // Large enough that rounding to whole samples does not matter.
        let unit = if reversible { 1 << 20 } else { 1 };
        let mut whole = vec![0_i32; SIDE * SIDE];
        let mut real = vec![0.0_f64; SIDE * SIDE];
        whole[place] = unit;
        real[place] = 1.0;
        for side in (0..depth).rev().map(|finer| SIDE >> finer) {
            if reversible {
                let config = Reversible53Config {
                    width: side,
                    height: side,
                    stride: SIDE,
                    edges: Reversible53Edges::from_tile_origin(0, 0, side, side),
                    sample_range: ComponentSampleRange::signed(31),
                };
                inverse_reversible_5_3(&mut whole, config, &mut vec![0; 3 * SIDE]).unwrap();
            } else {
                let config = Irreversible97Config {
                    width: side,
                    height: side,
                    stride: SIDE,
                    edges: Irreversible97Edges::from_tile_origin(0, 0, side, side),
                };
                inverse_irreversible_9_7_f64(&mut real, config, &mut vec![0.0; 3 * SIDE]).unwrap();
            }
        }
        if reversible {
            let unit = f64::from(unit);
            whole
                .iter()
                .map(|&sample| (f64::from(sample) / unit).powi(2))
                .sum()
        } else {
            real.iter().map(|sample| sample * sample).sum()
        }
    }

    fn assert_near(actual: f64, expected: f64) {
        assert!(
            (actual / expected - 1.0).abs() < 1e-4,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn a_band_weighs_what_its_coefficients_synthesise() {
        for reversible in [true, false] {
            for levels in 0..=3 {
                for resolution in 0..=levels {
                    let bands: &[_] = if resolution == 0 {
                        &[Orientation::Ll]
                    } else {
                        &[Orientation::Hl, Orientation::Lh, Orientation::Hh]
                    };
                    for &orientation in bands {
                        let weight = Energies::new(reversible, levels).unwrap().band_weight(
                            resolution,
                            orientation,
                            1.0,
                        );
                        assert_near(
                            weight,
                            synthesised(reversible, levels, resolution, orientation),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_weight_grows_with_the_square_of_the_step() {
        let energies = Energies::new(false, 5).unwrap();
        let weight = |step| energies.band_weight(2, Orientation::Hl, step);
        assert_near(weight(0.5), weight(1.0) / 4.0);
        // The most levels there are.
        for reversible in [true, false] {
            let energies = Energies::new(reversible, 32).unwrap();
            let coarsest = energies.band_weight(0, Orientation::Ll, 1.0);
            assert!(coarsest.is_finite() && coarsest > 1e18, "{coarsest}");
        }
    }

    #[test]
    fn a_component_weighs_what_it_adds_to_the_three() {
        for index in 0..3 {
            // Red, green and blue less their luma, by the equations of G.2.
            let mut planes = [[0_i32]; 3];
            planes[index] = [1 << 20];
            let [first, second, third] = &mut planes;
            inverse_reversible_color_transform(first, second, third).unwrap();
            let energy = planes
                .iter()
                .map(|plane| (f64::from(plane[0]) / f64::from(1 << 20)).powi(2))
                .sum();
            assert_near(component_weight(true, index).unwrap(), energy);
        }
        // Equations G-12 to G-14 (PDF page 155), squared and added by hand.
        for (index, energy) in [
            (0, 3.0),
            (1, 0.344_13_f64.powi(2) + 1.772_f64.powi(2)),
            (2, 1.402_f64.powi(2) + 0.714_14_f64.powi(2)),
        ] {
            assert_near(component_weight(false, index).unwrap(), energy);
        }
    }
}
