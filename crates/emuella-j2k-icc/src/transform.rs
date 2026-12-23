//! The transform from device values to the PCS that a profile gives for a
//! rendering intent (ICC.1:2010 6.2, 6.3 and 8.10.2, and ICC.1:2001-04 0.8,
//! 6.3 and Annex A for version 2).

use crate::black_point;
use crate::element::{type_signature, xyz_element};
use crate::error::{Error, Result, Signature, UnsupportedFeature, malformed, unsupported};
use crate::header::{ColourSpace, D50, DeviceClass, Pcs, RenderingIntent, is_d50};
use crate::lut::{Lut, LutType};
use crate::model::{GreyModel, MatrixModel, PcsColour};
use crate::profile::Profile;

/// The transform from device values to colour that a profile gives for one
/// rendering intent, from [`Profile::transform`] or
/// [`Profile::transform_with_black_point_compensation`].
///
/// It borrows the profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Transform<'a> {
    model: Model<'a>,
    /// What the ICC-absolute colorimetric intent or black-point compensation
    /// does to the model's XYZ.
    adjustment: Option<Adjustment>,
}

/// A scale and offset of XYZ, by component.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Adjustment {
    pub(crate) scale: [f64; 3],
    pub(crate) offset: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a caller holds one transform for a whole image"
)]
enum Model<'a> {
    Lut(Lut<'a>, Pcs),
    Grey(GreyModel),
    Matrix(MatrixModel),
}

impl<'a> Transform<'a> {
    pub(crate) fn new(profile: &Profile<'a>, intent: RenderingIntent) -> Result<Self> {
        let model = Model::select(profile, intent)?;
        let adjustment = match intent {
            RenderingIntent::IccAbsoluteColorimetric => Some(Adjustment {
                scale: absolute_scale(profile)?,
                offset: [0.0; 3],
            }),
            _ => None,
        };
        Ok(Self { model, adjustment })
    }

    pub(crate) fn with_black_point_compensation(
        profile: &Profile<'a>,
        intent: RenderingIntent,
    ) -> Result<Self> {
        black_point::check(profile.header(), intent)?;
        let transform = Self::new(profile, intent)?;
        let adjustment = black_point::compensation(profile, &transform)?;
        Ok(Self {
            adjustment: Some(adjustment),
            ..transform
        })
    }

    /// The number of device channels, 1 to 15.
    #[must_use]
    pub const fn inputs(&self) -> usize {
        match &self.model {
            Model::Lut(lut, _) => lut.inputs(),
            Model::Grey(_) => 1,
            Model::Matrix(_) => 3,
        }
    }

    /// The colour of `device`, or `None` unless `device` holds
    /// [`inputs`](Self::inputs) values.
    ///
    /// Device values are 0 to 1, in the channel order of ICC.1:2010 Table 38,
    /// and each is treated as [`Curve::evaluate`] treats its argument. This
    /// holds for every data colour space, Lab included: a channel's value is
    /// its place between the least and greatest values of its encoding.
    ///
    /// The colour is relative to the PCS white point, except that the
    /// ICC-absolute colorimetric intent gives XYZ relative to a perfect
    /// diffuser, in which the medium's white is its media white point.
    /// Black-point compensation gives XYZ, in which colours darker than the
    /// profile's black point have a luminance below 0.
    ///
    /// A lookup table's cost grows with the number of channels as
    /// [`Lut::evaluate`] states.
    ///
    /// [`Curve::evaluate`]: crate::Curve::evaluate
    #[must_use]
    pub fn evaluate(&self, device: &[f64]) -> Option<PcsColour> {
        let colour = match &self.model {
            Model::Lut(lut, pcs) => decode(lut.lut_type(), *pcs, lut.evaluate(device)?),
            Model::Grey(model) => {
                let [value] = *device.as_array()?;
                model.evaluate(value)
            }
            Model::Matrix(model) => model.evaluate(*device.as_array()?),
        };
        Some(match &self.adjustment {
            Some(Adjustment { scale, offset }) => {
                let xyz = colour.to_xyz();
                PcsColour::Xyz(core::array::from_fn(|index| {
                    scale[index] * xyz[index] + offset[index]
                }))
            }
            None => colour,
        })
    }
}

impl<'a> Model<'a> {
    /// Apply the precedence of 8.10.2: the lookup table of the intent, then
    /// that of the perceptual intent, then the curves and matrix.
    ///
    /// The floating-point tags that it ranks first are not supported here, so
    /// it passes over them.
    fn select(profile: &Profile<'a>, intent: RenderingIntent) -> Result<Self> {
        let designated = match intent {
            RenderingIntent::Perceptual => b"A2B0",
            RenderingIntent::MediaRelativeColorimetric
            | RenderingIntent::IccAbsoluteColorimetric => b"A2B1",
            RenderingIntent::Saturation => b"A2B2",
        };
        for tag in [designated, b"A2B0"] {
            if let Some(element) = profile.tag(Signature(*tag))? {
                return Self::lut(profile, element);
            }
        }
        Self::without_lut(profile).map_err(|error| match error {
            Error::MissingTag { .. } if has_floating_point_transform(profile) => unsupported(
                UnsupportedFeature::FloatingPointTransform,
                "the profile has no transform for the intent apart from floating-point DToB tags",
            ),
            error => error,
        })
    }

    fn lut(profile: &Profile<'a>, element: &'a [u8]) -> Result<Self> {
        let header = profile.header();
        let element_type = type_signature(element)?;
        // ICC.1:2001-04 6.4.1 to 6.4.3 (PDF pages 38 to 39).
        if header.is_version_2() && !matches!(&element_type, b"mft1" | b"mft2") {
            return Err(malformed(
                "a version 2 lookup table is neither lut8Type nor lut16Type",
            ));
        }
        // Before the tables, whose contents would have no meaning.
        if header.pcs == Pcs::Xyz && element_type == *b"mft1" {
            return Err(unsupported(
                UnsupportedFeature::LookupTable,
                "a lut8Type has no encoding of PCSXYZ",
            ));
        }
        // A version 2 matrix applies to any input in XYZ (ICC.1:2001-04 6.5.7
        // and 6.5.8, PDF pages 55 and 58), a version 4 one to PCSXYZ only.
        let xyz_data = header.is_version_2() && header.colour_space == ColourSpace::Xyz;
        let lut = Lut::read(element, xyz_data)?;
        if lut.inputs() != header.colour_space.channels() {
            return Err(malformed(
                "a lookup table's inputs do not match the data colour space",
            ));
        }
        Ok(Self::Lut(lut, header.pcs))
    }

    /// The model of a class, data colour space and PCS for which clause 8
    /// offers one without a lookup table.
    fn without_lut(profile: &Profile<'a>) -> Result<Self> {
        let header = profile.header();
        if GreyModel::check(header).is_ok() {
            profile.grey_model().map(Self::Grey)
        } else if MatrixModel::check(header).is_ok() {
            profile.matrix_model().map(Self::Matrix)
        } else {
            Err(Error::MissingTag {
                tag: Signature(*b"A2B0"),
            })
        }
    }
}

/// Version 2 does not define these tags, so they mean nothing in it.
fn has_floating_point_transform(profile: &Profile<'_>) -> bool {
    !profile.header().is_version_2() && profile.has_any(&[b"D2B0", b"D2B1", b"D2B2", b"D2B3"])
}

/// The factors of Equations 4 to 6 (6.3.2.2, and ICC.1:2001-04 A.1, PDF page
/// 75, for version 2).
fn absolute_scale(profile: &Profile<'_>) -> Result<[f64; 3]> {
    let white = xyz_element(profile.required(b"wtpt")?)?;
    if white.iter().any(|component| *component < 0.0) {
        return Err(malformed("the media white point has a negative value"));
    }
    // ICC.1:2001-04 A.3.1.1 (PDF page 77) only recommends this white point, for
    // a viewer who adapts to the display.
    let header = profile.header();
    if header.class == DeviceClass::Display && !header.is_version_2() && !is_d50(white) {
        return Err(malformed(
            "a display profile's media white point is not the PCS illuminant",
        ));
    }
    Ok(core::array::from_fn(|index| white[index] / D50[index]))
}

/// The PCS colour of a lookup table's output, whose values are the integers
/// of an encoding over the greatest of them.
///
/// Interpolated values are not rounded to an integer first (6.3.4.1, NOTE 2).
fn decode(lut_type: LutType, pcs: Pcs, [x, y, z]: [f64; 3]) -> PcsColour {
    match (pcs, lut_type) {
        // Table 11: 8000h is 1.0.
        (Pcs::Xyz, _) => PcsColour::Xyz([x, y, z].map(|value| value * (65535.0 / 32768.0))),
        // Tables 39 and 40: FF00h is 100.0 and 127.0, and 8000h is 0. Values
        // of L* above 100 are not to be used, while those of a* and b* above
        // 127 are valid. ICC.1:2001-04 Tables 81 and 82 (PDF page 76) say the
        // same for version 2.
        (Pcs::Lab, LutType::Lut16) => PcsColour::Lab([
            (x * (65535.0 / 65280.0)).min(1.0) * 100.0,
            y * (65535.0 / 256.0) - 128.0,
            z * (65535.0 / 256.0) - 128.0,
        ]),
        // Tables 12 and 13.
        (Pcs::Lab, LutType::Lut8 | LutType::LutAToB) => {
            PcsColour::Lab([x * 100.0, y * 255.0 - 128.0, z * 255.0 - 128.0])
        }
    }
}
