//! Black-point compensation (ISO 18619:2015).
//!
//! The destination of every transform here is D50 XYZ, linear sRGB or sRGB.
//! None is defined by a lookup table and each is black where XYZ is zero, so
//! the destination's black point has a luminance of 0 and the curve fitting of
//! 4.2.5 does not apply. Clause references are to ISO 18619:2015.

use crate::error::{Error, Result, Signature, UnsupportedFeature, malformed, unsupported};
use crate::header::{ColourSpace, D50, Header, RenderingIntent};
use crate::profile::Profile;
use crate::to_device::ToCmyk;
use crate::transform::{Adjustment, Transform};

/// The place of 0 between -128 and 127, the ends of the a\* and b\* channels of
/// device data (ICC.1:2010 Table 13).
const NEUTRAL: f64 = 128.0 / 255.0;

/// The luminance of L\* 50, the lightest black point (4.2.3).
const LIGHTEST: f64 = {
    let root = (50.0 + 16.0) / 116.0;
    root * root * root
};

/// Refuse what is outside the inputs of 4.1 (PDF page 8). The device classes
/// that it names are those that this package reads.
pub(crate) fn check(header: &Header, intent: RenderingIntent) -> Result<()> {
    let refuse = |detail| {
        Err(unsupported(
            UnsupportedFeature::BlackPointCompensation,
            detail,
        ))
    };
    if intent == RenderingIntent::IccAbsoluteColorimetric {
        return refuse(
            "black-point compensation does not apply to the ICC-absolute colorimetric intent",
        );
    }
    match header.colour_space {
        ColourSpace::Grey | ColourSpace::Rgb | ColourSpace::Cmyk | ColourSpace::Lab => Ok(()),
        _ => refuse(
            "black-point compensation applies to grey, RGB, CMYK and L*a*b* data colour spaces only",
        ),
    }
}

/// The scale and offset of XYZ by which 4.2.6 and 4.2.7 (PDF pages 16 and 17)
/// move the black point of `transform`, which is that of `profile` without
/// compensation, to zero.
pub(crate) fn compensation(profile: &Profile<'_>, transform: &Transform<'_>) -> Result<Adjustment> {
    let scale = 1.0 / (1.0 - black_luminance(profile, transform)?);
    Ok(Adjustment {
        scale: [scale; 3],
        offset: D50.map(|white| (1.0 - scale) * white),
    })
}

/// The luminance of the source black point (4.2.3, PDF page 10).
///
/// The text finds its L\*, limits that to 50, sets a\* and b\* to zero and then
/// converts L\* to a luminance. L\* rises with luminance and does not depend on
/// the other components, so all of this is done in luminance.
fn black_luminance(profile: &Profile<'_>, transform: &Transform<'_>) -> Result<f64> {
    let mut black = f64::INFINITY;
    let mut consider = |device: &[f64]| {
        let colour = transform
            .evaluate(device)
            .ok_or_else(|| malformed("the profile's channels do not match its colour space"))?;
        black = black.min(colour.to_xyz()[1]);
        Ok(())
    };
    match profile.header().colour_space {
        ColourSpace::Lab => consider(&[0.0, NEUTRAL, NEUTRAL])?,
        ColourSpace::Cmyk => match perceptual_black(profile)? {
            Some(inks) => consider(&inks)?,
            // The vertices of 4.2.2.2 (PDF page 9), of which the darkest counts.
            None => {
                for inks in [
                    [0.0; 4],
                    [1.0; 4],
                    [0.0, 0.0, 0.0, 1.0],
                    [1.0, 1.0, 1.0, 0.0],
                ] {
                    consider(&inks)?;
                }
            }
        },
        // Every channel at one end of its range, for the one channel of grey
        // and the three of RGB.
        _ => {
            for value in [[0.0; 3], [1.0; 3]] {
                consider(&value[..transform.inputs()])?;
            }
        }
    }
    // A profile may give its black a luminance slightly below zero.
    Ok(black.clamp(0.0, LIGHTEST))
}

/// The inks that `profile` gives for L\*a\*b\* 0, 0, 0 under the perceptual
/// intent, or `None` when it has no transform to device values (3.9 and 4.2.3,
/// PDF pages 8 and 10).
fn perceptual_black(profile: &Profile<'_>) -> Result<Option<[f64; 4]>> {
    let tag = Signature(*b"B2A0");
    if let Some(element) = profile.tag(tag)? {
        return Ok(Some(ToCmyk::read(element, profile.header())?.black()));
    }
    // ICC.1:2010 8.10.2 gives the perceptual intent no other table.
    if profile.has_any(&[b"B2A1", b"B2A2"]) {
        return Err(Error::MissingTag { tag });
    }
    if !profile.header().is_version_2() && profile.has_any(&[b"B2D0", b"B2D1", b"B2D2", b"B2D3"]) {
        return Err(unsupported(
            UnsupportedFeature::FloatingPointTransform,
            "the profile has no transform from the PCS apart from floating-point BToD tags",
        ));
    }
    Ok(None)
}
