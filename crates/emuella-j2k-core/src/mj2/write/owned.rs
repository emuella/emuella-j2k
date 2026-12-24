//! The options of a track of frames, whose profile, palette and channels the
//! writer borrows or has copies of.

use super::*;
use crate::{FileChannelDefinition, FileChannelSource, FileColor, FilePalette};

/// The options of a track, for as long as the writer has the track.
#[derive(Debug)]
pub(super) struct KeptOptions<'a> {
    /// The options. What `copies` has is left out of them.
    options: Mj2VideoOptions<'a>,
    copies: Option<Copies>,
}

/// What [`Mj2VideoOptions`] borrows.
#[derive(Debug)]
struct Copies {
    profile: Vec<u8>,
    /// The columns, values and mapping of the palette, where there is one.
    palette: Option<(Vec<SampleFormat>, Vec<i64>, Vec<FileChannelSource>)>,
    channels: Vec<FileChannelDefinition>,
}

fn copy<T: Copy>(values: &[T]) -> Result<Vec<T>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(values.len())
        .map_err(|_| sample_size_overflow())?;
    copy.extend_from_slice(values);
    Ok(copy)
}

impl<'a> KeptOptions<'a> {
    pub(super) const fn lent(options: &Mj2VideoOptions<'a>) -> Self {
        Self {
            options: *options,
            copies: None,
        }
    }

    pub(super) fn copied(options: &Mj2VideoOptions<'_>) -> Result<Self> {
        let (color, profile): (_, &[u8]) = match options.color {
            FileColor::Grayscale => (FileColor::Grayscale, &[]),
            FileColor::Srgb => (FileColor::Srgb, &[]),
            FileColor::Sycc => (FileColor::Sycc, &[]),
            FileColor::RestrictedIccProfile(profile) => {
                (FileColor::RestrictedIccProfile(&[]), profile)
            }
            FileColor::AnyIccProfile(profile) => (FileColor::AnyIccProfile(&[]), profile),
            FileColor::CodePoints(points) => (FileColor::CodePoints(points), &[]),
            FileColor::Unspecified => (FileColor::Unspecified, &[]),
        };
        let palette = options
            .palette
            .map(|palette| {
                Ok((
                    copy(palette.columns)?,
                    copy(palette.values)?,
                    copy(palette.mapping)?,
                ))
            })
            .transpose()?;
        let copies = Copies {
            profile: copy(profile)?,
            palette,
            channels: copy(options.channels)?,
        };
        // Named one by one, so that an option that borrows something new does
        // not compile until it is copied too.
        let options = Mj2VideoOptions {
            color,
            palette: None,
            channels: &[],
            timescale: options.timescale,
            resolution: options.resolution,
            fields: options.fields,
            original_format: options.original_format,
            graphics_mode: options.graphics_mode,
            opcolor: options.opcolor,
            pixel_aspect_ratio: options.pixel_aspect_ratio,
            clean_aperture: options.clean_aperture,
            display_size: options.display_size,
            matrix: options.matrix,
            layer: options.layer,
            track: options.track,
        };
        Ok(Self {
            options,
            copies: Some(copies),
        })
    }

    /// The options as they were given.
    pub(super) fn get(&self) -> Mj2VideoOptions<'_> {
        let mut options = self.options;
        let Some(copies) = &self.copies else {
            return options;
        };
        options.color = match options.color {
            FileColor::RestrictedIccProfile(_) => FileColor::RestrictedIccProfile(&copies.profile),
            FileColor::AnyIccProfile(_) => FileColor::AnyIccProfile(&copies.profile),
            color => color,
        };
        options.palette = copies
            .palette
            .as_ref()
            .map(|(columns, values, mapping)| FilePalette::new(columns, values, mapping));
        options.channels = &copies.channels;
        options
    }
}
