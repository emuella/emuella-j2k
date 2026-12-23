//! The reference images' format of ISO/IEC 15444-4:2024 B.2.6: one component
//! to a file, with a text line that gives the byte order, sign, precision,
//! width and height, then the samples row by row in 1, 2 or 4 bytes, the most
//! significant first and sign-extended.

use super::{Channel, Picture};
use std::io::Write;

pub(super) fn check(picture: &Picture<'_>) -> Result<(), String> {
    if picture.channels.len() != 1 {
        return Err("a PGX file holds one component".to_owned());
    }
    if picture.channels[0].bits() > 32 {
        return Err("PGX holds samples of at most 32 bits".to_owned());
    }
    Ok(())
}

pub(super) fn write(picture: &Picture<'_>, out: &mut dyn Write) -> Result<(), String> {
    let channel = &picture.channels[0];
    let sign = if channel.signed() { '-' } else { '+' };
    writeln!(
        out,
        "PG ML {sign}{} {} {}",
        channel.bits(),
        picture.width(),
        picture.height()
    )
    .map_err(|error| error.to_string())?;
    let bytes = match channel.bits() {
        0..=8 => 1,
        9..=16 => 2,
        _ => 4,
    };
    picture.write_rows(out, bytes, |_: &Channel<'_>, value, target| {
        target.copy_from_slice(&value.to_be_bytes()[8 - bytes..]);
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{info, picture, written};
    use super::super::{Color, Format, check};
    use crate::parse_pgx;

    #[test]
    fn samples_take_one_two_or_four_big_endian_bytes() {
        let cases: [(u8, bool, &[u8], &[u8]); 5] = [
            (8, false, &[0, 255], b"PG ML +8 2 1\n\x00\xff"),
            (3, true, &[0xfc, 0x03], b"PG ML -3 2 1\n\xfc\x03"),
            (
                10,
                true,
                &[0x00, 0xfe, 0xff, 0x01],
                b"PG ML -10 2 1\n\xfe\x00\x01\xff",
            ),
            (
                17,
                true,
                &[0xff, 0xff, 0xff, 0x01, 0x00, 0x00],
                b"PG ML -17 2 1\n\xff\xff\xff\xff\x00\x00\x00\x01",
            ),
            (
                32,
                false,
                &[1, 2, 3, 4, 0xff, 0xff, 0xff, 0xff],
                b"PG ML +32 2 1\n\x04\x03\x02\x01\xff\xff\xff\xff",
            ),
        ];
        for (bits, signed, samples, expected) in cases {
            let infos = [info(2, 1, bits, signed)];
            let file = written(&picture(&infos, &[samples], Color::Other), Format::Pgx);
            assert_eq!(file, expected, "{bits} bits");
            let read = parse_pgx(&file).unwrap();
            assert_eq!((read.width, read.height), (2, 1));
            assert_eq!((read.bits_per_sample, read.signed), (bits, signed));
        }
    }

    #[test]
    fn a_file_holds_one_component_of_at_most_32_bits() {
        let infos = vec![info(1, 1, 8, false); 3];
        let samples: [&[u8]; 3] = [&[1], &[2], &[3]];
        assert!(check(&picture(&infos, &samples, Color::Rgb), Format::Pgx).is_err());
        let infos = [info(1, 1, 33, false)];
        assert!(check(&picture(&infos, &[&[0; 5]], Color::Grey), Format::Pgx).is_err());
    }
}
