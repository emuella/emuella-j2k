//! Pictures to encode: PNM, PGX and PNG files, read into planes that the
//! codec can borrow.
//!
//! The first bytes of a file tell its format. A reader refuses what is damaged,
//! cut short or followed by more, takes no storage that the file's own length
//! does not account for, and converts nothing: what it cannot give the codec
//! with its meaning whole, it refuses.

mod pgx;
mod png;
mod pnm;

use emuella_j2k_core::SampleFormat;
pub(crate) use pgx::read as read_pgx;

/// How to read a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReadOptions {
    /// The most samples, over all components, that a picture may have.
    pub(crate) max_samples: u64,
    /// Whether to take only the bits that a PNG file's `sBIT` chunk calls
    /// significant.
    pub(crate) significant_bits: bool,
    /// Whether to give the numbers that a PNG file with a palette holds, and
    /// the palette, rather than colours.
    pub(crate) keep_palette: bool,
}

/// What a picture's components are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// One component, of which the file says nothing.
    Component,
    Grey,
    Rgb,
}

/// The colour space that a picture's file gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    /// None, which for a picture of colours is taken for sRGB, or sRGB itself.
    Srgb,
    /// That of an ICC profile.
    Profile(Vec<u8>),
    /// One that is not sRGB, and why.
    Other(&'static str),
}

/// Where the samples of one component are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plane {
    pub(crate) bits: u8,
    pub(crate) signed: bool,
    pub(crate) big_endian: bool,
    /// Where the first byte that the codec reads of the first sample is.
    offset: usize,
    /// Bytes from one sample to the next, and from one row to the next.
    pub(crate) step: usize,
    pub(crate) stride: usize,
}

/// A palette, and the columns that make a picture with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Palette {
    pub(crate) columns: Vec<SampleFormat>,
    /// A value for each column of the first entry, then of the next.
    pub(crate) values: Vec<i64>,
}

/// A picture to encode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) kind: Kind,
    /// Whether an opacity channel, straight and of the whole image, follows
    /// the colours.
    pub(crate) opacity: bool,
    pub(crate) space: Space,
    /// The palette that the only component's samples are entries of. `kind` and
    /// `opacity` then say what its columns are.
    pub(crate) palette: Option<Palette>,
    pub(crate) planes: Vec<Plane>,
    data: Vec<u8>,
}

impl Source {
    /// The samples of a plane, from its first.
    pub(crate) fn samples(&self, plane: &Plane) -> &[u8] {
        &self.data[plane.offset..]
    }

    /// What is known of the picture of a codestream that is there already:
    /// nothing that the codestream does not say.
    pub(crate) fn unknown() -> Self {
        Self {
            width: 0,
            height: 0,
            kind: Kind::Component,
            opacity: false,
            space: Space::Srgb,
            palette: None,
            planes: Vec::new(),
            data: Vec::new(),
        }
    }

    /// How many channels it has with so many components.
    pub(crate) fn channels(&self, components: usize) -> usize {
        self.palette
            .as_ref()
            .map_or(components, |palette| palette.columns.len())
    }

    /// The same without its planes, once they have been encoded.
    pub(crate) fn without_planes(self) -> Self {
        Self {
            planes: Vec::new(),
            data: Vec::new(),
            ..self
        }
    }
}

/// Read a picture of any format here.
pub(crate) fn read(bytes: Vec<u8>, options: &ReadOptions) -> Result<Source, String> {
    let png = bytes.starts_with(png::SIGNATURE);
    if options.significant_bits && !png {
        return Err("--significant-bits is for PNG files".to_owned());
    }
    if options.keep_palette && !png {
        return Err("--palette keep is for PNG files with a palette".to_owned());
    }
    match bytes.as_slice() {
        _ if png => png::read(&bytes, options),
        [b'P', b'1'..=b'6', ..] => pnm::read(bytes, options.max_samples),
        [b'P', b'G', b' ', ..] => read_pgx(bytes, 0, options.max_samples),
        [] => Err("it is empty".to_owned()),
        _ => Err("it is not a PGM, PPM, PBM, PGX or PNG file".to_owned()),
    }
}

/// The samples of a picture of `channels`, if there may be so many.
fn sample_count(width: u32, height: u32, channels: usize, limit: u64) -> Result<u64, String> {
    if width == 0 || height == 0 {
        return Err("it has no columns or no rows".to_owned());
    }
    let count = u128::from(width) * u128::from(height) * channels as u128;
    checked_samples(count, limit)
}

fn checked_samples(count: u128, limit: u64) -> Result<u64, String> {
    match u64::try_from(count) {
        Ok(count) if count <= limit => Ok(count),
        _ => Err(format!(
            "the picture has {count} samples, more than {limit} allowed by --max-input-samples"
        )),
    }
}

/// Storage for `length` bytes, or an error when there is none.
pub(crate) fn storage(length: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    usize::try_from(length)
        .ok()
        .filter(|length| data.try_reserve_exact(*length).is_ok())
        .map(|_| data)
        .ok_or_else(|| "there is no storage for its samples".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const PLAIN: ReadOptions = ReadOptions {
        max_samples: 1 << 20,
        significant_bits: false,
        keep_palette: false,
    };

    /// The value of every sample of a plane, row by row.
    pub(super) fn values(source: &Source, index: usize) -> Vec<i64> {
        let plane = &source.planes[index];
        let samples = source.samples(plane);
        let length = usize::from(plane.bits).div_ceil(8);
        let rows = 0..source.height as usize;
        rows.flat_map(|y| (0..source.width as usize).map(move |x| (x, y)))
            .map(|(x, y)| {
                let sample = &samples[y * plane.stride + x * plane.step..][..length];
                let append = |value: i64, byte: &u8| (value << 8) | i64::from(*byte);
                let raw = if plane.big_endian {
                    sample.iter().fold(0, append)
                } else {
                    sample.iter().rev().fold(0, append)
                };
                let unused = 64 - 8 * length as u32;
                if plane.signed {
                    (raw << unused) >> unused
                } else {
                    raw
                }
            })
            .collect()
    }

    #[test]
    fn a_file_of_another_format_is_refused() {
        for (bytes, message) in [
            (&b""[..], "empty"),
            (b"P", "not a PGM"),
            (b"P7\nWIDTH 1\n", "not a PGM"),
            (b"PGX", "not a PGM"),
            (b"\x89PNG\r\n\x1a", "not a PGM"),
            (b"\xff\x4f\xff\x51", "not a PGM"),
        ] {
            let error = read(bytes.to_vec(), &PLAIN).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        for (options, message) in [
            (
                ReadOptions {
                    significant_bits: true,
                    ..PLAIN
                },
                "--significant-bits",
            ),
            (
                ReadOptions {
                    keep_palette: true,
                    ..PLAIN
                },
                "--palette keep",
            ),
        ] {
            let error = read(b"P5 1 1 255\n\x00".to_vec(), &options).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
    }
}
