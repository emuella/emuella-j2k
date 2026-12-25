//! Whole-sample symmetric wavelet kernels (ISO/IEC 15444-2:2021 Annex G),
//! resolved from the ATK marker segments and the COD and COC segments that
//! name them.
//!
//! A [`Kernel`] is checked and converted once, and synthesises one line of
//! coefficients. [`Kernels`] keeps the indices that coding styles hold, with
//! their precedence. The coding styles of Part 1 have no value for such a
//! kernel, so the rest of the decoder sees the Part 1 transform of the same
//! reversibility, which decides the sample type, the quantisation and the
//! component transform, and asks [`Kernels::get`] for the filter.
//!
//! The readings chosen where Annex G leaves a choice are recorded in
//! `docs/part2-symmetric-kernels.md`.

use crate::{HeaderItems, HeaderMap};
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::super::{
    CodestreamError, CodingStyleMarker, Marker, MarkerSegment, Result, SizMarker,
    UnsupportedConstruct, WaveletTransform, invalid,
    transform::{TransformBand, TransformError},
    unsupported,
};
use super::decomposition::coding_field;
use super::segments::{self, ATK, Context, Fields, Part2SegmentContent};
use super::{KERNEL_RSIZ_BITS, PART2_RSIZ_BIT, Part2Elements, Part2Kernel};

/// Lifting steps and coefficients together that a kernel may have. Each one
/// costs work for every sample at every level, and an ATK marker segment can
/// hold thousands.
pub(crate) const MAX_TERMS: usize = 64;
/// The sum of the magnitudes of the coefficients of a reversible step stays
/// below this, so that a sum over samples of 32 bits fits 64 bits.
const MAX_REVERSIBLE_COEFFICIENTS: u64 = 1 << 30;
const MAX_REVERSIBLE_RESIDUE: u64 = 1 << 61;
/// How far the normalisation of a reversible kernel may lie from one, for the
/// rounding of its own evaluation.
const REVERSIBLE_TOLERANCE: f64 = 1e-9;
/// How far the normalisation of an irreversible kernel may lie from its
/// scaling factor, relative to that factor. Kernels signal rounded numbers.
const IRREVERSIBLE_TOLERANCE: f64 = 1.0 / 1024.0;
/// Samples whose sums a reversible step forms together.
const BLOCK: usize = 64;

/// A whole-sample symmetric kernel that satisfies Annex G.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Kernel {
    steps: Steps,
}

/// Every number of a kernel is finite, so equality is total.
impl Eq for Kernel {}

/// The steps of reconstruction, in the order in which it applies them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Steps {
    /// Equations G-4 to G-6. One term of a step reads only samples that the
    /// step leaves, so the terms stand alone.
    Irreversible { scale: f64, lifts: Vec<Lift> },
    /// Equation G-2.
    Reversible(Vec<RoundedStep>),
}

/// Subtract `factor` times the sum of two samples from each sample of one
/// parity: those `distance` before and after it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lift {
    pub(crate) odd: bool,
    pub(crate) distance: usize,
    pub(crate) factor: f64,
}

/// Subtract from each sample of one parity the rounded quotient of a sum:
/// `residue`, and for each coefficient its product with the sum of the
/// samples at its distance ([`distance`]), over two to the power `shift`. The
/// shift suits sums of 128 bits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoundedStep {
    pub(crate) odd: bool,
    pub(crate) coefficients: Vec<i64>,
    pub(crate) residue: i64,
    pub(crate) shift: u32,
}

/// The distance from a sample to those that coefficient `index` of a step
/// multiplies.
pub(crate) fn distance(index: usize) -> usize {
    2 * index + 1
}

/// Position `index` of a signal of `length` samples, two or more, extended
/// periodically and symmetrically about its first and last samples (ISO/IEC
/// 15444-1 Equation F-4).
pub(crate) fn reflect(index: i64, length: usize) -> usize {
    let last = length as i64 - 1;
    let position = index.rem_euclid(2 * last);
    position.min(2 * last - position) as usize
}

impl Kernel {
    /// The kernel of the ATK marker segment at `offset`.
    pub(crate) fn new(kernel: &Part2Kernel, offset: usize) -> Result<Self> {
        let refused = |message| {
            unsupported(
                Some(offset),
                Some(ATK),
                UnsupportedConstruct::Part2Capabilities,
                message,
            )
        };
        let malformed = |message| invalid(Some(offset), Some(ATK), message);
        if !kernel.whole_sample_symmetric {
            return Err(refused(super::Part2Extension::ArbitraryKernel.refusal()));
        }
        if kernel.steps.len() + kernel.coefficients.len() > MAX_TERMS {
            return Err(refused(
                "a wavelet kernel with more than 64 lifting steps and coefficients is not implemented",
            ));
        }
        let coefficients = numbers(&kernel.coefficients);
        let residues = numbers(&kernel.residues);
        let scale = kernel.scale.as_ref().map(numbers).unwrap_or_default();
        let mut infinite = coefficients
            .iter()
            .chain(&residues)
            .chain(&scale)
            .filter(|number| !number.value.is_finite())
            .peekable();
        if infinite.peek().is_some() {
            return Err(if infinite.any(|number| number.exact) {
                malformed("a number of a wavelet kernel is not finite")
            } else {
                refused(
                    "a wavelet kernel with a number beyond the range of 64-bit floating point is not implemented",
                )
            });
        }
        let mut split = Vec::with_capacity(kernel.steps.len());
        let mut rest = coefficients.as_slice();
        for step in &kernel.steps {
            let (own, others) = rest
                .split_at_checked(usize::from(step.coefficients))
                .ok_or(CodestreamError::SizeOverflow)?;
            split.push(own);
            rest = others;
        }

        // G.2.1: the low-pass gain of the lifting steps.
        let (mut before, mut gain) = (1.0, 1.0);
        for (step, own) in kernel.steps.iter().zip(&split) {
            let sum = own.iter().map(|number| number.value).sum::<f64>();
            let sum = sum * power_of_two(1 - i32::from(step.exponent));
            (before, gain) = (gain, sum * gain + before);
        }
        let gain = if kernel.starts_odd { before } else { gain };
        let (expected, tolerance) = match scale.first() {
            _ if kernel.reversible => (1.0, REVERSIBLE_TOLERANCE),
            Some(scale) if scale.value != 0.0 => (scale.value, IRREVERSIBLE_TOLERANCE),
            _ => return Err(malformed("the scaling factor of a wavelet kernel is zero")),
        };
        let normalised = magnitude(gain - expected) <= tolerance * magnitude(expected);
        if !normalised {
            return Err(malformed(
                "a wavelet kernel does not satisfy the normalisation of ISO/IEC 15444-2 G.2.1",
            ));
        }

        // Steps are signalled from s = 0 and applied from the last, which
        // changes the parity that m_init gives.
        let parity = |index: usize| (split.len() - index).is_multiple_of(2) != kernel.starts_odd;
        let steps = split.iter().zip(&kernel.steps).enumerate().rev();
        let steps = if kernel.reversible {
            steps
                .map(|(index, (own, step))| {
                    let residue = residues.get(index).ok_or(CodestreamError::SizeOverflow)?;
                    rounded(parity(index), own, *residue, step.exponent).ok_or(refused(
                        "a reversible wavelet kernel whose numbers need more than 30 bits is not implemented",
                    ))
                })
                .collect::<Result<_>>()
                .map(Steps::Reversible)?
        } else {
            Steps::Irreversible {
                scale: expected,
                lifts: steps
                    .flat_map(|(index, (own, _))| {
                        own.iter().enumerate().map(move |(term, number)| Lift {
                            odd: parity(index),
                            distance: distance(term),
                            factor: number.value,
                        })
                    })
                    .collect(),
            }
        };
        Ok(Self { steps })
    }

    pub(crate) fn is_reversible(&self) -> bool {
        matches!(self.steps, Steps::Reversible(_))
    }

    pub(crate) fn steps(&self) -> &Steps {
        &self.steps
    }

    /// Bytes that the kernel holds.
    pub(crate) fn retained_bytes(&self) -> usize {
        let lists = match &self.steps {
            Steps::Irreversible { lifts, .. } => lifts.capacity() * size_of::<Lift>(),
            Steps::Reversible(steps) => steps
                .iter()
                .map(|step| step.coefficients.capacity() * size_of::<i64>())
                .sum::<usize>()
                .saturating_add(steps.capacity() * size_of::<RoundedStep>()),
        };
        size_of::<Self>().saturating_add(lists)
    }

    /// The Part 1 transform of the same reversibility.
    pub(crate) fn part1_transform(&self) -> WaveletTransform {
        if self.is_reversible() {
            WaveletTransform::Reversible53
        } else {
            WaveletTransform::Irreversible97
        }
    }

    /// Reconstruct in place a line of two or more samples that holds its
    /// `low_samples` low-pass coefficients and then its high-pass ones, where
    /// the coefficient of band `first` comes first in the result. `work` is as
    /// long as the line.
    pub(crate) fn synthesise_integer(
        &self,
        samples: &mut [i32],
        low_samples: usize,
        first: TransformBand,
        work: &mut [i32],
    ) -> core::result::Result<(), TransformError> {
        let Steps::Reversible(steps) = &self.steps else {
            return Err(TransformError::InvalidSampleRange);
        };
        let mut line = Line::new(samples, low_samples, first, work)?;
        for step in steps {
            let (targets, sources, frame) = line.lifted(step.odd);
            // A larger shift leaves the same of a sum of 64 bits.
            let shift = step.shift.min(63);
            for (start, targets) in (0..).step_by(BLOCK).zip(targets.chunks_mut(BLOCK)) {
                let mut sums = [step.residue; BLOCK];
                let sums = &mut sums[..targets.len()];
                for (index, coefficient) in step.coefficients.iter().enumerate() {
                    frame.combine(sums, start, sources, distance(index), |sum, left, right| {
                        *sum += coefficient * (i64::from(left) + i64::from(right));
                    });
                }
                for (target, sum) in targets.iter_mut().zip(sums) {
                    *target = i32::try_from(i64::from(*target) - (*sum >> shift))
                        .map_err(|_| TransformError::ArithmeticOverflow)?;
                }
            }
        }
        line.interleave(samples);
        Ok(())
    }

    /// [`Self::synthesise_integer`] for an irreversible kernel.
    pub(crate) fn synthesise_real<T: Real>(
        &self,
        samples: &mut [T],
        low_samples: usize,
        first: TransformBand,
        work: &mut [T],
    ) -> core::result::Result<(), TransformError> {
        let Steps::Irreversible { scale, lifts } = &self.steps else {
            return Err(TransformError::InvalidSampleRange);
        };
        let mut line = Line::new(samples, low_samples, first, work)?;
        for (part, factor) in [
            (&mut *line.low, T::of(*scale)),
            (&mut *line.high, T::of(1.0 / scale)),
        ] {
            for sample in part {
                *sample = *sample * factor;
            }
        }
        for lift in lifts {
            let factor = T::of(lift.factor);
            let (targets, sources, frame) = line.lifted(lift.odd);
            frame.combine(targets, 0, sources, lift.distance, |target, left, right| {
                *target = *target - factor * (left + right);
            });
        }
        line.interleave(samples);
        Ok(())
    }
}

/// The samples of an irreversible transform.
pub(crate) trait Real:
    Copy + core::ops::Add<Output = Self> + core::ops::Sub<Output = Self> + core::ops::Mul<Output = Self>
{
    fn of(value: f64) -> Self;
}

impl Real for f32 {
    fn of(value: f64) -> Self {
        value as Self
    }
}

impl Real for f64 {
    fn of(value: f64) -> Self {
        value
    }
}

/// The low-pass coefficients of a line, which become its samples at even
/// coordinates, and the high-pass ones, which become those at odd coordinates.
struct Line<'a, T> {
    low: &'a mut [T],
    high: &'a mut [T],
    low_first: bool,
}

/// How the samples that a step changes lie among those of a line.
#[derive(Clone, Copy)]
struct Frame {
    /// Whether the line starts with one of them.
    first: bool,
    length: usize,
}

impl<'a, T: Copy> Line<'a, T> {
    fn new(
        samples: &[T],
        low_samples: usize,
        first: TransformBand,
        work: &'a mut [T],
    ) -> core::result::Result<Self, TransformError> {
        let length = samples.len();
        let actual = work.len();
        let work = work
            .get_mut(..length)
            .ok_or(TransformError::ScratchTooSmall {
                required: length,
                actual,
            })?;
        let low_first = first == TransformBand::Low;
        let lows = if low_first {
            length.div_ceil(2)
        } else {
            length / 2
        };
        if length < 2 || low_samples != lows {
            return Err(TransformError::InvalidEdges);
        }
        work.copy_from_slice(samples);
        let (low, high) = work.split_at_mut(low_samples);
        Ok(Self {
            low,
            high,
            low_first,
        })
    }

    /// The samples that a step of one parity changes, and those it reads.
    fn lifted(&mut self, odd: bool) -> (&mut [T], &[T], Frame) {
        let frame = Frame {
            first: self.low_first != odd,
            length: self.low.len() + self.high.len(),
        };
        if odd {
            (self.high, self.low, frame)
        } else {
            (self.low, self.high, frame)
        }
    }

    fn interleave(self, samples: &mut [T]) {
        let (first, second) = if self.low_first {
            (self.low, self.high)
        } else {
            (self.high, self.low)
        };
        for (pair, sample) in samples.chunks_mut(2).zip(first) {
            pair[0] = *sample;
        }
        for (pair, sample) in samples.as_chunks_mut::<2>().0.iter_mut().zip(second) {
            pair[1] = *sample;
        }
    }
}

impl Frame {
    /// Apply `apply` to each of `targets`, whose first is number `start` of
    /// the samples that the step changes, and the two samples `distance`
    /// before and after it, which lie among `sources`.
    fn combine<A, T: Copy>(
        self,
        targets: &mut [A],
        start: usize,
        sources: &[T],
        distance: usize,
        apply: impl Fn(&mut A, T, T),
    ) {
        // The distance is odd. From target `n`, `back` sources earlier lies
        // the one before it, and `ahead` sources later the one after it.
        let (back, ahead) = if self.first {
            (distance.div_ceil(2), distance / 2)
        } else {
            (distance / 2, distance.div_ceil(2))
        };
        let end = start + targets.len();
        let from = back.clamp(start, end);
        let to = sources.len().saturating_sub(ahead).clamp(from, end);
        for number in (start..from).chain(to..end) {
            let at = (2 * number + usize::from(!self.first)) as i64;
            let near = |position| sources[reflect(position, self.length) / 2];
            let reach = distance as i64;
            apply(
                &mut targets[number - start],
                near(at - reach),
                near(at + reach),
            );
        }
        if from < to {
            let inner = targets[from - start..to - start].iter_mut();
            let left = &sources[from - back..to - back];
            let right = &sources[from + ahead..to + ahead];
            for ((target, left), right) in inner.zip(left).zip(right) {
                apply(target, *left, *right);
            }
        }
    }
}

/// `f64::abs`, which `core` lacks.
fn magnitude(value: f64) -> f64 {
    if value < 0.0 { -value } else { value }
}

/// A signalled number, and whether `value` is it exactly.
#[derive(Debug, Clone, Copy)]
struct Number {
    value: f64,
    exact: bool,
}

fn numbers(elements: &Part2Elements) -> Vec<Number> {
    fn exact<T: Copy + Into<f64>>(elements: &[T]) -> Vec<Number> {
        elements
            .iter()
            .map(|element| Number {
                value: (*element).into(),
                exact: true,
            })
            .collect()
    }
    match elements {
        Part2Elements::U8(elements) => exact(elements),
        Part2Elements::I8(elements) => exact(elements),
        Part2Elements::I16(elements) => exact(elements),
        Part2Elements::I32(elements) => exact(elements),
        Part2Elements::F32(elements) => exact(elements),
        Part2Elements::F64(elements) => exact(elements),
        Part2Elements::F128(elements) => elements.iter().map(|bytes| quadruple(*bytes)).collect(),
    }
}

/// Two to the power `exponent`, which rounds to zero or infinity beyond the
/// range of normal numbers.
fn power_of_two(exponent: i32) -> f64 {
    match exponent {
        ..=-1023 => 0.0,
        1024.. => f64::INFINITY,
        _ => f64::from_bits(((exponent + 1023) as u64) << 52),
    }
}

/// A big-endian IEEE 754 number of 128 bits, rounded to 64 bits: a magnitude
/// beyond their range is infinite, and one below that of normal numbers zero.
fn quadruple(bytes: [u8; 16]) -> Number {
    const FRACTION_BITS: u32 = 112;
    let bits = u128::from_be_bytes(bytes);
    let exponent = (bits >> FRACTION_BITS & 0x7fff) as i32;
    let fraction = bits & ((1 << FRACTION_BITS) - 1);
    let sign = if bits >> 127 == 1 { -1.0 } else { 1.0 };
    let (value, exact) = match (exponent, fraction) {
        (0x7fff, 0) => (f64::INFINITY, true),
        (0x7fff, _) => (f64::NAN, true),
        (0, _) => (0.0, fraction == 0),
        _ => {
            let significand = fraction | 1 << FRACTION_BITS;
            // Below 2^113, so this rounds and never overflows.
            let rounded = significand as f64;
            let scale = power_of_two(exponent - 16383);
            let value = rounded * power_of_two(-(FRACTION_BITS as i32)) * scale;
            (
                value,
                rounded as u128 == significand && scale != 0.0 && value.is_finite(),
            )
        }
    };
    Number {
        value: sign * value,
        exact,
    }
}

/// A finite number as an integer times a power of two, the integer odd or
/// zero.
fn dyadic(value: f64) -> (i64, i32) {
    let bits = value.to_bits();
    let field = (bits >> 52 & 0x7ff) as i32;
    let fraction = (bits & ((1 << 52) - 1)) as i64;
    let (integer, exponent) = if field == 0 {
        (fraction, -1074)
    } else {
        (fraction | 1 << 52, field - 1075)
    };
    if integer == 0 {
        return (0, 0);
    }
    let zeros = integer.trailing_zeros();
    let integer = integer >> zeros;
    (
        if value < 0.0 { -integer } else { integer },
        exponent + zeros as i32,
    )
}

/// The step in integers: its numbers may be fractions, whose common
/// denominator, a power of two, joins the divisor. `None` when the numbers are
/// too large for that, or not known exactly.
fn rounded(
    odd: bool,
    coefficients: &[Number],
    residue: Number,
    exponent: u8,
) -> Option<RoundedStep> {
    let all = || coefficients.iter().chain([&residue]);
    if all().any(|number| !number.exact) {
        return None;
    }
    let lowest = all().map(|number| dyadic(number.value).1).min()?.min(0);
    let integer = |number: &Number| {
        let (integer, exponent) = dyadic(number.value);
        let power = u32::try_from(exponent - lowest).ok()?;
        let magnitude = integer.unsigned_abs();
        (integer == 0 || power <= magnitude.leading_zeros().saturating_sub(2))
            .then(|| integer.checked_shl(power).unwrap_or(0))
    };
    let mut sum = 0_u64;
    let mut converted = Vec::with_capacity(coefficients.len());
    for coefficient in coefficients {
        let coefficient = integer(coefficient)?;
        sum = sum.checked_add(coefficient.unsigned_abs())?;
        converted.push(coefficient);
    }
    let residue = integer(&residue)?;
    if sum >= MAX_REVERSIBLE_COEFFICIENTS || residue.unsigned_abs() >= MAX_REVERSIBLE_RESIDUE {
        return None;
    }
    Some(RoundedStep {
        odd,
        coefficients: converted,
        residue,
        // A larger shift leaves the same of a sum of 128 bits.
        shift: (u32::from(exponent) + lowest.unsigned_abs()).min(127),
    })
}

/// Whether `rsiz` lets COD and COC name an ATK marker segment.
pub(crate) fn declared(rsiz: u16) -> bool {
    rsiz & PART2_RSIZ_BIT != 0 && rsiz & KERNEL_RSIZ_BITS != 0
}

/// `segment`, a COD or COC payload, with the value of a Part 1 transform in
/// place of the index of an ATK marker segment in its field at `field`, or
/// `None` when that field holds no index. [`Kernels::apply`] gives the
/// transform that the kernel stands for.
pub(crate) fn with_part1_transform(segment: &[u8], field: usize) -> Result<Option<Vec<u8>>> {
    if segment.get(field).is_none_or(|index| *index < 2) {
        return Ok(None);
    }
    let mut segment = segment.iter().copied().collect_header()?;
    segment[field] = 1;
    Ok(Some(segment))
}

/// The kernels that a codestream's coding styles name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kernels {
    main: Header,
    /// How many components have each index by the main header.
    counts: HeaderMap<u8, usize>,
    components: usize,
    tiles: HeaderMap<u16, Header>,
}

/// The kernels that one header defines and names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Header {
    /// By index. One that no tile-component uses may be faulty.
    definitions: HeaderMap<u8, Result<Arc<Kernel>>>,
    /// The transformation fields of COD and of COC.
    default: Option<u8>,
    components: HeaderMap<u16, u8>,
    /// Whether QCD, and QCC for a component, give exponents alone, as a
    /// reversible transform needs.
    unquantised: HeaderMap<Option<u16>, bool>,
}

impl Header {
    fn new(
        input: &[u8],
        siz: &SizMarker,
        markers: &[MarkerSegment],
        named: &mut bool,
    ) -> Result<Self> {
        let context = Context {
            rsiz: siz.capabilities,
            ccap2: 0,
            siz,
        };
        let mut header = Self::default();
        for segment in markers {
            let payload = segment
                .data_offset
                .checked_add(segment.data_len)
                .and_then(|end| input.get(segment.data_offset..end))
                .ok_or(CodestreamError::SizeOverflow)?;
            if segment.marker == ATK {
                let mut fields = Fields::new(ATK, segment.offset, payload);
                if let Part2SegmentContent::Kernel(kernel) = segments::parse(&mut fields, &context)?
                {
                    let resolved = Kernel::new(&kernel, segment.offset).map(Arc::new);
                    header.definitions.set(kernel.index, resolved)?;
                }
            } else if matches!(segment.marker, Marker::Qcd | Marker::Qcc) {
                let (component, style) = match (segment.marker, siz.component_count()) {
                    (Marker::Qcd, _) => (None, payload.first()),
                    (_, ..257) => (payload.first().map(|c| u16::from(*c)), payload.get(1)),
                    _ => (
                        payload.first_chunk().map(|c| u16::from_be_bytes(*c)),
                        payload.get(2),
                    ),
                };
                let unquantised = style.is_some_and(|style| style & 0x1f == 0);
                header.unquantised.set(component, unquantised)?;
            } else if let Some((component, index)) = coding_field(siz, segment, payload, 4)? {
                *named |= index >= 2;
                match component {
                    Some(component) => {
                        header.components.set(component, index)?;
                    }
                    None => header.default = Some(index),
                }
            }
        }
        Ok(header)
    }

    fn index(&self, component: Option<u16>) -> Option<u8> {
        component
            .and_then(|component| self.components.get(&component))
            .copied()
            .or(self.default)
    }
}

impl Kernels {
    /// The kernels that `markers` of `input` give, or `None` when every coding
    /// style names a Part 1 transform.
    pub(crate) fn resolve(
        input: &[u8],
        siz: &SizMarker,
        markers: &[MarkerSegment],
    ) -> Result<Option<Self>> {
        if !declared(siz.capabilities) {
            return Ok(None);
        }
        let mut headers = markers.split(|segment| segment.marker == Marker::Sot);
        let starts = markers
            .iter()
            .filter(|segment| segment.marker == Marker::Sot);
        let mut named = false;
        let main = Header::new(input, siz, headers.next().unwrap_or(&[]), &mut named)?;
        let mut tiles = HeaderMap::default();
        for (sot, markers) in starts.zip(headers) {
            let header = Header::new(input, siz, markers, &mut named)?;
            // Only the first tile-part header of a tile may hold any.
            if header != Header::default() {
                let tile = input
                    .get(sot.data_offset..)
                    .and_then(<[u8]>::first_chunk)
                    .ok_or(CodestreamError::SizeOverflow)?;
                tiles.set(u16::from_be_bytes(*tile), header)?;
            }
        }
        if !named {
            return Ok(None);
        }
        let components = usize::from(siz.component_count());
        let mut counts = HeaderMap::default();
        for index in main.components.values() {
            *counts.get_or_default(*index)? += 1;
        }
        if let Some(default) = main.default {
            *counts.get_or_default(default)? += components - main.components.len();
        }
        Ok(Some(Self {
            main,
            counts,
            components,
            tiles,
        }))
    }

    /// Fail unless each component of `tile` has a usable kernel or a Part 1
    /// transform. The time does not depend on how many components inherit
    /// their styles, because a small header can make many tiles of many.
    pub(crate) fn check_tile(&self, tile: u16) -> Result<()> {
        let own = self.tiles.get(&tile);
        let styled = own.map(|own| &own.components);
        // Kernel identifiers are bytes. Fixed scratch here is independent
        // of the component count and keeps errors in ascending index order.
        let mut used = [false; 256];
        for index in styled.into_iter().flat_map(HeaderMap::values) {
            used[usize::from(*index)] = true;
        }
        let inherits = styled.map_or(0, HeaderMap::len) < self.components;
        if let Some(default) = own.and_then(|own| own.default) {
            used[usize::from(default)] |= inherits;
        } else if inherits {
            let mut replaced = [0_usize; 256];
            for (component, _) in styled.into_iter().flat_map(HeaderMap::entries) {
                if let Some(index) = self.main.index(Some(*component)) {
                    replaced[usize::from(index)] += 1;
                }
            }
            for (&index, &count) in self.counts.entries() {
                used[usize::from(index)] |= count > replaced[usize::from(index)];
            }
        }
        for (index, needed) in (0_u8..=u8::MAX).zip(used) {
            if needed {
                self.definition(own, index)?;
            }
        }
        Ok(())
    }

    /// The kernel that `index` names in the tile whose first header is `own`,
    /// or by the main header, or `None` for a Part 1 transform.
    fn definition<'a>(
        &'a self,
        own: Option<&'a Header>,
        index: u8,
    ) -> Result<Option<&'a Arc<Kernel>>> {
        if index < 2 {
            return Ok(None);
        }
        own.and_then(|own| own.definitions.get(&index))
            .or(self.main.definitions.get(&index))
            .ok_or(invalid(
                None,
                Some(Marker::Cod),
                "a coding style names a wavelet kernel that no applicable header defines",
            ))?
            .as_ref()
            .map(Some)
            .map_err(Clone::clone)
    }

    /// The kernel of `component`, or that of the COD marker segment alone, in
    /// `tile` or by the main header, or `None` for a Part 1 transform. A tile's
    /// own definitions come before those of the main header, whichever header
    /// holds the coding style (A.3.5).
    pub(crate) fn get(
        &self,
        tile: Option<u16>,
        component: Option<u16>,
    ) -> Result<Option<&Arc<Kernel>>> {
        let own = tile.and_then(|tile| self.tiles.get(&tile));
        let index = own
            .and_then(|own| own.index(component))
            .or(self.main.index(component));
        index.map_or(Ok(None), |index| self.definition(own, index))
    }

    /// Give `style`, the coding style of `component` in `tile`, the Part 1
    /// transform of the same reversibility as its kernel.
    pub(crate) fn apply(
        &self,
        tile: u16,
        component: Option<u16>,
        style: &mut CodingStyleMarker,
    ) -> Result<()> {
        if let Some(kernel) = self.get(Some(tile), component)? {
            style.transform = kernel.part1_transform();
        }
        Ok(())
    }

    /// [`Self::apply`] for the main header alone. It may name a kernel that
    /// only tile-part headers define, or that no tile uses: the transform is
    /// then one that the main header's quantisation suits.
    pub(crate) fn apply_main(&self, component: Option<u16>, style: &mut CodingStyleMarker) {
        match self.get(None, component) {
            Ok(Some(kernel)) => style.transform = kernel.part1_transform(),
            Ok(None) => {}
            Err(_) => {
                let unquantised = &self.main.unquantised;
                let quantisation = unquantised.get(&component).or(unquantised.get(&None));
                style.transform = match quantisation {
                    Some(false) => WaveletTransform::Irreversible97,
                    _ => WaveletTransform::Reversible53,
                };
            }
        }
    }
}

#[cfg(test)]
#[path = "kernel_tests.rs"]
pub(crate) mod tests;
