//! What a frame is, whether a track may have it, and how it divides into
//! fields.

use super::*;

/// The largest width or height of a sample entry.
const MAX_SIDE: u32 = 65_535;

/// A codestream of a frame, which exists or will.
#[derive(Debug)]
pub(super) struct Coded {
    pub(super) description: Description,
    /// The distance between samples across and down, for each component.
    separations: Vec<(u8, u8)>,
    /// The first column and row of the image on the reference grid.
    origin: (u32, u32),
}

impl Coded {
    /// Describe a complete codestream, checked as [`wrap_codestream`] does.
    pub(super) fn of_codestream(bytes: &[u8]) -> Result<Self> {
        let parsed = codestream::parse(bytes).map_err(map_codestream_error)?;
        let description = Description::of_codestream(bytes, &parsed)?;
        #[cfg(feature = "std")]
        codestream::validate_part15_packet_signalling(bytes, &parsed)
            .map_err(map_codestream_error)?;
        Ok(Self {
            description,
            separations: parsed
                .siz
                .components
                .iter()
                .map(|component| {
                    (
                        component.horizontal_separation,
                        component.vertical_separation,
                    )
                })
                .collect(),
            origin: (parsed.siz.image_origin_x, parsed.siz.image_origin_y),
        })
    }

    /// Describe the codestream that the encoder writes for `image`.
    pub(super) fn of_image(
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
    ) -> Result<Self> {
        Ok(Self {
            description: Description::of_image(image, options)?,
            separations: image
                .components
                .iter()
                .map(|component| {
                    (
                        component.horizontal_separation,
                        component.vertical_separation,
                    )
                })
                .collect(),
            origin: image.origin,
        })
    }
}

/// What the frames of a track are.
#[derive(Debug)]
pub(super) struct FrameDescription {
    /// The codestream of a whole frame. Whether it has a component transform
    /// says whether one has been checked against the colour.
    pub(super) image: Description,
    separations: Vec<(u8, u8)>,
    /// Pixels per inch across and down, as the sample entry states them.
    pub(super) resolutions: [u32; 2],
}

/// The place of the next frame of a track.
#[derive(Debug, Clone, Copy)]
pub(super) struct Frame<'t, 'a> {
    pub(super) options: &'t Mj2VideoOptions<'a>,
    pub(super) first: Option<&'t FrameDescription>,
}

impl Frame<'_, '_> {
    /// Check that the track may have a frame of these codestreams, and
    /// describe the track's frames where they say more of them than is known.
    pub(super) fn check(&self, coded: &[Coded]) -> Result<Option<FrameDescription>> {
        let (first, height) = self.whole(coded)?;
        let transform = coded
            .iter()
            .any(|field| field.description.component_transform);
        if let Some(known) = self.first {
            if (known.image.width, known.image.height) != (first.description.width, height)
                || known.image.components != first.description.components
                || known.separations != first.separations
            {
                return refuse(
                    "frame",
                    "every frame of a track must have the size, components and sampling of its first",
                );
            }
            if known.image.component_transform || !transform {
                return Ok(None);
            }
        }
        let image = Description {
            height,
            component_transform: transform,
            ..first.description.clone()
        };
        if image.width > MAX_SIDE || image.height > MAX_SIDE {
            return refuse("frame", "a frame is at most 65535 wide and 65535 high");
        }
        image.check_header(&self.options.header())?;
        Ok(Some(FrameDescription {
            resolutions: resolutions(self.options.resolution.as_ref(), &first.separations)?,
            separations: first.separations.clone(),
            image,
        }))
    }

    /// The first codestream of a frame, and the frame's height.
    fn whole<'c>(&self, coded: &'c [Coded]) -> Result<(&'c Coded, u32)> {
        let Mj2FieldCoding::TwoFields(order) = self.options.fields else {
            let [whole] = coded else {
                return refuse("frame", "a frame of this track is one codestream");
            };
            return Ok((whole, whole.description.height));
        };
        let [first, second] = coded else {
            return refuse(
                "frame",
                "a frame of this track is two codestreams, its fields",
            );
        };
        if first.description.width != second.description.width
            || first.description.components != second.description.components
            || first.separations != second.separations
            || first.origin != second.origin
        {
            return refuse(
                "frame",
                "the fields of a frame must have one width, and the same components and sampling",
            );
        }
        // Part 3 does not say how the lines of a field that starts elsewhere
        // fall in the frame, and the reader refuses to put them together.
        if first.origin.1 != 0 {
            return refuse(
                "frame",
                "a field must start at line zero of the reference grid",
            );
        }
        // Part 3, 6.1 (page 11): the field with the top line has the extra
        // one of an odd number.
        let (first_height, second_height) = (first.description.height, second.description.height);
        let extra = |more: u32, fewer: u32| more == fewer || Some(more) == fewer.checked_add(1);
        let agree = match order {
            Mj2FieldOrder::TopFirst => extra(first_height, second_height),
            Mj2FieldOrder::BottomFirst => extra(second_height, first_height),
            _ => extra(first_height, second_height) || extra(second_height, first_height),
        };
        if !agree {
            return refuse(
                "frame",
                "the field with the top line must have as many lines as the other, or one more",
            );
        }
        let height = first_height
            .checked_add(second_height)
            .ok_or_else(sample_size_overflow)?;
        Ok((first, height))
    }

    /// Divide an image into what its codestreams will hold.
    pub(super) fn split<'c>(&self, image: &GeneralEncodeImage<'c>) -> Result<Split<'c>> {
        let Mj2FieldCoding::TwoFields(order) = self.options.fields else {
            return Ok(Split::Whole);
        };
        if order != Mj2FieldOrder::TopFirst && order != Mj2FieldOrder::BottomFirst {
            return refuse(
                "fields",
                "which field is first must be known to divide a frame into fields",
            );
        }
        if image.origin.1 != 0 || image.height < 2 {
            return refuse(
                "image",
                "a frame of two fields starts at line zero of the reference grid and has two lines or more",
            );
        }
        let top = every_other_line(image, 0)?;
        let bottom = every_other_line(image, 1)?;
        Ok(Split::Fields(if order == Mj2FieldOrder::TopFirst {
            [top, bottom]
        } else {
            [bottom, top]
        }))
    }
}

/// The components of what an image divides into.
pub(super) enum Split<'c> {
    Whole,
    Fields([Field<'c>; 2]),
}

pub(super) struct Field<'c> {
    height: u32,
    components: Vec<GeneralEncodeComponent<'c>>,
}

impl<'c> Split<'c> {
    /// The images to encode, in their order in the sample.
    pub(super) fn images<'s>(
        &'s self,
        image: &GeneralEncodeImage<'s>,
    ) -> Vec<GeneralEncodeImage<'s>>
    where
        'c: 's,
    {
        match self {
            Self::Whole => Vec::from([*image]),
            Self::Fields(fields) => fields
                .iter()
                .map(|field| {
                    let mut part = *image;
                    part.height = field.height;
                    part.components = &field.components;
                    part
                })
                .collect(),
        }
    }
}

/// The field of `image` that has its line `first`, 0 or 1, and every second
/// one after that.
fn every_other_line<'c>(image: &GeneralEncodeImage<'c>, first: u32) -> Result<Field<'c>> {
    let share = |lines: u32| {
        if first == 0 {
            lines.div_ceil(2)
        } else {
            lines / 2
        }
    };
    let height = share(image.height);
    let field = |component: &GeneralEncodeComponent<'c>| {
        // The encoder refuses a separation of zero.
        let down = u32::from(component.vertical_separation.max(1));
        let lines = image.height.div_ceil(down);
        if height.div_ceil(down) != share(lines) {
            return refuse(
                "image",
                "the lines of a component do not divide between two fields of these heights: with half of the frame's lines, it needs a height that is 0, 1 or 3 more than a multiple of 4",
            );
        }
        check_stride(image, component)?;
        // A second line, which the check above has found, starts here.
        let start = first as usize * component.stride_bytes;
        let mut part = *component;
        part.samples = component
            .samples
            .get(start..)
            .ok_or(J2kError::InvalidParameter {
                parameter: "samples",
                message: "a component has fewer samples than its size and stride call for",
            })?;
        part.stride_bytes = component
            .stride_bytes
            .checked_mul(2)
            .ok_or_else(sample_size_overflow)?;
        Ok(part)
    };
    Ok(Field {
        height,
        components: image.components.iter().map(field).collect::<Result<_>>()?,
    })
}

/// Refuse lines that overlap, which the encoder cannot see in every other one.
fn check_stride(
    image: &GeneralEncodeImage<'_>,
    component: &GeneralEncodeComponent<'_>,
) -> Result<()> {
    let across = u64::from(component.horizontal_separation.max(1));
    let left = u64::from(image.origin.0);
    let columns = (left + u64::from(image.width)).div_ceil(across) - left.div_ceil(across);
    let sample = u64::from(component.bits_per_sample.div_ceil(8));
    let step = component.step_bytes.map_or(sample, |step| step as u64);
    let row = columns
        .saturating_sub(1)
        .checked_mul(step)
        .and_then(|bytes| bytes.checked_add(sample))
        .ok_or_else(sample_size_overflow)?;
    if (component.stride_bytes as u64) < row {
        return refuse("stride_bytes", "the stride is shorter than a row");
    }
    Ok(())
}

/// The resolutions of the sample entry: those of the component with the
/// highest, in pixels per inch (Part 3, 6.1, page 11), from the grid that the
/// header states, or 72 where it states none (Part 12, 12.1.3, page 190).
fn resolutions(stated: Option<&ResolutionInfo>, separations: &[(u8, u8)]) -> Result<[u32; 2]> {
    let Some(grid) = stated.and_then(|stated| stated.default_display.or(stated.capture)) else {
        return Ok([72 << 16; 2]);
    };
    let across = separations.iter().map(|separation| separation.0).min();
    let down = separations.iter().map(|separation| separation.1).min();
    let horizontal = per_inch(
        grid.horizontal_numerator,
        grid.horizontal_denominator,
        grid.horizontal_exponent,
        across.unwrap_or(1),
    );
    let vertical = per_inch(
        grid.vertical_numerator,
        grid.vertical_denominator,
        grid.vertical_exponent,
        down.unwrap_or(1),
    );
    match (horizontal, vertical) {
        (Some(horizontal), Some(vertical)) => Ok([horizontal, vertical]),
        _ => refuse(
            "resolution",
            "the sample entry cannot state this resolution: it holds from 1/65536 to 65535 pixels per inch, for the component with the most",
        ),
    }
}

/// Grid points per metre, as a fraction and a power of ten, in pixels per inch
/// with `separation` points to a pixel: the nearest 16.16 fixed-point number,
/// or `None` where that is zero or too large.
pub(super) fn per_inch(
    numerator: u16,
    denominator: u16,
    exponent: i8,
    separation: u8,
) -> Option<u32> {
    // An inch is 254 / 10000 of a metre.
    let mut over = u128::from(numerator) * 254 * 65_536;
    let mut under = u128::from(denominator) * 10_000 * u128::from(separation);
    // Past 2^88 on either side, the result is known: the other side is less
    // than 2^41.
    for _ in 0..exponent.unsigned_abs() {
        let side = if exponent < 0 { &mut under } else { &mut over };
        if *side > 1 << 88 {
            return None;
        }
        *side *= 10;
    }
    u32::try_from((over + under / 2).checked_div(under)?)
        .ok()
        .filter(|value| *value != 0)
}
