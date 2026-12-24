//! One-level lossless HTJ2K output for images whose sub-bands reach a largest
//! magnitude of 1, where QCD declares a single magnitude bit-plane.
//!
//! Each image is a flat background with one kind of pattern on it. The
//! reversible 5/3 filters take differences along odd positions, so a step of
//! one on an odd row, column or pixel lands in a single sub-band:
//!
//! - every sample one off mid-grey: LL alone;
//! - one odd column: HL alone;
//! - one odd row: LH alone;
//! - one pixel at an odd row and column: HH alone.
use super::*;

/// `(offset from mid-grey, step, column, row)`, where a missing column or row
/// spreads the step along the whole axis.
type Pattern = (i32, i32, Option<u32>, Option<u32>);

const WIDTH: u32 = 150;
const HEIGHT: u32 = 134;

fn plane(format: SampleFormat, (offset, step, column, row): Pattern) -> Vec<u8> {
    let mid = 1_i32 << (format.bits_per_sample - 1);
    let mut samples = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let here = column.is_none_or(|c| c == x) && row.is_none_or(|r| r == y);
            let value = (mid + offset + if here { step } else { 0 }) as u16;
            samples.extend_from_slice(&value.to_le_bytes()[..format.bytes_per_sample()]);
        }
    }
    samples
}

/// The exponents of the QCD segment, which has one guard bit, so each is also
/// its sub-band's number of magnitude bit-planes.
fn magnitude_planes(raw: &[u8]) -> [u8; 4] {
    let at = raw
        .windows(5)
        .position(|w| w == [0xff, 0x5c, 0, 7, 0x20])
        .expect("a QCD segment with one guard bit and four sub-bands");
    core::array::from_fn(|band| raw[at + 5 + band] >> 3)
}

fn assert_exact(format: SampleFormat, patterns: &[Pattern], planes: [u8; 4]) {
    let samples = patterns
        .iter()
        .map(|&pattern| plane(format, pattern))
        .collect::<Vec<_>>();
    let components = u16::try_from(samples.len()).unwrap();
    let colour = if components == 1 {
        ColorModel::Grayscale
    } else {
        ColorModel::Rgb
    };
    let bytes = format.bytes_per_sample();
    let info = |layout| ImageInfo::new(WIDTH, HEIGHT, components, format, colour, layout).unwrap();
    let options = Htj2kEncodeOptions::default().with_decomposition_levels(1);
    let components_mode = DecodeOptions {
        mode: DecodeMode::Components,
        ..DecodeOptions::default()
    };

    let planar = info(ComponentLayout::Planar);
    let views = samples
        .iter()
        .map(|p| Plane::new(p, WIDTH, HEIGHT, WIDTH as usize * bytes, format).unwrap())
        .collect::<Vec<_>>();
    let interleaved = info(ComponentLayout::Interleaved);
    let pixels = (0..samples[0].len() / bytes)
        .flat_map(|i| samples.iter().map(move |p| &p[i * bytes..(i + 1) * bytes]))
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    for view in [
        ImageView::Planar {
            info: &planar,
            planes: &views,
        },
        ImageView::Interleaved {
            info: &interleaved,
            samples: &pixels,
            stride_bytes: WIDTH as usize * bytes * samples.len(),
        },
    ] {
        let raw = encode_htj2k(view, &options).unwrap();
        assert_eq!(magnitude_planes(&raw), planes, "{format:?} {patterns:?}");
        let jph = encode_htj2k_jph(view, &options).unwrap();
        for (name, encoded) in [("raw", raw), ("JPH", jph)] {
            let decoded = decode(&encoded, &components_mode)
                .unwrap_or_else(|error| panic!("{name} {format:?} {patterns:?}: {error:?}"));
            assert!(
                decoded.data == ImageData::Planes(samples.clone()),
                "{name} {format:?} {patterns:?} samples differ"
            );
        }
    }
}

const FORMATS: [SampleFormat; 2] = [SampleFormat::U8, SampleFormat::U16_LE];
/// Odd positions inside the first code-block of a high-pass sub-band, on each
/// side of its boundary with the second, and on the image's last row.
const ODD: [u32; 4] = [21, 127, 129, 133];

#[test]
fn a_largest_magnitude_of_one_in_one_sub_band_round_trips() {
    for format in FORMATS {
        for step in [1, -1] {
            assert_exact(format, &[(step, 0, None, None)], [1; 4]);
            for at in ODD {
                assert_exact(format, &[(0, step, Some(at), None)], [1; 4]);
                assert_exact(format, &[(0, step, None, Some(at))], [1; 4]);
                assert_exact(format, &[(0, step, Some(at), Some(at))], [1; 4]);
            }
        }
    }
}

#[test]
fn a_largest_magnitude_of_one_beside_larger_sub_bands_round_trips() {
    for format in FORMATS {
        assert_exact(format, &[(5, 1, Some(21), None)], [3, 1, 1, 1]);
        assert_exact(format, &[(5, 1, None, Some(21))], [3, 1, 1, 1]);
        assert_exact(format, &[(5, 1, Some(21), Some(21))], [3, 1, 1, 1]);
        // The step of 100 lowers LL by 25 beside the row, to -24.
        assert_exact(format, &[(1, -100, None, Some(133))], [5, 1, 7, 1]);
    }
}

#[test]
fn components_that_share_one_magnitude_plane_round_trip() {
    let flat = (0, 0, None, None);
    let level = (1, 0, None, None);
    let column = (0, -1, Some(21), None);
    let row = (0, 1, None, Some(127));
    let pixel = (0, -1, Some(133), Some(129));
    for format in FORMATS {
        for only in [level, column, row, pixel] {
            for position in 0..3 {
                let mut patterns = [flat; 3];
                patterns[position] = only;
                assert_exact(format, &patterns, [1; 4]);
            }
        }
        assert_exact(format, &[column, row, pixel], [1; 4]);
        // The step of the last component raises only the planes of LL.
        assert_exact(format, &[level, pixel, (9, 0, None, None)], [4, 1, 1, 1]);
    }
}
