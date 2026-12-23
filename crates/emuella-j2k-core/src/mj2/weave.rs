//! Putting the lines of two fields together, and taking part of an image.

use crate::*;
use alloc::vec::Vec;

/// Drop the offset of an error in a file that was made to decode a codestream,
/// since it is no place in the caller's.
pub(super) fn detach(error: J2kError) -> J2kError {
    match error {
        J2kError::InvalidInput { message, .. } => J2kError::InvalidInput {
            offset: None,
            message,
        },
        error => error,
    }
}

/// Put the lines of two fields in their places in the frame: line `n` of the
/// top field is line `2n`, and that of the bottom field line `2n + 1`.
///
/// A part of a frame can have lines of one field alone. Each component has
/// lines of its own grid, and `y_origin` says which is its first.
pub(super) fn weave(top: Option<Image>, bottom: Option<Image>) -> Result<Image> {
    let of_one_field = |mut image: Image, offset| {
        for component in &mut image.component_info {
            component.y_origin = frame_line(component.y_origin, offset)?;
        }
        Ok(image)
    };
    let (top, bottom) = match (top, bottom) {
        (Some(top), Some(bottom)) => (top, bottom),
        (Some(top), None) => return of_one_field(top, 0),
        (None, Some(bottom)) => return of_one_field(bottom, 1),
        (None, None) => {
            return Err(J2kError::InternalInvariant {
                message: "a part of a frame has no lines".into(),
            });
        }
    };
    let alike = {
        let mut info = bottom.info.clone();
        info.height = top.info.height;
        info == top.info
            && top.component_info.len() == bottom.component_info.len()
            && top
                .component_info
                .iter()
                .zip(&bottom.component_info)
                .all(|(top, bottom)| {
                    let mut bottom = bottom.clone();
                    bottom.height = top.height;
                    bottom.y_origin = top.y_origin;
                    bottom == *top
                })
    };
    if !alike {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "fields whose components differ are not put together; ask for a field",
        ));
    }

    let mut component_info = top.component_info.clone();
    let mut top_is_first = Vec::with_capacity(component_info.len());
    for ((woven, top), bottom) in component_info
        .iter_mut()
        .zip(&top.component_info)
        .zip(&bottom.component_info)
    {
        let first = [
            frame_line(top.y_origin, 0)?,
            frame_line(bottom.y_origin, 1)?,
        ];
        // Lines `first`, `first + 2` and so on of each must fill one run.
        let (leading, following) = if first[0] < first[1] {
            (top.height, bottom.height)
        } else {
            (bottom.height, top.height)
        };
        if first[0].abs_diff(first[1]) != 1
            || !matches!(leading.checked_sub(following), Some(0 | 1))
        {
            return Err(J2kError::InternalInvariant {
                message: "the lines of two fields do not make one picture".into(),
            });
        }
        top_is_first.push(first[0] < first[1]);
        woven.y_origin = first[0].min(first[1]);
        woven.height = checked_sum(leading, following)?;
    }
    let mut info = top.info.clone();
    info.height = checked_sum(top.info.height, bottom.info.height)?;

    let data = match (&top.data, &bottom.data) {
        (ImageData::Planes(top_planes), ImageData::Planes(bottom_planes)) => ImageData::Planes(
            top_planes
                .iter()
                .zip(bottom_planes)
                .zip(top.component_info.iter().zip(&bottom.component_info))
                .zip(&top_is_first)
                .map(|((planes, infos), first)| {
                    let planes = [
                        (planes.0.as_slice(), infos.0.height),
                        (planes.1.as_slice(), infos.1.height),
                    ];
                    weave_rows(planes, *first)
                })
                .collect::<Result<_>>()?,
        ),
        (ImageData::Interleaved(top_pixels), ImageData::Interleaved(bottom_pixels)) => {
            ImageData::Interleaved(weave_rows(
                [
                    (top_pixels.as_slice(), top.info.height),
                    (bottom_pixels.as_slice(), bottom.info.height),
                ],
                top_is_first.first().copied().unwrap_or(true),
            )?)
        }
        _ => {
            return Err(J2kError::InternalInvariant {
                message: "two fields were decoded to different layouts".into(),
            });
        }
    };
    Ok(Image {
        info,
        component_info,
        data,
    })
}

fn frame_line(field_line: u32, offset: u32) -> Result<u32> {
    field_line
        .checked_mul(2)
        .and_then(|line| line.checked_add(offset))
        .ok_or_else(sample_size_overflow)
}

fn checked_sum(a: u32, b: u32) -> Result<u32> {
    a.checked_add(b).ok_or_else(sample_size_overflow)
}

/// The bytes of a row, from those of the whole.
fn row_bytes(samples: &[u8], rows: u32) -> Result<usize> {
    let rows = usize::try_from(rows).map_err(|_| sample_size_overflow())?;
    match samples.len().checked_div(rows) {
        Some(bytes) if bytes != 0 && bytes * rows == samples.len() => Ok(bytes),
        _ => Err(J2kError::InternalInvariant {
            message: "decoded samples do not fill their rows".into(),
        }),
    }
}

/// Take rows in turn from the top and the bottom field, each given with its
/// number of rows.
fn weave_rows([top, bottom]: [(&[u8], u32); 2], top_is_first: bool) -> Result<Vec<u8>> {
    let row = row_bytes(top.0, top.1)?;
    if row != row_bytes(bottom.0, bottom.1)? {
        return Err(J2kError::InternalInvariant {
            message: "the rows of two fields differ in length".into(),
        });
    }
    let (leading, following) = if top_is_first {
        (top.0, bottom.0)
    } else {
        (bottom.0, top.0)
    };
    let mut woven = Vec::new();
    woven
        .try_reserve_exact(top.0.len() + bottom.0.len())
        .map_err(|_| sample_size_overflow())?;
    let mut following = following.chunks_exact(row);
    for line in leading.chunks_exact(row) {
        woven.extend_from_slice(line);
        woven.extend_from_slice(following.next().unwrap_or(&[]));
    }
    Ok(woven)
}

pub(super) fn check_region(region: Region, width: u32, height: u32) -> Result<()> {
    let within = |start: u32, length: u32, whole: u32| {
        length != 0 && start.checked_add(length).is_some_and(|end| end <= whole)
    };
    if within(region.x, region.width, width) && within(region.y, region.height, height) {
        return Ok(());
    }
    Err(J2kError::InvalidParameter {
        parameter: "region",
        message: "partial decode region must be non-empty and inside the image",
    })
}

/// The part of a rendered image that is in `region`. Every channel of one is
/// on the grid of the image.
pub(super) fn crop(image: &Image, region: Region) -> Result<Image> {
    check_region(region, image.info.width, image.info.height)?;
    // Each fits, since the image was decoded in memory.
    let [width, left, columns, first, rows] = [
        image.info.width,
        region.x,
        region.width,
        region.y,
        region.height,
    ]
    .map(|value| value as usize);
    let part = |samples: &[u8]| -> Result<Vec<u8>> {
        let row = row_bytes(samples, image.info.height)?;
        let pixel = row / width;
        let mut part = Vec::new();
        part.try_reserve_exact(rows * columns * pixel)
            .map_err(|_| sample_size_overflow())?;
        for line in samples.chunks_exact(row).skip(first).take(rows) {
            part.extend_from_slice(&line[left * pixel..(left + columns) * pixel]);
        }
        Ok(part)
    };
    let mut info = image.info.clone();
    (info.width, info.height) = (region.width, region.height);
    let mut component_info = image.component_info.clone();
    for channel in &mut component_info {
        (channel.width, channel.height) = (region.width, region.height);
        (channel.x_origin, channel.y_origin) = (region.x, region.y);
    }
    Ok(Image {
        info,
        component_info,
        data: match &image.data {
            ImageData::Planes(planes) => ImageData::Planes(
                planes
                    .iter()
                    .map(|plane| part(plane))
                    .collect::<Result<_>>()?,
            ),
            ImageData::Interleaved(pixels) => ImageData::Interleaved(part(pixels)?),
        },
    })
}
