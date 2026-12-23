//! Rendering of samples through any ICC profile that `emuella-j2k-icc`
//! converts, as sRGB.
//!
//! Each unsigned `B`-bit sample is divided by its maximum, `2^B - 1`, to give
//! the device value that the profile's transform takes (ICC.1:2010 10.16 and
//! A.4). See docs/jp2-presentation.md for the contract.

use crate::*;
use alloc::vec::Vec;
use emuella_j2k_icc::{Error, Profile, RenderingIntent, Transform};

/// Most grid points of a lookup table that rendering one image may read. A
/// pixel of `n` channels reads up to `2^n`, so an image of four channels may
/// have 268,435,456 pixels, and one of fifteen 131,072.
const MAX_GRID_READS: u64 = 1 << 32;

/// One channel's samples among an image's bytes: a plane, or every `stride`th
/// sample of interleaved storage.
pub(crate) struct Channel<'a> {
    /// The storage from the channel's first sample onwards.
    pub(crate) samples: &'a [u8],
    /// Bytes from one sample of the channel to the next.
    pub(crate) stride: usize,
    pub(crate) format: SampleFormat,
}

impl Channel<'_> {
    fn device_value(&self, pixel: usize) -> f64 {
        let start = pixel * self.stride;
        let sample = &self.samples[start..start + self.format.bytes_per_sample()];
        let value = match self.format.byte_order {
            Some(SampleEndian::Big) => sample
                .iter()
                .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte)),
            // `apply_icc_profile` admits no other order above one byte.
            Some(SampleEndian::Little) | None => restricted_icc::native_unsigned(sample),
        };
        value as f64 / restricted_icc::maximum(self.format.bits_per_sample)
    }
}

/// How a caller asks for a profile's colours.
#[derive(Clone, Copy)]
pub(crate) struct Request {
    pub(crate) intent: RenderingIntent,
    pub(crate) black_point_compensation: bool,
}

/// The transform of `profile` for `request`. A profile that cannot be used is
/// a colour-model refusal, as a restricted one is.
pub(crate) fn transform(profile: &[u8], request: Request) -> Result<Transform<'_>> {
    Profile::parse(profile)
        .and_then(|profile| {
            if request.black_point_compensation {
                profile.transform_with_black_point_compensation(request.intent)
            } else {
                profile.transform(request.intent)
            }
        })
        .map_err(|error| match error {
            Error::OutOfMemory => sample_size_overflow(),
            _ => unsupported(UnsupportedFeature::ColorModel, alloc::format!("{error}")),
        })
}

/// Refuse an image whose conversion would take unbounded time.
pub(crate) fn check_work(transform: &Transform<'_>, pixels: u64) -> Result<()> {
    if pixels <= MAX_GRID_READS >> transform.inputs() {
        return Ok(());
    }
    Err(unsupported(
        UnsupportedFeature::ColorModel,
        "the image has too many pixels to convert with this many ICC channels; request component mode",
    ))
}

/// The format of the sRGB planes made from channels of `formats`: the finest
/// of their precisions, but at least 8 bits, in little-endian bytes. Channels
/// of few bits can combine to many colours.
pub(crate) fn output_format(
    formats: impl IntoIterator<Item = SampleFormat>,
) -> Result<SampleFormat> {
    let bits = formats
        .into_iter()
        .map(|format| format.bits_per_sample)
        .fold(8, u8::max);
    if bits > 32 {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "ICC rendering of samples above 32 bits is not implemented; request component mode",
        ));
    }
    SampleFormat::with_byte_order(bits, false, (bits > 8).then_some(SampleEndian::Little))
}

/// The R, G and B planes of `format` for `pixels` pixels of unsigned
/// `channels`, one for each input of `transform` and in its order.
pub(crate) fn render(
    transform: &Transform<'_>,
    channels: &[Channel<'_>],
    pixels: usize,
    format: SampleFormat,
) -> Result<[Vec<u8>; 3]> {
    let mismatch = || J2kError::InternalInvariant {
        message: "ICC channels disagree with the profile".into(),
    };
    let bytes = pixels
        .checked_mul(format.bytes_per_sample())
        .ok_or_else(sample_size_overflow)?;
    let mut planes: [Vec<u8>; 3] = Default::default();
    for plane in &mut planes {
        plane
            .try_reserve_exact(bytes)
            .map_err(|_| sample_size_overflow())?;
    }
    let mut device = alloc::vec![0.0; channels.len()];
    for pixel in 0..pixels {
        for (value, channel) in device.iter_mut().zip(channels) {
            *value = channel.device_value(pixel);
        }
        let colour = transform.evaluate(&device).ok_or_else(mismatch)?;
        for (plane, encoded) in planes.iter_mut().zip(colour.to_srgb()) {
            restricted_icc::push_quantised(plane, encoded, format);
        }
    }
    Ok(planes)
}

/// Convert decoded components to sRGB with an ICC profile.
///
/// `image` holds the profile's device channels only, one component for each
/// and in the profile's order, such as C, M, Y and K. [`DecodeMode::Components`]
/// gives such an image; [`DecodeOptions::requested_components`] selects and
/// orders the components. An unsigned `B`-bit sample is divided by `2^B - 1` to
/// give the device value, for every colour space, L\*a\*b\* included. The
/// image's [`ColorModel`] is not read.
///
/// `profile` is one whole ICC profile, of the versions, classes and transforms
/// that the `emuella-j2k-icc` package converts. This function does not look
/// for one in a file. To render a JP2 or JPH file by the profile, palette and
/// channel definitions it carries, set [`DecodeOptions::any_icc_profile`].
///
/// The result has three planes, R, G and B, on the grid of the components.
/// Their precision is the greatest of the components' precisions and 8 bits,
/// with little-endian storage above 8 bits. Colours outside sRGB are clipped.
/// [`apply_icc_profile_with_black_point_compensation`] also adjusts the
/// profile's black.
///
/// # Errors
/// - [`J2kError::InvalidParameter`] when the image's data and descriptions
///   disagree, it does not have one component for each channel, or a sample
///   format has a precision of zero bits, or more than one byte without a byte
///   order.
/// - [`J2kError::Unsupported`] for a profile that cannot be used, for signed
///   samples, which the ICC does not map, for samples above 32 bits, for
///   components on different grids, and for an image of more than `2^(32 - n)`
///   pixels with `n` channels, since each pixel can read `2^n` grid points of
///   a lookup table.
pub fn apply_icc_profile(image: &Image, profile: &[u8], intent: RenderingIntent) -> Result<Image> {
    let request = Request {
        intent,
        black_point_compensation: false,
    };
    convert(image, profile, request)
}

/// Convert decoded components to sRGB with an ICC profile, as
/// [`apply_icc_profile`] does, with the black-point compensation of ISO
/// 18619:2015.
///
/// The luminance of the darkest colour that the profile can give then becomes 0,
/// white does not move, and the colours between are scaled in CIE XYZ before the
/// conversion to sRGB. A darkest colour lighter than L\* 50 counts as one of L\*
/// 50, so it stays above black, and one with a tint can keep a trace of it.
///
/// Any profile that [`apply_icc_profile`] uses may be given, also one that Part 1
/// admits. To render a file so, set
/// [`DecodeOptions::icc_black_point_compensation`].
///
/// # Errors
/// - Those of [`apply_icc_profile`].
/// - [`J2kError::Unsupported`] also for the ICC-absolute colorimetric intent,
///   for a profile of data other than grey, RGB, CMYK and L\*a\*b\*, and for a
///   CMYK profile whose transforms to CMYK lack a usable one for the
///   perceptual intent, from which its black is found.
pub fn apply_icc_profile_with_black_point_compensation(
    image: &Image,
    profile: &[u8],
    intent: RenderingIntent,
) -> Result<Image> {
    let request = Request {
        intent,
        black_point_compensation: true,
    };
    convert(image, profile, request)
}

fn convert(image: &Image, profile: &[u8], request: Request) -> Result<Image> {
    let invalid = |message| J2kError::InvalidParameter {
        parameter: "image",
        message,
    };
    let transform = transform(profile, request)?;
    let components = &image.component_info;
    if components.len() != transform.inputs() {
        return Err(invalid(
            "the image must have one component for each channel of the ICC profile",
        ));
    }
    let formats = || components.iter().map(|component| component.sample_format);
    if formats().any(|format| format.bits_per_sample == 0) {
        return Err(invalid("the image's samples have a precision of zero bits"));
    }
    if formats().any(|format| format.bytes_per_sample() > 1 && format.byte_order.is_none()) {
        return Err(invalid(
            "the image's samples have more than one byte and no byte order",
        ));
    }
    let first = &components[0];
    let grid = |component: &ComponentInfo| {
        (
            (component.width, component.height),
            (component.x_origin, component.y_origin),
            (
                component.horizontal_separation,
                component.vertical_separation,
            ),
        )
    };
    if components.iter().any(|other| grid(other) != grid(first)) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "ICC conversion needs every component on one sample grid",
        ));
    }
    if formats().any(|format| format.signed) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "ICC conversion maps unsigned samples only",
        ));
    }
    let format = output_format(formats())?;
    let count = u64::from(first.width) * u64::from(first.height);
    check_work(&transform, count)?;
    let pixels = usize::try_from(count).map_err(|_| sample_size_overflow())?;
    let holds = |samples: &[u8], stride: usize| pixels.checked_mul(stride) == Some(samples.len());
    let channels = match &image.data {
        ImageData::Planes(planes) => {
            let channels = planes
                .iter()
                .zip(formats())
                .map(|(samples, format)| Channel {
                    samples,
                    stride: format.bytes_per_sample(),
                    format,
                })
                .collect::<Vec<_>>();
            if planes.len() != components.len()
                || channels
                    .iter()
                    .any(|channel| !holds(channel.samples, channel.stride))
            {
                return Err(invalid("the image's planes disagree with its descriptions"));
            }
            channels
        }
        ImageData::Interleaved(samples) => {
            let bytes = first.sample_format.bytes_per_sample();
            let stride = components.len() * bytes;
            if formats().any(|format| format != first.sample_format) || !holds(samples, stride) {
                return Err(invalid(
                    "the image's interleaved samples disagree with its descriptions",
                ));
            }
            (0..components.len())
                .map(|channel| Channel {
                    samples: samples.get(channel * bytes..).unwrap_or_default(),
                    stride,
                    format: first.sample_format,
                })
                .collect()
        }
    };
    let info = ImageInfo::new(
        first.width,
        first.height,
        3,
        format,
        ColorModel::Rgb,
        ComponentLayout::Planar,
    )?;
    let planes = render(&transform, &channels, pixels, format)?;
    let component_info = (0..3)
        .map(|_| ComponentInfo {
            source_component: None,
            sample_format: format,
            ..first.clone()
        })
        .collect();
    Ok(Image {
        info,
        component_info,
        data: ImageData::Planes(planes.into()),
    })
}
