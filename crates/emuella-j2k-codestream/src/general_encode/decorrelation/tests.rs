//! Arrays derived from images whose covariances are worked by hand, and what
//! must be true of those from any image.

use alloc::vec;
use core::sync::atomic::AtomicBool;

use super::super::{
    GeneralEncodeComponent, GeneralEncodeComponentStage, GeneralEncodeDcOffsets,
    GeneralEncodePart2Component, GeneralEncodePointTable, GeneralEncodePointTransform,
    component_depths,
};
use super::*;

const NONE: GeneralEncodePart2<'static> = GeneralEncodePart2 {
    dc_offsets: None,
    components: &[],
    component_stages: &[],
    bypass_start: None,
};

fn derive(
    image: &GeneralEncodeImage<'_>,
    components: &[u16],
    kept: usize,
) -> Result<GeneralEncodeDecorrelation> {
    decorrelation(
        image,
        &NONE,
        components,
        kept,
        &GeneralEncodeControl::default(),
    )
}

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= 1e-6 * expected.abs().max(1.0)
}

/// Two components of variance 5 and covariance 3 have their sum and their
/// difference as eigenvectors, of variances 8 and 2.
#[test]
fn two_components_by_hand() {
    // Less their means of 4: -3, -1, 1, 3 and -1, -3, 3, 1.
    let planes = [[1_u8, 3, 5, 7], [3, 1, 7, 5]];
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, 2));
    let image = GeneralEncodeImage::new(2, 2, &components);
    let found = derive(&image, &[0, 1], 2).unwrap();
    assert_eq!(found.offsets, [4.0, 4.0]);
    assert!(near(found.variances[0], 8.0) && near(found.variances[1], 2.0));
    let half = core::f32::consts::FRAC_1_SQRT_2;
    let [a, b, c, d] = found.array[..] else {
        panic!("{found:?}");
    };
    assert_eq!([a, c, b.abs(), d.abs()], [half; 4]);
    assert_eq!(b, -d);

    // The most variance is kept, and the rest is still told.
    let kept = derive(&image, &[1, 0], 1).unwrap();
    assert_eq!(kept.array, [half; 2]);
    assert_eq!(kept.variances, found.variances);

    // As signed samples of the same bytes.
    let signed = components.map(|own| GeneralEncodeComponent {
        signed: true,
        ..own
    });
    let image = GeneralEncodeImage::new(2, 2, &signed);
    assert_eq!(derive(&image, &[0, 1], 2).unwrap(), found);
}

/// Components without covariance keep to themselves, in the order of their
/// variances, and constant ones have none.
#[test]
fn uncorrelated_components_are_sorted() {
    let planes = [[9_u8; 4], [10, 10, 14, 14], [0, 200, 0, 200], [7, 9, 9, 7]];
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, 2));
    let image = GeneralEncodeImage::new(2, 2, &components);
    let found = derive(&image, &[0, 1, 2, 3], 4).unwrap();
    assert_eq!(found.variances, [10_000.0, 4.0, 1.0, 0.0]);
    assert_eq!(found.offsets, [9.0, 12.0, 100.0, 8.0]);
    #[rustfmt::skip]
    assert_eq!(found.array, [
        0.0, 0.0, 0.0, 1.0,
        0.0, 1.0, 0.0, 0.0,
        1.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
    ]);
    let found = derive(&image, &[0], 1).unwrap();
    assert_eq!((found.array, found.variances), (vec![1.0], vec![0.0]));
}

/// Samples of 27 bits at both ends of their range, whose variance is near 2^52:
/// a component that differs in one sample by one is told apart, but for the
/// last bit of an `f64`.
#[test]
fn the_widest_samples_are_summed_exactly() {
    let far = (1_u32 << 27) - 1;
    let words = |values: [u32; 4]| values.map(u32::to_le_bytes).concat();
    let planes = [
        words([0, far, 0, far]),
        words([0, far, 0, far - 1]),
        words([far, far, far, far]),
    ];
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(27, false, plane, 8));
    let image = GeneralEncodeImage::new(2, 2, &components);
    let found = derive(&image, &[0, 1, 2], 3).unwrap();
    let half = f64::from(far) / 2.0;
    assert!(near(found.variances[0], 2.0 * half * half));
    // The difference has a variance of 3 / 16, and a unit vector half of it.
    assert!((found.variances[1] - 3.0 / 32.0).abs() < 2.0, "{found:?}");
    assert_eq!(found.variances[2], 0.0);
    assert_eq!(found.offsets[2], far as f32);
}

/// Many components without structure: the columns are at right angles and of
/// length one, the variances fall and add up, and the covariances are those of
/// the image. Any number of threads derives the same.
#[test]
fn eigenvectors_make_the_covariances() {
    const COUNT: usize = 16;
    const SIDE: usize = 200;
    let mut state = 7_u32;
    let mut noise = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        i32::from((state >> 16) as u8)
    };
    let common: Vec<_> = (0..SIDE * SIDE).map(|_| [noise(), noise()]).collect();
    let planes: Vec<Vec<u8>> = (0..COUNT as i32)
        .map(|own| {
            let mixed = |[one, other]: &[i32; 2]| {
                let value = one * own / 30 + other * (20 - own) / 60 + noise() / 8;
                (value as u16).to_le_bytes()
            };
            common.iter().flat_map(mixed).collect()
        })
        .collect();
    let components: Vec<_> = planes
        .iter()
        .map(|plane| GeneralEncodeComponent::new(10, false, plane, 2 * SIDE))
        .collect();
    let image = GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components);
    let indices: Vec<u16> = (0..COUNT as u16).collect();
    let found = derive(&image, &indices, COUNT).unwrap();
    let samples = |own: usize| {
        planes[own]
            .chunks(2)
            .map(|own| f64::from(u16::from_le_bytes([own[0], own[1]])))
    };
    let number = (SIDE * SIDE) as f64;
    let mean = |own| samples(own).sum::<f64>() / number;
    let means: Vec<_> = (0..COUNT).map(mean).collect();
    let row = |own: usize| {
        found.array[own * COUNT..][..COUNT]
            .iter()
            .map(|own| f64::from(*own))
    };
    let mut total = 0.0;
    for one in 0..COUNT {
        assert!(near(found.offsets[one].into(), means[one]));
        for other in 0..=one {
            let products = samples(one).zip(samples(other));
            let expected = products
                .map(|(a, b)| (a - means[one]) * (b - means[other]))
                .sum::<f64>()
                / number;
            let weighted = row(one).zip(row(other)).zip(&found.variances);
            let made: f64 = weighted.map(|((a, b), variance)| a * b * variance).sum();
            assert!(
                (made - expected).abs() < 1e-3,
                "{one} {other}: {made} {expected}"
            );
            let angle: f64 = row(one).zip(row(other)).map(|(a, b)| a * b).sum();
            assert!((angle - f64::from(u8::from(one == other))).abs() < 1e-6);
            if one == other {
                total += expected;
            }
        }
    }
    assert!(found.variances.is_sorted_by(|one, other| one >= other));
    assert!(near(found.variances.iter().sum(), total));
    // Two sources and noise: the third is far below the second.
    assert!(
        found.variances[1] > 10.0 * found.variances[2],
        "{:?}",
        found.variances
    );
    for threads in [1, 2, 3, 8] {
        let control = GeneralEncodeControl::default().with_max_threads(threads);
        let same = decorrelation(&image, &NONE, &indices, COUNT, &control);
        assert_eq!(same.as_ref(), Ok(&found), "{threads}");
    }

    // The stages that they make are ones that an encode takes, with fewer
    // components too.
    for kept in [COUNT, 3, 1] {
        let found = derive(&image, &indices, kept).unwrap();
        let collections = [found.collection(&indices[..kept], &indices)];
        let stages = [GeneralEncodeComponentStage::new(&collections)];
        let depths = component_depths(&image, &NONE.with_component_stages(&stages));
        assert_eq!(depths.map(|own| own.len()), Ok(kept));
    }
}

/// The samples are those that a point transform makes.
#[test]
fn point_transforms_come_first() {
    let values = [0, 255];
    let table = GeneralEncodePointTable::new(8, &values, 10);
    let own = [GeneralEncodePart2Component::default()
        .with_point_transform(GeneralEncodePointTransform::Table(table))];
    let components = [GeneralEncodeComponent::new(8, false, &[0, 255, 0, 255], 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    let part2 = NONE.with_components(&own);
    let control = GeneralEncodeControl::default();
    let found = decorrelation(&image, &part2, &[0], 1, &control).unwrap();
    // 0 to 2 decode to 0, and 1021 to 1023 to 255; the middles are coded.
    assert_eq!(found.offsets, [(1.0 + 1022.0) / 2.0]);
    assert_eq!(found.variances, [510.5 * 510.5]);
}

/// Any offsets that an encode subtracts are not in the arrays, however far they
/// take the samples.
#[test]
fn dc_offsets_have_no_effect() {
    let values = [0, 255];
    let table = GeneralEncodePointTable::new(8, &values, 10);
    let transformed = [GeneralEncodePart2Component::default()
        .with_point_transform(GeneralEncodePointTransform::Table(table))];
    let samples = [0, 255, 0, 200].repeat(1 << 10);
    let components = [GeneralEncodeComponent::new(8, false, &samples, 64)];
    let image = GeneralEncodeImage::new(64, 64, &components);
    let control = GeneralEncodeControl::default();
    for part2 in [NONE, NONE.with_components(&transformed)] {
        let expected = decorrelation(&image, &part2, &[0], 1, &control);
        assert!(expected.is_ok());
        for offset in [3.0, 0.5, -2e9, f64::MAX, f64::NAN] {
            let offsets = [offset];
            let moved = part2.with_dc_offsets(GeneralEncodeDcOffsets::Float64(&offsets));
            let found = decorrelation(&image, &moved, &[0], 1, &control);
            assert_eq!(found, expected, "{offset}");
        }
    }
}

#[test]
fn what_has_no_arrays_is_refused() {
    let bytes = vec![200_u8; 600];
    let plane = GeneralEncodeComponent::new(8, false, &bytes, 4);
    let mut components = vec![plane; 300];
    components[1] = plane.with_separation(2, 1);
    components[2] = GeneralEncodeComponent::new(7, false, &bytes, 4);
    components[3] = GeneralEncodeComponent::new(8, false, &bytes[..15], 4);
    components[4] = GeneralEncodeComponent::new(28, false, &bytes, 16);
    let image = GeneralEncodeImage::new(4, 4, &components);
    let all: Vec<u16> = (10..267).collect();
    for (indices, kept, expected) in [
        (&[][..], 0, "components"),
        (&[0], 0, "kept"),
        (&[0, 5], 3, "kept"),
        (&[0, 300], 1, "components"),
        (&[0, 5, 0], 1, "components"),
        (&[0, 1], 1, "components"),
        (&[3], 1, "samples"),
        (&[4], 1, "bits_per_sample"),
    ] {
        match derive(&image, indices, kept).unwrap_err() {
            GeneralEncodeError::InvalidParameter { parameter, .. } => {
                assert_eq!(parameter, expected, "{indices:?}");
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(derive(&image, &all[..256], 256).is_ok());
    assert!(matches!(
        derive(&image, &all, 1),
        Err(GeneralEncodeError::LimitExceeded {
            requested: 257,
            limit: 256,
            ..
        })
    ));
    assert!(matches!(
        derive(&image, &[0, 2], 1),
        Err(GeneralEncodeError::SampleOutOfRange { component: 2, .. })
    ));
}

#[test]
fn derivation_keeps_to_limits_and_stops() {
    let bytes = vec![0_u8; 1 << 16];
    let components = vec![GeneralEncodeComponent::new(8, false, &bytes, 256); 4];
    let image = GeneralEncodeImage::new(256, 256, &components);
    let run = |control: GeneralEncodeControl<'_>| {
        decorrelation(&image, &NONE, &[0, 1, 2, 3], 4, &control)
    };
    // Strips of 2^14 samples of four components in 32 bits.
    let control = GeneralEncodeControl::default();
    assert!(run(control.with_max_working_bytes((1 << 18) + (1 << 12))).is_ok());
    assert!(matches!(
        run(control.with_max_working_bytes(1 << 18)),
        Err(GeneralEncodeError::LimitExceeded { .. })
    ));
    let stop = AtomicBool::new(true);
    let found = run(control.with_stop(&stop));
    assert_eq!(found, Err(GeneralEncodeError::Cancelled));
}
