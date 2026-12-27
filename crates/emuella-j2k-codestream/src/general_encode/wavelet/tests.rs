//! The transform, the sub-band weights and the guard bits of `wavelet.rs`,
//! against values worked by hand and against sums over whole lines. Round
//! trips are in `emuella-j2k-test-support`.

use alloc::vec;
use alloc::vec::Vec;

use super::super::decomposition::{
    GeneralEncodeDecomposition, GeneralEncodeIrreversibleKernel, GeneralEncodeReversibleKernel,
    GeneralEncodeReversibleStep, Shapes, SubBands,
};
use super::super::distortion::Energies;
use super::super::geometry::{Orientation, Rect};
use super::super::{
    GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, GeneralEncodePart2,
    GeneralEncodePart2Component, GeneralEncodeQuantization, GeneralEncodeStep, Settings,
    forward_irreversible_wavelet, forward_wavelet,
};
use super::*;

/// Kernels made up for these tests, the first two reversible.
const KERNELS: [GeneralEncodeKernel<'static>; 4] = [
    GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(
        true,
        &[
            GeneralEncodeReversibleStep::new(2, 1, &[-3, 1]),
            GeneralEncodeReversibleStep::new(2, 1, &[3]),
            GeneralEncodeReversibleStep::new(0, 0, &[1, -1]),
        ],
    )),
    GeneralEncodeKernel::Reversible(GeneralEncodeReversibleKernel::new(
        false,
        &[
            GeneralEncodeReversibleStep::new(4, 7, &[-11, 3]),
            GeneralEncodeReversibleStep::new(3, 3, &[2, 1]),
        ],
    )),
    GeneralEncodeKernel::Irreversible(GeneralEncodeIrreversibleKernel::new(
        false,
        0.88,
        &[&[-0.6], &[0.3]],
    )),
    // Even samples first: 1 + 2 * 0.05 = 1.1.
    GeneralEncodeKernel::Irreversible(GeneralEncodeIrreversibleKernel::new(
        true,
        1.1,
        &[&[0.05], &[-0.45, 0.04]],
    )),
];

/// Every filter: those of Part 1 and of the kernels.
fn filters() -> Vec<Filter> {
    let execution = Execution::unlimited();
    let kernels = KERNELS
        .iter()
        .map(|kernel| (Some(kernel), kernel.is_reversible()));
    [(None, true), (None, false)]
        .into_iter()
        .chain(kernels)
        .map(|(kernel, reversible)| Filter::new(kernel, reversible, &execution).unwrap().0)
        .collect()
}

fn filter(kernel: &GeneralEncodeKernel<'_>) -> Filter {
    Filter::new(
        Some(kernel),
        kernel.is_reversible(),
        &Execution::unlimited(),
    )
    .unwrap()
    .0
}

fn forward<T: Sample>(filter: &Filter, line: &[T], starts_odd: bool) -> Vec<T> {
    let mut lines: Vec<_> = line.iter().map(|sample| [*sample; LANES]).collect();
    T::forward(filter, &mut lines, starts_odd).unwrap();
    lines.iter().map(|lanes| lanes[LANES - 1]).collect()
}

/// Four samples by hand, with mirrored neighbours at the ends.
#[test]
fn steps_follow_annex_g() {
    // Odd samples gain (-3 * (3 + 1) + 1 + 1 + 1) / 4 and
    // (-3 * (1 + 1) + 3 + 3 + 1) / 4, rounded down: -3 and 0. Even ones gain
    // (3 * (4 + 4) + 1) / 4 and (3 * (4 + 8) + 1) / 4. Then odd ones gain the
    // near neighbours less the far ones: 9 + 10 - 10 - 10 and 10 + 10 - 9 - 9.
    let found = forward(&filter(&KERNELS[0]), &[3, 7, 1, 8], false);
    assert_eq!(found, [9, 3, 10, 10]);
    // From an odd coordinate, the first and third change first:
    // 3 + (-3 * (7 + 7) + 8 + 8 + 1) / 4 and 1 + (-3 * (7 + 8) + 7 + 7 + 1) / 4.
    // Then 7 + (3 * (-4 - 7) + 1) / 4 and 8 + (3 * (-7 - 7) + 1) / 4. Then
    // -4 - 1 - 1 + 3 + 3 and -7 - 1 - 3 + 1 + 1.
    let found = forward(&filter(&KERNELS[0]), &[3, 7, 1, 8], true);
    assert_eq!(found, [0, -1, -9, -3]);
    // Odd samples lose 0.6 of both neighbours, and even ones gain 0.3 of
    // theirs. The low-pass half is divided by 0.88 and the other multiplied.
    let found = forward(&filter(&KERNELS[2]), &[10.0, 20.0, 0.0], false);
    let odd = 20.0 - 0.6 * 10.0;
    let expected = [
        (10.0 + 0.3 * 2.0 * odd) / 0.88,
        odd * 0.88,
        0.3 * 2.0 * odd / 0.88,
    ];
    for (found, expected) in found.iter().zip(expected) {
        assert!((found - expected).abs() < 1e-12, "{found} {expected}");
    }
    // Marks: a coefficient matters to a sample from which the decoder's steps
    // reach it.
    let found = forward(&filter(&KERNELS[2]), &[0_u8, 0, 0, 0, 1, 0, 0, 0, 0], false);
    assert_eq!(found, [0, 0, 0, 1, 1, 1, 0, 0, 0]);
    let found = forward(&filter(&KERNELS[2]), &[0_u8, 0, 0, 1, 0, 0, 0, 0, 0], false);
    assert_eq!(found, [0, 1, 1, 1, 1, 1, 0, 0, 0]);
}

/// A sum or a sample that leaves 32 bits is not kept.
#[test]
fn overflow_is_found() {
    let filter = filter(&KERNELS[0]);
    let mut lines = [[i32::MAX; LANES], [i32::MIN; LANES]];
    assert!(i32::forward(&filter, &mut lines, false).is_none());
    let mut lines = [[1 << 29; LANES], [1 << 29; LANES]];
    assert!(i32::forward(&filter, &mut lines, false).is_some());
    assert_eq!((1_i32 << 30).alone(), None);
    assert_eq!((-1_i32 << 30).alone(), Some(i32::MIN));
}

/// Give `use_` the shape of one component of a decomposition.
fn with_shape(
    splits: &[GeneralEncodeSplit],
    depths: &[u8],
    kernel: Option<GeneralEncodeKernel<'_>>,
    reversible: bool,
    use_: &mut dyn FnMut(&Shape<'_>),
) {
    let own = GeneralEncodePart2Component::default()
        .with_decomposition(GeneralEncodeDecomposition::new(splits).with_sub_levels(depths, &[]));
    let own = [match kernel {
        Some(kernel) => own.with_kernel(kernel),
        None => own,
    }];
    let part2 = GeneralEncodePart2::default().with_components(&own);
    let steps = [GeneralEncodeStep::new(8, 0).unwrap(); 1024];
    let component = GeneralEncodeComponent::new(8, true, &[0; 64], 8);
    let components = [if reversible {
        component
    } else {
        component.with_quantization(GeneralEncodeQuantization::ScalarExpounded(&steps))
    }];
    let options = GeneralEncodeOptions::default().with_decomposition_levels(splits.len() as u8);
    let execution = Execution::unlimited();
    let image = GeneralEncodeImage::new(8, 8, &components);
    let shapes = Shapes::new(&image, &options, &part2, &execution).unwrap();
    use_(shapes.of(0).unwrap());
}

/// The finest level of a decomposition that differs only below it has what
/// Part 1 makes of the same samples, wherever the tile-component starts.
#[test]
fn a_level_of_part_1_is_that_of_part_1() {
    use GeneralEncodeSplit::{Both, Horizontal};
    for (width, height) in [(1, 1), (1, 7), (6, 1), (2, 2), (17, 9), (40, 33)] {
        for (x0, y0) in [(0, 0), (1, 0), (0, 1), (3, 5)] {
            let rect = Rect {
                x0,
                y0,
                x1: x0 + width,
                y1: y0 + height,
            };
            let count = (width * height) as usize;
            let samples: Vec<i32> = (0..count as u32)
                .map(|place| (place.wrapping_mul(0x9e37_79b9) >> 23) as i32 - 256)
                .collect();
            let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
            let settings = Settings::plain(&options);
            let execution = Execution::unlimited();
            let component = GeneralEncodeComponent::new(8, true, &[], 1);
            let one = super::super::tile_component(rect, &settings, 0, &component);
            let stride = width as usize;
            let high = |place: usize| {
                let at = |start: u64, length: u64, place: usize| {
                    place as u64 >= (start + length).div_ceil(2) - start.div_ceil(2)
                };
                at(x0, width, place % stride) || at(y0, height, place / stride)
            };
            for reversible in [false, true] {
                with_shape(&[Both, Horizontal], &[], None, reversible, &mut |shape| {
                    let two = TileComponent {
                        levels: 2,
                        shape: Some(shape),
                        ..one
                    };
                    if reversible {
                        let (mut own, mut part_1) = (samples.clone(), samples.clone());
                        analyse(&mut own, 0, &two, shape, &execution).unwrap();
                        forward_wavelet(&one, &mut part_1, stride, &mut Vec::new(), &execution, 1)
                            .unwrap();
                        for (place, (own, part_1)) in own.iter().zip(&part_1).enumerate() {
                            assert!(!high(place) || own == part_1, "{rect:?} {place}");
                        }
                    } else {
                        let mut own: Vec<_> = samples.iter().copied().map(f64::from).collect();
                        let mut part_1 = own.clone();
                        analyse(&mut own, 0, &two, shape, &execution).unwrap();
                        forward_irreversible_wavelet(
                            &one,
                            &mut part_1,
                            stride,
                            &mut Vec::new(),
                            &execution,
                            1,
                        )
                        .unwrap();
                        for (place, (own, part_1)) in own.iter().zip(&part_1).enumerate() {
                            let near = (own - part_1).abs() < 1e-9;
                            assert!(!high(place) || near, "{rect:?} {place}");
                        }
                    }
                });
            }
        }
    }
}

/// The weights of the sub-bands of Part 1 are those of `distortion.rs`.
#[test]
fn the_weights_of_part_1_are_the_same() {
    for (filter, reversible) in filters().iter().zip([true, false]) {
        for levels in [1, 2, 5, 32] {
            let energies = Energies::new(reversible, levels).unwrap();
            let bands = SubBands {
                levels,
                shape: None,
            };
            for band in bands.all() {
                let expected = energies.band_weight(band.resolution, band.orientation, 3.0);
                let found = filter.band_weight(&band, 3.0);
                let near = (found / expected - 1.0).abs() < 1e-9;
                assert!(near, "{reversible} {levels} {band:?}: {found} {expected}");
            }
        }
    }
    assert_eq!(Orientation::Ll.log2_gain(), 0);
}

/// Undo one halving far from both ends, as G.3 (page 99) has it.
fn synthesised(filter: &Filter, coarse: &[f64], high: bool) -> Vec<f64> {
    let mut line = vec![0.0; 2 * coarse.len()];
    for (place, value) in coarse.iter().enumerate() {
        line[2 * place + usize::from(high)] = if high {
            value / filter.scale
        } else {
            value * filter.scale
        };
    }
    for lift in filter.lifts().iter().rev() {
        for place in (REACH..line.len() - REACH).filter(|place| (place % 2 == 1) == lift.odd) {
            for (distance, index) in Filter::terms(lift) {
                line[place] -=
                    filter.factors[index] * (line[place - distance] + line[place + distance]);
            }
        }
    }
    line
}

/// The energy of every sequence of halvings is that of the samples which a
/// unit coefficient gives, and a coefficient's most is what the samples of a
/// line can give it.
#[test]
fn energies_and_the_most_are_those_of_whole_lines() {
    for (number, filter) in filters().iter().enumerate() {
        for finer in 0..=3_u8 {
            for own in 0..=OWN as u8 {
                for high in 0..1_u8 << own {
                    let axis = Axis { finer, own, high };
                    // From the last halving to the first.
                    let halvings: Vec<_> = (0..own)
                        .rev()
                        .map(|place| high >> place & 1 == 1)
                        .chain((0..finer).map(|_| false))
                        .collect();
                    let mut line = vec![0.0; 256];
                    line[128] = 1.0;
                    for high in &halvings {
                        line = synthesised(filter, &line, *high);
                    }
                    let expected: f64 = line.iter().map(|sample| sample * sample).sum();
                    let found = filter.energy(axis);
                    assert!(
                        (found / expected - 1.0).abs() < 1e-9,
                        "{number} {axis:?}: {found} {expected}"
                    );
                }
            }
        }
        // Coefficient by coefficient of a line of 512, from each sample.
        for (own, high, finer) in [(1, 0, 0), (1, 1, 0), (2, 0b01, 0), (3, 0b011, 0), (1, 1, 2)] {
            let mut most = 0.0;
            for start in (0..512).step_by(LANES) {
                let mut lines = vec![[0.0; LANES]; 512];
                for lane in 0..LANES {
                    lines[start + lane][lane] = 1.0;
                }
                for halving in 0..finer + own {
                    f64::forward(filter, &mut lines, false).unwrap();
                    let is_high = halving >= finer && high >> (halving - finer) & 1 == 1;
                    lines = lines
                        .iter()
                        .copied()
                        .skip(usize::from(is_high))
                        .step_by(2)
                        .collect();
                }
                most += lines[lines.len() / 2]
                    .iter()
                    .map(|taken| taken.abs())
                    .sum::<f64>();
            }
            let axis = Axis { finer, own, high };
            let found = filter.most(axis);
            assert!(
                (found / most - 1.0).abs() < 1e-9,
                "{number} {axis:?}: {found} {most}"
            );
        }
        // The deepest are estimates that never fall. Those of Part 1 settle.
        let deep = |finer| {
            filter.most(Axis {
                finer,
                own: 1,
                high: 1,
            })
        };
        assert!((5..32).all(|finer| deep(finer) <= deep(finer + 1)));
        assert!(number > 1 || deep(32) < 3.5, "{number}: {}", deep(32));
    }
}

/// Guard bits follow the most that a coefficient can be: a kernel whose first
/// step makes 2.8 of an odd sample among even ones of the other sign has 7.84
/// in HH, where the gain allows for four.
#[test]
fn guard_bits_follow_the_filter() {
    let steps: [&[f64]; 1] = [&[-0.9]];
    let sharp = GeneralEncodeIrreversibleKernel::new(true, 1.0, &steps);
    let sharp = GeneralEncodeKernel::Irreversible(sharp);
    let both = [GeneralEncodeSplit::Both];
    with_shape(&both, &[], Some(sharp), false, &mut |shape| {
        assert!((shape.excess - 1.96).abs() < 1e-12, "{}", shape.excess);
        // 1.96 * (1 + 8 / 256) is more than two, and with 512 it is less.
        assert_eq!(
            [1, 8, 9, 27].map(|bits| shape.guard_bits(bits)),
            [4, 2, 1, 1]
        );
    });
}
