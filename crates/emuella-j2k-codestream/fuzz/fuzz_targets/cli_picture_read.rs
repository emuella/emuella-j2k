#![no_main]
// Of the program, only the readers are used here.
#![allow(dead_code)]

use libfuzzer_sys::fuzz_target;

// The program's modules name one another from its root, so its root is this
// target's.
include!("../../../emuella-j2k-cli/src/main.rs");

const MOST_SAMPLES: u64 = 1 << 20;

// The readers of the pictures that the command line encodes and compares with.
// The first byte has the options of a PNG file.
fuzz_target!(|data: &[u8]| {
    let Some((options, file)) = data.split_first() else {
        return;
    };
    let options = source::ReadOptions {
        max_samples: MOST_SAMPLES >> (options >> 4),
        significant_bits: options & 1 == 1,
        keep_palette: options & 2 == 2,
    };
    if let Ok(picture) = source::read(file.to_vec(), &options) {
        check(&picture, &options);
    }

    let pixels = |width: u32, height: u32| width as usize * height as usize;
    if let Ok(image) = parse_pgx(file) {
        assert_eq!(image.samples.len(), pixels(image.width, image.height));
        let (low, high) = if image.signed {
            let half = 1_i64 << (image.bits_per_sample - 1);
            (-half, half - 1)
        } else {
            (0, (1_i64 << image.bits_per_sample) - 1)
        };
        assert!(image.samples.iter().all(|one| (low..=high).contains(one)));
    }
    if let Ok(image) = parse_tiff_rgb_u8_contiguous(file) {
        assert_eq!(image.samples.len(), 3 * pixels(image.width, image.height));
    }
    if let Ok(image) = measure_jpx::tiff::parse(file) {
        let counts: Vec<_> = match &image.samples {
            measure_jpx::Samples::Integers(planes) => planes.iter().map(Vec::len).collect(),
            measure_jpx::Samples::Numbers(planes) => {
                assert!(planes.iter().flatten().all(|one| one.is_finite()));
                planes.iter().map(Vec::len).collect()
            }
        };
        assert_eq!(counts, [pixels(image.width, image.height); 3]);
    }
    if let Ok((width, height, samples)) = parse_pgm_grey_u8(file) {
        assert_eq!(samples.len(), pixels(width, height));
    }
});

/// The samples of every plane are there, and those of a palette in it.
fn check(picture: &source::Source, options: &source::ReadOptions) {
    let (columns, rows) = (picture.width as usize, picture.height as usize);
    assert!(columns > 0 && rows > 0 && !picture.planes.is_empty());
    let samples = columns as u64 * rows as u64 * picture.planes.len() as u64;
    assert!(samples <= options.max_samples);
    let channels = match picture.kind {
        source::Kind::Component | source::Kind::Grey => 1,
        source::Kind::Rgb => 3,
    } + usize::from(picture.opacity);
    let sources = picture.palette.as_ref().map(|one| one.columns.len());
    assert_eq!(channels, sources.unwrap_or(picture.planes.len()));
    for plane in &picture.planes {
        let size = usize::from(plane.bits).div_ceil(8);
        assert!((1..=32).contains(&plane.bits) && size <= plane.step);
        let last = (rows - 1) * plane.stride + (columns - 1) * plane.step;
        assert!(last + size <= picture.samples(plane).len());
    }
    if let Some(palette) = &picture.palette {
        let entries = palette.values.len() / palette.columns.len();
        assert_eq!(entries * palette.columns.len(), palette.values.len());
        let [plane] = picture.planes.as_slice() else {
            panic!("a palette has one component");
        };
        let numbers = picture.samples(plane);
        assert!(numbers.iter().all(|number| usize::from(*number) < entries));
    }
}
