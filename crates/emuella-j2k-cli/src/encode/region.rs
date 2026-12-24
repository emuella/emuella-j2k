//! Regions of interest: a rectangle, or a mask that a picture file holds.

use crate::arguments::Arguments;
use crate::read_input;
use crate::source::{self, ReadOptions, Source};
use emuella_j2k_core::GeneralEncodeRegion;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The region that an option gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Region {
    /// None, for a component of an image whose others have one.
    None,
    Rectangle([u32; 4]),
    /// The samples that are not zero in the picture of a file.
    Mask(PathBuf),
}

impl Region {
    /// The value of `--roi`.
    pub(super) fn rectangle(name: &str, arguments: &mut Arguments) -> Result<Self, String> {
        let value = arguments.value(name)?;
        if value == "none" {
            return Ok(Self::None);
        }
        let sides = value
            .split(',')
            .map(|item| crate::arguments::number(item, name))
            .collect::<Result<Vec<_>, _>>()?;
        sides
            .try_into()
            .map(Self::Rectangle)
            .map_err(|_| format!("{name} takes none, or 4 numbers separated by commas"))
    }

    pub(super) fn file(&self) -> Option<&Path> {
        match self {
            Self::Mask(path) => Some(path),
            Self::None | Self::Rectangle(_) => None,
        }
    }

    /// The region for the codec, with the mask of this one's file.
    pub(super) fn borrowed<'a>(&self, masks: &'a Masks) -> Option<GeneralEncodeRegion<'a>> {
        match self {
            Self::None => None,
            Self::Rectangle([x, y, width, height]) => Some(GeneralEncodeRegion::Rectangle {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            }),
            Self::Mask(path) => masks.0.get(path).map(|mask| GeneralEncodeRegion::Mask {
                samples: &mask.samples,
                stride_bytes: mask.width as usize,
            }),
        }
    }
}

/// The mask of each file that a component's region names.
#[derive(Default)]
pub(super) struct Masks(BTreeMap<PathBuf, Mask>);

struct Mask {
    width: u32,
    height: u32,
    /// One byte for each sample.
    samples: Vec<u8>,
}

impl Masks {
    /// Read the file of `region`, if it has one, for a component of `size`.
    pub(super) fn read(
        &mut self,
        region: &Region,
        size: (u32, u32),
        max_samples: u64,
    ) -> Result<(), String> {
        let Some(path) = region.file() else {
            return Ok(());
        };
        if !self.0.contains_key(path) {
            let options = ReadOptions {
                max_samples,
                significant_bits: false,
                keep_palette: false,
            };
            let mask = read_input(path)?;
            let mask = source::read(mask, &options)
                .and_then(|source| mask_of(&source))
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            self.0.insert(path.to_owned(), mask);
        }
        let mask = &self.0[path];
        if (mask.width, mask.height) != size {
            return Err(format!(
                "the mask {} has {}x{} samples for a component of {}x{}",
                path.display(),
                mask.width,
                mask.height,
                size.0,
                size.1
            ));
        }
        Ok(())
    }
}

fn mask_of(source: &Source) -> Result<Mask, String> {
    let [plane] = source.planes.as_slice() else {
        return Err("a mask has one component".to_owned());
    };
    let bytes = usize::from(plane.bits).div_ceil(8);
    let count = source.width as usize * source.height as usize;
    let mut samples = source::storage(count as u64)?;
    let (width, all) = (source.width as usize, source.samples(plane));
    samples.extend(
        (0..source.height as usize)
            .flat_map(|row| (0..width).map(move |column| row * plane.stride + column * plane.step))
            .map(|at| u8::from(all[at..at + bytes].iter().any(|byte| *byte != 0))),
    );
    Ok(Mask {
        width: source.width,
        height: source.height,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(bytes: &[u8]) -> Result<Vec<u8>, String> {
        let options = ReadOptions {
            max_samples: 100,
            significant_bits: false,
            keep_palette: false,
        };
        mask_of(&source::read(bytes.to_vec(), &options)?).map(|mask| mask.samples)
    }

    #[test]
    fn samples_that_are_not_zero_are_in_a_mask() {
        for (file, expected) in [
            (
                &b"P5 3 2 255 \0\x01\xff\0\0\x80"[..],
                &[0, 1, 1, 0, 0, 1][..],
            ),
            (b"P5 3 1 65535 \0\0\x01\0\0\x01", &[0, 1, 1]),
            // White, whose bit is 0, is 1.
            (b"P1 3 1 0 1 0", &[1, 0, 1]),
            (b"PG LM -12 3 1\n\0\0\xff\xff\0\x01", &[0, 1, 1]),
            (b"PG ML 20 2 1\n\0\0\0\0\0\x01\0\0", &[0, 1]),
        ] {
            assert_eq!(mask(file).as_deref(), Ok(expected), "{file:?}");
        }
        let error = mask(b"P6 1 1 255 abc").unwrap_err();
        assert!(error.contains("one component"), "{error}");
        assert!(mask(b"P5 11 10 255 ").is_err());
    }
}
