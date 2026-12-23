//! The dependency transforms of J.3.1.2.

use super::*;

fn dependency_array(index: u8, elements: Elements<'_>) -> Segment {
    (MCT, mct(DEPENDENCY, index, elements))
}

/// One stage of one dependency transform over the first `count` components.
fn stage(reversible: bool, count: u16, offsets: u8) -> Vec<Segment> {
    let all = (0..count).collect::<Vec<_>>();
    let collection = if reversible {
        Collection::reversible(&all, &all, 1, offsets)
    } else {
        Collection::irreversible(&all, &all, 1, offsets)
    };
    vec![(MCC, mcc(1, &[collection.dependency()])), (MCO, mco(&[1]))]
}

/// Equations J-11 and J-12 for C = (10, −4, 7) and o = (1, 2, −3), so that
/// Y = (11, −2, 4):
///
/// - W₀ = 11;
/// - W₁ = 0.5·11 − 2 = 3.5, whose tie rounds to 4;
/// - W₂ = −2·11 + 1.5·3.5 + 4 = −12.75, which rounds to −13.
///
/// Without offsets, W₁ = 0.5·10 − 4 = 1 and W₂ = −20 + 1.5 + 7 = −11.5,
/// whose tie rounds to −12.
#[test]
fn an_irreversible_dependency_matches_values_worked_by_hand() {
    let coded = constants(&[10, -4, 7]);
    for elements in [
        Elements::F32(&[0.5, -2.0, 1.5]),
        Elements::F64(&[0.5, -2.0, 1.5]),
    ] {
        let mut segments = main(&[(8, true); 3], &stage(false, 3, 9));
        segments.extend([dependency_array(1, elements), offsets(9, &[1, 2, -3])]);
        assert_constants(
            &with_component_transforms(&coded, &segments, &[]),
            &[11, 4, -13],
        );
        segments[1] = stage(false, 3, 0).remove(0);
        assert_constants(
            &with_component_transforms(&coded, &segments, &[]),
            &[10, 1, -12],
        );
    }
}

/// Equations J-13 to J-15 for C = (10, −4, 7) and o = (1, 2, −3), so that
/// Y = (11, −2, 4):
///
/// - W₀ = 11;
/// - S₁ = 3·11 + 4/2 = 35, so W₁ = ⌊35/4⌋ − 2 = 6;
/// - S₂ = −5·11 + 2·6 + 8/2 = −39, so W₂ = ⌊−39/8⌋ + 4 = −1.
///
/// Without offsets, S₁ = 32 and W₁ = 8 − 4 = 4, and S₂ = −50 + 8 + 4 = −38
/// and W₂ = −5 + 7 = 2.
#[test]
fn a_reversible_dependency_matches_values_worked_by_hand() {
    let coded = constants(&[10, -4, 7]);
    for elements in [
        Elements::I16(&[3, 4, -5, 2, 8]),
        Elements::I32(&[3, 4, -5, 2, 8]),
    ] {
        let mut segments = main(&[(8, true); 3], &stage(true, 3, 9));
        segments.extend([dependency_array(1, elements), offsets(9, &[1, 2, -3])]);
        assert_constants(
            &with_component_transforms(&coded, &segments, &[]),
            &[11, 6, -1],
        );
        segments[1] = stage(true, 3, 0).remove(0);
        assert_constants(
            &with_component_transforms(&coded, &segments, &[]),
            &[10, 4, 2],
        );
    }

    // A divisor of one adds the sum itself: 3·10 − 4.
    let mut segments = main(&[(8, true); 2], &stage(true, 2, 0));
    segments.push(dependency_array(1, Elements::I16(&[3, 1])));
    segments[1] = (
        MCC,
        mcc(
            1,
            &[
                Collection::reversible(&[0, 1], &[0, 1], 1, 0).dependency(),
                Collection::null(&[2], &[]),
            ],
        ),
    );
    let coded = constants(&[10, -4]);
    segments[1] = stage(true, 2, 0).remove(0);
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[10, 26],
    );
}

/// A null array adds the offsets alone, as Equation J-11 does without
/// Equation J-12.
#[test]
fn a_null_dependency_array_only_adds_offsets() {
    let coded = constants(&[10, -4, 7]);
    let all = [0, 1, 2];
    for collection in [
        Collection::irreversible(&all, &all, 0, 9).dependency(),
        Collection::reversible(&all, &all, 0, 9).dependency(),
    ] {
        let segments = main(
            &[(8, true); 3],
            &[
                (MCC, mcc(1, &[collection])),
                (MCO, mco(&[1])),
                offsets(9, &[1, 2, -3]),
            ],
        );
        assert_constants(
            &with_component_transforms(&coded, &segments, &[]),
            &[11, -2, 4],
        );
    }
}

/// Each component less the rounded prediction from the originals before it,
/// the inverse of Equation J-14.
fn predict_forward(rows: &[&[i64]], offsets: &[i64], samples: &mut [i64]) {
    let originals = samples.to_vec();
    for (target, row) in (1..).zip(rows) {
        let divisor = row[target];
        let sum = (0..target)
            .map(|earlier| row[earlier] * originals[earlier])
            .sum::<i64>();
        samples[target] = originals[target] - (sum + divisor / 2).div_euclid(divisor);
    }
    for (sample, offset) in samples.iter_mut().zip(offsets) {
        *sample -= offset;
    }
}

#[test]
fn a_reversible_dependency_restores_what_its_forward_steps_took() {
    let (spec, _) = image(false);
    let rows: [&[i64]; 3] = [&[13, 16], &[-3, 5, 2], &[7, -9, 11, 8]];
    let shifts = [128, 100, 90, -3];
    let originals = (0..4)
        .map(|index| synthetic_component(8, false, 45, 38, 70 + index).samples)
        .collect::<Vec<_>>();
    let mut coded = vec![Vec::new(); 4];
    for mut samples in positions(&originals) {
        predict_forward(&rows, &shifts, &mut samples);
        for (plane, sample) in coded.iter_mut().zip(samples) {
            plane.push(sample);
        }
    }
    let components = coded
        .into_iter()
        .map(|samples| SyntheticComponent {
            bits_per_sample: 16,
            signed: true,
            samples,
        })
        .collect::<Vec<_>>();
    let elements = rows
        .concat()
        .iter()
        .map(|element| *element as i32)
        .collect::<Vec<_>>();
    let mut segments = main(&[(8, false); 4], &stage(true, 4, 4));
    segments.push(dependency_array(1, Elements::I32(&elements)));
    segments.push(offsets(4, &shifts.map(|shift| shift as i16)));
    let bytes = with_component_transforms(&encode(&spec, &components), &segments, &[]);
    assert_eq!(decode(&bytes).unwrap(), originals);

    // Each component alone reads those before it that its row names.
    let source = open(&bytes).unwrap();
    let siz = source.admission().image_siz().clone();
    for index in 0..4_u16 {
        let request = GeneralPart1Request {
            components: Some(&[index]),
            ..Default::default()
        };
        let image = source
            .decode(request, GeneralPart1Control::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            values(&siz, Some(&[index]), &image),
            [originals[usize::from(index)].clone()]
        );
    }
}

#[test]
fn ill_formed_dependency_arrays_are_rejected() {
    let coded = constants(&[1, 2, 3]);
    let stream = |reversible, elements: Elements<'_>| {
        let mut segments = main(&[(8, true); 3], &stage(reversible, 3, 0));
        segments.push(dependency_array(1, elements));
        with_component_transforms(&coded, &segments, &[])
    };
    let irreversible = "an irreversible dependency array must hold, for each component of its collection, one element for each earlier component";
    let reversible = "a reversible dependency array must hold, for each component of its collection after the first, one element for each earlier component and a divisor";
    let divisor = "a reversible dependency step must divide by a positive power of two";
    for (bytes, message) in [
        (stream(false, Elements::F32(&[1.0; 2])), irreversible),
        (stream(false, Elements::F32(&[1.0; 4])), irreversible),
        (stream(true, Elements::I16(&[1; 4])), reversible),
        (stream(true, Elements::I16(&[1; 6])), reversible),
        (stream(true, Elements::I16(&[1, 3, 1, 1, 1])), divisor),
        (stream(true, Elements::I16(&[1, 1, 1, 1, 0])), divisor),
        (stream(true, Elements::I16(&[1, 1, 1, 1, -2])), divisor),
        (
            stream(true, Elements::F32(&[1.0; 5])),
            "a reversible component transform needs integer array elements",
        ),
        (
            stream(false, Elements::F64(&[1.0, f64::NAN, 1.0])),
            "an MCT array element is not finite",
        ),
    ] {
        assert_eq!(rejected(&bytes), message);
    }

    // A second collection of another size cannot share the array.
    for reversible_transform in [false, true] {
        let pair = |inputs: &'static [u16]| {
            if reversible_transform {
                Collection::reversible(inputs, inputs, 1, 0).dependency()
            } else {
                Collection::irreversible(inputs, inputs, 1, 0).dependency()
            }
        };
        let segments = main(
            &[(8, true); 3],
            &[
                (MCC, mcc(1, &[pair(&[0, 1]), pair(&[2])])),
                (MCO, mco(&[1])),
                dependency_array(
                    1,
                    if reversible_transform {
                        Elements::I16(&[1, 2])
                    } else {
                        Elements::I16(&[1])
                    },
                ),
            ],
        );
        assert_eq!(
            rejected(&with_component_transforms(&coded, &segments, &[])),
            if reversible_transform {
                reversible
            } else {
                irreversible
            }
        );
    }
}

/// Sums that leave `i64` are refused, and one that needs more than `i64` on
/// the way to a small quotient is not.
#[test]
fn reversible_dependencies_neither_wrap_nor_grow_without_bound() {
    let coded = constants(&[2047, -2048, 1]);
    let widest = i32::MAX;
    // S₁ = 2047·2³¹⁻ᵋ over 2³⁰, then a third component that takes most of it
    // away again.
    let mut segments = main(&[(32, true); 3], &stage(true, 3, 0));
    segments.push(dependency_array(
        1,
        Elements::I32(&[widest, 1 << 30, widest, -(1 << 30), 1 << 30]),
    ));
    let first = 2047;
    let second = (first * i64::from(widest) + (1 << 29)).div_euclid(1 << 30) - 2048;
    let sum = first * i64::from(widest) - (second << 30) + (1 << 29);
    let third = sum.div_euclid(1 << 30) + 1;
    assert_constants(
        &with_component_transforms(&coded, &segments, &[]),
        &[first, second, third],
    );

    // Repeating a stage that multiplies by 2³¹ leaves the range.
    segments[3] = dependency_array(1, Elements::I32(&[widest, 1, 0, widest, 1]));
    segments[2] = (MCO, mco(&[1; 3]));
    let bytes = with_component_transforms(&coded, &segments, &[]);
    assert!(open(&bytes).is_ok());
    assert!(matches!(
        decode(&bytes),
        Err(CodestreamError::Unsupported {
            construct: UnsupportedConstruct::SamplePrecision,
            ..
        })
    ));
}
