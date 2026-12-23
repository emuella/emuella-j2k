//! Binary portable greymaps and pixmaps of the Netpbm formats: a text header
//! with the width, height and largest value, then the samples row by row, one
//! byte each up to a largest value of 255 and two bytes, the most significant
//! first, above it.

use super::{Channel, Color, Picture};
use std::io::Write;

pub(super) fn check(picture: &Picture<'_>) -> Result<(), String> {
    match (picture.color, picture.channels.len()) {
        (Color::Grey, 1) | (Color::Rgb, 3) => {}
        (Color::Rgba, _) => {
            return Err("PGM and PPM hold no opacity; write a PNG file".to_owned());
        }
        (_, count) => {
            return Err(format!(
                "PGM holds one component and PPM three, not {count}; select them with --components, or write PGX files"
            ));
        }
    }
    picture.check_grid()?;
    picture.check_samples("PNM")?;
    let bits = picture.channels[0].bits();
    if picture
        .channels
        .iter()
        .any(|channel| channel.bits() != bits)
    {
        return Err("PPM holds components of one precision; write a PNG or PGX files".to_owned());
    }
    Ok(())
}

pub(super) fn write(picture: &Picture<'_>, out: &mut dyn Write) -> Result<(), String> {
    let kind = if picture.color == Color::Grey { 5 } else { 6 };
    let maximum = picture.channels[0].maximum();
    write!(
        out,
        "P{kind}\n{} {}\n{maximum}\n",
        picture.width(),
        picture.height()
    )
    .map_err(|error| error.to_string())?;
    let bytes = if maximum > 255 { 2 } else { 1 };
    picture.write_rows(out, bytes, |_: &Channel<'_>, value, target| {
        target.copy_from_slice(&value.to_be_bytes()[8 - bytes..]);
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{info, picture, written};
    use super::super::{Color, Format, check};

    #[test]
    fn a_greymap_holds_one_or_two_bytes_a_sample() {
        let eight = [info(3, 2, 8, false)];
        assert_eq!(
            written(
                &picture(&eight, &[&[0, 1, 2, 253, 254, 255]], Color::Grey),
                Format::Pnm
            ),
            b"P5\n3 2\n255\n\x00\x01\x02\xfd\xfe\xff"
        );
        let nine = [info(2, 1, 9, false)];
        assert_eq!(
            written(
                &picture(&nine, &[&[0xff, 0x01, 0x02, 0x01]], Color::Grey),
                Format::Pnm
            ),
            b"P5\n2 1\n511\n\x01\xff\x01\x02"
        );
        let one = [info(2, 1, 1, false)];
        assert_eq!(
            written(&picture(&one, &[&[1, 0]], Color::Grey), Format::Pnm),
            b"P5\n2 1\n1\n\x01\x00"
        );
    }

    #[test]
    fn a_pixmap_interleaves_its_components() {
        let infos = vec![info(2, 1, 8, false); 3];
        let samples: [&[u8]; 3] = [&[1, 4], &[2, 5], &[3, 6]];
        assert_eq!(
            written(&picture(&infos, &samples, Color::Rgb), Format::Pnm),
            b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06"
        );
    }

    #[test]
    fn what_a_pixmap_cannot_hold_is_refused() {
        let refused = |infos: &[_], color| {
            let samples = vec![&[][..]; infos.len()];
            check(&picture(infos, &samples, color), Format::Pnm).unwrap_err()
        };
        let plain = info(2, 1, 8, false);
        assert!(refused(&[info(2, 1, 8, true)], Color::Grey).contains("signed"));
        assert!(refused(&[info(2, 1, 17, false)], Color::Grey).contains("16 bits"));
        assert!(refused(&vec![plain.clone(); 4], Color::Rgba).contains("opacity"));
        assert!(refused(&vec![plain.clone(); 2], Color::Other).contains("not 2"));
        assert!(
            refused(
                &[plain.clone(), plain.clone(), info(2, 1, 7, false)],
                Color::Rgb
            )
            .contains("one precision")
        );
        assert!(
            refused(&[plain.clone(), plain, info(1, 1, 8, false)], Color::Rgb).contains("size")
        );
    }
}
