//! PNG pictures, through the `png` crate.
//!
//! PNG samples have 1, 2, 4, 8 or 16 bits in greyscale and 8 or 16 bits in
//! colour. Samples of another precision, or of precisions that differ, are
//! scaled linearly to the least depth that holds them all, and the `sBIT` chunk
//! records the precision that each channel had, as the PNG specification
//! recommends. Shifting a scaled sample right then gives the original.

use super::{Channel, Color, Picture};
use std::io::Write;

pub(super) fn check(picture: &Picture<'_>) -> Result<(), String> {
    match (picture.color, picture.channels.len()) {
        (Color::Grey, 1) | (Color::Rgb, 3) | (Color::Rgba, 4) => {}
        (_, count) => {
            return Err(format!(
                "PNG holds greyscale, RGB or RGB with straight opacity, which these {count} components are not said to be; select one or three with --components, or write PGX files"
            ));
        }
    }
    picture.check_grid()?;
    picture.check_samples("PNG")?;
    let largest = i32::MAX.unsigned_abs();
    if picture.width() > largest || picture.height() > largest {
        return Err("PNG holds at most 2147483647 columns and rows; write PGX files".to_owned());
    }
    Ok(())
}

/// The least sample depth that holds every channel.
fn depth(picture: &Picture<'_>) -> u8 {
    let bits = picture.channels.iter().map(Channel::bits).max();
    let bits = bits.unwrap_or(16);
    let depths: &[u8] = if picture.color == Color::Grey {
        &[1, 2, 4, 8]
    } else {
        &[8]
    };
    depths
        .iter()
        .copied()
        .find(|depth| *depth >= bits)
        .unwrap_or(16)
}

/// `value` of a channel up to `maximum`, scaled to `depth` bits and rounded
/// to the nearest.
fn scaled(value: u64, maximum: u64, depth: u8) -> u64 {
    let largest = (1 << depth) - 1;
    (value * largest * 2 + maximum) / (maximum * 2)
}

pub(super) fn write(picture: &Picture<'_>, out: &mut dyn Write) -> Result<(), String> {
    let error = |error: png::EncodingError| error.to_string();
    let depth = depth(picture);
    let mut encoder = png::Encoder::new(out, picture.width(), picture.height());
    encoder.set_color(match picture.color {
        Color::Grey => png::ColorType::Grayscale,
        Color::Rgba => png::ColorType::Rgba,
        _ => png::ColorType::Rgb,
    });
    encoder.set_depth(match depth {
        1 => png::BitDepth::One,
        2 => png::BitDepth::Two,
        4 => png::BitDepth::Four,
        8 => png::BitDepth::Eight,
        _ => png::BitDepth::Sixteen,
    });
    if picture.srgb {
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    let mut writer = encoder.write_header().map_err(error)?;
    let significant = picture.channels.iter().map(Channel::bits);
    let significant = significant.collect::<Vec<_>>();
    if significant.iter().any(|bits| *bits != depth) {
        writer
            .write_chunk(png::chunk::ChunkType(*b"sBIT"), &significant)
            .map_err(error)?;
    }
    let mut stream = writer.stream_writer().map_err(error)?;
    // `check` admits unsigned samples alone.
    let sample =
        |channel: &Channel<'_>, value: i64| scaled(value.unsigned_abs(), channel.maximum(), depth);
    if depth < 8 {
        // The first sample of a byte takes its most significant bits, and a
        // row ends on a whole byte.
        for row in picture.channels[0].rows() {
            let mut row = row.map(|value| sample(&picture.channels[0], value) as u8);
            let mut packed = Vec::with_capacity((picture.width() as usize).div_ceil(2));
            while let Some(first) = row.next() {
                let used = 8 / u32::from(depth);
                packed.push((0..used).fold(0, |byte, index| {
                    let next = if index == 0 {
                        first
                    } else {
                        row.next().unwrap_or(0)
                    };
                    (byte << depth) | next
                }));
            }
            stream
                .write_all(&packed)
                .map_err(|error| error.to_string())?;
        }
    } else {
        let bytes = usize::from(depth / 8);
        picture.write_rows(&mut stream, bytes, |channel, value, target| {
            target.copy_from_slice(&sample(channel, value).to_be_bytes()[8 - bytes..]);
        })?;
    }
    stream.finish().map_err(error)?;
    writer.finish().map_err(error)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{info, picture, written};
    use super::super::{Color, Format, check};
    use super::scaled;

    /// The size, colour, depth, significant bits, sRGB chunk and rows of a
    /// PNG file, as the `png` crate reads them.
    #[derive(Debug, PartialEq)]
    struct Read {
        size: (u32, u32),
        color: png::ColorType,
        depth: u8,
        significant: Option<Vec<u8>>,
        srgb: bool,
        rows: Vec<u8>,
    }

    fn read(file: &[u8]) -> Read {
        let mut reader = png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .unwrap();
        let mut rows = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rows).unwrap();
        reader.finish().unwrap();
        let info = reader.info();
        Read {
            size: (info.width, info.height),
            color: info.color_type,
            depth: info.bit_depth as u8,
            significant: info.sbit.as_deref().map(<[u8]>::to_vec),
            srgb: info.srgb.is_some(),
            rows,
        }
    }

    #[test]
    fn shifting_right_recovers_every_scaled_sample() {
        for (depth, bits) in [2, 4, 8, 16].map(|depth| (depth, 1..=depth)) {
            for bits in bits {
                let maximum = (1_u64 << bits) - 1;
                for value in 0..=maximum {
                    let stored = scaled(value, maximum, depth);
                    assert_eq!(stored >> (depth - bits), value, "{bits} bits in {depth}");
                }
                assert_eq!(scaled(maximum, maximum, depth), (1 << depth) - 1);
            }
        }
    }

    #[test]
    fn greyscale_of_png_depths_is_stored_as_it_is() {
        // Nine samples, so that the last byte of a row is not full.
        let cases: [(u8, [u8; 9], &[u8]); 4] = [
            (1, [1, 0, 1, 1, 0, 0, 0, 1, 1], &[0b1011_0001, 0b1000_0000]),
            (
                2,
                [0, 1, 2, 3, 3, 2, 1, 0, 2],
                &[0b0001_1011, 0b1110_0100, 0b1000_0000],
            ),
            (
                4,
                [0, 1, 2, 3, 4, 5, 14, 15, 9],
                &[0x01, 0x23, 0x45, 0xef, 0x90],
            ),
            (
                8,
                [0, 1, 2, 3, 4, 5, 6, 254, 255],
                &[0, 1, 2, 3, 4, 5, 6, 254, 255],
            ),
        ];
        for (bits, samples, rows) in cases {
            let infos = [info(9, 1, bits, false)];
            assert_eq!(
                read(&written(
                    &picture(&infos, &[&samples], Color::Grey),
                    Format::Png
                )),
                Read {
                    size: (9, 1),
                    color: png::ColorType::Grayscale,
                    depth: bits,
                    significant: None,
                    srgb: false,
                    rows: rows.to_vec(),
                }
            );
        }
    }

    #[test]
    fn other_precisions_are_scaled_and_record_their_significant_bits() {
        // 2048 * 65535 / 4095 is 32776 and 8/4095.
        let infos = [info(3, 1, 12, false)];
        let samples = [0x00, 0x00, 0x00, 0x08, 0xff, 0x0f];
        assert_eq!(
            read(&written(
                &picture(&infos, &[&samples], Color::Grey),
                Format::Png
            )),
            Read {
                size: (3, 1),
                color: png::ColorType::Grayscale,
                depth: 16,
                significant: Some(vec![12]),
                srgb: false,
                rows: vec![0, 0, 0x80, 0x08, 0xff, 0xff],
            }
        );
    }

    #[test]
    fn colour_takes_opacity_of_another_precision_and_the_srgb_chunk() {
        let mut infos = vec![info(2, 1, 8, false); 3];
        infos.push(info(2, 1, 1, false));
        let samples: [&[u8]; 4] = [&[1, 4], &[2, 5], &[3, 6], &[0, 1]];
        let mut picture = picture(&infos, &samples, Color::Rgba);
        picture.srgb = true;
        assert_eq!(
            read(&written(&picture, Format::Png)),
            Read {
                size: (2, 1),
                color: png::ColorType::Rgba,
                depth: 8,
                significant: Some(vec![8, 8, 8, 1]),
                srgb: true,
                rows: vec![1, 2, 3, 0, 4, 5, 6, 255],
            }
        );
    }

    #[test]
    fn what_png_cannot_hold_is_refused() {
        let refused = |infos: &[_], color| {
            let samples = vec![&[][..]; infos.len()];
            check(&picture(infos, &samples, color), Format::Png).unwrap_err()
        };
        let plain = info(2, 1, 8, false);
        assert!(refused(&[info(2, 1, 12, true)], Color::Grey).contains("signed"));
        assert!(refused(&[info(2, 1, 24, false)], Color::Grey).contains("16 bits"));
        assert!(refused(&vec![plain.clone(); 4], Color::Other).contains("these 4"));
        assert!(
            refused(&[plain.clone(), plain, info(2, 2, 8, false)], Color::Rgb).contains("size")
        );
    }
}
