//! The wavelet-based transforms of J.3.2.

use alloc::sync::Arc;

use super::super::selection::Bits;
use super::super::wavelet::{Filter, Wavelet};
use super::*;
use crate::general_part1_fixture::SyntheticNumbers;
use crate::part2::kernel::tests::{
    lifted, odd_irreversible, odd_reversible, parsed, wide_irreversible, wide_reversible,
};

fn stream(coded: &[u8], collection: Collection<'_>, shifts: &[i16]) -> Vec<u8> {
    let depths = vec![(9, true); collection.outputs.len()];
    let mut segments = main(&depths, &[(MCC, mcc(1, &[collection])), (MCO, mco(&[1]))]);
    if !shifts.is_empty() {
        segments.push(offsets(3, shifts));
    }
    with_selected_component_transforms(coded, 4, &segments, &[])
}

/// Two levels of the 5-3 transform over coordinates 1 to 5, so Omcc = 1. The
/// low band of level 2 holds coordinate 4, its high band coordinate 2, and
/// the high band of level 1 coordinates 1, 3 and 5, so that
/// C = (40, 6, 3, −5, 8) gives
///
/// - level 2, over coordinates 2 and 4: x₄ = 40 − ⌊(6 + 6 + 2)/4⌋ = 37 and
///   x₂ = 6 + ⌊(37 + 37)/2⌋ = 43;
/// - level 1: x₂ = 43 − ⌊(3 − 5 + 2)/4⌋ = 43, x₄ = 37 − ⌊(−5 + 8 + 2)/4⌋ = 36,
///   x₁ = 3 + ⌊(43 + 43)/2⌋ = 46, x₃ = −5 + ⌊(43 + 36)/2⌋ = 34 and
///   x₅ = 8 + ⌊(36 + 36)/2⌋ = 44.
#[test]
fn a_reversible_wavelet_matches_values_worked_by_hand() {
    let coded = constants(&[40, 6, 3, -5, 8]);
    let all = [0, 1, 2, 3, 4];
    let collection = Collection::wavelet(&all, 1, 2, 1);
    assert_constants(&stream(&coded, collection, &[]), &[46, 43, 34, 36, 44]);

    // The offsets follow the transform, and the outputs may be in any order.
    let collection = Collection {
        outputs: &[4, 2, 0, 1, 3],
        offsets: 3,
        ..collection
    };
    assert_constants(
        &stream(&coded, collection, &[10, 20, 30, 40, 50]),
        &[64, 76, 63, 94, 56],
    );
}

/// One component is an even coordinate that nothing changes, or an odd one
/// that its first level halves.
#[test]
fn a_lone_component_is_halved_at_an_odd_coordinate() {
    let coded = constants(&[-7]);
    for (kernel, levels, origin, expected) in [
        (1, 3, 6, -4),
        (1, 1, 6, -7),
        (1, 1, 5, -4),
        (1, 0, 5, -7),
        (1, 32, u32::MAX, -4),
        (1, 32, 0, -7),
        // −3.5 rounds to the even −4.
        (0, 1, 5, -4),
        (0, 32, 1 << 31, -4),
        (0, 31, 1 << 31, -7),
    ] {
        let collection = Collection::wavelet(&[0], kernel, levels, origin);
        assert_constants(&stream(&coded, collection, &[]), &[expected]);
    }
}

/// The low band of a constant signal is that constant and its high bands are
/// zero (the 9-7 low-pass filter has a gain of one), so that zeros around
/// it give the constant back.
#[test]
fn an_irreversible_wavelet_spreads_a_constant_low_band() {
    let coded = constants(&[200, 200, 0, 0, 0, 0, 0]);
    let all = [0, 1, 2, 3, 4, 5, 6];
    // Coordinates 0 and 4 lie in the low band of level 2.
    let collection = Collection {
        offsets: 3,
        ..Collection::wavelet(&all, 0, 2, 0)
    };
    assert_constants(
        &stream(&coded, collection, &[1, 2, 3, 4, 5, 6, 7]),
        &[201, 202, 203, 204, 205, 206, 207],
    );
}

/// A one-dimensional signal over coordinates that start at `origin`,
/// symmetric about both ends.
fn sample(signal: &[f64], origin: i64, coordinate: i64) -> f64 {
    let last = signal.len() as i64 - 1;
    let mut index = coordinate - origin;
    while !(0..=last).contains(&index) {
        index = if index < 0 { -index } else { 2 * last - index };
    }
    signal[index as usize]
}

/// The inverse transform written plainly from ISO/IEC 15444-1 F.3.6 to
/// F.3.8: split the bands, synthesise the low band, interleave and filter
/// into a new signal for every step.
fn synthesise(reversible: bool, levels: u8, origin: i64, inputs: &[f64]) -> Vec<f64> {
    let filter = |origin, signal: &mut Vec<f64>| part1_filter(reversible, origin, signal);
    synthesise_with(&filter, reversible, levels, origin, inputs)
}

/// Change the interleaved coefficients of a signal into its samples.
type FilterLine<'a> = &'a dyn Fn(i64, &mut Vec<f64>);

fn synthesise_with(
    filter: FilterLine<'_>,
    reversible: bool,
    levels: u8,
    origin: i64,
    inputs: &[f64],
) -> Vec<f64> {
    if levels == 0 {
        return inputs.to_vec();
    }
    let count = inputs.len() as i64;
    let coordinates = origin..origin + count;
    let low_origin = origin.div_euclid(2) + origin.rem_euclid(2);
    let lows = coordinates.clone().filter(|at| at % 2 == 0).count();
    let low = synthesise_with(filter, reversible, levels - 1, low_origin, &inputs[..lows]);
    let (mut low, mut high) = (low.into_iter(), inputs[lows..].iter().copied());
    let mut signal = coordinates
        .clone()
        .map(|at| if at % 2 == 0 { low.next() } else { high.next() }.unwrap())
        .collect::<Vec<_>>();
    if count == 1 {
        if origin % 2 != 0 {
            signal[0] /= 2.0;
            if reversible {
                signal[0] = signal[0].floor();
            }
        }
        return signal;
    }
    if count > 1 {
        filter(origin, &mut signal);
    }
    signal
}

fn part1_filter(reversible: bool, origin: i64, signal: &mut [f64]) {
    let coordinates = origin..origin + signal.len() as i64;
    let mut step = |parity: i64, change: &dyn Fn(f64, f64) -> f64| {
        let before = signal.to_vec();
        for at in coordinates.clone().filter(|at| at.rem_euclid(2) == parity) {
            let around = sample(&before, origin, at - 1) + sample(&before, origin, at + 1);
            let index = (at - origin) as usize;
            signal[index] = change(before[index], around);
        }
    };
    if reversible {
        step(0, &|sample, around| sample - ((around + 2.0) / 4.0).floor());
        step(1, &|sample, around| sample + (around / 2.0).floor());
    } else {
        let scale = 1.230_174_104_914_001;
        step(0, &|sample, _| sample * scale);
        step(1, &|sample, _| sample / scale);
        step(0, &|sample, around| sample - 0.443_506_852_043_971 * around);
        step(1, &|sample, around| sample - 0.882_911_075_530_934 * around);
        step(0, &|sample, around| sample + 0.052_980_118_572_961 * around);
        step(1, &|sample, around| sample + 1.586_134_342_059_924 * around);
    }
}

/// Every count of components, coordinate and level that a small signal
/// tells apart, against the plain transform. Each output alone gives the same
/// value whatever the inputs that its selection leaves out hold.
#[test]
fn wavelets_match_the_plain_transform_for_every_output() {
    let inputs = synthetic_component(9, true, 40, 1, 5).samples;
    let part1 = [true, false].map(|reversible| (reversible, None));
    let kernels = [
        wide_reversible(),
        odd_reversible(),
        wide_irreversible(),
        odd_irreversible(),
    ];
    let kernels = kernels.map(|kernel| (kernel.scale.is_none(), Some(kernel)));
    for (reversible, kernel) in part1.into_iter().chain(kernels) {
        let filter = Arc::new(match &kernel {
            Some(kernel) => Filter::new(&parsed(kernel, SyntheticNumbers::F64).unwrap()),
            None => Filter::part1(reversible),
        });
        let line = |origin, signal: &mut Vec<f64>| match &kernel {
            Some(kernel) => lifted(kernel, origin, signal),
            None => part1_filter(reversible, origin, signal),
        };
        for count in 1..=19_usize {
            for (levels, origin) in (0..=4)
                .flat_map(|levels| (0..=9).map(move |origin| (levels, origin)))
                .chain([(9, 1021), (32, u32::MAX - 7), (32, u32::MAX)])
            {
                let inputs = inputs[..count]
                    .iter()
                    .map(|sample| *sample as f64)
                    .collect::<Vec<_>>();
                let wavelet = Wavelet::new(Arc::clone(&filter), levels, origin, count).unwrap();
                let expected =
                    synthesise_with(&line, reversible, levels, i64::from(origin), &inputs);
                let context = (reversible, count, levels, origin);
                let apply = |outputs: &[usize]| {
                    let mut needed = Bits::new(count);
                    outputs.iter().for_each(|output| needed.insert(*output));
                    let (ranks, _) = wavelet.select(&mut needed).unwrap();
                    // Whatever is not needed holds a value that would show.
                    let mut rows = vec![1e9; count];
                    for (input, sample) in inputs.iter().enumerate() {
                        let position = wavelet.position(input);
                        if needed.contains(position) {
                            rows[position] = *sample;
                        }
                    }
                    if reversible {
                        let mut rows = rows.iter().map(|row| *row as i64).collect::<Vec<_>>();
                        wavelet.apply_integer(&ranks, &mut rows, 1, 1).unwrap();
                        rows.iter().map(|row| *row as f64).collect()
                    } else {
                        wavelet.apply_real(&ranks, &mut rows, 1, 1);
                        rows
                    }
                };
                let whole = apply(&(0..count).collect::<Vec<_>>());
                for output in 0..count {
                    let alone = apply(&[output])[output];
                    assert_eq!(alone, whole[output], "{output} of {context:?}");
                    assert!(
                        (alone - expected[output]).abs() < 1e-9,
                        "{output} of {context:?}: {alone} is not {}",
                        expected[output]
                    );
                }
            }
        }
    }
}

#[test]
fn a_wavelet_transform_applies_to_decoded_components() {
    let (spec, components) = image(false);
    let coded = encode(&spec, &components);
    let all = [0, 1, 2, 3];
    let inputs = decode(&coded).unwrap();
    for kernel in [0, 1] {
        let bytes = stream(
            &coded,
            Collection {
                inputs: &[3, 1, 0, 2],
                ..Collection::wavelet(&all, kernel, 2, 3)
            },
            &[],
        );
        let expected = positions(&inputs)
            .map(|samples| {
                let samples = [3, 1, 0, 2].map(|input| samples[input] as f64);
                synthesise(kernel == 1, 2, 3, &samples)
                    .iter()
                    .map(|sample| clip(sample.round_ties_even() as i64, (9, true)))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let decoded = decode(&bytes).unwrap();
        assert!(positions(&decoded).eq(expected));
    }

    // 9-7 components reach the 9-7 transform as real samples, and are refused
    // by the 5-3 one.
    let (spec, components) = image(true);
    let coded = encode(&spec, &components);
    let collection = Collection::wavelet(&all, 0, 1, 0);
    assert!(decode(&stream(&coded, collection, &[])).is_ok());
    let collection = Collection::wavelet(&all, 1, 1, 0);
    assert_eq!(
        refused(&stream(&coded, collection, &[])).1,
        "a reversible component transform of irreversibly transformed samples is not defined"
    );
}

#[test]
fn ill_formed_wavelet_transforms_are_rejected() {
    let coded = constants(&[1, 2, 3]);
    let all = [0, 1, 2];
    let with_offsets = |kernel| Collection {
        offsets: 3,
        ..Collection::wavelet(&all, kernel, 1, 0)
    };
    assert_eq!(
        rejected(&stream(&coded, with_offsets(1), &[1, 2])),
        "an offset array must hold one element for each output of its collection"
    );
    let stream = |collection, elements: Elements<'_>| {
        let segments = main(
            &[(8, true); 3],
            &[
                (MCC, mcc(1, &[collection])),
                (MCO, mco(&[1])),
                (MCT, mct(OFFSET, 3, elements)),
            ],
        );
        with_selected_component_transforms(&coded, 4, &segments, &[])
    };
    let real = Elements::F32(&[0.5; 3]);
    assert_eq!(
        rejected(&stream(with_offsets(1), real)),
        "a reversible component transform needs integer array elements"
    );
    assert!(decode(&stream(with_offsets(0), real)).is_ok());
}

/// Array-based and wavelet-based stages of one tile.
#[test]
fn both_kinds_of_transform_combine() {
    let coded = constants(&[40, 6, 3]);
    let all = [0, 1, 2];
    let segments = main(
        &[(9, true); 3],
        &[
            (
                MCC,
                mcc(1, &[Collection::reversible(&all, &all, 1, 0).dependency()]),
            ),
            (MCC, mcc(2, &[Collection::wavelet(&all, 1, 1, 0)])),
            (MCO, mco(&[1, 2])),
            (MCT, mct(DEPENDENCY, 1, Elements::I16(&[1, 2, -1, 0, 4]))),
        ],
    );
    // W₁ = ⌊41/2⌋ + 6 = 26 and W₂ = ⌊(−40 + 2)/4⌋ + 3 = −7. Coordinates 0
    // and 2 are the low band (40, 26) and 1 the high band −7:
    // x₀ = 40 − ⌊(−14 + 2)/4⌋ = 43, x₂ = 26 + 3 = 29 and
    // x₁ = −7 + ⌊72/2⌋ = 29.
    assert_constants(
        &with_selected_component_transforms(&coded, 6, &segments, &[]),
        &[43, 29, 29],
    );
}

/// Sums beyond 64 bits, which only components can reach: the first step makes
/// their samples large. Low (0, 0) and high (100, -156) over 0 to 3 give
///
/// - x₀ = 0 − 2²⁸(2 × 100 + 2 × 156) = −2³⁷ and
///   x₂ = 0 − 2²⁸(100 − 156 − 2 × 100) = 2³⁶;
/// - x₁ = 100 − ⌊2²⁸(x₀ + x₂ − 2x₂)/2ᴱ⌋ = 100 + 3 × 2⁶⁴⁻ᴱ and
///   x₃ = −156 − ⌊2²⁸(2x₂ − 2x₀)/2ᴱ⌋ = −156 − 6 × 2⁶⁴⁻ᴱ, each quotient
///   rounded down.
#[test]
fn a_reversible_step_divides_sums_beyond_64_bits() {
    let coded = constants(&[0, 0, 100, -156]);
    let all = [0, 1, 2, 3];
    let mut kernel = wide_reversible();
    let coefficients = vec![2_f64.powi(28), -(2_f64.powi(28))];
    for step in &mut kernel.steps {
        step.coefficients.clone_from(&coefficients);
        (step.offset, step.exponent) = (0.0, 0);
    }
    for (exponent, odd) in [
        (63, [106, -168]),
        (64, [103, -162]),
        (65, [102, -159]),
        (66, [101, -157]),
        (67, [101, -156]),
        (127, [101, -156]),
        (255, [101, -156]),
    ] {
        kernel.steps[0].exponent = exponent;
        let mut segments = main(
            &[(9, true); 4],
            &[
                (MCC, mcc(1, &[Collection::wavelet(&all, 2, 1, 0)])),
                (MCO, mco(&[1])),
            ],
        );
        segments.push(kernel.segment(SyntheticNumbers::F64));
        let mut bytes = with_selected_component_transforms(&coded, 4, &segments, &[]);
        bytes[7] |= 0x80;
        // The outputs of the first step exceed the 9 bits of a component.
        assert_constants(&bytes, &[-256, odd[0], 255, odd[1]]);
    }
}

/// The kernels of J.3.2 that ATK defines, from the main header and from a
/// tile that gives the index another meaning.
#[test]
fn a_wavelet_transform_uses_the_kernels_of_its_tile() {
    let coded = constants(&[10, 20, 3, -5]);
    let all = [0, 1, 2, 3];
    let collection = Collection::wavelet(&all, 2, 1, 0);
    let segments = |kernel: Option<crate::general_part1_fixture::SyntheticKernel>| {
        let mut segments = main(
            &[(9, true); 4],
            &[(MCC, mcc(1, &[collection])), (MCO, mco(&[1]))],
        );
        segments.extend(kernel.map(|kernel| kernel.segment(SyntheticNumbers::I8)));
        segments
    };
    let stream = |main: &[Segment], tile: &[(u16, Vec<Segment>)]| {
        let mut bytes = with_selected_component_transforms(&coded, 4, main, tile);
        bytes[7] |= 0x80;
        bytes
    };
    // The lines worked by hand in the tests of the kernels.
    let bytes = stream(&segments(Some(wide_reversible())), &[]);
    assert_constants(&bytes, &[8, 15, 20, 18]);
    let mut own = odd_reversible();
    own.index = 2;
    // Low (10, 20) and high (3, −5) over 0 to 3: x₁ = 3 − ⌊(−90 + 1)/4⌋ = 26,
    // x₃ = −5 − ⌊(−120 + 1)/4⌋ = 25, x₀ = 10 − ⌊(52 − 50 + 1)/2⌋ = 9 and
    // x₂ = 20 − ⌊(51 − 52 + 1)/2⌋ = 20.
    let own = vec![own.segment(SyntheticNumbers::I8)];
    for main in [Some(wide_reversible()), None] {
        let bytes = stream(&segments(main), &[(0, own.clone())]);
        assert_constants(&bytes, &[9, 26, 20, 25]);
    }
    assert!(rejected(&stream(&segments(None), &[])).contains("no applicable header defines"));
    // An irreversible kernel, whose real results are rounded.
    let mut real = segments(None);
    let mut kernel = odd_irreversible();
    kernel.index = 2;
    real.push(kernel.segment(SyntheticNumbers::F32));
    let decoded = decode(&stream(&real, &[])).unwrap();
    let mut expected = [10.0, 3.0, 20.0, -5.0];
    lifted(&odd_irreversible(), 0, &mut expected);
    for (samples, expected) in decoded.iter().zip(expected) {
        assert!(
            samples
                .iter()
                .all(|sample| *sample == expected.round() as i64)
        );
    }
}
