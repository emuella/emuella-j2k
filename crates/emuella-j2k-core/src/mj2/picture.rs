//! Decoding the pictures of a frame.
//!
//! The JP2 Header box of a sample entry applies to each frame as that of a JP2
//! file does to its image (ISO/IEC 15444-3:2007, 6.1, PDF page 10). So a
//! codestream is decoded as the JP2 file that the two make, by the same
//! functions that decode JP2 files. Its colour, palette, channels and opacity,
//! and what is refused, are then those of the JP2 reader.

use super::weave::{check_region, crop, detach, weave};
use super::{Mj2Codestream, Mj2FieldCoding, Mj2FieldOrder, Mj2Sample};
use crate::container::mj2;
use crate::*;
use alloc::vec::Vec;

/// One frame of a Motion JPEG 2000 track, with the description that applies to
/// it.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Mj2Frame<'t, 'a> {
    /// The sample that holds the frame, with its times.
    pub sample: Mj2Sample<'a>,
    /// The codestream of the whole frame, or of the field stored first.
    pub first: Mj2Codestream<'a>,
    /// The codestream of the field stored second, where the frame has two.
    pub second: Option<Mj2Codestream<'a>>,
    description: &'t mj2::FrameDescription<'a>,
}

/// Which picture of a frame to decode.
///
/// The fields are for a frame that has a codestream for each. They are stored
/// in the order in which they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mj2Picture {
    /// The whole frame. Where it has two fields their lines are put back in
    /// their places, the first line of the frame from the top field.
    Frame,
    /// The field stored first, alone.
    FirstField,
    /// The field stored second, alone.
    SecondField,
    /// The field that has the first line of the frame, alone.
    TopField,
    /// The field that has the second line of the frame, alone.
    BottomField,
}

/// Which lines of a frame a codestream has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lines {
    All,
    Top,
    Bottom,
    /// Those of one of the fields, and the file does not say which.
    EitherField,
}

/// The codestreams that make a picture.
enum Codestreams<'a> {
    One(Mj2Codestream<'a>, Lines),
    Fields {
        top: Mj2Codestream<'a>,
        bottom: Mj2Codestream<'a>,
    },
}

impl<'t, 'a> Mj2Frame<'t, 'a> {
    pub(super) fn new(track: &'t mj2::Track<'a>, frame: mj2::Frame<'a>) -> Result<Self> {
        let description = match &track.media {
            mj2::Media::Video { descriptions, .. } => descriptions.get(frame.sample.description),
            _ => None,
        };
        let Some(mj2::VideoDescription::MotionJpeg2000(description)) = description else {
            return Err(J2kError::InternalInvariant {
                message: "a frame has no Motion JPEG 2000 description".into(),
            });
        };
        Ok(Self {
            sample: frame.sample,
            first: frame.first,
            second: frame.second,
            description,
        })
    }

    /// Decodes a picture, as [`crate::decode`] decodes a JP2 file with the same
    /// codestream and JP2 Header box.
    ///
    /// Rendered output has the colour, palette, channels and opacity that the
    /// sample entry gives. The clean aperture, the shape of a pixel, the place
    /// of chroma samples and everything that says how tracks are composed are
    /// left to the caller.
    ///
    /// `limits` bound the whole picture. The two fields of a frame are decoded
    /// one after the other, so a frame that only the second takes over the limit
    /// is refused when the first has been decoded.
    ///
    /// # Errors
    ///
    /// Those of [`crate::decode`], but with no offset, since a codestream may be
    /// in two places of the file. Also:
    ///
    /// - [`J2kError::InvalidInput`] where the depth or a resolution of the sample
    ///   entry contradicts its JP2 Header box, or that box the codestream;
    /// - [`J2kError::InvalidParameter`] for a field of a frame that has none; and
    /// - [`J2kError::Unsupported`] for [`Mj2Picture::Frame`],
    ///   [`Mj2Picture::TopField`] or [`Mj2Picture::BottomField`] where the file
    ///   does not say which field has the first line, and for a frame of fields
    ///   that do not start at the first line of their reference grids or do not
    ///   have components alike.
    pub fn decode(&self, picture: Mj2Picture, options: &DecodeOptions) -> Result<Image> {
        self.decode_with(picture, &options.limits, None, |file, limits, _| {
            decode(file, &options.clone().with_limits(limits))
        })
    }

    /// Decodes the components of a picture in part or at a lower resolution, as
    /// [`crate::decode_partial`] does those of a JP2 file.
    ///
    /// A region is of the picture: for [`Mj2Picture::Frame`] in the lines of the
    /// frame, and otherwise in those of the field. Where a frame has two fields,
    /// each line comes from its own field at the resolution that is asked for.
    /// The height of a component is then the sum of its heights in the two
    /// fields, which can be a line more than that of a frame coded whole. A
    /// region must have a line of each component in each field that it touches.
    ///
    /// # Errors
    ///
    /// Those of [`Self::decode`] and [`crate::decode_partial`]. A tile of a frame
    /// that has two fields is [`J2kError::Unsupported`], since each has its own.
    pub fn decode_partial(
        &self,
        picture: Mj2Picture,
        options: &PartialDecodeOptions,
    ) -> Result<Image> {
        self.decode_part(picture, options, decode_partial)
    }

    /// Decodes a region of a picture with its rendered colour, equal to that
    /// part of what [`Self::decode`] renders.
    ///
    /// The files that [`crate::decode_rendered_partial`] serves are decoded as
    /// it does, in the region alone. For others each codestream is rendered
    /// whole and cropped, and then `limits` bound that rendering and not only
    /// the region.
    ///
    /// # Errors
    ///
    /// Those of [`Self::decode`]. A tile, a lower resolution, a selection of
    /// components, or their codestream domain is [`J2kError::Unsupported`].
    pub fn decode_rendered_partial(
        &self,
        picture: Mj2Picture,
        options: &PartialDecodeOptions,
    ) -> Result<Image> {
        self.decode_part(picture, options, |file, options| {
            match (decode_rendered_partial(file, options), options.region) {
                (Err(J2kError::Unsupported { .. }), Some(region))
                    if options.tile.is_none()
                        && options.resolution == ResolutionLevel::Full
                        && options.components == ComponentSelection::All
                        && options.component_domain == ComponentDomain::Image =>
                {
                    let whole = DecodeOptions::default()
                        .with_max_quality_layers(options.max_quality_layers)
                        .with_target_layout(options.target_layout)
                        .with_limits(options.limits);
                    crop(&decode(file, &whole)?, region)
                }
                (result, _) => result,
            }
        })
    }

    fn decode_part(
        &self,
        picture: Mj2Picture,
        options: &PartialDecodeOptions,
        mut decode: impl FnMut(&[u8], &PartialDecodeOptions) -> Result<Image>,
    ) -> Result<Image> {
        if options.tile.is_some() && picture == Mj2Picture::Frame && self.second.is_some() {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "each field of a frame has its own tiles; ask for a tile of a field",
            ));
        }
        self.decode_with(
            picture,
            &options.limits,
            options.region,
            |file, limits, region| {
                decode(
                    file,
                    &options.clone().with_limits(limits).with_region(region),
                )
            },
        )
    }

    /// Decodes each codestream of a picture as a JP2 file, and puts fields
    /// together.
    fn decode_with(
        &self,
        picture: Mj2Picture,
        limits: &DecodeLimits,
        region: Option<Region>,
        mut decode: impl FnMut(&[u8], DecodeLimits, Option<Region>) -> Result<Image>,
    ) -> Result<Image> {
        let (top, bottom) = match self.codestreams(picture)? {
            Codestreams::One(codestream, lines) => {
                let (file, _) = self.still_image(codestream, lines)?;
                return decode(&file, *limits, region).map_err(detach);
            }
            Codestreams::Fields { top, bottom } => (top, bottom),
        };
        let height = self.description.image_header.height;
        if let Some(region) = region {
            check_region(region, self.description.image_header.width, height)?;
        }
        let maximum = limits
            .max_output_samples
            .min(DecodeLimits::BUILT_IN_MAX_OUTPUT_SAMPLES);
        let mut taken = 0;
        let mut field = |codestream, lines| -> Result<Option<Image>> {
            let region = match (region, lines) {
                (None, _) => None,
                (Some(region), Lines::Bottom) => {
                    Some((region, region.y / 2, (region.y + region.height) / 2))
                }
                (Some(region), _) => Some((
                    region,
                    region.y.div_ceil(2),
                    (region.y + region.height).div_ceil(2),
                )),
            };
            if region.is_some_and(|(_, start, end)| start == end) {
                return Ok(None);
            }
            let region = region.map(|(region, start, end)| Region {
                y: start,
                height: end - start,
                ..region
            });
            let (file, siz) = self.still_image(codestream, lines)?;
            if siz.image_origin_y != 0 {
                return Err(unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "fields that do not start at the first line of the reference grid are not put together; ask for a field",
                ));
            }
            // A limit of zero is an error of its own.
            let left = if taken == 0 {
                maximum
            } else {
                maximum.saturating_sub(taken).max(1)
            };
            let image =
                decode(&file, limits.with_max_output_samples(left), region).map_err(|error| {
                    match error {
                        J2kError::LimitExceeded {
                            limit: limit @ "max_output_samples",
                            requested,
                            ..
                        } => J2kError::LimitExceeded {
                            limit,
                            requested: requested.saturating_add(taken),
                            maximum,
                        },
                        error => detach(error),
                    }
                })?;
            taken += output_samples(&image, siz.component_count());
            check_output_sample_limit(Some(taken), maximum)?;
            Ok(Some(image))
        };
        let top = field(top, Lines::Top)?;
        let bottom = field(bottom, Lines::Bottom)?;
        weave(top, bottom)
    }

    fn codestreams(&self, picture: Mj2Picture) -> Result<Codestreams<'a>> {
        let first = self.first;
        let (Mj2FieldCoding::TwoFields(order), Some(second)) =
            (self.description.fields, self.second)
        else {
            if picture == Mj2Picture::Frame {
                return Ok(Codestreams::One(first, Lines::All));
            }
            return Err(J2kError::InvalidParameter {
                parameter: "picture",
                message: "the frame is coded whole and has no fields of its own",
            });
        };
        let (first_lines, second_lines) = match order {
            Mj2FieldOrder::TopFirst => (Lines::Top, Lines::Bottom),
            Mj2FieldOrder::BottomFirst => (Lines::Bottom, Lines::Top),
            _ => (Lines::EitherField, Lines::EitherField),
        };
        Ok(match (picture, first_lines) {
            (Mj2Picture::FirstField, _) => Codestreams::One(first, first_lines),
            (Mj2Picture::SecondField, _) => Codestreams::One(second, second_lines),
            (_, Lines::EitherField) => {
                return Err(unsupported(
                    UnsupportedFeature::ContainerBox,
                    "the `fiel` box does not say which field has the first line; ask for the first or second field",
                ));
            }
            (Mj2Picture::Frame, Lines::Top) => Codestreams::Fields {
                top: first,
                bottom: second,
            },
            (Mj2Picture::Frame, _) => Codestreams::Fields {
                top: second,
                bottom: first,
            },
            (Mj2Picture::TopField, Lines::Top) | (Mj2Picture::BottomField, Lines::Bottom) => {
                Codestreams::One(first, first_lines)
            }
            (Mj2Picture::TopField | Mj2Picture::BottomField, _) => {
                Codestreams::One(second, second_lines)
            }
        })
    }

    /// The JP2 file that a codestream and the JP2 Header box of its sample
    /// entry make, and the image that the codestream says it has.
    ///
    /// The header's height is that of the frame (6.1, page 10), so for a field
    /// it is replaced by the number of lines that the field has.
    fn still_image(
        &self,
        codestream: Mj2Codestream<'_>,
        lines: Lines,
    ) -> Result<(Vec<u8>, codestream::SizMarker)> {
        const SIGNATURE_AND_TYPE: &[u8] =
            b"\0\0\0\x0cjP  \x0d\x0a\x87\x0a\0\0\0\x14ftypjp2 \0\0\0\0jp2 ";
        // A length of zero, for a box that ends with the file.
        const CODESTREAM_HEADER: &[u8] = b"\0\0\0\0jp2c";

        let header = self.description.jp2_header;
        let header_bytes = u32::try_from(header.len())
            .ok()
            .and_then(|bytes| bytes.checked_add(8))
            .ok_or_else(sample_size_overflow)?;
        let pieces = [
            SIGNATURE_AND_TYPE,
            &header_bytes.to_be_bytes(),
            &container::boxes::JP2_HEADER.0,
            header,
            CODESTREAM_HEADER,
            codestream.prefix,
            codestream.body,
        ];
        let mut file = Vec::new();
        let bytes = pieces
            .iter()
            .try_fold(0usize, |sum, piece| sum.checked_add(piece.len()))
            .ok_or_else(sample_size_overflow)?;
        file.try_reserve_exact(bytes)
            .map_err(|_| sample_size_overflow())?;
        for piece in pieces {
            file.extend_from_slice(piece);
        }
        let header_start = SIGNATURE_AND_TYPE.len() + 8;
        let codestream_start = header_start + header.len() + CODESTREAM_HEADER.len();

        let siz = codestream::parse(&file[codestream_start..])
            .map_err(|error| detach(map_codestream_error(error)))?
            .siz;
        let height = self.description.image_header.height;
        let height = match lines {
            Lines::All => height,
            Lines::Top => height.div_ceil(2),
            Lines::Bottom => height / 2,
            Lines::EitherField => {
                let coded = siz.reference_grid_height - siz.image_origin_y;
                if coded == height / 2 {
                    coded
                } else {
                    height.div_ceil(2)
                }
            }
        };
        if height == 0 {
            return Err(J2kError::InvalidInput {
                offset: None,
                message: "a frame of one line cannot have two fields".into(),
            });
        }
        // The Image Header box is the first, and its height is its first field.
        // Its own header is longer where it has a 64-bit length.
        let height_start = header_start
            + if header.starts_with(&[0, 0, 0, 1]) {
                16
            } else {
                8
            };
        file.get_mut(height_start..height_start + 4)
            .ok_or_else(sample_size_overflow)?
            .copy_from_slice(&height.to_be_bytes());

        let parsed = container::parse(&file).map_err(|error| detach(map_container_error(error)))?;
        check_depth(self.description.depth, &file, &parsed)?;
        check_resolutions(self.description, &file, &parsed, &siz)?;
        Ok((file, siz))
    }
}

/// The samples of an image as [`DecodeLimits::max_output_samples`] counts them.
fn output_samples(image: &Image, components: u16) -> u64 {
    let plane = |component: &ComponentInfo| {
        u64::from(component.width).saturating_mul(u64::from(component.height))
    };
    let samples = image.component_info.iter().map(plane).sum();
    match image.component_info.first() {
        // A rendered channel. All of them are alike in size.
        Some(channel) if channel.source_component.is_none() => plane(channel)
            .saturating_mul(u64::from(components))
            .max(samples),
        _ => samples,
    }
}

/// Check what the sample entry says of the colour and alpha of its pictures
/// against the JP2 Header box (ISO/IEC 15444-3:2007, 6.1, PDF pages 11 and 12).
fn check_depth(depth: u16, file: &[u8], parsed: &container::Container) -> Result<()> {
    const COLOUR: u16 = 0x18;
    const ALPHA: u16 = 0x20;
    const GREYSCALE: u16 = 0x28;

    let contents = |kind| -> Result<Option<&[u8]>> {
        jp2_child_record(parsed, kind)
            .map(|record| jp2_presentation::payload(file, record))
            .transpose()
    };
    // Each channel of a definition box has a number, a type and an association.
    let has_alpha = contents(container::boxes::CHANNEL_DEFINITION)?
        .and_then(|definitions| definitions.get(2..))
        .is_some_and(|definitions| {
            let mut channels = definitions.as_chunks::<6>().0.iter();
            channels.any(|&[_, _, high, low, _, _]| matches!((high, low), (0, 1 | 2)))
        });
    let agrees = if has_alpha {
        depth == ALPHA
    } else {
        // An ICC profile names the colour space of its device at byte 16, and
        // follows three bytes of the colour specification box.
        let profile_is_grey = || -> Result<bool> {
            Ok(contents(container::boxes::COLOR_SPECIFICATION)?
                .and_then(|colour| colour.get(19..23))
                == Some(b"GRAY"))
        };
        let grey = match parsed.color_specification.as_ref() {
            Some(colour) => match (colour.method, colour.enumerated_color_space) {
                (_, Some(container::EnumeratedColorSpace::Greyscale)) => Some(true),
                (
                    _,
                    Some(
                        container::EnumeratedColorSpace::SRgb
                        | container::EnumeratedColorSpace::SYcc,
                    ),
                ) => Some(false),
                (container::ColorSpecificationMethod::RestrictedIccProfile, _) => {
                    Some(profile_is_grey()?)
                }
                _ => None,
            },
            None => None,
        };
        match grey {
            Some(true) => depth == GREYSCALE,
            Some(false) => depth == COLOUR,
            // The colour space is one that is not known here.
            None => matches!(depth, COLOUR | GREYSCALE),
        }
    };
    if agrees {
        return Ok(());
    }
    Err(J2kError::InvalidInput {
        offset: None,
        message: alloc::format!(
            "the depth {depth:#x} of the sample entry contradicts its JP2 header box"
        ),
    })
}

/// Check the resolutions of the sample entry against those of the JP2 Header
/// box, where it has any (ISO/IEC 15444-3:2007, 6.1, PDF page 11).
///
/// The text does not say which of the two that a header can have is meant, so
/// either will do. The entry gives those of the component with the highest
/// resolution, and the header those of the reference grid.
fn check_resolutions(
    description: &mj2::FrameDescription<'_>,
    file: &[u8],
    parsed: &container::Container,
    siz: &codestream::SizMarker,
) -> Result<()> {
    let Some(stated) = parsed
        .resolution(file)
        .map_err(|error| detach(map_container_error(error)))?
    else {
        return Ok(());
    };
    let separation = |of: fn(&codestream::ComponentParameters) -> u8| {
        siz.components.iter().map(of).min().unwrap_or(1)
    };
    let across = separation(|component| component.horizontal_separation);
    let down = separation(|component| component.vertical_separation);
    let agrees = |grid: &container::GridResolution| {
        resolution_agrees(
            description.horizontal_resolution,
            (
                grid.horizontal_numerator,
                grid.horizontal_denominator,
                grid.horizontal_exponent,
            ),
            across,
        ) && resolution_agrees(
            description.vertical_resolution,
            (
                grid.vertical_numerator,
                grid.vertical_denominator,
                grid.vertical_exponent,
            ),
            down,
        )
    };
    if [stated.capture, stated.default_display]
        .iter()
        .flatten()
        .any(agrees)
    {
        return Ok(());
    }
    Err(J2kError::InvalidInput {
        offset: None,
        message: "the resolution of the sample entry contradicts its JP2 header box".into(),
    })
}

/// Whether pixels per inch, a 16.16 fixed-point number, can be the same
/// resolution as grid points per metre with `separation` of them to a pixel.
///
/// Each number was brought to the precision of its own field, up or down, so
/// each may be out by one in its last place.
fn resolution_agrees(per_inch: u32, per_metre: (u16, u16, i8), separation: u8) -> bool {
    const METRES_PER_INCH: f64 = 0.0254;
    let (numerator, denominator, exponent) = per_metre;
    let mut scale = METRES_PER_INCH * 65_536.0 / f64::from(denominator) / f64::from(separation);
    for _ in 0..exponent.unsigned_abs() {
        scale = if exponent < 0 {
            scale / 10.0
        } else {
            scale * 10.0
        };
    }
    let lowest = (f64::from(numerator) - 1.0) * scale;
    let highest = (f64::from(numerator) + 1.0) * scale;
    // The field of the sample entry cannot hold more than its largest value, so
    // there is nothing to compare with a resolution above that.
    lowest > f64::from(u32::MAX)
        || (lowest <= f64::from(per_inch) + 1.0 && f64::from(per_inch) - 1.0 <= highest)
}
