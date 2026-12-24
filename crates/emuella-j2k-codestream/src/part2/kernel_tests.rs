//! Wavelet kernels of ATK marker segments, against lines worked by hand, a
//! plain transform written from the equations of ISO/IEC 15444-2 Annex G and
//! an encoder with its own forward transform. The kernels are this project's
//! own, apart from the two of ISO/IEC 15444-1.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::super::decomposition::tests::{ads, assert_decodes, dfs, image};
use super::super::point_transform::tests::{decode, decode_request, open, refused, rejected};
use super::super::tests::content;
use super::*;
use crate::GeneralPart1Request;
use crate::ProgressionOrder;
use crate::general_part1_fixture::SyntheticBand::{self, Across, Coded, Joint};
use crate::general_part1_fixture::{
    SyntheticKernel, SyntheticNumbers, SyntheticPacketHeaders, SyntheticPoc, SyntheticQuantisation,
    SyntheticRoi, SyntheticSpec, SyntheticStep, SyntheticTileOverride, encode, reduced_reference,
    synthetic_component,
};
use crate::part2_fixture::{COC, COD, Headers, QCC, QCD, cod, join};

const ATK_CODE: u16 = 0xff79;

fn lift(coefficients: &[f64]) -> SyntheticStep {
    divided(coefficients, 0.0, 0)
}

fn divided(coefficients: &[f64], offset: f64, exponent: u8) -> SyntheticStep {
    SyntheticStep {
        coefficients: coefficients.to_vec(),
        offset,
        exponent,
    }
}

/// A reversible kernel whose last step changes even coordinates: the low-pass
/// gain is one because the first step's coefficients sum to minus one half,
/// whatever the second adds.
pub(crate) fn wide_reversible() -> SyntheticKernel {
    SyntheticKernel {
        index: 2,
        starts_odd: false,
        scale: None,
        steps: vec![divided(&[-7.0, 3.0], 3.0, 3), divided(&[3.0], 1.0, 2)],
    }
}

/// A reversible kernel whose last step changes odd coordinates, and whose
/// first adds differences alone.
pub(crate) fn odd_reversible() -> SyntheticKernel {
    SyntheticKernel {
        index: 7,
        starts_odd: true,
        scale: None,
        steps: vec![divided(&[1.0, -1.0], 1.0, 1), divided(&[-3.0], 1.0, 2)],
    }
}

/// An irreversible kernel of three steps. Its gains are 1 + 0.2 = 1.2, then
/// −0.7 × 1.2 + 1 = 0.16, and 0.6 × 0.16 + 1.2 = 1.296, which is K.
pub(crate) fn wide_irreversible() -> SyntheticKernel {
    SyntheticKernel {
        index: 200,
        starts_odd: false,
        scale: Some(1.296),
        steps: vec![lift(&[0.1]), lift(&[-0.4, 0.05]), lift(&[0.3])],
    }
}

/// An irreversible kernel whose last step changes odd coordinates, with the
/// gain 1 + 2 × (1/4 − 1/8) of its first step.
pub(crate) fn odd_irreversible() -> SyntheticKernel {
    SyntheticKernel {
        index: 255,
        starts_odd: true,
        scale: Some(1.25),
        steps: vec![lift(&[0.25, -0.125]), lift(&[-0.375])],
    }
}

/// The filters of ISO/IEC 15444-1, from its Equation F-9 with the subtracted
/// `floor(x / 2)` written as the added `floor((1 - x) / 2)`, Equation F-10 and
/// the lifting parameters of its Table F.4.
fn part1(reversible: bool) -> SyntheticKernel {
    let (scale, steps) = if reversible {
        let steps = vec![divided(&[-1.0], 1.0, 1), divided(&[1.0], 2.0, 2)];
        (None, steps)
    } else {
        let steps = [
            -1.586_134_342_059_924,
            -0.052_980_118_572_961,
            0.882_911_075_530_934,
            0.443_506_852_043_971,
        ];
        let steps = steps.iter().map(|step| lift(&[*step])).collect();
        (Some(1.230_174_104_914_001), steps)
    };
    SyntheticKernel {
        index: 3,
        starts_odd: false,
        scale,
        steps,
    }
}

/// Steps that reach far beyond the ends of short signals.
fn long(reversible: bool) -> SyntheticKernel {
    let terms = [3.0, -5.0, 2.0, 7.0, -4.0, 1.0, -6.0, 2.0, -3.0, 1.0, 2.0];
    let sum = terms.iter().sum::<f64>();
    assert_eq!(sum, 0.0);
    let steps = if reversible {
        // Minus one half in all, from sixteenths.
        let mut first = terms;
        first[4] -= 8.0;
        vec![divided(&first, 7.0, 4), divided(&terms, -3.0, 5)]
    } else {
        let terms = terms.map(|term| term / 64.0);
        vec![lift(&terms), lift(&[-0.3]), lift(&terms)]
    };
    SyntheticKernel {
        index: 9,
        starts_odd: false,
        scale: (!reversible).then_some(1.0),
        steps,
    }
}

/// The most exact number format that every test's kernels fit.
const EXACT: SyntheticNumbers = SyntheticNumbers::F64;

pub(crate) fn parsed(kernel: &SyntheticKernel, numbers: SyntheticNumbers) -> Result<Kernel> {
    let (code, payload) = kernel.segment(numbers);
    let headers = Headers::new(0x8080).main(code, payload);
    let Part2SegmentContent::Kernel(kernel) = content(&headers, code) else {
        panic!("ATK is not a kernel");
    };
    Kernel::new(&kernel, 0)
}

/// The sample at `coordinate` of a signal that starts at `origin`, which
/// extends about both ends.
fn extended(signal: &[f64], origin: i64, coordinate: i64) -> f64 {
    let last = signal.len() as i64 - 1;
    let mut index = coordinate - origin;
    while !(0..=last).contains(&index) {
        index = if index < 0 { -index } else { 2 * last - index };
    }
    signal[index as usize]
}

/// Equations G-2 and G-4 to G-6 written plainly, for two samples or more that
/// are in the order of their coordinates.
pub(crate) fn lifted(kernel: &SyntheticKernel, origin: i64, signal: &mut [f64]) {
    assert!(signal.len() > 1);
    let coordinates = origin..origin + signal.len() as i64;
    if let Some(scale) = kernel.scale {
        for (at, sample) in coordinates.clone().zip(signal.iter_mut()) {
            *sample *= if at % 2 == 0 { scale } else { 1.0 / scale };
        }
    }
    let mut parity = i64::from(kernel.starts_odd);
    for step in kernel.steps.iter().rev() {
        let before = signal.to_vec();
        for at in coordinates.clone().filter(|at| at % 2 == parity) {
            let mut sum = step.offset;
            for (k, coefficient) in (0..).zip(&step.coefficients) {
                let left = extended(&before, origin, at - 2 * k - 1);
                sum += coefficient * (left + extended(&before, origin, at + 2 * k + 1));
            }
            let change = match kernel.scale {
                Some(_) => sum,
                None => (sum / 2_f64.powi(step.exponent.into())).floor(),
            };
            signal[(at - origin) as usize] -= change;
        }
        parity = 1 - parity;
    }
}

/// A line from `origin` in both orders: its coefficients by coordinate, and
/// the low-pass ones before the high-pass ones.
fn split<T: Copy>(line: &[T], origin: usize) -> (Vec<T>, usize, TransformBand) {
    let part = |parity| line.iter().skip((origin + parity) % 2).step_by(2);
    let lows = part(0).count();
    let first = if origin.is_multiple_of(2) {
        TransformBand::Low
    } else {
        TransformBand::High
    };
    (part(0).chain(part(1)).copied().collect(), lows, first)
}

#[track_caller]
fn integers(kernel: &SyntheticKernel, origin: usize, line: &[i32]) -> Vec<i32> {
    let kernel = parsed(kernel, EXACT).unwrap();
    let (mut samples, lows, first) = split(line, origin);
    let mut work = vec![0; line.len()];
    kernel
        .synthesise_integer(&mut samples, lows, first, &mut work)
        .unwrap();
    samples
}

fn reals<T: Real + Default>(kernel: &SyntheticKernel, origin: usize, line: &[T]) -> Vec<T> {
    let kernel = parsed(kernel, EXACT).unwrap();
    let (mut samples, lows, first) = split(line, origin);
    let mut work = vec![T::default(); line.len()];
    kernel
        .synthesise_real(&mut samples, lows, first, &mut work)
        .unwrap();
    samples
}

/// Both reversible kernels, by hand. With C the coefficients by coordinate:
///
/// The wide kernel over 0 to 3, C = (10, 3, 20, −5):
/// - x₀ = 10 − ⌊(3(3 + 3) + 1)/4⌋ = 6 and x₂ = 20 − ⌊(3(3 − 5) + 1)/4⌋ = 22;
/// - x₁ = 3 − ⌊(−7(6 + 22) + 3(22 + 22) + 3)/8⌋ = 3 + 8 = 11 and
///   x₃ = −5 − ⌊(−7(22 + 22) + 3(6 + 6) + 3)/8⌋ = −5 + 34 = 29.
///
/// The same over 1 to 4, C = (3, 10, −5, 20):
/// - x₂ = 10 − ⌊(3(3 − 5) + 1)/4⌋ = 12 and x₄ = 20 − ⌊(3(−5 − 5) + 1)/4⌋ = 28;
/// - x₁ = 3 − ⌊(−7(12 + 12) + 3(28 + 28) + 3)/8⌋ = 3 − 0 = 3 and
///   x₃ = −5 − ⌊(−7(12 + 28) + 3(12 + 12) + 3)/8⌋ = −5 + 26 = 21.
///
/// The other kernel over 0 to 3, C = (4, 5, 6, −2):
/// - x₁ = 5 − ⌊(−3(4 + 6) + 1)/4⌋ = 13 and x₃ = −2 − ⌊(−3(6 + 6) + 1)/4⌋ = 7;
/// - x₀ = 4 − ⌊((13 + 13) − (7 + 7) + 1)/2⌋ = −2 and
///   x₂ = 6 − ⌊((13 + 7) − (13 + 13) + 1)/2⌋ = 9.
#[test]
fn reversible_kernels_match_lines_worked_by_hand() {
    let wide = wide_reversible();
    assert_eq!(integers(&wide, 0, &[10, 3, 20, -5]), [6, 11, 22, 29]);
    assert_eq!(integers(&wide, 1, &[3, 10, -5, 20]), [3, 12, 21, 28]);
    let odd = odd_reversible();
    assert_eq!(integers(&odd, 0, &[4, 5, 6, -2]), [-2, 13, 9, 7]);
}

/// The kernel with K = 1.25 over 0 to 2, C = (8, 5, 16): the scaled samples
/// are 10, 4 and 20, x₁ = 4 + 3(10 + 20)/8 = 15.25, and both even samples
/// lose (1/4 − 1/8)(15.25 + 15.25) = 3.8125.
#[test]
fn an_irreversible_kernel_matches_a_line_worked_by_hand() {
    let expected = [6.1875, 15.25, 16.1875];
    assert_eq!(
        reals(&odd_irreversible(), 0, &[8.0_f64, 5.0, 16.0]),
        expected
    );
    assert_eq!(
        reals(&odd_irreversible(), 0, &[8.0_f32, 5.0, 16.0]),
        expected.map(|sample| sample as f32)
    );
}

/// Every length and origin that a filter tells apart, where its reach passes
/// both ends of the signal several times over, and lines longer than the
/// blocks that a step sums together.
#[test]
fn kernels_match_the_plain_equations() {
    let samples = synthetic_component(12, true, 400, 1, 8).samples;
    for length in (2..=40).chain([127, 128, 129, 130, 131, 400]) {
        for origin in [0, 1] {
            let line = &samples[..length];
            let plain = |kernel: &SyntheticKernel| {
                let mut plain = line.iter().map(|sample| *sample as f64).collect::<Vec<_>>();
                lifted(kernel, origin as i64, &mut plain);
                plain
            };
            for kernel in [part1(true), wide_reversible(), odd_reversible(), long(true)] {
                let line = line.iter().map(|sample| *sample as i32).collect::<Vec<_>>();
                let synthesised = integers(&kernel, origin, &line);
                let synthesised = synthesised.iter().map(|sample| f64::from(*sample));
                assert!(synthesised.eq(plain(&kernel)), "{length} from {origin}");
            }
            for kernel in [
                part1(false),
                wide_irreversible(),
                odd_irreversible(),
                long(false),
            ] {
                let line = line.iter().map(|sample| *sample as f64).collect::<Vec<_>>();
                for (sample, plain) in reals(&kernel, origin, &line).iter().zip(plain(&kernel)) {
                    assert!((sample - plain).abs() < 1e-6, "{length} from {origin}");
                }
            }
        }
    }
}

/// Every number format gives the kernel that its numbers are.
#[test]
fn number_formats_agree() {
    use SyntheticNumbers::{F32, F64, F128, I8, I16};

    for kernel in [wide_reversible(), odd_reversible(), long(true)] {
        let expected = parsed(&kernel, I8).unwrap();
        for numbers in [I16, F32, F64, F128] {
            assert_eq!(parsed(&kernel, numbers).unwrap(), expected);
        }
    }
    for kernel in [odd_irreversible(), wide_irreversible(), part1(false)] {
        let expected = parsed(&kernel, F64).unwrap();
        assert_eq!(parsed(&kernel, F128).unwrap(), expected);
        assert!(parsed(&kernel, F32).is_ok());
    }

    // The fractions of a reversible step join its divisor: these are the
    // numbers of the wide kernel over eight and over four.
    let mut fractions = wide_reversible();
    fractions.steps = vec![divided(&[-0.875, 0.375], 0.375, 0), lift(&[0.75])];
    fractions.steps[1].offset = 0.25;
    for numbers in [F32, F64, F128] {
        let kernel = parsed(&fractions, numbers).unwrap();
        assert_eq!(
            kernel.synthesise_pair([7, -9]),
            parsed(&wide_reversible(), I8)
                .unwrap()
                .synthesise_pair([7, -9])
        );
        let Steps::Reversible(steps) = &kernel.steps else {
            panic!("a reversible kernel");
        };
        assert_eq!(
            (&steps[1].coefficients[..], steps[1].residue),
            (&[-7, 3][..], 3)
        );
        assert_eq!(steps[1].shift, 3);
    }
}

impl Kernel {
    fn synthesise_pair(&self, mut pair: [i32; 2]) -> [i32; 2] {
        self.synthesise_integer(&mut pair, 1, TransformBand::Low, &mut [0; 2])
            .unwrap();
        pair
    }
}

#[test]
fn quadruple_numbers_are_rounded() {
    let number = |high: u64, low: u64| {
        let Number { value, exact } =
            quadruple(((u128::from(high) << 64) | u128::from(low)).to_be_bytes());
        (value, exact)
    };
    assert_eq!(number(0x3fff_0000_0000_0000, 0), (1.0, true));
    assert_eq!(number(0xc000_8000_0000_0000, 0), (-3.0, true));
    assert_eq!(number(0, 0), (0.0, true));
    // One and the last place of its fraction, and a number below any here.
    assert_eq!(number(0x3fff_0000_0000_0000, 1), (1.0, false));
    assert_eq!(number(0x3c00_0000_0000_0000, 0), (0.0, false));
    assert_eq!(number(0, 1), (0.0, false));
    // Too large for 64 bits, and infinite in 128 bits.
    assert_eq!(number(0x7ffe_0000_0000_0000, 0), (f64::INFINITY, false));
    assert_eq!(number(0x7fff_0000_0000_0000, 0), (f64::INFINITY, true));
    assert!(number(0x7fff_0000_0000_0000, 1).0.is_nan());
}

#[track_caller]
fn failure(kernel: &SyntheticKernel, numbers: SyntheticNumbers) -> (bool, &'static str) {
    match parsed(kernel, numbers) {
        Err(CodestreamError::InvalidMarker { message, .. }) => (true, message),
        Err(CodestreamError::Unsupported { message, .. }) => (false, message),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ill_formed_kernels_are_rejected() {
    use SyntheticNumbers::{F32, F64, F128};

    let normalisation =
        "a wavelet kernel does not satisfy the normalisation of ISO/IEC 15444-2 G.2.1";
    // A low-pass gain that is not one: from the wrong sum, from the other
    // order of parities, and from an exponent that is one off.
    let mut kernel = wide_reversible();
    kernel.steps[0].coefficients[1] = 2.0;
    assert_eq!(failure(&kernel, F64), (true, normalisation));
    let mut kernel = wide_reversible();
    kernel.starts_odd = true;
    assert_eq!(failure(&kernel, F64), (true, normalisation));
    let mut kernel = wide_reversible();
    kernel.steps[0].exponent = 4;
    assert_eq!(failure(&kernel, F64), (true, normalisation));
    // K may be rounded, but not be another number.
    let mut kernel = wide_irreversible();
    kernel.scale = Some(1.2965);
    assert!(parsed(&kernel, F64).is_ok());
    for scale in [1.3, -1.296, 1.0] {
        kernel.scale = Some(scale);
        assert_eq!(failure(&kernel, F64), (true, normalisation));
    }
    kernel.scale = Some(0.0);
    let zero = "the scaling factor of a wavelet kernel is zero";
    assert_eq!(failure(&kernel, F32), (true, zero));

    let finite = "a number of a wavelet kernel is not finite";
    for value in [f64::INFINITY, f64::NAN] {
        kernel.scale = Some(value);
        assert_eq!(failure(&kernel, F32), (true, finite));
        let mut kernel = wide_reversible();
        kernel.steps[1].offset = value;
        assert_eq!(failure(&kernel, F64), (true, finite));
        kernel.steps[1] = lift(&[value]);
        assert_eq!(failure(&kernel, F64), (true, finite));
    }

    // A finite number of 128 bits that 64 bits cannot hold: 2^1024.
    let mut kernel = wide_irreversible();
    kernel.index = 2;
    kernel.scale = Some(1.0);
    let (_, mut segment) = kernel.segment(F128);
    let one = 0x3fff_u16.to_be_bytes();
    let at = segment.windows(2).position(|pair| pair == one).unwrap();
    segment[at..at + 2].copy_from_slice(&(0x3fff_u16 + 1024).to_be_bytes());
    assert_eq!(
        refused(&headers(0x8080, &[segment]).bytes()).1,
        "a wavelet kernel with a number beyond the range of 64-bit floating point is not implemented"
    );

    // No lifting steps leave the coefficients as they are, which K cannot
    // scale.
    let lazy = |scale| SyntheticKernel {
        index: 2,
        starts_odd: false,
        scale,
        steps: Vec::new(),
    };
    assert_eq!(integers(&lazy(None), 1, &[1, 2, 3]), [1, 2, 3]);
    assert_eq!(reals(&lazy(Some(1.0)), 0, &[1.5, 2.0]), [1.5, 2.0]);
    assert_eq!(failure(&lazy(Some(2.0)), F64), (true, normalisation));

    // Numbers that integers of a bounded size cannot hold.
    let large =
        "a reversible wavelet kernel whose numbers need more than 30 bits is not implemented";
    let mut kernel = wide_reversible();
    kernel.steps[1].coefficients = vec![2_f64.powi(29)];
    assert!(parsed(&kernel, F64).is_ok());
    for coefficients in [
        vec![2_f64.powi(30)],
        vec![2_f64.powi(29), -(2_f64.powi(29))],
        vec![1.0, 2_f64.powi(-30)],
        vec![1e300, -1e300],
        vec![1e-300],
    ] {
        kernel.steps[1].coefficients = coefficients;
        assert_eq!(failure(&kernel, F64), (false, large));
        assert_eq!(failure(&kernel, F128), (false, large));
    }

    // The bound on the work for each sample.
    let mut kernel = wide_reversible();
    kernel.steps[1].coefficients = vec![1.0; MAX_TERMS - 4];
    assert!(parsed(&kernel, F64).is_ok());
    kernel.steps[1].coefficients.push(0.0);
    assert_eq!(
        failure(&kernel, F64),
        (
            false,
            "a wavelet kernel with more than 64 lifting steps and coefficients is not implemented"
        )
    );
}

/// The largest exponent leaves the sign of a sum.
#[test]
fn a_large_exponent_shifts_to_the_sign() {
    let mut kernel = odd_reversible();
    kernel.steps[1] = divided(&[-3.0], 0.0, 255);
    // x₁ = 5 − ⌊−3(4 + 4)/2²⁵⁵⌋ = 6, and x₀ loses ⌊(12 − 12 + 1)/2⌋.
    assert_eq!(integers(&kernel, 0, &[4, 5]), [4, 6]);
}

#[test]
fn results_beyond_32_bits_are_refused() {
    let kernel = parsed(&wide_reversible(), EXACT).unwrap();
    let mut line = [i32::MAX, i32::MIN, i32::MAX, i32::MIN];
    let error = kernel.synthesise_integer(&mut line, 2, TransformBand::Low, &mut [0; 4]);
    assert_eq!(error, Err(TransformError::ArithmeticOverflow));
}

/// Kernels from the main header, which every component of every tile uses.
pub(crate) fn with(spec: &mut SyntheticSpec, kernel: &SyntheticKernel) {
    spec.transform_with(kernel);
    let numbers = if kernel.scale.is_some() {
        SyntheticNumbers::F64
    } else {
        SyntheticNumbers::I8
    };
    spec.decomposition_segments.push(kernel.segment(numbers));
}

type Case = (&'static str, fn(&mut SyntheticSpec));

/// The kernels decode in every setting that has a path of its own: sizes with
/// lone samples, sample precisions, component transforms and tilings.
#[test]
fn kernels_decode() {
    let cases: [Case; 9] = [
        ("one tile", |_| {}),
        ("five levels", |spec| spec.decomposition_levels = 5),
        ("no levels", |spec| spec.decomposition_levels = 0),
        ("tiles at odd origins", |spec| {
            spec.image_origin = (5, 3);
            spec.tile_size = Some((17, 11));
            spec.tile_origin = (4, 2);
        }),
        ("components of different sizes", |spec| {
            spec.sampling = vec![(1, 1), (2, 1), (3, 2)];
        }),
        ("the transform of the first components", |spec| {
            spec.component_transform = true;
        }),
        ("derived steps", |spec| {
            spec.quantisation = SyntheticQuantisation::Derived;
        }),
        ("high-throughput blocks", |spec| {
            spec.code_block_style = 0x40;
        }),
        ("a region of interest", |spec| {
            spec.rois.push(SyntheticRoi {
                tile: None,
                component: 1,
                shift: 13,
            });
        }),
    ];
    for kernel in [
        part1(true),
        wide_reversible(),
        odd_reversible(),
        long(true),
        part1(false),
        wide_irreversible(),
        odd_irreversible(),
        long(false),
    ] {
        for (name, change) in &cases {
            let (spec, mut components) = image((61, 43), 8, |spec| {
                with(spec, &kernel);
                change(spec);
            });
            if spec.component_transform {
                components
                    .iter_mut()
                    .for_each(|component| component.signed = true);
                for component in &mut components {
                    component
                        .samples
                        .iter_mut()
                        .for_each(|sample| *sample = (*sample).clamp(-128, 127));
                }
            }
            let context = alloc::format!("{name}, kernel {}", kernel.index);
            assert_decodes(&spec, &components, &context);
        }
    }
}

/// One line and one column of samples, whose lone samples at odd coordinates
/// a level halves, and precisions that need wider arithmetic.
#[test]
fn small_images_and_wide_samples_decode() {
    for kernel in [
        wide_reversible(),
        odd_reversible(),
        wide_irreversible(),
        odd_irreversible(),
    ] {
        for (size, origin) in [
            ((1, 1), (0, 0)),
            ((1, 1), (1, 1)),
            ((1, 23), (3, 2)),
            ((23, 1), (2, 5)),
            ((2, 3), (1, 1)),
        ] {
            let (spec, components) = image(size, 8, |spec| {
                with(spec, &kernel);
                spec.image_origin = origin;
            });
            assert_decodes(&spec, &components, "small");
        }
        for bits in [1, 12, 16, 20, 24] {
            let (spec, components) = image((40, 37), bits, |spec| with(spec, &kernel));
            assert_decodes(&spec, &components, &alloc::format!("{bits} bits"));
        }
    }
}

/// The two filters of Part 1 as kernels decode the packets of a codestream
/// that names them there, to the same samples.
#[test]
fn the_filters_of_part_1_decode_alike() {
    for reversible in [true, false] {
        let (mut spec, components) = image((61, 43), 10, |spec| {
            spec.irreversible = !reversible;
        });
        let plain = encode(&spec, &components);
        with(&mut spec, &part1(reversible));
        let kernel = encode(&spec, &components);
        let packets = |bytes: &[u8]| {
            let start = bytes.windows(2).position(|pair| pair == [0xff, 0x93]);
            bytes[start.unwrap()..].to_vec()
        };
        assert_eq!(packets(&kernel), packets(&plain));
        let pairs = decode(&kernel)
            .concat()
            .into_iter()
            .zip(decode(&plain).concat());
        for (kernel, plain) in pairs {
            // The planes of Part 1 round some products another way.
            assert!((kernel - plain).abs() <= i64::from(!reversible));
        }
    }
}

/// Fewer resolution levels hold the low band of the levels left out.
#[test]
fn reduced_resolutions_hold_the_low_band() {
    for kernel in [
        wide_reversible(),
        odd_reversible(),
        wide_irreversible(),
        odd_irreversible(),
    ] {
        let (spec, components) = image((61, 43), 8, |spec| {
            with(spec, &kernel);
            spec.image_origin = (3, 1);
        });
        let bytes = encode(&spec, &components);
        for levels in 1..=2 {
            let expected = reduced_reference(&spec, &components, levels, true);
            for threads in [1, 3] {
                let request = GeneralPart1Request {
                    discard_levels: levels,
                    ..GeneralPart1Request::default()
                };
                let decoded = decode_request(&bytes, request, threads).unwrap();
                for ((expected, decoded), component) in
                    expected.iter().zip(&decoded).zip(&components)
                {
                    assert_eq!(expected.len(), decoded.len());
                    let shift = if component.signed { 0.0 } else { 128.0 };
                    let low = shift - 128.0;
                    for (expected, decoded) in expected.iter().zip(decoded) {
                        let expected = (expected + shift).clamp(low, low + 255.0);
                        let error = (expected - *decoded as f64).abs();
                        assert!(error <= f64::from(u8::from(spec.irreversible)), "{error}");
                    }
                }
            }
        }
    }
}

/// Each component of each tile has the kernel of the coding style that comes
/// first, and a tile's own definition of an index comes before that of the
/// main header.
#[test]
fn kernels_follow_the_precedence_of_coding_styles() {
    let (mut spec, components) = image((64, 40), 8, |spec| {
        spec.tile_size = Some((16, 40));
        with(spec, &wide_reversible());
        let mut coc = spec.clone();
        with(&mut coc, &wide_irreversible());
        let mut plain = spec.clone();
        plain.kernel = None;
        plain.irreversible = true;
        spec.decomposition_segments = coc.decomposition_segments.clone();
        spec.component_coding = vec![(1, coc), (2, plain)];
    });
    assert_decodes(&spec, &components, "COC");

    // The second tile replaces COD, the third one component, and the fourth
    // the definition that the main COD names, by one of its own.
    let tile = |index, coding: &SyntheticSpec| SyntheticTileOverride::new(index, coding.clone());
    let mut base = spec.clone();
    base.component_coding = Vec::new();
    base.decomposition_segments = Vec::new();
    let mut cod = base.clone();
    with(&mut cod, &odd_reversible());
    let mut second = tile(1, &cod);
    second.cod = true;
    second.qcd = true;
    let mut one = base.clone();
    with(&mut one, &odd_irreversible());
    let mut third = tile(2, &base);
    third.coding.decomposition_segments = one.decomposition_segments.clone();
    third.component_coding = vec![(0, one)];
    spec.tile_overrides = vec![second, third];
    assert_decodes(&spec, &components, "tile styles");

    // The fourth tile's packets hold what its own kernel gives, though only
    // the main header's COD names the index.
    let mut own = odd_reversible();
    own.index = wide_reversible().index;
    let mut coding = base.clone();
    coding.transform_with(&own);
    coding.decomposition_segments = vec![own.segment(SyntheticNumbers::I16)];
    let mut fourth = tile(3, &coding);
    fourth.cod = true;
    fourth.qcd = true;
    let mut redefined = spec.clone();
    redefined.component_coding = Vec::new();
    redefined.tile_overrides = vec![fourth.clone()];
    assert_decodes(&redefined, &components, "a definition of a tile");
    // The same without the tile's COD, whose payload matches the main one.
    let mut inherited = encode(&redefined, &components);
    let main_cod = inherited
        .windows(2)
        .position(|pair| pair == [0xff, 0x52])
        .unwrap();
    let tile_cod = inherited
        .windows(2)
        .rposition(|pair| pair == [0xff, 0x52])
        .unwrap();
    let length = 2 + usize::from(inherited[main_cod + 3]);
    assert!(tile_cod > main_cod);
    assert_eq!(
        inherited[main_cod..main_cod + length],
        inherited[tile_cod..tile_cod + length]
    );
    // A comment in its place names no style.
    inherited[tile_cod + 1] = 0x64;
    for (coded, decoded) in components.iter().zip(decode(&inherited)) {
        assert_eq!(coded.samples, decoded);
    }
}

/// A tile may redefine the main header's index with the other reversibility,
/// or define it alone, when it brings the quantisation to match.
#[test]
fn a_tile_may_change_what_an_index_means() {
    for (main, own) in [
        (wide_reversible(), odd_irreversible()),
        (wide_irreversible(), odd_reversible()),
    ] {
        for defined in [true, false] {
            let (spec, components) = image((32, 24), 8, |spec| {
                spec.tile_size = Some((16, 24));
                with(spec, &main);
                if !defined {
                    spec.decomposition_segments.clear();
                }
                let mut kernel = own.clone();
                kernel.index = main.index;
                let mut coding = spec.clone();
                coding.decomposition_segments.clear();
                with(&mut coding, &kernel);
                spec.tile_overrides = (0..2)
                    .map(|index| {
                        let mut tile = SyntheticTileOverride::new(index, coding.clone());
                        tile.cod = true;
                        tile.qcd = true;
                        tile
                    })
                    .collect();
            });
            assert_decodes(&spec, &components, "another reversibility");
        }
    }
}

/// Kernels filter whatever sub-bands other extensions give.
#[test]
fn other_extensions_combine_with_a_kernel() {
    let decomposed: [Case; 2] = [
        ("DFS", |spec| {
            spec.decomposition_segments.push(dfs(1, &[2, 1, 3]));
            let levels = vec![
                Across(vec![Coded]),
                Joint(vec![Coded; 3]),
                SyntheticBand::Down(vec![Coded]),
            ];
            spec.decompose(0x81, levels);
        }),
        ("ADS", |spec| {
            spec.decomposition_segments
                .push(ads(1, &[2, 1], &[1, 2, 0]));
            let level = Joint(vec![Coded, Across(vec![Coded; 2]), Joint(vec![Coded; 4])]);
            let count = usize::from(spec.decomposition_levels);
            let mut levels = vec![Joint(vec![Coded; 3]); count];
            levels[0] = level;
            spec.decompose(0x81, levels);
        }),
    ];
    for kernel in [
        wide_reversible(),
        odd_reversible(),
        wide_irreversible(),
        odd_irreversible(),
    ] {
        for (name, change) in &decomposed {
            if *name == "ADS" {
                // Only a tile-part header holds the structure that it names.
                let (spec, components) = image((45, 38), 8, |spec| {
                    with(spec, &kernel);
                    let mut coding = spec.clone();
                    coding.decomposition_segments.clear();
                    change(&mut coding);
                    let mut tile = SyntheticTileOverride::new(0, coding);
                    tile.cod = true;
                    tile.qcd = true;
                    spec.tile_overrides = vec![tile];
                });
                assert_decodes(&spec, &components, name);
                continue;
            }
            let (spec, components) = image((45, 38), 8, |spec| {
                with(spec, &kernel);
                change(spec);
            });
            assert_decodes(&spec, &components, name);
        }
    }
    let quantised: [Case; 2] = [
        ("trellis", |spec| spec.trellis = true),
        ("deadzones", |spec| spec.deadzones = vec![700]),
    ];
    for kernel in [wide_irreversible(), odd_irreversible()] {
        for (name, change) in &quantised {
            let (spec, components) = image((45, 38), 8, |spec| {
                with(spec, &kernel);
                change(spec);
            });
            assert_decodes(&spec, &components, name);
        }
    }
}

/// Headers of an image whose COD names index 2.
fn headers(rsiz: u16, segments: &[Vec<u8>]) -> Headers {
    let headers = Headers::new(rsiz)
        .main(COD, cod(0, 0, 0, 2, 2))
        .main(QCD, join(&[0x40, 64], &[72; 6]));
    segments.iter().fold(headers, |headers, payload| {
        headers.main(ATK_CODE, payload.as_slice())
    })
}

#[test]
fn headers_that_name_no_usable_kernel_are_rejected() {
    let (_, valid) = wide_reversible().segment(SyntheticNumbers::I8);
    assert!(open(&headers(0x8080, std::slice::from_ref(&valid)).bytes()).is_ok());

    let undefined = "the marker segment refers to an index that no applicable header defines";
    assert_eq!(rejected(&headers(0x8080, &[]).bytes()), undefined);
    let (_, other) = odd_reversible().segment(SyntheticNumbers::I8);
    assert_eq!(
        rejected(&headers(0x8080, std::slice::from_ref(&other)).bytes()),
        undefined
    );
    // A definition in the tile-part header serves the main COD too.
    let own = headers(0x8080, &[]).tile(ATK_CODE, valid.clone());
    assert!(open(&own.bytes()).is_ok());
    // An unusable kernel fails when a tile uses it.
    let mut wrong = wide_reversible();
    wrong.steps[0].offset = 1.0;
    wrong.steps[0].coefficients = vec![3.0];
    let (_, wrong) = wrong.segment(SyntheticNumbers::I8);
    let message = rejected(&headers(0x8080, std::slice::from_ref(&wrong)).bytes());
    assert!(message.contains("normalisation"), "{message}");
    let replaced = headers(0x8080, std::slice::from_ref(&wrong)).tile(ATK_CODE, valid.clone());
    assert!(open(&replaced.bytes()).is_ok());
    let mut unused = wrong;
    unused[1] = 77;
    assert!(open(&headers(0x8080, &[unused, valid.clone()]).bytes()).is_ok());

    // Rsiz declares each category of kernel by a bit of its own.
    let message = rejected(&headers(0x8040, std::slice::from_ref(&valid)).bytes());
    assert!(message.contains("which Rsiz does not declare"), "{message}");
    assert!(open(&headers(0x80c0, std::slice::from_ref(&valid)).bytes()).is_ok());
    let arbitrary = crate::part2_fixture::kernel(2, false);
    let message = rejected(&headers(0x8080, std::slice::from_ref(&arbitrary)).bytes());
    assert!(message.contains("which Rsiz does not declare"), "{message}");
    let (_, message) = refused(&headers(0x80c0, &[arbitrary]).bytes());
    assert!(message.contains("Annex H"), "{message}");

    // Quantisation for the other reversibility.
    let mut mismatched = headers(0x8080, std::slice::from_ref(&valid));
    mismatched.main[1].1 = join(&[0x42], &[0x48; 14]);
    let error = open(&mismatched.bytes()).err().unwrap();
    assert!(
        error_message(&error).contains("no-quantization"),
        "{error:?}"
    );
    // The kernel of one component alone.
    let coc = headers(0x8080, std::slice::from_ref(&valid))
        .main(COC, vec![1, 0, 2, 4, 4, 0, 9])
        .main(QCC, join(&[1, 0x40, 64], &[72; 6]));
    assert_eq!(rejected(&coc.bytes()), undefined);
}

/// A tile fails for a faulty kernel that only its first component has, or that
/// only the last keeps from the main header, and not for one that every
/// component replaces.
#[test]
fn a_tile_needs_the_kernels_that_its_components_use() {
    let segments = |last: f64| {
        let mut ninth = wide_reversible();
        ninth.index = 9;
        *ninth.steps[0].coefficients.last_mut().unwrap() += last;
        [wide_reversible(), ninth].map(|kernel| kernel.segment(SyntheticNumbers::I8).1)
    };
    let coc = |component, index| vec![component, 0, 2, 4, 4, 0, index];
    let headers = |last: f64, main: u8, tile: &[(u8, u8)]| {
        let headers = headers(0x8080, &segments(last)).main(COC, coc(2, main));
        tile.iter()
            .fold(headers, |headers, (component, index)| {
                headers.tile(COC, coc(*component, *index))
            })
            .bytes()
    };
    for (main, tile, usable) in [
        (2, &[][..], true),
        (1, &[(0, 2), (2, 1)], true),
        (9, &[(2, 2)], true),
        (9, &[(0, 1), (1, 1), (2, 1)], true),
        (9, &[], false),
        (9, &[(0, 1), (1, 1)], false),
        (2, &[(0, 9)], false),
        (2, &[(0, 1), (1, 1), (2, 9)], false),
    ] {
        let bytes = headers(1.0, main, tile);
        if usable {
            assert!(open(&bytes).is_ok(), "{main} {tile:?}");
        } else {
            let message = rejected(&bytes);
            assert!(message.contains("normalisation"), "{message}");
        }
        // The check of a whole tile finds the same as those of its
        // components. The markers are those of the headers without the fault.
        let sound = headers(0.0, main, tile);
        let source = open(&sound).unwrap();
        let codestream = source.codestream();
        let kernels = Kernels::resolve(&bytes, &codestream.siz, &codestream.markers)
            .unwrap()
            .unwrap();
        assert_eq!(kernels.check_tile(0).is_ok(), usable, "{main} {tile:?}");
        let each = (0..3).all(|component| kernels.get(Some(0), Some(component)).is_ok());
        assert_eq!(each, usable, "{main} {tile:?}");
    }
}

fn error_message(error: &CodestreamError) -> String {
    alloc::format!("{error:?}")
}

/// Altered headers and packets decode or fail, within the time of a test.
#[test]
fn altered_codestreams_do_not_panic() {
    let mut decoded = 0;
    for kernel in [wide_reversible(), odd_irreversible()] {
        let (spec, components) = image((21, 18), 8, |spec| with(spec, &kernel));
        let input = encode(&spec, &components);
        let data = input
            .windows(2)
            .position(|pair| pair == [0xff, 0x93])
            .unwrap();
        for at in 2..data + 20 {
            for value in [0x00, 0x01, 0x42, 0x7f, 0x80, 0xff, input[at] ^ 1] {
                let mut altered = input.clone();
                altered[at] = value;
                if (8..40).contains(&at) {
                    let _ = open(&altered);
                    continue;
                }
                let request = GeneralPart1Request::default();
                decoded += usize::from(decode_request(&altered, request, 1).is_ok());
            }
        }
        for length in 0..data {
            let _ = decode_request(&input[..length], GeneralPart1Request::default(), 1);
        }
    }
    assert!(decoded > 0);
}

/// Packed headers in the first tile-part come before the POC marker segments
/// of the later ones, in tiles whose kernels are of the main header and of
/// their own.
#[test]
fn packed_headers_come_before_later_progression_changes() {
    for headers_first in [false, true] {
        for noise in [0, 0b010, 0b111] {
            let (spec, mut components) = image((60, 40), 8, |spec| {
                spec.tile_size = Some((30, 40));
                spec.layers = 2;
                spec.packet_headers = SyntheticPacketHeaders::Ppt;
                spec.ppt_in_first_tile_part = headers_first;
                let mut coding = spec.clone();
                with(&mut coding, &odd_reversible());
                with(spec, &wide_reversible());
                let mut own = SyntheticTileOverride::new(0, coding);
                own.cod = true;
                let mut plain = spec.clone();
                plain.decomposition_segments = Vec::new();
                spec.tile_overrides = vec![own, SyntheticTileOverride::new(1, plain)];
                // A tile-part for the packets of each component.
                for tile in &mut spec.tile_overrides {
                    tile.poc_segments = (1..=3)
                        .map(|component_end| {
                            vec![SyntheticPoc {
                                resolution_start: 0,
                                component_start: 0,
                                layer_end: 2,
                                resolution_end: 4,
                                component_end,
                                progression: ProgressionOrder::Rlcp,
                            }]
                        })
                        .collect();
                }
            });
            for (index, component) in components.iter_mut().enumerate() {
                if noise >> index & 1 == 0 {
                    // Mid-grey, whose packets have no data.
                    let grey = if component.signed { 0 } else { 128 };
                    component.samples.fill(grey);
                }
            }
            assert_decodes(&spec, &components, &format!("{headers_first} {noise:03b}"));
        }
    }
}
