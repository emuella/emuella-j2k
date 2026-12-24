//! The colourspace of a compositing layer (M.11.7.2 to M.11.7.4, pages 193 to
//! 202) and the conversion of its colours to sRGB.

use super::channels::{Number, power_of_two};
use crate::general_presentation::{channel_format, sycc_to_rgb};
use crate::*;
use alloc::format;
use emuella_j2k_icc::{PcsColour, Transform};

/// What `render` gives for the specification of highest precedence among those
/// that it does not refuse as unsupported, the first of them when several have
/// it (M.11.7.2, page 194). The refusal is that of the first choice.
pub(super) fn choose<'a, T>(
    specifications: &'a [JpxColorSpecification<'_>],
    mut render: impl FnMut(&'a JpxColorSpecification<'_>) -> Result<T>,
) -> Result<T> {
    let mut ordered = specifications.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|one| core::cmp::Reverse(one.precedence));
    let mut refusal = None;
    for specification in ordered {
        match render(specification) {
            Err(J2kError::Unsupported { feature, detail }) => {
                refusal.get_or_insert(J2kError::Unsupported { feature, detail });
            }
            other => return other,
        }
    }
    Err(refusal.unwrap_or_else(|| {
        refused("the layer has no colour specification of a method that the standard lists")
    }))
}

/// A colourspace that a layer is rendered from.
pub(super) enum Colour<'a> {
    Greyscale,
    SRgb,
    /// One bit, where 0 is white (`true`) or black.
    BiLevel(bool),
    Cmyk,
    SYcc,
    Lab(Lab),
    RestrictedIcc(Box<restricted_icc::Profile>),
    AnyIcc(Box<Transform<'a>>),
    CodePoints(Box<h273::Colour>),
}

/// The range and the offset of L*, a* and b* (Equation M-18, page 199).
#[derive(Clone, Copy)]
pub(super) struct Lab([(f64, f64); 3]);

/// The IL value of illuminant D50 (Table M.29, page 200).
const D50: u32 = 0x0044_3530;

impl<'a> Colour<'a> {
    /// The colourspace that a colour specification states.
    pub(super) fn new(method: &'a JpxColorMethod<'_>, options: &DecodeOptions) -> Result<Self> {
        let any_icc = options.any_icc_profile.map(|intent| icc::Request {
            intent,
            black_point_compensation: options.icc_black_point_compensation,
        });
        match method {
            JpxColorMethod::Enumerated { space, parameters } => enumerated(*space, parameters),
            JpxColorMethod::RestrictedIcc(profile) => {
                match (restricted_icc::parse(profile), any_icc) {
                    (Ok(profile), _) => Ok(Self::RestrictedIcc(Box::new(profile))),
                    (Err(refusal), None) => Err(refusal),
                    (Err(error @ J2kError::AllocationFailed { .. }), _) => Err(error),
                    (Err(_), Some(request)) => {
                        Ok(Self::AnyIcc(Box::new(icc::transform(profile, request)?)))
                    }
                }
            }
            JpxColorMethod::AnyIcc(profile) => match any_icc {
                Some(request) => Ok(Self::AnyIcc(Box::new(icc::transform(profile, request)?))),
                None => Err(refused(
                    "an any-ICC colour specification is rendered only when the any_icc_profile \
                     decode option is set",
                )),
            },
            JpxColorMethod::Vendor { .. } => Err(refused(
                "a colour specification of the vendor method has no meaning that the file states",
            )),
            JpxColorMethod::Parameterized {
                primaries,
                transfer,
                matrix,
                full_range,
            } => {
                let points = ColorCodePoints::new(*primaries, *transfer, *matrix, *full_range);
                Ok(Self::CodePoints(Box::new(h273::Colour::new(points)?)))
            }
            _ => Err(refused("a colour specification method is not known")),
        }
    }

    /// The colour channels of the space.
    pub(super) fn channels(&self) -> usize {
        match self {
            Self::Greyscale | Self::BiLevel(_) => 1,
            Self::SRgb | Self::SYcc | Self::Lab(_) | Self::CodePoints(_) => 3,
            Self::Cmyk => 4,
            Self::RestrictedIcc(profile) => profile.colours(),
            Self::AnyIcc(transform) => transform.inputs(),
        }
    }

    /// Whether the image is grey. Any ICC profile gives red, green and blue.
    pub(super) fn is_grey(&self) -> bool {
        self.channels() == 1 && !matches!(self, Self::AnyIcc(_))
    }

    /// The conversion of `colours`, and the format that it gives them unless
    /// each keeps its own.
    pub(super) fn conversion(
        self,
        colours: &[Number],
    ) -> Result<(Conversion<'a>, Option<SampleFormat>)> {
        let precision = colours.iter().map(Number::precision).fold(1, u8::max);
        let conversion = match self {
            Self::BiLevel(_)
                if colours
                    .iter()
                    .any(|number| !number.is_exact() || number.bits() != 1) =>
            {
                return Err(super::invalid(
                    "a bi-level layer has samples that are not unsigned integers of one bit",
                ));
            }
            Self::BiLevel(true) => Conversion::Inverted,
            Self::Cmyk if colours.iter().any(Number::signed) => {
                return Err(refused(
                    "enumerated CMYK has no stated value for a signed sample of 0",
                ));
            }
            Self::Greyscale | Self::SRgb | Self::BiLevel(false) | Self::Cmyk => {
                if colours.iter().all(Number::is_exact) {
                    return Ok((Conversion::Exact, None));
                }
                Conversion::Scaled
            }
            Self::SYcc => Conversion::SYcc,
            Self::Lab(lab) => {
                let format = channel_format(precision.max(8), false)?;
                return Ok((Conversion::Lab(lab), Some(format)));
            }
            Self::CodePoints(colour) => {
                let [first, second, third] = colours else {
                    return Err(super::disagreement());
                };
                let channel = |number: &Number| h273::Channel {
                    bits: number.bits(),
                    signed: number.signed(),
                    integer: number.is_integer(),
                    maximum: number.maximum,
                };
                let channels = [first, second, third].map(channel);
                Conversion::CodePoints(Box::new(colour.conversion(channels)?))
            }
            Self::RestrictedIcc(_) | Self::AnyIcc(_) if colours.iter().any(Number::signed) => {
                return Err(refused(
                    "the ICC maps unsigned channel values only, so a signed one has no colour",
                ));
            }
            Self::RestrictedIcc(profile) => Conversion::RestrictedIcc(profile),
            Self::AnyIcc(transform) => {
                let format = channel_format(precision, false)?;
                let format = icc::output_format([format])?;
                return Ok((Conversion::AnyIcc(transform), Some(format)));
            }
        };
        Ok((conversion, Some(channel_format(precision, false)?)))
    }
}

/// How the numbers of the colour channels become the samples of the image.
pub(super) enum Conversion<'a> {
    /// The samples are given as they are.
    Exact,
    /// Each is a part of the nominal maximum.
    Scaled,
    /// The same, where 0 is white.
    Inverted,
    SYcc,
    Lab(Lab),
    RestrictedIcc(Box<restricted_icc::Profile>),
    AnyIcc(Box<Transform<'a>>),
    CodePoints(Box<h273::Conversion>),
}

impl Conversion<'_> {
    /// The colours of the image for the values `device` of `numbers`, in
    /// samples whose greatest is `steps`, neither rounded nor clipped.
    pub(super) fn convert(
        &self,
        device: &[f64],
        numbers: &[Number],
        steps: f64,
    ) -> Option<[f64; 4]> {
        let part = |index: usize, whole: f64| device[index] * (whole / numbers[index].maximum);
        let rgb = match self {
            Self::Exact => return None,
            Self::Scaled | Self::Inverted => {
                let mut scaled = [0.0; 4];
                for (index, value) in scaled.iter_mut().enumerate() {
                    // Grey is repeated.
                    let from = if numbers.len() == 1 { 0 } else { index };
                    if from < numbers.len() {
                        *value = part(from, steps);
                    }
                }
                if matches!(self, Self::Inverted) {
                    scaled = scaled.map(|value| steps - value);
                }
                return Some(scaled);
            }
            Self::SYcc => {
                // In the 0 to 255 framework of the colourspace, in which a
                // signed chroma value of 0 is 128 (M.11.7.2, page 193).
                let chroma = |index: usize| {
                    if numbers[index].signed() {
                        128.0 + part(index, 127.0)
                    } else {
                        part(index, 255.0)
                    }
                };
                let rgb = sycc_to_rgb([part(0, 255.0), chroma(1), chroma(2)]);
                rgb.map(|value| value * (steps / 255.0))
            }
            Self::Lab(lab) => {
                let mut value = [0.0; 3];
                for (index, value) in value.iter_mut().enumerate() {
                    *value = lab.value(index, device[index], &numbers[index]);
                }
                PcsColour::Lab(value).to_srgb().map(|value| value * steps)
            }
            Self::CodePoints(conversion) => {
                let samples = *device.first_chunk::<3>()?;
                conversion.convert(samples).map(|value| value * steps)
            }
            Self::RestrictedIcc(profile) => icc_colour(device, numbers, |device| {
                profile
                    .evaluate(device)
                    .map(|rgb| rgb.map(|value| value * steps))
            })?,
            Self::AnyIcc(transform) => icc_colour(device, numbers, |device| {
                let colour = transform.evaluate(device)?;
                Some(colour.to_srgb().map(|value| value * steps))
            })?,
        };
        Some([rgb[0], rgb[1], rgb[2], 0.0])
    }
}

/// Convert the device values, each a part of its nominal maximum, by `convert`.
fn icc_colour(
    device: &[f64],
    numbers: &[Number],
    convert: impl Fn(&[f64]) -> Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    // An ICC profile has 15 device channels at most.
    let mut parts = [0.0; 15];
    let parts = parts.get_mut(..device.len())?;
    for ((part, value), number) in parts.iter_mut().zip(device).zip(numbers) {
        *part = value / number.maximum;
    }
    convert(parts)
}

impl Lab {
    /// L*, a* or b* of `encoded`, by Equation M-18 solved for it.
    fn value(&self, index: usize, encoded: f64, number: &Number) -> f64 {
        let (range, offset) = self.0[index];
        // The nominal maximum of integers is 2^n - 1, and that of others is 1.
        let above = if number.is_integer() && number.maximum > 1.0 {
            number.maximum + 1.0
        } else {
            1.0
        };
        let step = above * power_of_two(-i64::from(number.bits()));
        (encoded - step * offset) * range / number.maximum
    }

    fn new(parameters: &[u8]) -> Result<Self> {
        let Some(fields) = parameters.first_chunk::<28>() else {
            // The text gives default ranges and offsets, and no illuminant.
            return Err(refused(
                "enumerated CIELab without parameters has no illuminant that ISO/IEC 15444-2 \
                 states",
            ));
        };
        let field = |index: usize| {
            let at = index * 4;
            u32::from_be_bytes([fields[at], fields[at + 1], fields[at + 2], fields[at + 3]])
        };
        if field(6) != D50 {
            return Err(refused(
                "enumerated CIELab is implemented for illuminant D50 only",
            ));
        }
        let part = |index: usize| (f64::from(field(index)), f64::from(field(index + 1)));
        let parts = [part(0), part(2), part(4)];
        if parts.iter().any(|(range, _)| *range == 0.0) {
            return Err(super::invalid("enumerated CIELab has a range of 0"));
        }
        Ok(Self(parts))
    }
}

/// An enumerated colourspace (Table M.25, pages 196 and 197, and Part 1, Table
/// I.10).
fn enumerated<'a>(space: u32, parameters: &[u8]) -> Result<Colour<'a>> {
    let needs = |name: &str, text: &str| {
        Err(refused(format!(
            "enumerated colourspace {space}, {name}, is not implemented: it is defined by {text}"
        )))
    };
    match space {
        0 => Ok(Colour::BiLevel(true)),
        1 => needs("YCbCr(1)", "Rec. ITU-R BT.601-5 and BT.709-4"),
        3 => needs("YCbCr(2)", "Rec. ITU-R BT.601-5"),
        4 => needs("YCbCr(3)", "Rec. ITU-R BT.601-5"),
        9 => needs("PhotoYCC", "Photo CD documents"),
        11 => Err(refused(
            "enumerated colourspace 11, CMY, has no conversion that the standard states",
        )),
        12 => Ok(Colour::Cmyk),
        13 => needs("YCCK", "Rec. ITU-R BT.601-5"),
        14 => Lab::new(parameters).map(Colour::Lab),
        15 => Ok(Colour::BiLevel(false)),
        16 => Ok(Colour::SRgb),
        17 => Ok(Colour::Greyscale),
        18 => Ok(Colour::SYcc),
        19 => needs("CIEJab", "CIE Publication 131"),
        20 => needs("e-sRGB", "PIMA 7667"),
        21 => needs("ROMM-RGB", "ISO 22028-2"),
        22 => needs("YPbPr(1125/60)", "Rec. ITU-R BT.709-3"),
        23 => needs("YPbPr(1250/50)", "Rec. ITU-R BT.709-3"),
        24 => needs("e-sYCC", "PIMA 7667"),
        25 => needs("scRGB", "IEC 61966-2-2"),
        26 => needs("scRGB grey scale", "IEC 61966-2-2"),
        _ => Err(refused(format!(
            "enumerated colourspace {space} is not one that ISO/IEC 15444-2 lists"
        ))),
    }
}

fn refused(detail: impl Into<String>) -> J2kError {
    unsupported(UnsupportedFeature::ColorModel, detail)
}
