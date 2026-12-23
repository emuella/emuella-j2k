//! Conversions from the PCS to the output colour spaces.

use crate::header::D50;
use crate::math::{clip_unit, power};
use crate::model::PcsColour;

/// ISO/IEC 15444-1:2024 Equation J-7: linear sRGB from D50 PCS XYZ, by row.
const PCS_TO_SRGB: [[f64; 3]; 3] = [
    [3.1337, -1.6173, -0.4907],
    [-0.9785, 1.9162, 0.0334],
    [0.0720, -0.2290, 1.4056],
];

impl PcsColour {
    /// The colour as CIE XYZ adapted to D50, on the scale of the PCS: the
    /// PCS white point is 0.9642, 1.0 and 0.8249.
    ///
    /// L\*a\*b\* is converted by the inverse of ICC.1:2010 A.3, without
    /// clipping, so L\*a\*b\* values that no surface has can give negative
    /// components.
    #[must_use]
    pub fn to_xyz(self) -> [f64; 3] {
        match self {
            Self::Xyz(xyz) => xyz,
            Self::Lab([lightness, a, b]) => {
                let y = (lightness + 16.0) / 116.0;
                let ratios = [y + a / 500.0, y, y - b / 200.0];
                core::array::from_fn(|index| D50[index] * inverse_lab_function(ratios[index]))
            }
        }
    }

    /// The colour as linear sRGB, by ISO/IEC 15444-1:2024 Equation J-7, which
    /// includes the chromatic adaptation from D50 to the white of sRGB.
    ///
    /// A colour outside the sRGB gamut has components outside 0 to 1.
    #[must_use]
    pub fn to_linear_srgb(self) -> [f64; 3] {
        let [x, y, z] = self.to_xyz();
        PCS_TO_SRGB.map(|row| row[0] * x + row[1] * y + row[2] * z)
    }

    /// The colour as sRGB values of 0 to 1: [`to_linear_srgb`], clipped to 0
    /// to 1 for each component and encoded by ISO/IEC 15444-1:2024 Equation
    /// J-8.
    ///
    /// [`to_linear_srgb`]: Self::to_linear_srgb
    #[must_use]
    pub fn to_srgb(self) -> [f64; 3] {
        self.to_linear_srgb().map(|component| {
            let linear = clip_unit(component);
            if linear <= 0.003_130_8 {
                12.92 * linear
            } else {
                1.055 * power(linear, 1.0 / 2.4) - 0.055
            }
        })
    }
}

/// The inverse of the function of ICC.1:2010 Equations A.7 to A.12. Its
/// straight piece also serves negative results, as 6.4 requires.
fn inverse_lab_function(value: f64) -> f64 {
    if value > 6.0 / 29.0 {
        value * value * value
    } else {
        (value - 4.0 / 29.0) * (108.0 / 841.0)
    }
}
