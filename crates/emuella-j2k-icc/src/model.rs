//! The computational models of ICC.1:2010 Annex F that need no lookup table,
//! evaluated from device values to the profile connection space (PCS).

use crate::curve::Curve;
use crate::error::{Result, UnsupportedFeature, unsupported};
use crate::header::{ColourSpace, D50, DeviceClass, Header, Pcs};

/// A colour in the PCS, as colorimetric values rather than an encoding.
///
/// Values are relative to the PCS white point: XYZ of 0.9642, 1.0 and 0.8249,
/// or L\*a\*b\* of 100, 0 and 0 (ICC.1:2010 Table 14). The exception is the
/// ICC-absolute colorimetric intent of a [`Transform`], which states the scale
/// of its XYZ. Black-point compensation keeps this white point. Values are not
/// clipped or rounded to a PCS encoding.
///
/// [`Transform`]: crate::Transform
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PcsColour {
    /// PCSXYZ X, Y and Z.
    Xyz([f64; 3]),
    /// PCSLAB L\*, a\* and b\*.
    Lab([f64; 3]),
}

/// A monochrome profile's grey tone reproduction curve (ICC.1:2010 F.2).
#[derive(Clone, Debug, PartialEq)]
pub struct GreyModel {
    curve: Curve,
    pcs: Pcs,
}

impl GreyModel {
    pub(crate) fn check(header: &Header) -> Result<()> {
        if header.colour_space != ColourSpace::Grey {
            return Err(unsupported(
                UnsupportedFeature::Model,
                "the grey model needs a profile of grey data",
            ));
        }
        if header.class == DeviceClass::ColourSpace {
            return Err(unsupported(
                UnsupportedFeature::Model,
                "the grey model needs an input, display or output profile",
            ));
        }
        Ok(())
    }

    pub(crate) fn new(curve: Curve, pcs: Pcs) -> Self {
        Self { curve, pcs }
    }

    /// The PCS colour of a device value in 0 to 1: the PCS white point scaled
    /// by the curve's value. The device value is treated as
    /// [`Curve::evaluate`] treats its argument.
    #[must_use]
    pub fn evaluate(&self, device: f64) -> PcsColour {
        let connection = self.curve.evaluate(device);
        match self.pcs {
            Pcs::Xyz => PcsColour::Xyz(D50.map(|white| connection * white)),
            Pcs::Lab => PcsColour::Lab([connection * 100.0, 0.0, 0.0]),
        }
    }
}

/// A three-component matrix-based profile's curves and matrix (ICC.1:2010
/// F.3).
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixModel {
    curves: [Curve; 3],
    /// The red, green and blue matrix columns, each X, Y and Z.
    columns: [[f64; 3]; 3],
}

impl MatrixModel {
    pub(crate) fn check(header: &Header) -> Result<()> {
        if !matches!(header.class, DeviceClass::Input | DeviceClass::Display) {
            return Err(unsupported(
                UnsupportedFeature::Model,
                "the matrix model needs an input or display profile",
            ));
        }
        if header.colour_space.channels() != 3 {
            return Err(unsupported(
                UnsupportedFeature::Model,
                "the matrix model needs a profile of three-component data",
            ));
        }
        // ICC.1:2001-04 6.3.1.2 (PDF page 29) offers the model for any
        // three-component input, but 6.3.2.2 (PDF page 32) for RGB displays.
        if header.is_version_2()
            && header.class == DeviceClass::Display
            && header.colour_space != ColourSpace::Rgb
        {
            return Err(unsupported(
                UnsupportedFeature::Model,
                "the matrix model needs RGB data in a version 2 display profile",
            ));
        }
        if header.pcs != Pcs::Xyz {
            return Err(unsupported(
                UnsupportedFeature::Model,
                "the matrix model needs PCSXYZ",
            ));
        }
        Ok(())
    }

    pub(crate) fn new(curves: [Curve; 3], columns: [[f64; 3]; 3]) -> Self {
        Self { curves, columns }
    }

    /// The PCSXYZ colour of device values in 0 to 1, in the order of the
    /// profile's red, green and blue tags. Each device value is treated as
    /// [`Curve::evaluate`] treats its argument.
    #[must_use]
    pub fn evaluate(&self, device: [f64; 3]) -> PcsColour {
        let mut xyz = [0.0; 3];
        for ((curve, column), value) in self.curves.iter().zip(&self.columns).zip(device) {
            let linear = curve.evaluate(value);
            for (total, component) in xyz.iter_mut().zip(column) {
                *total += component * linear;
            }
        }
        PcsColour::Xyz(xyz)
    }
}
