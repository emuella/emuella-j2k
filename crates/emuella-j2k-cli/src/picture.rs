//! Decoded channels as PNM, PGX and PNG pictures.
//!
//! [`check`] refuses what a format cannot hold without changing a sample's
//! meaning, so that a caller learns of it before a file is opened. [`write`]
//! then fails only where writing or the picture's own encoder does.

mod pgx;
mod png;
mod pnm;

use emuella_j2k_core::{ComponentInfo, SampleEndian};
use std::io::Write;

/// A picture file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    /// Binary PGM (`P5`) or PPM (`P6`).
    Pnm,
    /// The reference images' format of ISO/IEC 15444-4:2024 B.2.6, one
    /// component to a file.
    Pgx,
    Png,
}

/// What a picture's channels are, as far as the picture formats tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Color {
    Grey,
    Rgb,
    /// Red, green and blue with straight opacity.
    Rgba,
    /// Channels that no format here gives a meaning to.
    Other,
}

/// One channel's samples as the codec stores them: whole bytes, the smallest
/// number that holds the precision.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Channel<'a> {
    pub(crate) info: &'a ComponentInfo,
    pub(crate) samples: &'a [u8],
}

impl<'a> Channel<'a> {
    fn bits(&self) -> u8 {
        self.info.sample_format.bits_per_sample
    }

    fn signed(&self) -> bool {
        self.info.sample_format.signed
    }

    /// The largest sample of an unsigned channel.
    fn maximum(&self) -> u64 {
        (1 << self.bits()) - 1
    }

    /// The sample values of each row.
    fn rows(&self) -> impl Iterator<Item = impl Iterator<Item = i64> + 'a> + 'a {
        let format = self.info.sample_format;
        let bytes = format.bytes_per_sample();
        let unused = 64 - u32::from(format.bits_per_sample);
        self.samples
            .chunks_exact(bytes * self.info.width as usize)
            .map(move |row| {
                row.chunks_exact(bytes).map(move |sample| {
                    let append = |value, byte: &u8| (value << 8) | u64::from(*byte);
                    let raw: u64 = if format.byte_order == Some(SampleEndian::Big) {
                        sample.iter().fold(0, append)
                    } else {
                        sample.iter().rev().fold(0, append)
                    } << unused;
                    if format.signed {
                        raw.cast_signed() >> unused
                    } else {
                        // At least 26 of the 64 bits are unused.
                        (raw >> unused).cast_signed()
                    }
                })
            })
    }
}

/// The channels of one picture file.
#[derive(Clone, Debug)]
pub(crate) struct Picture<'a> {
    pub(crate) channels: Vec<Channel<'a>>,
    pub(crate) color: Color,
    /// Whether the colours are known to be those of sRGB.
    pub(crate) srgb: bool,
}

impl Picture<'_> {
    fn width(&self) -> u32 {
        self.channels[0].info.width
    }

    fn height(&self) -> u32 {
        self.channels[0].info.height
    }

    /// Lay the rows out pixel by pixel, one `sample` call to a value.
    fn write_rows(
        &self,
        out: &mut dyn Write,
        bytes_per_sample: usize,
        sample: impl Fn(&Channel<'_>, i64, &mut [u8]),
    ) -> Result<(), String> {
        let pixel = self.channels.len() * bytes_per_sample;
        let mut row = vec![0; pixel * self.width() as usize];
        let mut channels = self.channels.iter().map(Channel::rows).collect::<Vec<_>>();
        for _ in 0..self.height() {
            for (index, (channel, rows)) in self.channels.iter().zip(&mut channels).enumerate() {
                let values = rows.next().ok_or("a decoded channel is short of rows")?;
                for (value, target) in values.zip(row.chunks_exact_mut(pixel)) {
                    let target = &mut target[index * bytes_per_sample..][..bytes_per_sample];
                    sample(channel, value, target);
                }
            }
            out.write_all(&row).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// Refuse channels that do not lie on one grid.
    fn check_grid(&self) -> Result<(), String> {
        let grid = |info: &ComponentInfo| {
            (
                (info.width, info.height),
                (info.horizontal_separation, info.vertical_separation),
            )
        };
        let first = grid(self.channels[0].info);
        if self
            .channels
            .iter()
            .any(|channel| grid(channel.info) != first)
        {
            return Err(
                "the components differ in size or sampling; write them as PGX files".to_owned(),
            );
        }
        Ok(())
    }

    /// Refuse samples that a format of unsigned samples up to 16 bits cannot
    /// hold.
    fn check_samples(&self, format: &str) -> Result<(), String> {
        if self.channels.iter().any(Channel::signed) {
            return Err(format!("{format} holds no signed samples; write PGX files"));
        }
        if self.channels.iter().any(|channel| channel.bits() > 16) {
            return Err(format!(
                "{format} holds samples of at most 16 bits; write PGX files"
            ));
        }
        Ok(())
    }
}

/// Refuse a picture that `format` cannot hold.
pub(crate) fn check(picture: &Picture<'_>, format: Format) -> Result<(), String> {
    let empty = |channel: &Channel<'_>| channel.info.width == 0 || channel.info.height == 0;
    if picture.channels.iter().any(empty) {
        return Err("a component has no samples here".to_owned());
    }
    match format {
        Format::Pnm => pnm::check(picture),
        Format::Pgx => pgx::check(picture),
        Format::Png => png::check(picture),
    }
}

/// Write a picture that [`check`] accepted.
pub(crate) fn write(
    picture: &Picture<'_>,
    format: Format,
    out: &mut dyn Write,
) -> Result<(), String> {
    match format {
        Format::Pnm => pnm::write(picture, out),
        Format::Pgx => pgx::write(picture, out),
        Format::Png => png::write(picture, out),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use emuella_j2k_core::{
        GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, PartialDecodeOptions,
        SampleFormat, decode_partial_component_info, encode_general,
    };

    /// The codec's description of a component of this size, with samples of
    /// this format, which the codec may only decode and not encode.
    pub(crate) fn info(width: u32, height: u32, bits: u8, signed: bool) -> ComponentInfo {
        let zeros = vec![0; width as usize * height as usize];
        let component = GeneralEncodeComponent::new(8, false, &zeros, width as usize);
        let image = GeneralEncodeImage::new(width, height, std::slice::from_ref(&component));
        let codestream = encode_general(&image, &GeneralEncodeOptions::default()).unwrap();
        let mut info = decode_partial_component_info(&codestream, &PartialDecodeOptions::default())
            .unwrap()
            .remove(0);
        let order = (bits > 8).then_some(SampleEndian::Little);
        info.sample_format = SampleFormat::with_byte_order(bits, signed, order).unwrap();
        info
    }

    pub(crate) fn picture<'a>(
        infos: &'a [ComponentInfo],
        samples: &'a [&'a [u8]],
        color: Color,
    ) -> Picture<'a> {
        Picture {
            channels: infos
                .iter()
                .zip(samples)
                .map(|(info, samples)| Channel { info, samples })
                .collect(),
            color,
            srgb: false,
        }
    }

    pub(crate) fn written(picture: &Picture<'_>, format: Format) -> Vec<u8> {
        check(picture, format).unwrap();
        let mut out = Vec::new();
        write(picture, format, &mut out).unwrap();
        out
    }

    #[test]
    fn a_channel_without_samples_is_refused() {
        let mut empty = info(1, 1, 8, false);
        empty.width = 0;
        for format in [Format::Pnm, Format::Pgx, Format::Png] {
            let error = check(
                &picture(std::slice::from_ref(&empty), &[&[]], Color::Grey),
                format,
            )
            .unwrap_err();
            assert!(error.contains("no samples"), "{error}");
        }
    }

    #[test]
    fn samples_are_read_at_their_precision_and_sign() {
        let values = |bits, signed, samples: &[u8]| {
            let width = samples.len() / usize::from(bits).div_ceil(8);
            let info = info(width as u32, 1, bits, signed);
            let channel = Channel {
                info: &info,
                samples,
            };
            let mut rows = channel.rows();
            let row = rows.next().unwrap().collect::<Vec<_>>();
            assert!(rows.next().is_none());
            row
        };
        assert_eq!(values(8, false, &[0, 127, 255]), [0, 127, 255]);
        assert_eq!(values(8, true, &[0x80, 0xff, 0x7f]), [-128, -1, 127]);
        assert_eq!(values(5, true, &[0xf0, 0x0f]), [-16, 15]);
        assert_eq!(values(12, false, &[0xff, 0x0f, 0x34, 0x02]), [4095, 0x234]);
        assert_eq!(values(12, true, &[0x00, 0xf8, 0xff, 0x07]), [-2048, 2047]);
        assert_eq!(values(20, true, &[0xff, 0xff, 0xff]), [-1]);
        assert_eq!(values(32, false, &[0xff; 4]), [i64::from(u32::MAX)]);
        assert_eq!(values(32, true, &[0, 0, 0, 0x80]), [i64::from(i32::MIN)]);
    }
}
