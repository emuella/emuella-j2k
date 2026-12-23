//! Portable bitmaps, greymaps and pixmaps of the Netpbm formats, `P1` to `P6`:
//! a text header, then samples as text or as bytes.
//!
//! A bitmap becomes greyscale of one bit, in which black, its 1, is 0. In the
//! others the largest value must be one that a number of bits reaches, since a
//! codestream has only precisions to tell what its largest sample means.

use super::{Kind, Plane, Source, Space, sample_count, storage};

const SHORT: &str = "it ends before its samples do";

/// What is left of a file.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// Pass over spaces and comments, which run from `#` to the end of the
    /// line.
    fn skip_space(&mut self) {
        while let Some(byte) = self.bytes.get(self.at) {
            if *byte == b'#' {
                let line = &self.bytes[self.at..];
                let length = line.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
                self.at += length.unwrap_or(line.len());
            } else if is_space(*byte) {
                self.at += 1;
            } else {
                return;
            }
        }
    }

    /// The next number, which no more than `most` may be.
    fn number(&mut self, most: u32) -> Result<u32, String> {
        self.skip_space();
        let mut value = None;
        while let Some(digit @ b'0'..=b'9') = self.bytes.get(self.at) {
            let next = u64::from(value.unwrap_or(0)) * 10 + u64::from(digit - b'0');
            value = Some(
                u32::try_from(next)
                    .ok()
                    .filter(|next| *next <= most)
                    .ok_or_else(|| format!("it has a number above {most}"))?,
            );
            self.at += 1;
        }
        match (value, self.bytes.get(self.at)) {
            (Some(value), None) => Ok(value),
            (Some(value), Some(byte)) if is_space(*byte) || *byte == b'#' => Ok(value),
            (None, None) => Err(SHORT.to_owned()),
            _ => Err("it has something other than a number where one belongs".to_owned()),
        }
    }

    /// The next bit of a plain bitmap, whose digits may run together.
    fn bit(&mut self) -> Result<u8, String> {
        self.skip_space();
        let bit = match self.bytes.get(self.at) {
            Some(b'0') => 0,
            Some(b'1') => 1,
            Some(_) => return Err("it has something other than 0 or 1 for a pixel".to_owned()),
            None => return Err(SHORT.to_owned()),
        };
        self.at += 1;
        Ok(bit)
    }
}

/// White space as the formats have it.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

/// Read a file whose first two bytes are `P1` to `P6`.
pub(super) fn read(bytes: Vec<u8>, max_samples: u64) -> Result<Source, String> {
    let kind = bytes[1] - b'0';
    let mut reader = Reader {
        bytes: &bytes,
        at: 2,
    };
    if !bytes
        .get(2)
        .is_some_and(|byte| is_space(*byte) || *byte == b'#')
    {
        return Err("it is not a PGM, PPM, PBM, PGX or PNG file".to_owned());
    }
    let width = reader.number(u32::MAX)?;
    let height = reader.number(u32::MAX)?;
    let bitmap = matches!(kind, 1 | 4);
    let maximum = if bitmap { 1 } else { reader.number(65535)? };
    if !(maximum + 1).is_power_of_two() || maximum == 0 {
        return Err(format!(
            "its largest value, {maximum}, is not the largest of any number of bits; scale its samples to one that is, such as 255 or 65535"
        ));
    }
    let bits = maximum.count_ones() as u8;
    let channels = if matches!(kind, 3 | 6) { 3 } else { 1 };
    let count = sample_count(width, height, channels, max_samples)?;
    let stored = if maximum > 255 { 2 } else { 1 };
    let plain = kind <= 3;
    if !plain {
        // One space, whatever the samples look like.
        if !reader
            .bytes
            .get(reader.at)
            .is_some_and(|byte| is_space(*byte))
        {
            return Err("its header does not end with a space".to_owned());
        }
        reader.at += 1;
    }
    let start = reader.at;
    let left = (bytes.len() - start) as u64;
    let columns = width as usize;
    let (offset, data) = if plain {
        // Each sample has a digit at least.
        if left < count {
            return Err(SHORT.to_owned());
        }
        let mut data = storage(count * stored as u64)?;
        for _ in 0..count {
            if bitmap {
                data.push(reader.bit()? ^ 1);
            } else {
                let value = reader.number(maximum)?;
                data.extend_from_slice(&value.to_be_bytes()[4 - stored..]);
            }
        }
        reader.skip_space();
        check_end(bytes.len() as u64, reader.at as u64)?;
        (0, data)
    } else if bitmap {
        let row = columns.div_ceil(8);
        check_end(left, row as u64 * u64::from(height))?;
        let mut data = storage(count)?;
        for row in bytes[start..].chunks_exact(row) {
            data.extend((0..columns).map(|x| (!row[x / 8] >> (7 - x % 8)) & 1));
        }
        (0, data)
    } else {
        check_end(left, count.saturating_mul(stored as u64))?;
        (start, bytes)
    };
    let step = channels * stored;
    Ok(Source {
        width,
        height,
        kind: if channels == 3 { Kind::Rgb } else { Kind::Grey },
        opacity: false,
        space: Space::Srgb,
        palette: None,
        planes: (0..channels)
            .map(|channel| Plane {
                bits,
                signed: false,
                big_endian: true,
                offset: offset + channel * stored,
                step,
                stride: step * columns,
            })
            .collect(),
        data,
    })
}

/// Refuse a file of `length` whose samples end at `end`.
fn check_end(length: u64, end: u64) -> Result<(), String> {
    match length.cmp(&end) {
        std::cmp::Ordering::Less => Err(SHORT.to_owned()),
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Greater => {
            Err("something follows its samples; only a file of one picture is read".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PLAIN, values};
    use super::super::{Kind, ReadOptions, Source, read};

    fn picture(file: &[u8]) -> Source {
        read(file.to_vec(), &PLAIN).unwrap()
    }

    #[test]
    fn every_kind_is_read() {
        for (file, kind, bits, expected) in [
            (
                &b"P1\n# comment\n3 2\n101\n0 1 0 "[..],
                Kind::Grey,
                1,
                vec![vec![0, 1, 0, 1, 0, 1]],
            ),
            (
                b"P2 3 1 15\n0 15\n#x\n7",
                Kind::Grey,
                4,
                vec![vec![0, 15, 7]],
            ),
            (
                b"P3\n1 2 1023\n1 2 3 1021 1022 1023\n",
                Kind::Rgb,
                10,
                vec![vec![1, 1021], vec![2, 1022], vec![3, 1023]],
            ),
            (
                b"P4 9 2 \x80\x80\x00\x7f",
                Kind::Grey,
                1,
                vec![vec![0, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1]],
            ),
            (
                b"P5\n#a\r#b\n2\t1\r\n255\n\n#",
                Kind::Grey,
                8,
                vec![vec![10, 35]],
            ),
            (
                b"P5 2 1 4095\n\x0f\xff\x00\x01",
                Kind::Grey,
                12,
                vec![vec![4095, 1]],
            ),
            (
                b"P6 2 1 255\n\x01\x02\x03\x04\x05\x06",
                Kind::Rgb,
                8,
                vec![vec![1, 4], vec![2, 5], vec![3, 6]],
            ),
            (
                b"P6 1 1 65535\n\x01\x02\x03\x04\x05\x06",
                Kind::Rgb,
                16,
                vec![vec![0x0102], vec![0x0304], vec![0x0506]],
            ),
        ] {
            let source = picture(file);
            assert_eq!(source.kind, kind);
            assert!(source.planes.iter().all(|plane| plane.bits == bits));
            let planes = (0..source.planes.len()).map(|index| values(&source, index));
            assert_eq!(planes.collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        for (file, message) in [
            (&b"P5"[..], "not a PGM"),
            (b"P55 1 1 255\n\x00", "not a PGM"),
            (b"P5 1", "ends before"),
            (b"P5 1 1 255", "header does not end"),
            (b"P5 1 1 255#\n\x00", "header does not end"),
            (b"P5 -1 1 255\n\x00", "other than a number"),
            (b"P5 1x 1 255\n\x00", "other than a number"),
            (b"P5 4294967296 1 255\n\x00", "above 4294967295"),
            (b"P5 99999999999999999999 1 255\n", "above 4294967295"),
            (b"P5 1 1 65536\n\x00\x00", "above 65535"),
            (b"P5 1 1 0\n\x00", "largest value"),
            (b"P5 1 1 100\n\x00", "largest value"),
            (b"P5 0 1 255\n", "no columns"),
            (b"P5 2 1 255\n\x00", "ends before"),
            (b"P5 2 1 511\n\x00\x00\x00", "ends before"),
            (b"P5 1 1 255\n\x00\x00", "follows"),
            (b"P6 4294967295 4294967295 65535\n", "--max-input-samples"),
            (b"P4 9 1\n\x00", "ends before"),
            (b"P4 9 1\n\x00\x00\x00", "follows"),
            (b"P1 2 1 1", "ends before"),
            (b"P1 2 1 12", "other than 0 or 1"),
            (b"P1 2 1 101", "follows"),
            (b"P2 2 1 15 1 16", "above 15"),
            (b"P2 2 1 15 1", "ends before"),
            (b"P2 2 1 15 1 # 2", "ends before"),
            (b"P2 1000 1000 15 1 2", "ends before"),
            (b"P2 2 1 15 1 2 3", "follows"),
        ] {
            let error = read(file.to_vec(), &PLAIN).unwrap_err();
            let name = String::from_utf8_lossy(file);
            assert!(error.contains(message), "{name}: {error}");
        }
    }

    #[test]
    fn a_picture_above_the_limit_is_refused() {
        let options = ReadOptions {
            max_samples: 5,
            ..PLAIN
        };
        let file = b"P6 1 2 255\n\x01\x02\x03\x04\x05\x06";
        let error = read(file.to_vec(), &options).unwrap_err();
        assert!(error.contains("6 samples, more than 5"), "{error}");
        assert!(read(b"P5 5 1 255\n12345".to_vec(), &options).is_ok());
    }
}
