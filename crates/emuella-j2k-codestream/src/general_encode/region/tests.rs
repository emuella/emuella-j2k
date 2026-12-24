use alloc::vec;
use alloc::vec::Vec;
use core::ops::RangeInclusive;
use core::sync::atomic::Ordering;

use super::super::*;
use super::*;

const TWO: GeneralEncodeRegion<'_> = GeneralEncodeRegion::Rectangle {
    x: 1,
    y: 0,
    width: 1,
    height: 2,
};

fn component(bits: u8, samples: &[u8]) -> GeneralEncodeComponent<'_> {
    GeneralEncodeComponent::new(bits, false, samples, 4 * usize::from(bits.div_ceil(8)))
}

fn geometry(x: (u64, u64), y: (u64, u64), levels: u8) -> TileComponent<'static> {
    TileComponent {
        rect: Rect {
            x0: x.0,
            y0: y.0,
            x1: x.0 + x.1,
            y1: y.0 + y.1,
        },
        levels,
        shape: None,
        code_block: (6, 6),
        precincts: MAXIMUM_PRECINCTS,
    }
}

fn traced(geometry: &TileComponent, marks: &[u8], reversible: bool) -> Vec<u8> {
    let mut marks = marks.to_vec();
    let steps = if reversible { 2 } else { 4 };
    trace_back(geometry, &mut marks, steps, &Execution::unlimited()).unwrap();
    marks
}

/// The coefficients of one level that the sample at `at` is made of, low-pass
/// and high-pass, before the ends of the line: the text of H.3.1.1 and
/// H.3.1.2 (PDF pages 158 and 159) in numbers.
fn made_of(at: i64, reversible: bool) -> [RangeInclusive<i64>; 2] {
    let n = at.div_euclid(2);
    match (reversible, at.rem_euclid(2)) {
        (true, 0) => [n..=n, n - 1..=n],
        (true, _) => [n..=n + 1, n - 1..=n + 1],
        (false, 0) => [n - 1..=n + 1, n - 2..=n + 1],
        (false, _) => [n - 1..=n + 2, n - 2..=n + 2],
    }
}

/// The same mask from those ranges alone, placed by the sub-bands' geometry.
fn expected(geometry: &TileComponent, marks: &[u8], reversible: bool) -> Vec<u8> {
    let rect = geometry.rect;
    let width = rect.width() as usize;
    let mut found = vec![0; marks.len()];
    let mut place = |band: &Band, x: i64, y: i64| {
        let inside = |at: i64, start: u64, end: u64| (start as i64..end as i64).contains(&at);
        let own = band.rect;
        if inside(x, own.x0, own.x1) && inside(y, own.y0, own.y1) {
            let column = band.plane_origin.0 as usize + (x as u64 - own.x0) as usize;
            let row = band.plane_origin.1 as usize + (y as u64 - own.y0) as usize;
            found[row * width + column] = 1;
        }
    };
    let mut current: Vec<(i64, i64)> = (0..marks.len())
        .filter(|at| marks[*at] != 0)
        .map(|at| {
            (
                rect.x0 as i64 + (at % width) as i64,
                rect.y0 as i64 + (at / width) as i64,
            )
        })
        .collect();
    for resolution in (1..=geometry.levels).rev() {
        let mut low = Vec::new();
        let ends = rect.reduced(geometry.levels - resolution + 1);
        for (x, y) in current {
            let (columns, rows) = (made_of(x, reversible), made_of(y, reversible));
            for band in geometry.bands(resolution) {
                let (high_x, high_y) = band.own.orientation.high();
                for y in rows[usize::from(high_y)].clone() {
                    for x in columns[usize::from(high_x)].clone() {
                        place(&band, x, y);
                    }
                }
            }
            for y in rows[0].clone() {
                for x in columns[0].clone() {
                    let inside = (ends.x0 as i64..ends.x1 as i64).contains(&x)
                        && (ends.y0 as i64..ends.y1 as i64).contains(&y);
                    if inside && !low.contains(&(x, y)) {
                        low.push((x, y));
                    }
                }
            }
        }
        current = low;
    }
    for band in geometry.bands(0) {
        for &(x, y) in &current {
            place(&band, x, y);
        }
    }
    found
}

/// One level over a row of eight, worked out by hand: four low-pass
/// coefficients and then four high-pass ones.
#[test]
fn a_sample_marks_what_the_inverse_transform_makes_it_of() {
    let traced = |start, sample: usize, reversible| {
        let mut marks = [0; 8];
        marks[sample] = 1;
        traced(&geometry((start, 8), (0, 1), 1), &marks, reversible)
    };
    // Sample 4 is of low 2 and high 1 and 2, sample 3 of low 1 and 2 and
    // high 0 to 2.
    assert_eq!(traced(0, 4, true), [0, 0, 1, 0, 0, 1, 1, 0]);
    assert_eq!(traced(0, 3, true), [0, 1, 1, 0, 1, 1, 1, 0]);
    // Two steps more reach one coefficient further in each direction.
    assert_eq!(traced(0, 4, false), [0, 1, 1, 1, 1, 1, 1, 1]);
    assert_eq!(traced(0, 7, false), [0, 0, 1, 1, 0, 1, 1, 1]);
    // From column 1 on, the low half holds 1 to 4 and the high half 0 to 3.
    // Column 1 is of low 0 and 1 and high 0 and 1.
    assert_eq!(traced(1, 0, true), [1, 0, 0, 0, 1, 1, 0, 0]);
    assert_eq!(traced(1, 7, true), [0, 0, 0, 1, 0, 0, 0, 1]);
}

#[test]
fn masks_follow_annex_h_at_every_origin_and_size() {
    for reversible in [true, false] {
        for x0 in 0..4 {
            for width in 1..=9 {
                for (y0, height) in [(0, 1), (1, 1), (2, 3), (5, 4)] {
                    for levels in [0, 1, 3] {
                        let geometry = geometry((x0, width), (y0, height), levels);
                        let count = (width * height) as usize;
                        for sample in 0..=count {
                            // One sample each, and then every third.
                            let marks: Vec<_> = (0..count)
                                .map(|at| u8::from(at == sample || sample == count && at % 3 == 0))
                                .collect();
                            assert_eq!(
                                traced(&geometry, &marks, reversible),
                                expected(&geometry, &marks, reversible),
                                "{:?} {} {sample} {reversible}",
                                geometry.rect,
                                geometry.levels
                            );
                        }
                    }
                }
            }
        }
    }
}

/// A tile that starts at column 5 and row 3 of a component from column 2 and
/// row 1 on.
#[test]
fn regions_are_counted_from_the_components_first_sample() {
    let rect = |x0, y0, x1, y1| Rect { x0, y0, x1, y1 };
    let (area, tile) = (rect(2, 1, 12, 6), rect(5, 3, 9, 5));
    let mark = |region: GeneralEncodeRegion<'_>| {
        region.check(area).unwrap();
        assert!(region.check_samples(area).unwrap());
        region.mark(area, tile).unwrap()
    };
    let rectangle = |x, y, width, height| GeneralEncodeRegion::Rectangle {
        x,
        y,
        width,
        height,
    };
    // The tile has columns 3 to 6 and rows 2 and 3 of the component's own.
    assert_eq!(mark(rectangle(0, 0, 3, 5)), None);
    assert_eq!(mark(rectangle(7, 0, 3, 5)), None);
    assert_eq!(mark(rectangle(0, 0, 10, 2)), None);
    assert_eq!(mark(rectangle(0, 4, 10, 1)), None);
    assert_eq!(mark(rectangle(0, 0, 10, 5)), Some(vec![1; 8]));
    let corner = [0, 0, 0, 0, 0, 0, 1, 1];
    assert_eq!(mark(rectangle(5, 3, 5, 2)), Some(corner.to_vec()));

    // The same of a mask with rows of eleven bytes and no padding at its end.
    let mut samples = [0; 4 * 11 + 10];
    samples[3 * 11 + 5] = 2;
    samples[3 * 11 + 6] = 255;
    samples[3 * 11 + 7] = 1;
    fn mask(samples: &[u8]) -> GeneralEncodeRegion<'_> {
        GeneralEncodeRegion::Mask {
            samples,
            stride_bytes: 11,
        }
    }
    assert_eq!(mark(mask(&samples)), Some(corner.to_vec()));
    samples[3 * 11 + 5..][..2].fill(0);
    assert_eq!(mark(mask(&samples)), None);
    assert!(!mask(&samples[1..]).check_samples(area).unwrap());
}

/// The coefficients of a row that the transform leaves alone.
#[test]
fn only_the_region_is_scaled() {
    let samples = [0; 4];
    let component = component(8, &samples).with_region(TWO);
    let components = [component];
    let image = GeneralEncodeImage::new(4, 1, &components);
    let options = GeneralEncodeOptions::default().with_decomposition_levels(0);
    let grid = check_grid(&image, &options).unwrap();
    let part = parts(
        &image,
        &Settings::plain(&options),
        Default::default(),
        &grid,
        grid.image,
    )
    .next()
    .unwrap();
    // Precision and two guard bits less one.
    assert_eq!(part.quantization.region_shift, 9);
    let mut plane = [5, -7, 9, -11];
    scale(&part, &mut plane, &Execution::unlimited()).unwrap();
    assert_eq!(plane, [5, -7 * 512, 9, -11]);
}

fn refusal(component: GeneralEncodeComponent<'_>, options: &GeneralEncodeOptions) -> &'static str {
    match encode(&GeneralEncodeImage::new(4, 2, &[component]), options) {
        Err(GeneralEncodeError::InvalidParameter {
            parameter,
            component: Some(0),
            ..
        }) => parameter,
        other => panic!("expected an invalid parameter, got {other:?}"),
    }
}

#[test]
fn regions_outside_their_component_are_refused() {
    let samples = [0; 8];
    let options = GeneralEncodeOptions::default();
    let component = component(8, &samples);
    let rectangle = |x, y, width, height| {
        let region = GeneralEncodeRegion::Rectangle {
            x,
            y,
            width,
            height,
        };
        encode(
            &GeneralEncodeImage::new(4, 2, &[component.with_region(region)]),
            &options,
        )
        .is_ok()
    };
    assert!(rectangle(0, 0, 4, 2) && rectangle(3, 1, 1, 1));
    for (x, y, width, height) in [
        (0, 0, 0, 1),
        (0, 0, 1, 0),
        (0, 0, 5, 1),
        (0, 0, 1, 3),
        (4, 0, 1, 1),
        (0, 2, 1, 1),
        (u32::MAX, 0, u32::MAX, 1),
        (0, u32::MAX, 1, u32::MAX),
    ] {
        assert!(!rectangle(x, y, width, height), "{x} {y} {width} {height}");
    }
    let mask = |samples, stride_bytes| {
        component.with_region(GeneralEncodeRegion::Mask {
            samples,
            stride_bytes,
        })
    };
    assert_eq!(refusal(mask(&[0; 8], 3), &options), "region");
    assert_eq!(refusal(mask(&[0; 8], 0), &options), "region");
    assert_eq!(refusal(mask(&[0; 7], 4), &options), "region");
    assert_eq!(refusal(mask(&[0; 8], 5), &options), "region");
    let far = [mask(&[0; 8], usize::MAX)];
    let far = GeneralEncodeImage::new(4, 2, &far);
    assert_eq!(
        encode(&far, &options),
        Err(GeneralEncodeError::SizeOverflow)
    );
    assert!(
        encode(
            &GeneralEncodeImage::new(4, 2, &[mask(&[0; 9], 5)]),
            &options
        )
        .is_ok()
    );

    // What the encode takes needs no mask, and has room for its own.
    let markers = GeneralEncodeMarkers::default();
    let needs = |component| {
        let components = [component];
        let image = GeneralEncodeImage::new(1000, 700, &components);
        requirements(&image, &options, &markers).unwrap()
    };
    let component = GeneralEncodeComponent::new(8, false, &[], 1000);
    let masked = component.with_region(GeneralEncodeRegion::Mask {
        samples: &[],
        stride_bytes: 1000,
    });
    let more = needs(masked).working_bytes - needs(component).working_bytes;
    assert_eq!(more, 2 * 1000 * 700);
}

/// Every sub-band has 15 bit-planes at most: those of the precision, of the
/// gain, two of HH, and of the guard bits less one.
#[test]
fn a_regions_bit_planes_are_limited_before_coding() {
    let samples = [0; 16];
    let options = GeneralEncodeOptions::default();
    let guard_bits = |bits, options: &GeneralEncodeOptions, index| {
        let component = component(bits, &samples).with_region(TWO);
        let coded = Coded::unextended(component.bits_per_sample, component.signed);
        Quantization::new(index, &component, &Settings::plain(options), &coded).guard_bits
    };
    assert_eq!(guard_bits(12, &options, 0), 2);
    assert_eq!(guard_bits(13, &options, 0), 1);
    assert_eq!(guard_bits(14, &options, 0), 0);
    let transformed = options.with_component_transform(true);
    assert_eq!(
        [0, 1].map(|index| guard_bits(13, &transformed, index)),
        [1, 0]
    );
    let region = |bits| component(bits, &samples).with_region(TWO);
    assert_eq!(refusal(region(15), &options), "region");
    assert_eq!(refusal(region(16), &options), "region");
    // Without a decomposition there is no gain.
    let whole = options.with_decomposition_levels(0);
    assert_eq!(guard_bits(16, &whole, 0), 0);

    assert_eq!(
        refusal(region(12).with_guard_bits(3), &options),
        "guard_bits"
    );
    let image = [region(12).with_guard_bits(2)];
    assert!(encode(&GeneralEncodeImage::new(4, 2, &image), &options).is_ok());
    assert_eq!(
        refusal(region(14).with_guard_bits(1), &options),
        "guard_bits"
    );
}

/// RGN written out by hand from A.6.3 (PDF pages 51 and 52), after the
/// component's QCC. The shift is that of HH: the precision, two and one.
#[test]
fn region_fields_follow_annex_a() {
    let samples = [0; 16];
    let components = [
        component(8, &samples),
        component(9, &samples).with_region(TWO),
        component(8, &samples).with_region(TWO),
    ];
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let codestream = encode(&GeneralEncodeImage::new(4, 2, &components), &options).unwrap();
    // SOC, SIZ, COD and QCD of four exponents come first.
    let start = 2 + 2 + 38 + 3 * 3 + 14 + 2 + 7;
    #[rustfmt::skip]
    let expected = [
        0xff, 0x5d, 0, 8, 1, 0x40, 9 << 3, 10 << 3, 10 << 3, 11 << 3,
        0xff, 0x5e, 0, 5, 1, 0, 12,
        0xff, 0x5e, 0, 5, 2, 0, 11,
        0xff, 0x90,
    ];
    assert_eq!(codestream[start..][..expected.len()], expected);

    let last = |count: usize| {
        let mut components = vec![component(8, &samples); count];
        components[count - 1].region = Some(TWO);
        let options = options.with_decomposition_levels(0);
        let codestream = encode(&GeneralEncodeImage::new(4, 2, &components), &options).unwrap();
        let start = 2 + 2 + 38 + 3 * count + 14 + 2 + 4;
        codestream[start..][..10].to_vec()
    };
    assert_eq!(last(256), [0xff, 0x5e, 0, 5, 255, 0, 9, 0xff, 0x90, 0]);
    assert_eq!(last(257), [0xff, 0x5e, 0, 6, 1, 0, 0, 9, 0xff, 0x90]);
}

/// Bit 12 of Ccap15 (Part 15 A.3.4, PDF page 36) and the bound of 8.7.3 (PDF
/// page 32), which the region's bit-planes count towards.
#[test]
fn high_throughput_capabilities_tell_of_a_region() {
    let samples = [0; 8];
    let capability = |components: &[GeneralEncodeComponent<'_>]| {
        let options = GeneralEncodeOptions::default()
            .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            ))
            .with_decomposition_levels(0);
        let codestream = encode(&GeneralEncodeImage::new(4, 2, components), &options).unwrap();
        let cap = &codestream[2 + 2 + 38 + 3 * components.len()..];
        assert_eq!(cap[..8], [0xff, 0x50, 0, 8, 0, 2, 0, 0]);
        u16::from_be_bytes([cap[8], cap[9]])
    };
    let plain = component(8, &samples);
    // Three guard bits: 10 bit-planes, which a region doubles.
    assert_eq!(capability(&[plain]), 2);
    assert_eq!(capability(&[plain.with_region(TWO)]), 1 << 12 | 12);
    // A region of classic code-blocks has a marker segment, and no HT set.
    let classic = GeneralEncodeCoding::default().with_decomposition_levels(0);
    let classic = plain.with_coding(&classic).with_region(TWO);
    // Bit 15 alone: components of either kind.
    assert_eq!(capability(&[plain, classic]), 1 << 15 | 1 << 12 | 2);
}

#[test]
fn finding_a_mask_can_be_stopped() {
    let geometry = geometry((0, 9), (0, 200), 2);
    let attempt = |allowed: usize| {
        let execution = Execution::unlimited();
        execution.checks.store(allowed, Ordering::Relaxed);
        let result = trace_back(&geometry, &mut [1; 1800], 4, &execution);
        (
            result,
            allowed.wrapping_sub(execution.checks.load(Ordering::Relaxed)),
        )
    };
    let (result, made) = attempt(1000);
    assert_eq!(result, Ok(()));
    // Of 200 rows and then 100, four steps and the rows' own.
    assert!(made >= 5 * (3 + 2), "{made}");
    for allowed in 0..made {
        assert_eq!(attempt(allowed).0, Err(GeneralEncodeError::Cancelled));
    }
}
