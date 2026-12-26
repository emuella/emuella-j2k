//! The reference images' format of ISO/IEC 15444-4:2024 B.2.6, one component
//! to a file.

use super::{Kind, Plane, Source, Space, checked_samples};
use crate::parse_pgx_header;

pub(crate) fn read(bytes: Vec<u8>, previous: u64, max_samples: u64) -> Result<Source, String> {
    let header = parse_pgx_header(&bytes)?;
    let count = u64::from(header.width) * u64::from(header.height);
    checked_samples(u128::from(previous) + u128::from(count), max_samples)?;
    let stored = header.bytes_per_sample();
    let samples = &bytes[header.samples..];
    if u128::from(count) * stored as u128 != samples.len() as u128 {
        return Err(format!(
            "PGX samples of {} bytes disagree with the header, which gives {count} of {stored}",
            samples.len()
        ));
    }
    // The codec reads as few bytes as hold the precision, and checks that they
    // hold a sample of it. Of the four of up to 24 bits it reads three.
    let read = usize::from(header.bits_per_sample).div_ceil(8);
    let (first, unread) = if header.little_endian {
        (0, 3)
    } else {
        (stored - read, 0)
    };
    if read < stored {
        let sign = if header.little_endian { 2 } else { 1 };
        let extends = |sample: &[u8]| {
            let negative = header.signed && sample[sign] & 0x80 != 0;
            sample[unread] == if negative { 0xff } else { 0 }
        };
        if !samples.chunks_exact(stored).all(extends) {
            return Err("a PGX sample does not fit its precision".to_owned());
        }
    }
    Ok(Source {
        width: header.width,
        height: header.height,
        kind: Kind::Component,
        opacity: false,
        space: Space::Srgb,
        palette: None,
        planes: vec![Plane {
            bits: header.bits_per_sample,
            signed: header.signed,
            big_endian: !header.little_endian,
            offset: header.samples + first,
            step: stored,
            stride: stored * header.width as usize,
        }],
        data: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PLAIN, values};
    use super::super::{ReadOptions, read};

    fn file(header: &str, samples: &[u8]) -> Vec<u8> {
        [header.as_bytes(), samples].concat()
    }

    #[test]
    fn samples_keep_their_byte_order_precision_and_sign() {
        for (header, samples, bits, signed, expected) in [
            ("PG ML +8 2 1\n", &[1, 255][..], 8, false, &[1, 255][..]),
            ("PG ML -8 2 1\n", &[0x80, 0x7f], 8, true, &[-128, 127]),
            (
                "PG LM 12 2 1\n",
                &[0xff, 0x0f, 0x34, 0x02],
                12,
                false,
                &[4095, 0x234],
            ),
            (
                "PG ML - 12 1 2\n",
                &[0xf8, 0, 0x07, 0xff],
                12,
                true,
                &[-2048, 2047],
            ),
            (
                "PG ML -20 2 1\n",
                &[0xff, 0xf8, 0, 0, 0, 0x07, 0xff, 0xff],
                20,
                true,
                &[-(1 << 19), (1 << 19) - 1],
            ),
            (
                "PG LM +24 1 1\n",
                &[1, 2, 0xff, 0],
                24,
                false,
                &[0x00ff_0201],
            ),
            ("PG LM -24 1 1\n", &[1, 2, 0xff, 0xff], 24, true, &[-0xfdff]),
            ("PG ML +27 1 1\n", &[7, 0, 0, 1], 27, false, &[0x0700_0001]),
        ] {
            let source = read(file(header, samples), &PLAIN).unwrap();
            assert_eq!(
                (source.planes[0].bits, source.planes[0].signed),
                (bits, signed),
                "{header}"
            );
            assert_eq!(values(&source, 0), expected, "{header}");
        }
    }

    #[test]
    fn a_combined_count_beyond_u64_exceeds_even_the_largest_limit() {
        let bytes = file("PG ML +8 1 1\n", &[0]);
        let error = super::read(bytes, u64::MAX, u64::MAX).unwrap_err();
        assert!(error.contains("18446744073709551616 samples"), "{error}");
        assert!(error.contains(&u64::MAX.to_string()), "{error}");
    }

    #[test]
    fn damaged_files_are_refused() {
        for (header, samples, message) in [
            ("PG ML +8 2 1", &[][..], "header"),
            ("PG XX +8 2 1\n", &[0, 0], "byte order"),
            ("PG ML +0 2 1\n", &[0, 0], "bounds"),
            ("PG ML +33 1 1\n", &[0; 4], "bounds"),
            ("PG ML +8 0 1\n", &[], "bounds"),
            ("PG ML +8 2 1\n", &[0], "disagree"),
            ("PG ML +8 2 1\n", &[0; 3], "disagree"),
            ("PG ML +8 4294967295 4294967295\n", &[0], "--max-input"),
            ("PG ML +20 1 1\n", &[1, 0, 0, 0], "does not fit"),
            ("PG LM +20 1 1\n", &[0, 0, 0, 1], "does not fit"),
            ("PG ML -20 1 1\n", &[0, 0xf8, 0, 0], "does not fit"),
        ] {
            let error = read(file(header, samples), &PLAIN).unwrap_err();
            assert!(error.contains(message), "{header}: {error}");
        }
        let limited = ReadOptions {
            max_samples: 1,
            ..PLAIN
        };
        assert!(read(file("PG ML +8 2 1\n", &[0, 0]), &limited).is_err());
    }
}
