#![cfg_attr(not(feature = "std"), no_std)]
//! Wavelet transform and quantization boundary.
//!
//! This crate owns reversible 5/3, irreversible 9/7, component transform, and
//! quantization code. SIMD and parallel paths must remain feature-gated and keep
//! deterministic scalar fallbacks.

extern crate alloc;

use alloc::vec::Vec;
use core::fmt;

#[cfg(feature = "classic-execution-diagnostics")]
mod forward_diagnostics;
#[cfg(feature = "classic-execution-diagnostics")]
pub use forward_diagnostics::{
    ForwardTransformDiagnostic, forward53_diagnostic_policy, observe_forward_transform,
    with_forward53_diagnostic_policy,
};

mod analysis53;
pub use analysis53::{
    Forward53Backend, Forward53Plan, Forward53Workspace, forward_reversible_5_3_planned_bounded,
};

mod full;
#[cfg(all(feature = "simd", target_arch = "x86_64"))]
mod synthesis;
mod window;

fn reserve_to<T>(values: &mut Vec<T>, capacity: usize) -> Result<(), TransformError> {
    if values.capacity() < capacity {
        values
            .try_reserve_exact(capacity - values.len())
            .map_err(|_| TransformError::allocation_failed())?;
    }
    Ok(())
}

fn resize_fallibly<T: Copy + Default>(
    values: &mut Vec<T>,
    len: usize,
) -> Result<(), TransformError> {
    reserve_to(values, len)?;
    values.resize(len, T::default());
    Ok(())
}

#[cfg(feature = "parallel")]
fn worker_jobs<T>(count: usize) -> Result<Vec<T>, TransformError> {
    let mut jobs = Vec::new();
    reserve_to(&mut jobs, count)?;
    Ok(jobs)
}

pub use full::{
    FullSynthesisBackend, FullSynthesisEstimate, FullSynthesisLevel, FullSynthesisPlan,
    FullSynthesisReport, FullSynthesisWorkspace, FullWorkspaceCapacities,
    full_transpose_backend_name,
};
#[cfg(feature = "parallel")]
pub use full::{
    inverse_irreversible_9_7_full_parallel,
    inverse_irreversible_9_7_full_parallel_deferred_transpose,
    inverse_irreversible_9_7_full_parallel_deferred_transpose_with_workers,
    inverse_irreversible_9_7_full_parallel_with_workers, inverse_reversible_5_3_full_parallel,
    inverse_reversible_5_3_full_parallel_deferred_transpose,
    inverse_reversible_5_3_full_parallel_deferred_transpose_with_workers,
    inverse_reversible_5_3_full_parallel_direct_unsigned_u8,
    inverse_reversible_5_3_full_parallel_direct_unsigned_u8_region,
    inverse_reversible_5_3_full_parallel_direct_unsigned_u8_region_with_workers,
    inverse_reversible_5_3_full_parallel_with_workers,
};
pub use window::{
    AxisAlignedRegion, ResolutionWindowPlan, WindowCoefficientBand, WindowCoefficientPlane,
    WindowSubband, WindowSynthesisPlan, WindowSynthesisReport, WindowSynthesisStageTimings,
    WindowSynthesisWork, WindowSynthesisWorkspace, WindowWorkspaceCapacities,
    inverse_irreversible_9_7_window, inverse_reversible_5_3_window, plan_window_synthesis,
};
#[cfg(feature = "parallel")]
pub use window::{
    inverse_irreversible_9_7_window_parallel,
    inverse_irreversible_9_7_window_parallel_with_workers, inverse_reversible_5_3_window_parallel,
    inverse_reversible_5_3_window_parallel_with_workers,
};

#[cfg(test)]
extern crate std;

/// Wavelet transform family selected by coding style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveletTransform {
    /// Reversible 5/3 integer transform.
    Reversible53,
    /// Irreversible 9/7 floating-point transform.
    Irreversible97,
}

/// Boundary marker for future scalar transform state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformBoundary {
    pub transform: WaveletTransform,
}

/// Low-pass or high-pass band placement for one transform axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformBand {
    /// The first sample along the axis belongs to the low-pass band.
    Low,
    /// The first sample along the axis belongs to the high-pass band.
    High,
}

/// Original component sample range used for reversible-transform validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentSampleRange {
    /// Number of significant bits in the original component samples.
    pub precision_bits: u8,
    /// Whether the original component samples are signed.
    pub signed: bool,
}

impl ComponentSampleRange {
    /// Construct a signed component range with JPEG 2000 sample precision.
    pub const fn signed(precision_bits: u8) -> Self {
        Self {
            precision_bits,
            signed: true,
        }
    }

    /// Construct an unsigned component range with JPEG 2000 sample precision.
    pub const fn unsigned(precision_bits: u8) -> Self {
        Self {
            precision_bits,
            signed: false,
        }
    }

    fn bounds(self) -> Result<(i32, i32), TransformError> {
        if self.signed {
            if self.precision_bits == 0 || self.precision_bits > 32 {
                return Err(TransformError::InvalidSampleRange);
            }
            if self.precision_bits == 32 {
                Ok((i32::MIN, i32::MAX))
            } else {
                let magnitude_bits = u32::from(self.precision_bits - 1);
                let min = -(1_i32 << magnitude_bits);
                let max = (1_i32 << magnitude_bits) - 1;
                Ok((min, max))
            }
        } else {
            if self.precision_bits == 0 || self.precision_bits > 31 {
                return Err(TransformError::InvalidSampleRange);
            }
            Ok((0, (1_i32 << u32::from(self.precision_bits)) - 1))
        }
    }

    fn contains(self, value: i32) -> Result<bool, TransformError> {
        let (min, max) = self.bounds()?;
        Ok((min..=max).contains(&value))
    }
}

/// Low-band sizes and first-sample parity for the two reversible 5/3 axes.
///
/// JPEG 2000 subband parity comes from the tile-component origin. Use
/// [`Reversible53Edges::from_tile_origin`] when the original coordinate origin
/// is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reversible53Edges {
    /// Number of low-pass samples produced by each transformed row.
    pub horizontal_low_samples: usize,
    /// Number of low-pass samples produced by each transformed column.
    pub vertical_low_samples: usize,
    /// Band assignment for the first sample in every row.
    pub horizontal_first: TransformBand,
    /// Band assignment for the first sample in every column.
    pub vertical_first: TransformBand,
}

impl Reversible53Edges {
    /// Return JPEG 2000 Part 1 edge sizes for a tile-component origin.
    ///
    /// A sample at an even reference-grid coordinate starts in the low-pass
    /// band; a sample at an odd coordinate starts in the high-pass band.
    pub const fn from_tile_origin(x0: usize, y0: usize, width: usize, height: usize) -> Self {
        let horizontal_first = if x0.is_multiple_of(2) {
            TransformBand::Low
        } else {
            TransformBand::High
        };
        let vertical_first = if y0.is_multiple_of(2) {
            TransformBand::Low
        } else {
            TransformBand::High
        };

        Self {
            horizontal_low_samples: low_sample_count(width, horizontal_first),
            vertical_low_samples: low_sample_count(height, vertical_first),
            horizontal_first,
            vertical_first,
        }
    }
}

/// Geometry and validation parameters for an in-place reversible 5/3 transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reversible53Config {
    /// Active component-plane width in samples.
    pub width: usize,
    /// Active component-plane height in samples.
    pub height: usize,
    /// Distance between the first samples of adjacent rows in `plane`.
    pub stride: usize,
    /// Low-band edge sizes and first-sample parity.
    pub edges: Reversible53Edges,
    /// Original component sample range.
    pub sample_range: ComponentSampleRange,
}

/// JPEG 2000 scalar quantization style declared by QCD or QCC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantizationStyle {
    /// One exponent byte per subband; valid only with the reversible transform.
    NoQuantization,
    /// One exponent/mantissa pair from which every subband step is derived.
    ScalarDerived,
    /// One explicit exponent/mantissa pair per subband.
    ScalarExpounded,
}

/// One Part 1 irreversible scalar quantization step-size entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IrreversibleQuantizationStep {
    /// Five-bit exponent epsilon_b from the marker segment.
    pub exponent: u8,
    /// Eleven-bit mantissa mu_b from the marker segment.
    pub mantissa: u16,
}

impl IrreversibleQuantizationStep {
    /// Construct a validated Part 1 irreversible quantization step.
    pub const fn new(exponent: u8, mantissa: u16) -> Result<Self, TransformError> {
        if exponent > 31 || mantissa > 0x07ff {
            return Err(TransformError::InvalidQuantizationStep);
        }
        Ok(Self { exponent, mantissa })
    }

    /// Compute Delta_b from Part 1 equation E-3.
    ///
    /// `component_precision` is the SIZ component precision and
    /// `subband_gain` is zero for LL, one for HL/LH, and two for HH.
    pub fn delta(self, component_precision: u8, subband_gain: u8) -> Result<f32, TransformError> {
        if component_precision == 0 || component_precision > 31 || subband_gain > 2 {
            return Err(TransformError::InvalidQuantizationStep);
        }
        let power =
            i16::from(component_precision) + i16::from(subband_gain) - i16::from(self.exponent);
        let scale = power_of_two_f32(power).ok_or(TransformError::InvalidQuantizationStep)?;
        Ok((1.0 + f32::from(self.mantissa) / 2048.0) * scale)
    }

    /// Compute Delta_b from Part 1 equation E-3 in `f64`, for any SIZ
    /// component precision from 1 through 38 bits.
    ///
    /// The step is a power of two times a mantissa of at most twelve
    /// significant bits, so it is exact in `f64` across that whole range.
    pub fn delta_f64(
        self,
        component_precision: u8,
        subband_gain: u8,
    ) -> Result<f64, TransformError> {
        if component_precision == 0 || component_precision > 38 || subband_gain > 2 {
            return Err(TransformError::InvalidQuantizationStep);
        }
        let power =
            i16::from(component_precision) + i16::from(subband_gain) - i16::from(self.exponent);
        let biased =
            u64::try_from(power + 1023).map_err(|_| TransformError::InvalidQuantizationStep)?;
        let scale = f64::from_bits(biased << 52);
        Ok((1.0 + f64::from(self.mantissa) / 2048.0) * scale)
    }
}

/// Low-band sizes and first-sample parity for the irreversible 9/7 axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Irreversible97Edges {
    pub horizontal_low_samples: usize,
    pub vertical_low_samples: usize,
    pub horizontal_first: TransformBand,
    pub vertical_first: TransformBand,
}

impl Irreversible97Edges {
    /// Return JPEG 2000 Part 1 edge sizes for a tile-component origin.
    pub const fn from_tile_origin(x0: usize, y0: usize, width: usize, height: usize) -> Self {
        let horizontal_first = if x0.is_multiple_of(2) {
            TransformBand::Low
        } else {
            TransformBand::High
        };
        let vertical_first = if y0.is_multiple_of(2) {
            TransformBand::Low
        } else {
            TransformBand::High
        };
        Self {
            horizontal_low_samples: low_sample_count(width, horizontal_first),
            vertical_low_samples: low_sample_count(height, vertical_first),
            horizontal_first,
            vertical_first,
        }
    }
}

/// Geometry for an allocation-free in-place inverse irreversible 9/7 transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Irreversible97Config {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub edges: Irreversible97Edges,
}

impl Irreversible97Config {
    /// Scratch elements required by [`forward_irreversible_9_7`] and
    /// [`inverse_irreversible_9_7`].
    pub const fn scratch_len(self) -> usize {
        2 * max_usize(self.width, self.height)
    }
}

impl Reversible53Config {
    /// Scratch elements required by [`forward_reversible_5_3`] and
    /// [`inverse_reversible_5_3`].
    ///
    /// Callers provide a temporary row or column, a read buffer and a
    /// coefficient buffer, each sized for the longer plane axis. The
    /// transform uses no heap storage beyond those buffers.
    pub const fn scratch_len(self) -> usize {
        3 * max_usize(self.width, self.height)
    }
}

/// Errors reported by reversible transform APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformError {
    /// Width and height must both be greater than zero.
    EmptyPlane,
    /// Stride must be at least the active width.
    StrideTooSmall,
    /// Plane length cannot contain the configured width, height, and stride.
    PlaneTooSmall,
    /// Scratch length is smaller than [`Reversible53Config::scratch_len`].
    ScratchTooSmall { required: usize, actual: usize },
    /// Low-band edge sizes or first-band parity do not match plane dimensions.
    InvalidEdges,
    /// Component precision cannot be represented by this `i32` transform API.
    InvalidSampleRange,
    /// A source or reconstructed sample is outside the configured range.
    SampleOutOfRange { index: usize, value: i32 },
    /// Component planes supplied to a multi-component transform have different lengths.
    ComponentLengthMismatch,
    /// Intermediate arithmetic overflowed `i32`.
    ArithmeticOverflow,
    /// A quantization exponent, mantissa, precision, or gain is outside Part 1 bounds.
    InvalidQuantizationStep,
    /// Irreversible reconstruction produced a non-finite floating-point value.
    NonFiniteSample { index: usize },
    /// A bounded synthesis region, level, or coefficient layout is invalid.
    InvalidWindow,
    /// Bounded synthesis dimensions or storage requirements overflowed.
    /// Storage that could not be had is
    /// [`Self::is_allocation_failure`] instead.
    SizeOverflow,
}

impl TransformError {
    /// The error of storage that could not be had.
    ///
    /// Tell it with [`Self::is_allocation_failure`]. The enum is exhaustive,
    /// so the failure is a [`Self::ScratchTooSmall`] that no scratch buffer
    /// gives: one that needs nothing.
    #[must_use]
    pub const fn allocation_failed() -> Self {
        Self::ScratchTooSmall {
            required: 0,
            actual: 0,
        }
    }

    /// Whether storage could not be had, as opposed to a size that overflowed
    /// or a refused argument.
    #[must_use]
    pub const fn is_allocation_failure(&self) -> bool {
        matches!(
            self,
            Self::ScratchTooSmall {
                required: 0,
                actual: 0
            }
        )
    }
}

impl fmt::Display for TransformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            error if error.is_allocation_failure() => {
                f.write_str("storage for a transform could not be allocated")
            }
            Self::EmptyPlane => f.write_str("transform plane dimensions must be greater than zero"),
            Self::StrideTooSmall => {
                f.write_str("transform stride must be at least the plane width")
            }
            Self::PlaneTooSmall => {
                f.write_str("transform plane buffer is too small for width, height, and stride")
            }
            Self::ScratchTooSmall { required, actual } => write!(
                f,
                "transform scratch buffer is too small: required {required}, got {actual}"
            ),
            Self::InvalidEdges => {
                f.write_str("transform edge sizes do not match dimensions and first-band parity")
            }
            Self::InvalidSampleRange => {
                f.write_str("component sample range is not representable by i32 samples")
            }
            Self::SampleOutOfRange { index, value } => {
                write!(
                    f,
                    "component sample {index} with value {value} is out of range"
                )
            }
            Self::ComponentLengthMismatch => {
                f.write_str("component transform planes must have matching lengths")
            }
            Self::ArithmeticOverflow => {
                f.write_str("reversible 5/3 transform arithmetic overflowed i32")
            }
            Self::InvalidQuantizationStep => {
                f.write_str("irreversible quantization step is outside Part 1 bounds")
            }
            Self::NonFiniteSample { index } => {
                write!(f, "irreversible transform sample {index} is not finite")
            }
            Self::InvalidWindow => f.write_str("bounded synthesis window is invalid"),
            Self::SizeOverflow => f.write_str("bounded synthesis storage size overflowed"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for TransformError {}

/// Apply an in-place two-dimensional reversible 5/3 forward transform.
///
/// Coefficients are stored with low-pass samples first along each transformed
/// axis. After the transform, the top-left region is LL, the top-right region is
/// HL, the bottom-left region is LH, and the bottom-right region is HH. The
/// scalar lifting path is deterministic and does not allocate.
pub fn forward_reversible_5_3(
    plane: &mut [i32],
    config: Reversible53Config,
    scratch: &mut [i32],
) -> Result<(), TransformError> {
    validate_config(plane, config, scratch)?;
    validate_samples_in_range(plane, config)?;

    let max_axis = max_usize(config.width, config.height);
    let (line, rest) = scratch.split_at_mut(max_axis);
    let (read, coeffs) = rest.split_at_mut(max_axis);
    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_forward_5_3_checked(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        )?;
    } else {
        for x in 0..config.width {
            copy_strided_column_to_line(plane, config.stride, x, &mut line[..config.height]);
            transform_line_forward(
                &mut line[..config.height],
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &mut read[..config.height],
                &mut coeffs[..config.height],
            )?;
            write_line_to_strided_column(plane, config.stride, x, &line[..config.height]);
        }
    }

    for y in 0..config.height {
        let start = y * config.stride;
        transform_line_forward(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut read[..config.width],
            &mut coeffs[..config.width],
        )?;
    }

    Ok(())
}

/// Apply an in-place reversible 5/3 forward transform for prevalidated bounded data.
///
/// This fast path preserves the same coefficient layout as
/// [`forward_reversible_5_3`] but skips per-lift overflow checks. Callers must
/// prove the configured profile cannot overflow `i32`; use the checked API for
/// untrusted or general-purpose transform input.
pub fn forward_reversible_5_3_bounded(
    plane: &mut [i32],
    config: Reversible53Config,
    scratch: &mut [i32],
) -> Result<(), TransformError> {
    #[cfg(feature = "classic-execution-diagnostics")]
    let validation = forward_diagnostics::Clock::start();
    validate_config(plane, config, scratch)?;
    validate_samples_in_range(plane, config)?;

    #[cfg(feature = "classic-execution-diagnostics")]
    validation.finish(|d| &mut d.validation_ns);

    let max_axis = max_usize(config.width, config.height);
    let (line, rest) = scratch.split_at_mut(max_axis);
    let (read, coeffs) = rest.split_at_mut(max_axis);
    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_forward_5_3_bounded(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        );
    } else {
        for x in 0..config.width {
            #[cfg(feature = "classic-execution-diagnostics")]
            let gather = forward_diagnostics::Clock::start();
            copy_strided_column_to_line(plane, config.stride, x, &mut read[..config.height]);
            #[cfg(feature = "classic-execution-diagnostics")]
            gather.finish(|d| &mut d.vertical_gather_ns);
            transform_line_forward_from_read_to_strided_bounded(
                config.height,
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &read[..config.height],
                &mut coeffs[..config.height],
                plane,
                config.stride,
                x,
            );
        }
    }

    for y in 0..config.height {
        let start = y * config.stride;
        transform_line_forward_bounded(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut coeffs[..config.width],
        );
    }

    Ok(())
}

/// Apply an in-place two-dimensional reversible 5/3 inverse transform.
///
/// The input coefficient layout must match [`forward_reversible_5_3`]. The
/// reconstructed samples are validated against the configured signedness and
/// precision range before the function returns.
pub fn inverse_reversible_5_3(
    plane: &mut [i32],
    config: Reversible53Config,
    scratch: &mut [i32],
) -> Result<(), TransformError> {
    validate_config(plane, config, scratch)?;

    let max_axis = max_usize(config.width, config.height);
    let (line, rest) = scratch.split_at_mut(max_axis);
    let (read, _coeffs) = rest.split_at_mut(max_axis);
    for y in 0..config.height {
        let start = y * config.stride;
        transform_line_inverse(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut read[..config.width],
        )?;
    }

    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_inverse_5_3_checked(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        )?;
    } else {
        for x in 0..config.width {
            copy_strided_column_to_line(plane, config.stride, x, &mut line[..config.height]);
            transform_line_inverse(
                &mut line[..config.height],
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &mut read[..config.height],
            )?;
            write_line_to_strided_column(plane, config.stride, x, &line[..config.height]);
        }
    }

    validate_samples_in_range(plane, config)?;
    Ok(())
}

/// Apply an in-place reversible 5/3 inverse transform for prevalidated bounded data.
///
/// This fast path preserves the checked API's coefficient layout but skips
/// per-lift overflow checks. Callers must prove the transform coefficients are
/// bounded enough that reconstruction cannot overflow `i32`.
pub fn inverse_reversible_5_3_bounded(
    plane: &mut [i32],
    config: Reversible53Config,
    scratch: &mut [i32],
) -> Result<(), TransformError> {
    inverse_reversible_5_3_bounded_with_stage_timings(plane, config, scratch, false).map(|_| ())
}

/// Profiled form of [`inverse_reversible_5_3_bounded`].
///
/// Timing is opt-in and leaves the non-profiled path free of clock reads.
#[cfg_attr(not(feature = "std"), allow(unused_mut, unused_variables))]
pub fn inverse_reversible_5_3_bounded_with_stage_timings(
    plane: &mut [i32],
    config: Reversible53Config,
    scratch: &mut [i32],
    collect_stage_timings: bool,
) -> Result<WindowSynthesisStageTimings, TransformError> {
    #[cfg(feature = "std")]
    let preparation_started = collect_stage_timings.then(std::time::Instant::now);
    validate_config(plane, config, scratch)?;

    let max_axis = max_usize(config.width, config.height);
    let (line, rest) = scratch.split_at_mut(max_axis);
    let (read, _coeffs) = rest.split_at_mut(max_axis);
    let mut timings = WindowSynthesisStageTimings::default();
    #[cfg(feature = "std")]
    if let Some(preparation_started) = preparation_started {
        timings.level_preparation_ns = preparation_started.elapsed().as_nanos();
    }
    #[cfg(feature = "std")]
    let horizontal_started = collect_stage_timings.then(std::time::Instant::now);
    for y in 0..config.height {
        let start = y * config.stride;
        transform_line_inverse_bounded(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut read[..config.width],
        );
    }
    #[cfg(feature = "std")]
    if let Some(horizontal_started) = horizontal_started {
        timings.horizontal_ns = horizontal_started.elapsed().as_nanos();
    }

    #[cfg(feature = "std")]
    let vertical_started = collect_stage_timings.then(std::time::Instant::now);
    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_inverse_5_3_bounded(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        );
    } else {
        for x in 0..config.width {
            copy_strided_column_to_line(plane, config.stride, x, &mut read[..config.height]);
            transform_line_inverse_from_read_bounded(
                config.height,
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &read[..config.height],
                &mut line[..config.height],
            );
            write_line_to_strided_column(plane, config.stride, x, &line[..config.height]);
        }
    }
    #[cfg(feature = "std")]
    if let Some(vertical_started) = vertical_started {
        timings.vertical_ns = vertical_started.elapsed().as_nanos();
    }

    validate_samples_in_range(plane, config)?;
    Ok(timings)
}

const IRREVERSIBLE_97_ALPHA: f32 = -1.586_134_3;
const IRREVERSIBLE_97_BETA: f32 = -0.052_980_118;
const IRREVERSIBLE_97_GAMMA: f32 = 0.882_911_1;
const IRREVERSIBLE_97_DELTA: f32 = 0.443_506_87;
const IRREVERSIBLE_97_K: f32 = 1.230_174_1;
const IRREVERSIBLE_97_INV_K: f32 = 0.812_893_1;

/// Floating-point working sample of the irreversible 9/7 lifting steps and
/// the irreversible component transform (Part 1 Table F.4 and equations
/// G-9 to G-14). `f32` keeps the established single-precision paths; `f64`
/// serves components whose precision exceeds what `f32` holds exactly.
trait IrreversibleSample:
    Copy
    + core::ops::Add<Output = Self>
    + core::ops::Sub<Output = Self>
    + core::ops::Mul<Output = Self>
    + core::ops::Neg<Output = Self>
    + core::ops::AddAssign
    + core::ops::MulAssign
{
    const ALPHA: Self;
    const BETA: Self;
    const GAMMA: Self;
    const DELTA: Self;
    const K: Self;
    const INV_K: Self;
    const RED_TO_Y: Self;
    const GREEN_TO_Y: Self;
    const BLUE_TO_Y: Self;
    const RED_TO_CB: Self;
    const GREEN_TO_CB: Self;
    const GREEN_TO_CR: Self;
    const BLUE_TO_CR: Self;
    const HALF: Self;
    const CR_TO_RED: Self;
    const CB_TO_GREEN: Self;
    const CR_TO_GREEN: Self;
    const CB_TO_BLUE: Self;

    fn finite(self) -> bool;
}

impl IrreversibleSample for f32 {
    const ALPHA: Self = IRREVERSIBLE_97_ALPHA;
    const BETA: Self = IRREVERSIBLE_97_BETA;
    const GAMMA: Self = IRREVERSIBLE_97_GAMMA;
    const DELTA: Self = IRREVERSIBLE_97_DELTA;
    const K: Self = IRREVERSIBLE_97_K;
    const INV_K: Self = IRREVERSIBLE_97_INV_K;
    const RED_TO_Y: Self = 0.299;
    const GREEN_TO_Y: Self = 0.587;
    const BLUE_TO_Y: Self = 0.114;
    const RED_TO_CB: Self = 0.168_75;
    const GREEN_TO_CB: Self = 0.331_26;
    const GREEN_TO_CR: Self = 0.418_69;
    const BLUE_TO_CR: Self = 0.081_31;
    const HALF: Self = 0.5;
    const CR_TO_RED: Self = 1.402;
    const CB_TO_GREEN: Self = 0.344_13;
    const CR_TO_GREEN: Self = 0.714_14;
    const CB_TO_BLUE: Self = 1.772;

    fn finite(self) -> bool {
        self.is_finite()
    }
}

/// The lifting parameters alpha, beta, gamma and delta of the irreversible 9-7
/// filter, and then its scaling parameter K (ISO/IEC 15444-1:2024 Table F.4, PDF
/// page 142).
pub const IRREVERSIBLE_9_7_LIFTING: [f64; 5] = [
    <f64 as IrreversibleSample>::ALPHA,
    <f64 as IrreversibleSample>::BETA,
    <f64 as IrreversibleSample>::GAMMA,
    <f64 as IrreversibleSample>::DELTA,
    <f64 as IrreversibleSample>::K,
];

impl IrreversibleSample for f64 {
    const ALPHA: Self = -1.586_134_342_059_924;
    const BETA: Self = -0.052_980_118_572_961;
    const GAMMA: Self = 0.882_911_075_530_934;
    const DELTA: Self = 0.443_506_852_043_971;
    const K: Self = 1.230_174_104_914_001;
    const INV_K: Self = 1.0 / 1.230_174_104_914_001;
    const RED_TO_Y: Self = 0.299;
    const GREEN_TO_Y: Self = 0.587;
    const BLUE_TO_Y: Self = 0.114;
    const RED_TO_CB: Self = 0.168_75;
    const GREEN_TO_CB: Self = 0.331_26;
    const GREEN_TO_CR: Self = 0.418_69;
    const BLUE_TO_CR: Self = 0.081_31;
    const HALF: Self = 0.5;
    const CR_TO_RED: Self = 1.402;
    const CB_TO_GREEN: Self = 0.344_13;
    const CR_TO_GREEN: Self = 0.714_14;
    const CB_TO_BLUE: Self = 1.772;

    fn finite(self) -> bool {
        self.is_finite()
    }
}

/// Apply an allocation-free in-place two-dimensional forward irreversible 9/7
/// transform to level-shifted `f32` samples.
///
/// Coefficients are stored low-pass first along each transformed axis. Callers
/// apply one level at a time from the full tile-component towards its lowest
/// resolution.
pub fn forward_irreversible_9_7(
    plane: &mut [f32],
    config: Irreversible97Config,
    scratch: &mut [f32],
) -> Result<(), TransformError> {
    forward_irreversible_9_7_generic(plane, config, scratch)
}

/// Apply [`forward_irreversible_9_7`] to `f64` samples.
///
/// Every sample of up to 38 bits is exact in `f64`, so coefficients keep the
/// precision that quantisation of deep components needs.
pub fn forward_irreversible_9_7_f64(
    plane: &mut [f64],
    config: Irreversible97Config,
    scratch: &mut [f64],
) -> Result<(), TransformError> {
    forward_irreversible_9_7_generic(plane, config, scratch)
}

fn forward_irreversible_9_7_generic<T: IrreversibleSample>(
    plane: &mut [T],
    config: Irreversible97Config,
    scratch: &mut [T],
) -> Result<(), TransformError> {
    validate_irreversible_config(plane, config, scratch)?;
    let max_axis = max_usize(config.width, config.height);
    let (line, work) = scratch.split_at_mut(max_axis);

    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_forward_9_7(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        );
    } else {
        for x in 0..config.width {
            copy_strided_f32_column_to_line(plane, config.stride, x, &mut line[..config.height]);
            forward_irreversible_9_7_line(
                &mut line[..config.height],
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &mut work[..config.height],
            );
            write_f32_line_to_strided_column(plane, config.stride, x, &line[..config.height]);
        }
    }

    for y in 0..config.height {
        let start = y * config.stride;
        forward_irreversible_9_7_line(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut work[..config.width],
        );
    }

    validate_finite_irreversible_samples(plane, config)
}

/// Apply an allocation-free in-place two-dimensional inverse irreversible 9/7
/// transform to dequantized `f32` coefficients.
///
/// Coefficients use the same low-first rectangular subband layout as the
/// reversible transform. Horizontal reconstruction precedes vertical
/// reconstruction, matching JPEG 2000 synthesis order. Callers apply one
/// level at a time from the lowest retained resolution upward.
pub fn inverse_irreversible_9_7(
    plane: &mut [f32],
    config: Irreversible97Config,
    scratch: &mut [f32],
) -> Result<(), TransformError> {
    inverse_irreversible_9_7_with_stage_timings(plane, config, scratch, false).map(|_| ())
}

/// Profiled form of [`inverse_irreversible_9_7`].
///
/// Timing is opt-in and leaves the non-profiled path free of clock reads.
/// When horizontal synthesis writes directly to the interleaved rows, the
/// horizontal time includes row placement. The vertical time then covers
/// the remaining lifting work including any checks fused with the stores.
#[cfg_attr(not(feature = "std"), allow(unused_mut, unused_variables))]
pub fn inverse_irreversible_9_7_with_stage_timings(
    plane: &mut [f32],
    config: Irreversible97Config,
    scratch: &mut [f32],
    collect_stage_timings: bool,
) -> Result<WindowSynthesisStageTimings, TransformError> {
    #[cfg(feature = "std")]
    let preparation_started = collect_stage_timings.then(std::time::Instant::now);
    validate_irreversible_config(plane, config, scratch)?;
    let max_axis = max_usize(config.width, config.height);
    let (line, work) = scratch.split_at_mut(max_axis);
    let mut timings = WindowSynthesisStageTimings::default();
    #[cfg(feature = "std")]
    if let Some(preparation_started) = preparation_started {
        timings.level_preparation_ns = preparation_started.elapsed().as_nanos();
    }

    #[cfg(feature = "std")]
    let horizontal_started = collect_stage_timings.then(std::time::Instant::now);
    #[cfg(all(feature = "simd", target_arch = "x86_64"))]
    if let Some(kernel) = synthesis::select(
        config.width,
        config.height,
        config.stride,
        config.edges.horizontal_first,
        config.edges.vertical_first,
    ) {
        let finite = synthesis::run(
            kernel,
            plane,
            line,
            config,
            &mut timings,
            horizontal_started,
        )?;
        if !finite {
            // Recover the first failing sample in the usual row-major order.
            validate_finite_irreversible_samples(plane, config)?;
        }
        return Ok(timings);
    }
    for y in 0..config.height {
        let start = y * config.stride;
        inverse_irreversible_9_7_line(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut work[..config.width],
        );
    }
    #[cfg(feature = "std")]
    if let Some(horizontal_started) = horizontal_started {
        timings.horizontal_ns = horizontal_started.elapsed().as_nanos();
    }

    #[cfg(feature = "std")]
    let vertical_started = collect_stage_timings.then(std::time::Instant::now);
    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_inverse_9_7(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        );
    } else {
        for x in 0..config.width {
            copy_strided_f32_column_to_line(plane, config.stride, x, &mut line[..config.height]);
            inverse_irreversible_9_7_line(
                &mut line[..config.height],
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &mut work[..config.height],
            );
            write_f32_line_to_strided_column(plane, config.stride, x, &line[..config.height]);
        }
    }
    #[cfg(feature = "std")]
    if let Some(vertical_started) = vertical_started {
        timings.vertical_ns = vertical_started.elapsed().as_nanos();
    }

    validate_finite_irreversible_samples(plane, config)?;
    Ok(timings)
}

/// Apply the inverse JPEG 2000 irreversible component transform in place.
///
/// Inputs are `Y`, `Cb`, and `Cr` transform-component planes. They are replaced
/// by level-shifted `R`, `G`, and `B` planes. Rounding and clamping belong at
/// the sample-output boundary.
pub fn inverse_irreversible_color_transform(
    y_plane: &mut [f32],
    cb_plane: &mut [f32],
    cr_plane: &mut [f32],
) -> Result<(), TransformError> {
    inverse_irreversible_color_transform_generic(y_plane, cb_plane, cr_plane)
}

/// Apply the inverse irreversible 9/7 transform of [`inverse_irreversible_9_7`]
/// to dequantized `f64` coefficients.
///
/// The layout, edge handling and synthesis order are those of the `f32`
/// form. The wider significand keeps reconstruction of components above
/// 24 bits of precision within rounding of the exact lifting result.
pub fn inverse_irreversible_9_7_f64(
    plane: &mut [f64],
    config: Irreversible97Config,
    scratch: &mut [f64],
) -> Result<(), TransformError> {
    validate_irreversible_config(plane, config, scratch)?;
    let max_axis = max_usize(config.width, config.height);
    let (line, work) = scratch.split_at_mut(max_axis);
    for y in 0..config.height {
        let start = y * config.stride;
        inverse_irreversible_9_7_line(
            &mut plane[start..start + config.width],
            config.edges.horizontal_low_samples,
            config.edges.horizontal_first,
            &mut work[..config.width],
        );
    }
    if config.height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT {
        vertical_inverse_9_7(
            plane,
            config.width,
            config.height,
            config.stride,
            config.edges.vertical_low_samples,
            config.edges.vertical_first,
            &mut line[..config.width],
        );
    } else {
        for x in 0..config.width {
            copy_strided_f32_column_to_line(plane, config.stride, x, &mut line[..config.height]);
            inverse_irreversible_9_7_line(
                &mut line[..config.height],
                config.edges.vertical_low_samples,
                config.edges.vertical_first,
                &mut work[..config.height],
            );
            write_f32_line_to_strided_column(plane, config.stride, x, &line[..config.height]);
        }
    }
    validate_finite_irreversible_samples(plane, config)
}

/// Apply one complete row or column of [`forward_reversible_5_3`] in place.
///
/// The first sample lies in band `first`. The result has low-pass
/// coefficients first. The caller supplies two scratch lines and samples
/// in the signed 32-bit range. Every lifting step checks for overflow.
pub fn forward_reversible_5_3_line(
    line: &mut [i32],
    first: TransformBand,
    scratch: &mut [i32],
) -> Result<(), TransformError> {
    let len = line.len();
    if len == 0 {
        return Err(TransformError::EmptyPlane);
    }
    let required = len.checked_mul(2).ok_or(TransformError::SizeOverflow)?;
    if scratch.len() < required {
        return Err(TransformError::ScratchTooSmall {
            required,
            actual: scratch.len(),
        });
    }
    let (read, coeffs) = scratch.split_at_mut(len);
    transform_line_forward(line, low_sample_count(len, first), first, read, coeffs)
}

/// Apply one complete row or column of [`forward_irreversible_9_7_f64`]
/// in place, with its first sample in band `first` and one scratch line.
pub fn forward_irreversible_9_7_f64_line(
    line: &mut [f64],
    first: TransformBand,
    scratch: &mut [f64],
) -> Result<(), TransformError> {
    let low = low_sample_count(line.len(), first);
    validate_line(line.len(), low, first, scratch.len())?;
    let check = |values: &[f64]| match values.iter().position(|v| !v.is_finite()) {
        None => Ok(()),
        Some(index) => Err(TransformError::NonFiniteSample { index }),
    };
    check(line)?;
    forward_irreversible_9_7_line(line, low, first, scratch);
    check(line)
}

/// Apply one line of [`inverse_reversible_5_3`] in place.
///
/// `line` holds one row or column of a level in the layout that function
/// reads, its `low_samples` low-pass coefficients first, and its first
/// sample lies in band `first`; `read` is scratch of at least `line.len()`
/// samples. The plane form applies the same arithmetic across rows with
/// its horizontal edges, then down columns with its vertical edges.
/// Each line's result depends on that line alone. Doing the same in any
/// order of rows, and then of columns, therefore gives the same samples and
/// fails exactly where it fails, so callers may share one level's lines
/// among threads. The arithmetic is checked: a line whose synthesis leaves
/// `i32` returns the error that function returns. That function's final
/// sample-range check is the caller's to make.
pub fn inverse_reversible_5_3_line(
    line: &mut [i32],
    low_samples: usize,
    first: TransformBand,
    read: &mut [i32],
) -> Result<(), TransformError> {
    validate_line(line.len(), low_samples, first, read.len())?;
    transform_line_inverse(line, low_samples, first, read)
}

/// [`inverse_reversible_5_3_line`] for prevalidated bounded data.
///
/// As [`inverse_reversible_5_3_bounded`] is to [`inverse_reversible_5_3`]:
/// the lifting arithmetic is not checked, so callers must prove that no value
/// of the level's synthesis, and no sum of two neighbours with its rounding
/// term, leaves `i32`. The samples then equal the checked form's.
pub fn inverse_reversible_5_3_line_bounded(
    line: &mut [i32],
    low_samples: usize,
    first: TransformBand,
    read: &mut [i32],
) -> Result<(), TransformError> {
    validate_line(line.len(), low_samples, first, read.len())?;
    transform_line_inverse_bounded(line, low_samples, first, read);
    Ok(())
}

/// Apply one line of [`inverse_irreversible_9_7`] in place.
///
/// As [`inverse_reversible_5_3_line`] is to [`inverse_reversible_5_3`],
/// with `work` as the scratch. That function also requires every sample of
/// the level to be finite before and after its synthesis; those checks are
/// the caller's to make.
pub fn inverse_irreversible_9_7_f32_line(
    line: &mut [f32],
    low_samples: usize,
    first: TransformBand,
    work: &mut [f32],
) -> Result<(), TransformError> {
    validate_line(line.len(), low_samples, first, work.len())?;
    inverse_irreversible_9_7_line(line, low_samples, first, work);
    Ok(())
}

/// Apply one line of [`inverse_irreversible_9_7_f64`] in place, as
/// [`inverse_irreversible_9_7_f32_line`] does for the `f32` form.
pub fn inverse_irreversible_9_7_f64_line(
    line: &mut [f64],
    low_samples: usize,
    first: TransformBand,
    work: &mut [f64],
) -> Result<(), TransformError> {
    validate_line(line.len(), low_samples, first, work.len())?;
    inverse_irreversible_9_7_line(line, low_samples, first, work);
    Ok(())
}

/// Check one line's length, edges and scratch as the plane forms check
/// those of every row and column.
fn validate_line(
    len: usize,
    low_samples: usize,
    first: TransformBand,
    scratch_len: usize,
) -> Result<(), TransformError> {
    if len == 0 {
        return Err(TransformError::EmptyPlane);
    }
    validate_axis_edges(len, low_samples, first)?;
    if scratch_len < len {
        return Err(TransformError::ScratchTooSmall {
            required: len,
            actual: scratch_len,
        });
    }
    Ok(())
}

/// Apply the inverse irreversible component transform of
/// [`inverse_irreversible_color_transform`] to `f64` planes.
pub fn inverse_irreversible_color_transform_f64(
    y_plane: &mut [f64],
    cb_plane: &mut [f64],
    cr_plane: &mut [f64],
) -> Result<(), TransformError> {
    inverse_irreversible_color_transform_generic(y_plane, cb_plane, cr_plane)
}

fn inverse_irreversible_color_transform_generic<T: IrreversibleSample>(
    y_plane: &mut [T],
    cb_plane: &mut [T],
    cr_plane: &mut [T],
) -> Result<(), TransformError> {
    if y_plane.len() != cb_plane.len() || y_plane.len() != cr_plane.len() {
        return Err(TransformError::ComponentLengthMismatch);
    }
    for index in 0..y_plane.len() {
        let y = y_plane[index];
        let cb = cb_plane[index];
        let cr = cr_plane[index];
        let red = y + T::CR_TO_RED * cr;
        let green = y - T::CB_TO_GREEN * cb - T::CR_TO_GREEN * cr;
        let blue = y + T::CB_TO_BLUE * cb;
        if !red.finite() || !green.finite() || !blue.finite() {
            return Err(TransformError::NonFiniteSample { index });
        }
        y_plane[index] = red;
        cb_plane[index] = green;
        cr_plane[index] = blue;
    }
    Ok(())
}

/// Apply the forward JPEG 2000 irreversible component transform in place.
///
/// Inputs are level-shifted `R`, `G`, and `B` planes. They are replaced by
/// `Y`, `Cb`, and `Cr` transform-component planes.
pub fn forward_irreversible_color_transform(
    r_plane: &mut [f32],
    g_plane: &mut [f32],
    b_plane: &mut [f32],
) -> Result<(), TransformError> {
    forward_irreversible_color_transform_generic(r_plane, g_plane, b_plane)
}

/// Apply [`forward_irreversible_color_transform`] to `f64` planes.
pub fn forward_irreversible_color_transform_f64(
    r_plane: &mut [f64],
    g_plane: &mut [f64],
    b_plane: &mut [f64],
) -> Result<(), TransformError> {
    forward_irreversible_color_transform_generic(r_plane, g_plane, b_plane)
}

fn forward_irreversible_color_transform_generic<T: IrreversibleSample>(
    r_plane: &mut [T],
    g_plane: &mut [T],
    b_plane: &mut [T],
) -> Result<(), TransformError> {
    if r_plane.len() != g_plane.len() || r_plane.len() != b_plane.len() {
        return Err(TransformError::ComponentLengthMismatch);
    }
    for index in 0..r_plane.len() {
        let red = r_plane[index];
        let green = g_plane[index];
        let blue = b_plane[index];
        let y = T::RED_TO_Y * red + T::GREEN_TO_Y * green + T::BLUE_TO_Y * blue;
        let cb = -T::RED_TO_CB * red - T::GREEN_TO_CB * green + T::HALF * blue;
        let cr = T::HALF * red - T::GREEN_TO_CR * green - T::BLUE_TO_CR * blue;
        if !y.finite() || !cb.finite() || !cr.finite() {
            return Err(TransformError::NonFiniteSample { index });
        }
        r_plane[index] = y;
        g_plane[index] = cb;
        b_plane[index] = cr;
    }
    Ok(())
}

fn validate_irreversible_config<T: IrreversibleSample>(
    plane: &[T],
    config: Irreversible97Config,
    scratch: &[T],
) -> Result<(), TransformError> {
    if config.width == 0 || config.height == 0 {
        return Err(TransformError::EmptyPlane);
    }
    if config.stride < config.width {
        return Err(TransformError::StrideTooSmall);
    }
    let required_len = (config.height - 1)
        .checked_mul(config.stride)
        .and_then(|offset| offset.checked_add(config.width))
        .ok_or(TransformError::PlaneTooSmall)?;
    if plane.len() < required_len {
        return Err(TransformError::PlaneTooSmall);
    }
    if scratch.len() < config.scratch_len() {
        return Err(TransformError::ScratchTooSmall {
            required: config.scratch_len(),
            actual: scratch.len(),
        });
    }
    validate_axis_edges(
        config.width,
        config.edges.horizontal_low_samples,
        config.edges.horizontal_first,
    )?;
    validate_axis_edges(
        config.height,
        config.edges.vertical_low_samples,
        config.edges.vertical_first,
    )?;
    validate_finite_irreversible_samples(plane, config)
}

fn validate_finite_irreversible_samples<T: IrreversibleSample>(
    plane: &[T],
    config: Irreversible97Config,
) -> Result<(), TransformError> {
    for y in 0..config.height {
        let start = y * config.stride;
        let row = &plane[start..start + config.width];
        // Avoid short-circuiting so the compiler can vectorise the reduction.
        // Only a failing row needs an ordered search for the first bad sample.
        if row.iter().fold(true, |valid, v| valid & v.finite()) {
            continue;
        }
        if let Some(x) = row.iter().position(|v| !v.finite()) {
            return Err(TransformError::NonFiniteSample { index: start + x });
        }
    }
    Ok(())
}

fn inverse_irreversible_9_7_line<T: IrreversibleSample>(
    line: &mut [T],
    low_samples: usize,
    first: TransformBand,
    work: &mut [T],
) {
    if line.len() <= 1 {
        return;
    }
    work[..line.len()].copy_from_slice(line);
    inverse_irreversible_9_7_line_from_read(&mut work[..line.len()], line, low_samples, first);
}

fn forward_irreversible_9_7_line<T: IrreversibleSample>(
    line: &mut [T],
    low_samples: usize,
    first: TransformBand,
    work: &mut [T],
) {
    if line.len() <= 1 {
        return;
    }
    let high_samples = line.len() - low_samples;
    for index in 0..low_samples {
        work[index] = match first {
            TransformBand::Low => line[2 * index],
            TransformBand::High => line[2 * index + 1],
        };
    }
    for index in 0..high_samples {
        work[low_samples + index] = match first {
            TransformBand::Low => line[2 * index + 1],
            TransformBand::High => line[2 * index],
        };
    }
    let (low, high) = work[..line.len()].split_at_mut(low_samples);
    update_irreversible_high(low, high, first, T::ALPHA);
    update_irreversible_low(low, high, first, T::BETA);
    update_irreversible_high(low, high, first, T::GAMMA);
    update_irreversible_low(low, high, first, T::DELTA);
    for value in low.iter_mut() {
        *value *= T::INV_K;
    }
    for value in high.iter_mut() {
        *value *= T::K;
    }
    line.copy_from_slice(&work[..line.len()]);
}

fn inverse_irreversible_9_7_line_from_read<T: IrreversibleSample>(
    read: &mut [T],
    line: &mut [T],
    low_samples: usize,
    first: TransformBand,
) {
    if line.len() <= 1 {
        if let (Some(output), Some(input)) = (line.first_mut(), read.first()) {
            *output = *input;
        }
        return;
    }
    let (low, high) = read[..line.len()].split_at_mut(low_samples);
    for value in low.iter_mut() {
        *value *= T::K;
    }
    for value in high.iter_mut() {
        *value *= T::INV_K;
    }
    let low_first = first == TransformBand::Low;
    inverse_lift_9_7(low, high, low_first, -T::DELTA);
    inverse_lift_9_7(high, low, !low_first, -T::GAMMA);
    inverse_lift_9_7(low, high, low_first, -T::BETA);
    inverse_lift_9_7(high, low, !low_first, -T::ALPHA);

    let (leading, following) = if low_first { (low, high) } else { (high, low) };
    let (pairs, tail) = line.as_chunks_mut::<2>();
    for ((pair, &left), &right) in pairs.iter_mut().zip(leading.iter()).zip(following.iter()) {
        *pair = [left, right];
    }
    if leading.len() > following.len() {
        tail.copy_from_slice(&leading[following.len()..]);
    }
}

// Only the band at the start of the line needs its first neighbour repeated.
// After that, each adjacent pair in the other band brackets one interior
// sample. Keeping both reflected edges out of this loop lets it vectorise.
fn inverse_lift_9_7<T: IrreversibleSample>(
    samples: &mut [T],
    neighbours: &[T],
    starts_line: bool,
    factor: T,
) {
    if samples.is_empty() || neighbours.is_empty() {
        return;
    }
    let samples = if starts_line {
        samples[0] += factor * (neighbours[0] + neighbours[0]);
        &mut samples[1..]
    } else {
        samples
    };
    for (dst, &[left, right]) in samples.iter_mut().zip(neighbours.array_windows()) {
        *dst += factor * (left + right);
    }
    let last = neighbours.len() - 1;
    if let Some(dst) = samples.get_mut(last) {
        *dst += factor * (neighbours[last] + neighbours[last]);
    }
}

fn update_irreversible_low<T: IrreversibleSample>(
    low: &mut [T],
    high: &[T],
    first: TransformBand,
    factor: T,
) {
    if high.is_empty() {
        return;
    }
    let last_high = high.len() - 1;
    for index in 0..low.len() {
        let (left, right) = match first {
            TransformBand::Low => (
                high[if index == 0 { 0 } else { index - 1 }],
                high[index.min(last_high)],
            ),
            TransformBand::High => (high[index.min(last_high)], high[(index + 1).min(last_high)]),
        };
        low[index] += factor * (left + right);
    }
}

fn update_irreversible_high<T: IrreversibleSample>(
    low: &[T],
    high: &mut [T],
    first: TransformBand,
    factor: T,
) {
    if low.is_empty() {
        return;
    }
    let last_low = low.len() - 1;
    for index in 0..high.len() {
        let (left, right) = match first {
            TransformBand::Low => (low[index.min(last_low)], low[(index + 1).min(last_low)]),
            TransformBand::High => (
                low[if index == 0 { 0 } else { index - 1 }],
                low[index.min(last_low)],
            ),
        };
        high[index] += factor * (left + right);
    }
}

/// Maximum plane height handled by the zero-allocation row-major vertical
/// DWT path using a 4 KiB stack visited bitset.
const MAX_ROW_MAJOR_VERTICAL_HEIGHT: usize = 512 * 64;

#[inline]
const fn low_neighbor_rows(low: usize, high_h: usize, first: TransformBand) -> (usize, usize) {
    let last_high = high_h - 1;
    match first {
        TransformBand::Low => (
            low.saturating_sub(1),
            if low < last_high { low } else { last_high },
        ),
        TransformBand::High => (
            if low < last_high { low } else { last_high },
            if low + 1 < last_high {
                low + 1
            } else {
                last_high
            },
        ),
    }
}

#[inline]
const fn high_neighbor_rows(high: usize, low_h: usize, first: TransformBand) -> (usize, usize) {
    let last_low = low_h - 1;
    match first {
        TransformBand::Low => (
            if high < last_low { high } else { last_low },
            if high + 1 < last_low {
                high + 1
            } else {
                last_low
            },
        ),
        TransformBand::High => (
            high.saturating_sub(1),
            if high < last_low { high } else { last_low },
        ),
    }
}

#[inline]
const fn interleaved_source_row(dst: usize, low_h: usize, first: TransformBand) -> usize {
    match first {
        TransformBand::Low => {
            if dst & 1 == 0 {
                dst >> 1
            } else {
                low_h + (dst >> 1)
            }
        }
        TransformBand::High => {
            if dst & 1 == 0 {
                low_h + (dst >> 1)
            } else {
                dst >> 1
            }
        }
    }
}

#[inline]
const fn separated_source_row(dst: usize, low_h: usize, first: TransformBand) -> usize {
    if dst < low_h {
        match first {
            TransformBand::Low => 2 * dst,
            TransformBand::High => 2 * dst + 1,
        }
    } else {
        let high = dst - low_h;
        match first {
            TransformBand::Low => 2 * high + 1,
            TransformBand::High => 2 * high,
        }
    }
}

#[inline]
fn row_pair<T>(
    plane: &mut [T],
    stride: usize,
    width: usize,
    src_row: usize,
    dst_row: usize,
) -> (&[T], &mut [T]) {
    debug_assert_ne!(src_row, dst_row);
    if src_row < dst_row {
        let (before, after) = plane.split_at_mut(dst_row * stride);
        (
            &before[src_row * stride..src_row * stride + width],
            &mut after[..width],
        )
    } else {
        let (before, after) = plane.split_at_mut(src_row * stride);
        (
            &after[..width],
            &mut before[dst_row * stride..dst_row * stride + width],
        )
    }
}

/// Visit every destination once, saving the row at the start of each cycle
/// before overwriting it. Plain copies can skip cycles of length one.
fn map_rows_in_place<T: Copy, const COPY_ONLY: bool>(
    plane: &mut [T],
    height: usize,
    stride: usize,
    temp_row: &mut [T],
    src_of: impl Fn(usize) -> usize,
    mut map: impl FnMut(&[T], &mut [T]) -> Option<()>,
) -> Option<()> {
    debug_assert!(height <= MAX_ROW_MAJOR_VERTICAL_HEIGHT);
    let width = temp_row.len();
    let mut visited = [0_u64; 512];
    for start in 0..height {
        if (visited[start >> 6] & (1_u64 << (start & 63))) != 0 {
            continue;
        }
        visited[start >> 6] |= 1_u64 << (start & 63);
        let first_src = src_of(start);
        if COPY_ONLY && first_src == start {
            continue;
        }
        temp_row.copy_from_slice(&plane[start * stride..start * stride + width]);
        let mut dst = start;
        let mut src = first_src;
        while src != start {
            visited[src >> 6] |= 1_u64 << (src & 63);
            let (input, output) = row_pair(plane, stride, width, src, dst);
            map(input, output)?;
            dst = src;
            src = src_of(dst);
        }
        map(temp_row, &mut plane[dst * stride..dst * stride + width])?;
    }
    Some(())
}

fn permute_rows_in_place<T: Copy>(
    plane: &mut [T],
    width: usize,
    height: usize,
    stride: usize,
    temp_row: &mut [T],
    src_of: impl Fn(usize) -> usize,
) {
    map_rows_in_place::<_, true>(
        plane,
        height,
        stride,
        &mut temp_row[..width],
        src_of,
        |src, dst| {
            dst.copy_from_slice(src);
            Some(())
        },
    )
    .expect("copying equal length rows is infallible");
}

fn vertical_forward_5_3_checked(
    plane: &mut [i32],
    width: usize,
    height: usize,
    stride: usize,
    low_h: usize,
    first: TransformBand,
    temp_row: &mut [i32],
) -> Result<(), TransformError> {
    if height <= 1 {
        return Ok(());
    }
    let high_h = height - low_h;
    permute_rows_in_place(plane, width, height, stride, temp_row, |dst| {
        separated_source_row(dst, low_h, first)
    });
    let (low_region, high_region) = plane.split_at_mut(low_h * stride);
    for high in 0..high_h {
        let (left_idx, right_idx) = high_neighbor_rows(high, low_h, first);
        let left_row = &low_region[left_idx * stride..left_idx * stride + width];
        let right_row = &low_region[right_idx * stride..right_idx * stride + width];
        let high_row = &mut high_region[high * stride..high * stride + width];
        for ((dst, &left), &right) in high_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst
                .checked_sub(floor_div2_sum(left, right)?)
                .ok_or(TransformError::ArithmeticOverflow)?;
        }
    }
    for low in 0..low_h {
        let (left_idx, right_idx) = low_neighbor_rows(low, high_h, first);
        let left_row = &high_region[left_idx * stride..left_idx * stride + width];
        let right_row = &high_region[right_idx * stride..right_idx * stride + width];
        let low_row = &mut low_region[low * stride..low * stride + width];
        for ((dst, &left), &right) in low_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst
                .checked_add(floor_div4_sum_plus_two(left, right)?)
                .ok_or(TransformError::ArithmeticOverflow)?;
        }
    }
    Ok(())
}

fn vertical_forward_5_3_bounded(
    plane: &mut [i32],
    width: usize,
    height: usize,
    stride: usize,
    low_h: usize,
    first: TransformBand,
    temp_row: &mut [i32],
) {
    if height <= 1 {
        return;
    }
    let high_h = height - low_h;
    #[cfg(feature = "classic-execution-diagnostics")]
    let gather = forward_diagnostics::Clock::start();
    permute_rows_in_place(plane, width, height, stride, temp_row, |dst| {
        separated_source_row(dst, low_h, first)
    });
    #[cfg(feature = "classic-execution-diagnostics")]
    gather.finish(|d| &mut d.vertical_gather_ns);

    #[cfg(feature = "classic-execution-diagnostics")]
    let lifting = forward_diagnostics::Clock::start();
    let (low_region, high_region) = plane.split_at_mut(low_h * stride);
    for high in 0..high_h {
        let (left_idx, right_idx) = high_neighbor_rows(high, low_h, first);
        let left_row = &low_region[left_idx * stride..left_idx * stride + width];
        let right_row = &low_region[right_idx * stride..right_idx * stride + width];
        let high_row = &mut high_region[high * stride..high * stride + width];
        for ((dst, &left), &right) in high_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst.wrapping_sub(floor_div2_sum_bounded(left, right));
        }
    }
    for low in 0..low_h {
        let (left_idx, right_idx) = low_neighbor_rows(low, high_h, first);
        let left_row = &high_region[left_idx * stride..left_idx * stride + width];
        let right_row = &high_region[right_idx * stride..right_idx * stride + width];
        let low_row = &mut low_region[low * stride..low * stride + width];
        for ((dst, &left), &right) in low_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst.wrapping_add(floor_div4_sum_plus_two_bounded(left, right));
        }
    }
    #[cfg(feature = "classic-execution-diagnostics")]
    lifting.finish(|d| &mut d.vertical_lifting_ns);
}

fn vertical_inverse_5_3_checked(
    plane: &mut [i32],
    width: usize,
    height: usize,
    stride: usize,
    low_h: usize,
    first: TransformBand,
    temp_row: &mut [i32],
) -> Result<(), TransformError> {
    if height <= 1 {
        return Ok(());
    }
    let high_h = height - low_h;
    let (low_region, high_region) = plane.split_at_mut(low_h * stride);
    for low in 0..low_h {
        let (left_idx, right_idx) = low_neighbor_rows(low, high_h, first);
        let left_row = &high_region[left_idx * stride..left_idx * stride + width];
        let right_row = &high_region[right_idx * stride..right_idx * stride + width];
        let low_row = &mut low_region[low * stride..low * stride + width];
        for ((dst, &left), &right) in low_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst
                .checked_sub(floor_div4_sum_plus_two(left, right)?)
                .ok_or(TransformError::ArithmeticOverflow)?;
        }
    }
    for high in 0..high_h {
        let (left_idx, right_idx) = high_neighbor_rows(high, low_h, first);
        let left_row = &low_region[left_idx * stride..left_idx * stride + width];
        let right_row = &low_region[right_idx * stride..right_idx * stride + width];
        let high_row = &mut high_region[high * stride..high * stride + width];
        for ((dst, &left), &right) in high_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst
                .checked_add(floor_div2_sum(left, right)?)
                .ok_or(TransformError::ArithmeticOverflow)?;
        }
    }
    permute_rows_in_place(plane, width, height, stride, temp_row, |dst| {
        interleaved_source_row(dst, low_h, first)
    });
    Ok(())
}

fn vertical_inverse_5_3_bounded(
    plane: &mut [i32],
    width: usize,
    height: usize,
    stride: usize,
    low_h: usize,
    first: TransformBand,
    temp_row: &mut [i32],
) {
    if height <= 1 {
        return;
    }
    let high_h = height - low_h;
    let (low_region, high_region) = plane.split_at_mut(low_h * stride);
    for low in 0..low_h {
        let (left_idx, right_idx) = low_neighbor_rows(low, high_h, first);
        let left_row = &high_region[left_idx * stride..left_idx * stride + width];
        let right_row = &high_region[right_idx * stride..right_idx * stride + width];
        let low_row = &mut low_region[low * stride..low * stride + width];
        for ((dst, &left), &right) in low_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst.wrapping_sub(floor_div4_sum_plus_two_bounded(left, right));
        }
    }
    for high in 0..high_h {
        let (left_idx, right_idx) = high_neighbor_rows(high, low_h, first);
        let left_row = &low_region[left_idx * stride..left_idx * stride + width];
        let right_row = &low_region[right_idx * stride..right_idx * stride + width];
        let high_row = &mut high_region[high * stride..high * stride + width];
        for ((dst, &left), &right) in high_row.iter_mut().zip(left_row).zip(right_row) {
            *dst = dst.wrapping_add(floor_div2_sum_bounded(left, right));
        }
    }
    permute_rows_in_place(plane, width, height, stride, temp_row, |dst| {
        interleaved_source_row(dst, low_h, first)
    });
}

#[allow(clippy::too_many_arguments)]
fn vertical_update_irreversible_low<T: IrreversibleSample>(
    low_region: &mut [T],
    high_region: &[T],
    width: usize,
    stride: usize,
    low_h: usize,
    high_h: usize,
    first: TransformBand,
    factor: T,
) {
    if high_h == 0 {
        return;
    }
    for low in 0..low_h {
        let (left_idx, right_idx) = low_neighbor_rows(low, high_h, first);
        let left_row = &high_region[left_idx * stride..left_idx * stride + width];
        let right_row = &high_region[right_idx * stride..right_idx * stride + width];
        let low_row = &mut low_region[low * stride..low * stride + width];
        for ((dst, &left), &right) in low_row.iter_mut().zip(left_row).zip(right_row) {
            *dst += factor * (left + right);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn vertical_update_irreversible_high<T: IrreversibleSample>(
    low_region: &[T],
    high_region: &mut [T],
    width: usize,
    stride: usize,
    low_h: usize,
    high_h: usize,
    first: TransformBand,
    factor: T,
) {
    if low_h == 0 {
        return;
    }
    for high in 0..high_h {
        let (left_idx, right_idx) = high_neighbor_rows(high, low_h, first);
        let left_row = &low_region[left_idx * stride..left_idx * stride + width];
        let right_row = &low_region[right_idx * stride..right_idx * stride + width];
        let high_row = &mut high_region[high * stride..high * stride + width];
        for ((dst, &left), &right) in high_row.iter_mut().zip(left_row).zip(right_row) {
            *dst += factor * (left + right);
        }
    }
}

fn vertical_forward_9_7<T: IrreversibleSample>(
    plane: &mut [T],
    width: usize,
    height: usize,
    stride: usize,
    low_h: usize,
    first: TransformBand,
    temp_row: &mut [T],
) {
    if height <= 1 {
        return;
    }
    let high_h = height - low_h;
    permute_rows_in_place(plane, width, height, stride, temp_row, |dst| {
        separated_source_row(dst, low_h, first)
    });
    let (low_region, high_region) = plane.split_at_mut(low_h * stride);
    vertical_update_irreversible_high(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        T::ALPHA,
    );
    vertical_update_irreversible_low(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        T::BETA,
    );
    vertical_update_irreversible_high(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        T::GAMMA,
    );
    vertical_update_irreversible_low(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        T::DELTA,
    );
    for low in 0..low_h {
        for value in &mut low_region[low * stride..low * stride + width] {
            *value *= T::INV_K;
        }
    }
    for high in 0..high_h {
        for value in &mut high_region[high * stride..high * stride + width] {
            *value *= T::K;
        }
    }
}

fn vertical_inverse_9_7<T: IrreversibleSample>(
    plane: &mut [T],
    width: usize,
    height: usize,
    stride: usize,
    low_h: usize,
    first: TransformBand,
    temp_row: &mut [T],
) {
    if height <= 1 {
        return;
    }
    let high_h = height - low_h;
    let (low_region, high_region) = plane.split_at_mut(low_h * stride);
    for low in 0..low_h {
        for value in &mut low_region[low * stride..low * stride + width] {
            *value *= T::K;
        }
    }
    for high in 0..high_h {
        for value in &mut high_region[high * stride..high * stride + width] {
            *value *= T::INV_K;
        }
    }
    vertical_update_irreversible_low(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        -T::DELTA,
    );
    vertical_update_irreversible_high(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        -T::GAMMA,
    );
    vertical_update_irreversible_low(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        -T::BETA,
    );
    vertical_update_irreversible_high(
        low_region,
        high_region,
        width,
        stride,
        low_h,
        high_h,
        first,
        -T::ALPHA,
    );
    permute_rows_in_place(plane, width, height, stride, temp_row, |dst| {
        interleaved_source_row(dst, low_h, first)
    });
}

fn copy_strided_f32_column_to_line<T: Copy>(plane: &[T], stride: usize, x: usize, line: &mut [T]) {
    let mut offset = x;
    for value in line {
        *value = plane[offset];
        offset += stride;
    }
}

fn write_f32_line_to_strided_column<T: Copy>(plane: &mut [T], stride: usize, x: usize, line: &[T]) {
    let mut offset = x;
    for value in line {
        plane[offset] = *value;
        offset += stride;
    }
}

fn power_of_two_f32(power: i16) -> Option<f32> {
    if !(-126..=127).contains(&power) {
        return None;
    }
    let biased = u32::try_from(power + 127).ok()?;
    Some(f32::from_bits(biased << 23))
}

const fn max_usize(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

const fn low_sample_count(len: usize, first: TransformBand) -> usize {
    match first {
        TransformBand::Low => len.div_ceil(2),
        TransformBand::High => len / 2,
    }
}

fn copy_strided_column_to_line(plane: &[i32], stride: usize, x: usize, line: &mut [i32]) {
    let mut offset = x;
    for value in line {
        *value = plane[offset];
        offset += stride;
    }
}

fn write_line_to_strided_column(plane: &mut [i32], stride: usize, x: usize, line: &[i32]) {
    let mut offset = x;
    for value in line {
        plane[offset] = *value;
        offset += stride;
    }
}

/// Apply the inverse JPEG 2000 reversible color transform in place.
///
/// Inputs are the three reconstructed transform-component planes in `Y`, `Db`,
/// `Dr` order. On success they are replaced with `R`, `G`, `B` planes in that
/// same slice order. Public sample level shifting belongs outside this function.
pub fn inverse_reversible_color_transform(
    y_plane: &mut [i32],
    db_plane: &mut [i32],
    dr_plane: &mut [i32],
) -> Result<(), TransformError> {
    if y_plane.len() != db_plane.len() || y_plane.len() != dr_plane.len() {
        return Err(TransformError::ComponentLengthMismatch);
    }

    for index in 0..y_plane.len() {
        let y = y_plane[index];
        let db = db_plane[index];
        let dr = dr_plane[index];
        let chroma_sum = db
            .checked_add(dr)
            .ok_or(TransformError::ArithmeticOverflow)?;
        let green = y
            .checked_sub(chroma_sum.div_euclid(4))
            .ok_or(TransformError::ArithmeticOverflow)?;
        let red = dr
            .checked_add(green)
            .ok_or(TransformError::ArithmeticOverflow)?;
        let blue = db
            .checked_add(green)
            .ok_or(TransformError::ArithmeticOverflow)?;
        y_plane[index] = red;
        db_plane[index] = green;
        dr_plane[index] = blue;
    }

    Ok(())
}

/// Apply the inverse JPEG 2000 reversible color transform for prevalidated
/// bounded data.
///
/// This fast path preserves [`inverse_reversible_color_transform`]'s component
/// layout but skips per-sample overflow checks. Callers must prove the
/// transform components are bounded enough that reconstructed samples cannot
/// overflow `i32`.
pub fn inverse_reversible_color_transform_bounded(
    y_plane: &mut [i32],
    db_plane: &mut [i32],
    dr_plane: &mut [i32],
) -> Result<(), TransformError> {
    if y_plane.len() != db_plane.len() || y_plane.len() != dr_plane.len() {
        return Err(TransformError::ComponentLengthMismatch);
    }

    for index in 0..y_plane.len() {
        let y = y_plane[index];
        let db = db_plane[index];
        let dr = dr_plane[index];
        let green = y.wrapping_sub(db.wrapping_add(dr) >> 2);
        y_plane[index] = dr.wrapping_add(green);
        db_plane[index] = green;
        dr_plane[index] = db.wrapping_add(green);
    }

    Ok(())
}

/// Apply the forward JPEG 2000 reversible color transform in place.
///
/// Inputs are signed, level-shifted `R`, `G`, `B` planes. On success they are
/// replaced with transform-component planes in `Y`, `Db`, `Dr` order. Public
/// sample level shifting belongs outside this function.
pub fn forward_reversible_color_transform(
    r_plane: &mut [i32],
    g_plane: &mut [i32],
    b_plane: &mut [i32],
) -> Result<(), TransformError> {
    if r_plane.len() != g_plane.len() || r_plane.len() != b_plane.len() {
        return Err(TransformError::ComponentLengthMismatch);
    }

    for index in 0..r_plane.len() {
        let red = r_plane[index];
        let green = g_plane[index];
        let blue = b_plane[index];
        let doubled_green = green
            .checked_mul(2)
            .ok_or(TransformError::ArithmeticOverflow)?;
        let luma_sum = red
            .checked_add(doubled_green)
            .and_then(|value| value.checked_add(blue))
            .ok_or(TransformError::ArithmeticOverflow)?;
        let y = luma_sum.div_euclid(4);
        let db = blue
            .checked_sub(green)
            .ok_or(TransformError::ArithmeticOverflow)?;
        let dr = red
            .checked_sub(green)
            .ok_or(TransformError::ArithmeticOverflow)?;
        r_plane[index] = y;
        g_plane[index] = db;
        b_plane[index] = dr;
    }

    Ok(())
}

/// Apply the forward JPEG 2000 reversible color transform for prevalidated
/// bounded data.
///
/// This fast path preserves [`forward_reversible_color_transform`]'s component
/// layout but skips per-sample overflow checks. Callers must prove the input
/// component samples are bounded enough that transform components cannot
/// overflow `i32`.
pub fn forward_reversible_color_transform_bounded(
    r_plane: &mut [i32],
    g_plane: &mut [i32],
    b_plane: &mut [i32],
) -> Result<(), TransformError> {
    if r_plane.len() != g_plane.len() || r_plane.len() != b_plane.len() {
        return Err(TransformError::ComponentLengthMismatch);
    }

    for index in 0..r_plane.len() {
        let red = r_plane[index];
        let green = g_plane[index];
        let blue = b_plane[index];
        r_plane[index] = red.wrapping_add(green.wrapping_shl(1)).wrapping_add(blue) >> 2;
        g_plane[index] = blue.wrapping_sub(green);
        b_plane[index] = red.wrapping_sub(green);
    }

    Ok(())
}

fn validate_config(
    plane: &[i32],
    config: Reversible53Config,
    scratch: &[i32],
) -> Result<(), TransformError> {
    if config.width == 0 || config.height == 0 {
        return Err(TransformError::EmptyPlane);
    }
    if config.stride < config.width {
        return Err(TransformError::StrideTooSmall);
    }
    let required_len = (config.height - 1)
        .checked_mul(config.stride)
        .and_then(|offset| offset.checked_add(config.width))
        .ok_or(TransformError::PlaneTooSmall)?;
    if plane.len() < required_len {
        return Err(TransformError::PlaneTooSmall);
    }
    let required_scratch = config.scratch_len();
    if scratch.len() < required_scratch {
        return Err(TransformError::ScratchTooSmall {
            required: required_scratch,
            actual: scratch.len(),
        });
    }
    validate_axis_edges(
        config.width,
        config.edges.horizontal_low_samples,
        config.edges.horizontal_first,
    )?;
    validate_axis_edges(
        config.height,
        config.edges.vertical_low_samples,
        config.edges.vertical_first,
    )?;
    config.sample_range.bounds()?;
    Ok(())
}

fn validate_axis_edges(
    len: usize,
    low_samples: usize,
    first: TransformBand,
) -> Result<(), TransformError> {
    if low_samples != low_sample_count(len, first) {
        return Err(TransformError::InvalidEdges);
    }
    Ok(())
}

fn validate_samples_in_range(
    plane: &[i32],
    config: Reversible53Config,
) -> Result<(), TransformError> {
    if config.sample_range.signed && config.sample_range.precision_bits == 32 {
        return Ok(());
    }

    for y in 0..config.height {
        let row_offset = y * config.stride;
        for x in 0..config.width {
            let index = row_offset + x;
            let value = plane[index];
            if !config.sample_range.contains(value)? {
                return Err(TransformError::SampleOutOfRange { index, value });
            }
        }
    }
    Ok(())
}

fn transform_line_forward(
    line: &mut [i32],
    low_samples: usize,
    first: TransformBand,
    read: &mut [i32],
    coeffs: &mut [i32],
) -> Result<(), TransformError> {
    let len = line.len();
    if len == 1 {
        return Ok(());
    }
    read[..len].copy_from_slice(line);

    match first {
        TransformBand::Low => {
            transform_line_forward_first_low(len, low_samples, read, coeffs, line)?
        }
        TransformBand::High => {
            transform_line_forward_first_high(len, low_samples, read, coeffs, line)?
        }
    }

    Ok(())
}

fn transform_line_forward_first_low(
    len: usize,
    low_samples: usize,
    read: &[i32],
    coeffs: &mut [i32],
    line: &mut [i32],
) -> Result<(), TransformError> {
    let high_samples = len - low_samples;
    for high in 0..high_samples {
        let pos = 2 * high + 1;
        let left = read[2 * high];
        let right_low = if high + 1 < low_samples {
            high + 1
        } else {
            high
        };
        let right = read[2 * right_low];
        coeffs[low_samples + high] = read[pos]
            .checked_sub(floor_div2_sum(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
    }

    for low in 0..low_samples {
        let pos = 2 * low;
        let left = if low == 0 {
            coeffs[low_samples]
        } else {
            coeffs[low_samples + low - 1]
        };
        let right = if low < high_samples {
            coeffs[low_samples + low]
        } else {
            coeffs[low_samples + high_samples - 1]
        };
        coeffs[low] = read[pos]
            .checked_add(floor_div4_sum_plus_two(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
    }

    line.copy_from_slice(&coeffs[..len]);
    Ok(())
}

fn transform_line_forward_first_high(
    len: usize,
    low_samples: usize,
    read: &[i32],
    coeffs: &mut [i32],
    line: &mut [i32],
) -> Result<(), TransformError> {
    let high_samples = len - low_samples;
    for high in 0..high_samples {
        let pos = 2 * high;
        let left = if high == 0 {
            read[1]
        } else {
            read[2 * high - 1]
        };
        let right = if high < low_samples {
            read[2 * high + 1]
        } else {
            left
        };
        coeffs[low_samples + high] = read[pos]
            .checked_sub(floor_div2_sum(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
    }

    for low in 0..low_samples {
        let pos = 2 * low + 1;
        let left = coeffs[low_samples + low];
        let right = if low + 1 < high_samples {
            coeffs[low_samples + low + 1]
        } else {
            left
        };
        coeffs[low] = read[pos]
            .checked_add(floor_div4_sum_plus_two(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
    }

    line.copy_from_slice(&coeffs[..len]);
    Ok(())
}

fn transform_line_inverse(
    line: &mut [i32],
    low_samples: usize,
    first: TransformBand,
    read: &mut [i32],
) -> Result<(), TransformError> {
    let len = line.len();
    if len == 1 {
        return Ok(());
    }
    read[..len].copy_from_slice(line);

    match first {
        TransformBand::Low => transform_line_inverse_first_low(len, low_samples, read, line)?,
        TransformBand::High => transform_line_inverse_first_high(len, low_samples, read, line)?,
    }

    Ok(())
}

fn transform_line_inverse_first_low(
    len: usize,
    low_samples: usize,
    read: &[i32],
    line: &mut [i32],
) -> Result<(), TransformError> {
    let high_samples = len - low_samples;
    for low in 0..low_samples {
        let left = if low == 0 {
            read[low_samples]
        } else {
            read[low_samples + low - 1]
        };
        let right = if low < high_samples {
            read[low_samples + low]
        } else {
            read[low_samples + high_samples - 1]
        };
        let original = read[low]
            .checked_sub(floor_div4_sum_plus_two(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
        line[2 * low] = original;
    }

    for high in 0..high_samples {
        let left = line[2 * high];
        let right_low = if high + 1 < low_samples {
            high + 1
        } else {
            high
        };
        let right = line[2 * right_low];
        line[2 * high + 1] = read[low_samples + high]
            .checked_add(floor_div2_sum(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
    }

    Ok(())
}

fn transform_line_inverse_first_high(
    len: usize,
    low_samples: usize,
    read: &[i32],
    line: &mut [i32],
) -> Result<(), TransformError> {
    let high_samples = len - low_samples;
    for low in 0..low_samples {
        let left = read[low_samples + low];
        let right = if low + 1 < high_samples {
            read[low_samples + low + 1]
        } else {
            left
        };
        let original = read[low]
            .checked_sub(floor_div4_sum_plus_two(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
        line[2 * low + 1] = original;
    }

    for high in 0..high_samples {
        let left = if high == 0 {
            line[1]
        } else {
            line[2 * (high - 1) + 1]
        };
        let right = if high < low_samples {
            line[2 * high + 1]
        } else {
            left
        };
        line[2 * high] = read[low_samples + high]
            .checked_add(floor_div2_sum(left, right)?)
            .ok_or(TransformError::ArithmeticOverflow)?;
    }

    Ok(())
}

fn floor_div2_sum(a: i32, b: i32) -> Result<i32, TransformError> {
    if let Some(sum) = a.checked_add(b) {
        return Ok(sum >> 1);
    }
    let sum = i64::from(a) + i64::from(b);
    i32::try_from(sum.div_euclid(2)).map_err(|_| TransformError::ArithmeticOverflow)
}

fn floor_div4_sum_plus_two(a: i32, b: i32) -> Result<i32, TransformError> {
    if let Some(sum) = a.checked_add(b).and_then(|sum| sum.checked_add(2)) {
        return Ok(sum >> 2);
    }
    let sum = i64::from(a) + i64::from(b) + 2;
    i32::try_from(sum.div_euclid(4)).map_err(|_| TransformError::ArithmeticOverflow)
}

fn transform_line_forward_bounded(
    line: &mut [i32],
    low_samples: usize,
    first: TransformBand,
    coeffs: &mut [i32],
) {
    let len = line.len();
    if len == 1 {
        return;
    }

    #[cfg(feature = "classic-execution-diagnostics")]
    let lifting = forward_diagnostics::Clock::start();
    match first {
        TransformBand::Low => {
            transform_line_forward_first_low_bounded(len, low_samples, line, coeffs)
        }
        TransformBand::High => {
            transform_line_forward_first_high_bounded(len, low_samples, line, coeffs)
        }
    }
    #[cfg(feature = "classic-execution-diagnostics")]
    lifting.finish(|d| &mut d.horizontal_lifting_ns);
    #[cfg(feature = "classic-execution-diagnostics")]
    let copying = forward_diagnostics::Clock::start();
    line.copy_from_slice(&coeffs[..len]);
    #[cfg(feature = "classic-execution-diagnostics")]
    copying.finish(|d| &mut d.horizontal_copy_ns);
}

#[allow(clippy::too_many_arguments)]
fn transform_line_forward_from_read_to_strided_bounded(
    len: usize,
    low_samples: usize,
    first: TransformBand,
    read: &[i32],
    coeffs: &mut [i32],
    plane: &mut [i32],
    stride: usize,
    x: usize,
) {
    if len == 1 {
        plane[x] = read[0];
        return;
    }

    #[cfg(feature = "classic-execution-diagnostics")]
    let lifting = forward_diagnostics::Clock::start();
    match first {
        TransformBand::Low => {
            transform_line_forward_first_low_bounded(len, low_samples, read, coeffs)
        }
        TransformBand::High => {
            transform_line_forward_first_high_bounded(len, low_samples, read, coeffs)
        }
    }
    #[cfg(feature = "classic-execution-diagnostics")]
    lifting.finish(|d| &mut d.vertical_lifting_ns);
    #[cfg(feature = "classic-execution-diagnostics")]
    let copying = forward_diagnostics::Clock::start();
    write_line_to_strided_column(plane, stride, x, &coeffs[..len]);
    #[cfg(feature = "classic-execution-diagnostics")]
    copying.finish(|d| &mut d.vertical_store_ns);
}

fn transform_line_forward_first_low_bounded(
    len: usize,
    low_samples: usize,
    read: &[i32],
    coeffs: &mut [i32],
) {
    let high_samples = len - low_samples;
    if low_samples == high_samples {
        transform_line_forward_first_low_even_bounded(low_samples, read, coeffs);
        return;
    }

    for high in 0..high_samples {
        let pos = 2 * high + 1;
        let left = read[2 * high];
        let right_low = if high + 1 < low_samples {
            high + 1
        } else {
            high
        };
        let right = read[2 * right_low];
        coeffs[low_samples + high] = read[pos].wrapping_sub(floor_div2_sum_bounded(left, right));
    }

    for low in 0..low_samples {
        let pos = 2 * low;
        let left = if low == 0 {
            coeffs[low_samples]
        } else {
            coeffs[low_samples + low - 1]
        };
        let right = if low < high_samples {
            coeffs[low_samples + low]
        } else {
            coeffs[low_samples + high_samples - 1]
        };
        coeffs[low] = read[pos].wrapping_add(floor_div4_sum_plus_two_bounded(left, right));
    }
}

fn transform_line_forward_first_low_even_bounded(
    band_samples: usize,
    read: &[i32],
    coeffs: &mut [i32],
) {
    for high in 0..band_samples.saturating_sub(1) {
        let pos = 2 * high + 1;
        let left = read[2 * high];
        let right = read[2 * high + 2];
        coeffs[band_samples + high] = read[pos].wrapping_sub(floor_div2_sum_bounded(left, right));
    }
    let last = band_samples - 1;
    let pos = 2 * last + 1;
    let left = read[2 * last];
    coeffs[band_samples + last] = read[pos].wrapping_sub(floor_div2_sum_bounded(left, left));

    let first_high = coeffs[band_samples];
    coeffs[0] = read[0].wrapping_add(floor_div4_sum_plus_two_bounded(first_high, first_high));
    for low in 1..band_samples {
        let pos = 2 * low;
        let left = coeffs[band_samples + low - 1];
        let right = coeffs[band_samples + low];
        coeffs[low] = read[pos].wrapping_add(floor_div4_sum_plus_two_bounded(left, right));
    }
}

fn transform_line_forward_first_high_bounded(
    len: usize,
    low_samples: usize,
    read: &[i32],
    coeffs: &mut [i32],
) {
    let high_samples = len - low_samples;
    if low_samples == high_samples {
        transform_line_forward_first_high_even_bounded(low_samples, read, coeffs);
        return;
    }

    for high in 0..high_samples {
        let pos = 2 * high;
        let left = if high == 0 {
            read[1]
        } else {
            read[2 * high - 1]
        };
        let right = if high < low_samples {
            read[2 * high + 1]
        } else {
            left
        };
        coeffs[low_samples + high] = read[pos].wrapping_sub(floor_div2_sum_bounded(left, right));
    }

    for low in 0..low_samples {
        let pos = 2 * low + 1;
        let left = coeffs[low_samples + low];
        let right = if low + 1 < high_samples {
            coeffs[low_samples + low + 1]
        } else {
            left
        };
        coeffs[low] = read[pos].wrapping_add(floor_div4_sum_plus_two_bounded(left, right));
    }
}

fn transform_line_forward_first_high_even_bounded(
    band_samples: usize,
    read: &[i32],
    coeffs: &mut [i32],
) {
    let first_low = read[1];
    coeffs[band_samples] = read[0].wrapping_sub(floor_div2_sum_bounded(first_low, first_low));
    for high in 1..band_samples {
        let pos = 2 * high;
        let left = read[pos - 1];
        let right = read[pos + 1];
        coeffs[band_samples + high] = read[pos].wrapping_sub(floor_div2_sum_bounded(left, right));
    }

    for low in 0..band_samples.saturating_sub(1) {
        let pos = 2 * low + 1;
        let left = coeffs[band_samples + low];
        let right = coeffs[band_samples + low + 1];
        coeffs[low] = read[pos].wrapping_add(floor_div4_sum_plus_two_bounded(left, right));
    }
    let last = band_samples - 1;
    let pos = 2 * last + 1;
    let last_high = coeffs[band_samples + last];
    coeffs[last] = read[pos].wrapping_add(floor_div4_sum_plus_two_bounded(last_high, last_high));
}

fn transform_line_inverse_bounded(
    line: &mut [i32],
    low_samples: usize,
    first: TransformBand,
    read: &mut [i32],
) {
    let len = line.len();
    if len == 1 {
        return;
    }
    read[..len].copy_from_slice(line);

    match first {
        TransformBand::Low => {
            transform_line_inverse_first_low_bounded(len, low_samples, read, line)
        }
        TransformBand::High => {
            transform_line_inverse_first_high_bounded(len, low_samples, read, line)
        }
    }
}

fn transform_line_inverse_first_low_bounded(
    len: usize,
    low_samples: usize,
    read: &[i32],
    line: &mut [i32],
) {
    let high_samples = len - low_samples;
    if low_samples == high_samples {
        transform_line_inverse_first_low_even_bounded(low_samples, read, line);
        return;
    }

    for low in 0..low_samples {
        let left = if low == 0 {
            read[low_samples]
        } else {
            read[low_samples + low - 1]
        };
        let right = if low < high_samples {
            read[low_samples + low]
        } else {
            read[low_samples + high_samples - 1]
        };
        line[2 * low] = read[low].wrapping_sub(floor_div4_sum_plus_two_bounded(left, right));
    }

    for high in 0..high_samples {
        let left = line[2 * high];
        let right_low = if high + 1 < low_samples {
            high + 1
        } else {
            high
        };
        let right = line[2 * right_low];
        line[2 * high + 1] =
            read[low_samples + high].wrapping_add(floor_div2_sum_bounded(left, right));
    }
}

fn transform_line_inverse_first_low_even_bounded(
    band_samples: usize,
    read: &[i32],
    line: &mut [i32],
) {
    let first_high = read[band_samples];
    line[0] = read[0].wrapping_sub(floor_div4_sum_plus_two_bounded(first_high, first_high));
    for low in 1..band_samples {
        let left = read[band_samples + low - 1];
        let right = read[band_samples + low];
        line[2 * low] = read[low].wrapping_sub(floor_div4_sum_plus_two_bounded(left, right));
    }

    for high in 0..band_samples.saturating_sub(1) {
        let left = line[2 * high];
        let right = line[2 * high + 2];
        line[2 * high + 1] =
            read[band_samples + high].wrapping_add(floor_div2_sum_bounded(left, right));
    }
    let last = band_samples - 1;
    let left = line[2 * last];
    line[2 * last + 1] = read[band_samples + last].wrapping_add(floor_div2_sum_bounded(left, left));
}

fn transform_line_inverse_from_read_bounded(
    len: usize,
    low_samples: usize,
    first: TransformBand,
    read: &[i32],
    line: &mut [i32],
) {
    if len == 1 {
        line[0] = read[0];
        return;
    }

    match first {
        TransformBand::Low => {
            transform_line_inverse_first_low_bounded(len, low_samples, read, line)
        }
        TransformBand::High => {
            transform_line_inverse_first_high_bounded(len, low_samples, read, line)
        }
    }
}

fn transform_line_inverse_first_high_bounded(
    len: usize,
    low_samples: usize,
    read: &[i32],
    line: &mut [i32],
) {
    let high_samples = len - low_samples;
    if low_samples == high_samples {
        transform_line_inverse_first_high_even_bounded(low_samples, read, line);
        return;
    }

    for low in 0..low_samples {
        let left = read[low_samples + low];
        let right = if low + 1 < high_samples {
            read[low_samples + low + 1]
        } else {
            left
        };
        line[2 * low + 1] = read[low].wrapping_sub(floor_div4_sum_plus_two_bounded(left, right));
    }

    for high in 0..high_samples {
        let left = if high == 0 {
            line[1]
        } else {
            line[2 * (high - 1) + 1]
        };
        let right = if high < low_samples {
            line[2 * high + 1]
        } else {
            left
        };
        line[2 * high] = read[low_samples + high].wrapping_add(floor_div2_sum_bounded(left, right));
    }
}

fn transform_line_inverse_first_high_even_bounded(
    band_samples: usize,
    read: &[i32],
    line: &mut [i32],
) {
    for low in 0..band_samples.saturating_sub(1) {
        let left = read[band_samples + low];
        let right = read[band_samples + low + 1];
        line[2 * low + 1] = read[low].wrapping_sub(floor_div4_sum_plus_two_bounded(left, right));
    }
    let last = band_samples - 1;
    let last_high = read[band_samples + last];
    line[2 * last + 1] =
        read[last].wrapping_sub(floor_div4_sum_plus_two_bounded(last_high, last_high));

    let first_low = line[1];
    line[0] = read[band_samples].wrapping_add(floor_div2_sum_bounded(first_low, first_low));
    for high in 1..band_samples {
        let left = line[2 * high - 1];
        let right = line[2 * high + 1];
        line[2 * high] =
            read[band_samples + high].wrapping_add(floor_div2_sum_bounded(left, right));
    }
}

fn floor_div2_sum_bounded(a: i32, b: i32) -> i32 {
    a.wrapping_add(b) >> 1
}

fn floor_div4_sum_plus_two_bounded(a: i32, b: i32) -> i32 {
    a.wrapping_add(b).wrapping_add(2) >> 2
}

#[cfg(test)]
mod forward_line_tests {
    use super::*;

    #[test]
    fn checked_lines_reject_short_buffers_and_invalid_samples() {
        let first = TransformBand::Low;
        assert_eq!(
            forward_reversible_5_3_line(&mut [], first, &mut []),
            Err(TransformError::EmptyPlane)
        );
        assert_eq!(
            forward_irreversible_9_7_f64_line(&mut [], first, &mut []),
            Err(TransformError::EmptyPlane)
        );
        assert_eq!(
            forward_reversible_5_3_line(&mut [1, 2], first, &mut [0; 3]),
            Err(TransformError::ScratchTooSmall {
                required: 4,
                actual: 3
            })
        );
        assert_eq!(
            forward_irreversible_9_7_f64_line(&mut [1.0, 2.0], first, &mut [0.0; 1]),
            Err(TransformError::ScratchTooSmall {
                required: 2,
                actual: 1
            })
        );
        assert_eq!(
            forward_reversible_5_3_line(&mut [i32::MAX, i32::MIN], first, &mut [0; 4]),
            Err(TransformError::ArithmeticOverflow)
        );
        assert_eq!(
            forward_irreversible_9_7_f64_line(&mut [1.0, f64::NAN], first, &mut [0.0; 2]),
            Err(TransformError::NonFiniteSample { index: 1 })
        );
        assert!(matches!(
            forward_irreversible_9_7_f64_line(&mut [f64::MAX; 2], first, &mut [0.0; 2]),
            Err(TransformError::NonFiniteSample { .. })
        ));
    }
}

#[cfg(test)]
mod irreversible_encode_tests {
    use super::*;

    #[test]
    fn finite_check_skips_padding_and_reports_the_first_invalid_plane_index() {
        fn check<T: IrreversibleSample>(max: T, tiny: T, infinity: T, nan: T) {
            const WIDTH: usize = 33;
            const STRIDE: usize = WIDTH + 2;
            let config = Irreversible97Config {
                width: WIDTH,
                height: 3,
                stride: STRIDE,
                edges: Irreversible97Edges::from_tile_origin(0, 0, WIDTH, 3),
            };
            let mut plane = [max; 2 * STRIDE + WIDTH];
            plane[..3].copy_from_slice(&[-max, tiny, -tiny]);
            plane[WIDTH] = nan;
            plane[STRIDE + WIDTH] = infinity;
            assert_eq!(validate_finite_irreversible_samples(&plane, config), Ok(()));

            // Exercise every position in the middle row, including its tail.
            plane[2 * STRIDE] = nan;
            for value in [nan, -nan, infinity, -infinity] {
                for index in STRIDE..STRIDE + WIDTH {
                    let mut bad = plane;
                    bad[index] = value;
                    assert_eq!(
                        validate_finite_irreversible_samples(&bad, config),
                        Err(TransformError::NonFiniteSample { index })
                    );
                }
            }
            plane[STRIDE + 1] = -infinity;
            plane[STRIDE + WIDTH - 1] = nan;
            assert_eq!(
                validate_finite_irreversible_samples(&plane, config),
                Err(TransformError::NonFiniteSample { index: STRIDE + 1 })
            );
        }
        check(f32::MAX, f32::from_bits(1), f32::INFINITY, f32::NAN);
        check(f64::MAX, f64::from_bits(1), f64::INFINITY, f64::NAN);
    }

    #[test]
    fn forward_and_inverse_irreversible_9_7_round_trip_odd_plane() {
        let width = 17;
        let height = 13;
        let mut plane = (0..width * height)
            .map(|index| ((index * 37 + index / width * 19) % 511) as f32 - 255.0)
            .collect::<Vec<_>>();
        let source = plane.clone();
        let config = Irreversible97Config {
            width,
            height,
            stride: width,
            edges: Irreversible97Edges::from_tile_origin(0, 0, width, height),
        };
        let mut scratch = vec![0.0; config.scratch_len()];
        forward_irreversible_9_7(&mut plane, config, &mut scratch).unwrap();
        inverse_irreversible_9_7(&mut plane, config, &mut scratch).unwrap();
        for (expected, actual) in source.iter().zip(&plane) {
            assert!((expected - actual).abs() < 0.001, "{expected} != {actual}");
        }
    }

    /// Synthesis in `f64` follows the `f32` form at every edge parity and
    /// keeps its full significand at 31-bit magnitudes.
    #[test]
    fn f64_inverse_irreversible_9_7_matches_f32_and_keeps_wide_samples() {
        for (x0, y0, width, height) in [(0, 0, 17, 13), (1, 0, 16, 9), (0, 1, 2, 7), (1, 1, 5, 2)] {
            let config = Irreversible97Config {
                width,
                height,
                stride: width + 3,
                edges: Irreversible97Edges::from_tile_origin(x0, y0, width, height),
            };
            let len = (height - 1) * config.stride + width;
            let narrow = (0..len)
                .map(|index| ((index * 37 + index / width * 19) % 511) as f32 - 255.0)
                .collect::<Vec<_>>();
            let mut forward = narrow.clone();
            let mut scratch = vec![0.0_f32; config.scratch_len()];
            forward_irreversible_9_7(&mut forward, config, &mut scratch).unwrap();
            let mut single = forward.clone();
            inverse_irreversible_9_7(&mut single, config, &mut scratch).unwrap();
            let mut double = forward
                .iter()
                .map(|value| f64::from(*value))
                .collect::<Vec<_>>();
            let mut wide_scratch = vec![0.0_f64; config.scratch_len()];
            inverse_irreversible_9_7_f64(&mut double, config, &mut wide_scratch).unwrap();
            for (single, double) in single.iter().zip(&double) {
                assert!(
                    (f64::from(*single) - double).abs() < 0.001,
                    "{single} != {double}"
                );
            }

            // Scaling by a power of two commutes exactly with every lifting
            // step, so a 31-bit signal keeps the full f64 significand.
            let scale = f64::from(1_u32 << 22);
            let mut coefficients = forward
                .iter()
                .map(|value| f64::from(*value) * scale)
                .collect::<Vec<_>>();
            inverse_irreversible_9_7_f64(&mut coefficients, config, &mut wide_scratch).unwrap();
            for (unscaled, scaled) in double.iter().zip(&coefficients) {
                assert_eq!(unscaled * scale, *scaled);
            }
        }
        let mut nan = vec![f64::NAN; 4];
        let config = Irreversible97Config {
            width: 2,
            height: 2,
            stride: 2,
            edges: Irreversible97Edges::from_tile_origin(0, 0, 2, 2),
        };
        assert!(matches!(
            inverse_irreversible_9_7_f64(&mut nan, config, &mut [0.0; 8]),
            Err(TransformError::NonFiniteSample { .. })
        ));
    }

    /// Analysis in `f64` follows the `f32` form at every edge parity, and
    /// synthesis undoes it at 31-bit magnitudes, which `f32` cannot hold.
    #[test]
    fn f64_forward_irreversible_9_7_matches_f32_and_keeps_wide_samples() {
        for (x0, y0, width, height) in [(0, 0, 17, 13), (1, 0, 16, 9), (0, 1, 2, 7), (1, 1, 5, 2)] {
            let config = Irreversible97Config {
                width,
                height,
                stride: width + 3,
                edges: Irreversible97Edges::from_tile_origin(x0, y0, width, height),
            };
            let len = (height - 1) * config.stride + width;
            let source = (0..len)
                .map(|index| ((index * 37 + index / width * 19) % 511) as f64 - 255.0)
                .collect::<Vec<_>>();
            let mut single = source.iter().map(|value| *value as f32).collect::<Vec<_>>();
            let mut scratch = vec![0.0_f32; config.scratch_len()];
            forward_irreversible_9_7(&mut single, config, &mut scratch).unwrap();
            let mut double = source.clone();
            let mut wide_scratch = vec![0.0_f64; config.scratch_len()];
            forward_irreversible_9_7_f64(&mut double, config, &mut wide_scratch).unwrap();
            for (single, double) in single.iter().zip(&double) {
                assert!(
                    (f64::from(*single) - double).abs() < 0.001,
                    "{single} != {double}"
                );
            }

            let wide = source
                .iter()
                .map(|value| value * f64::from(1_u32 << 22) + 1.0)
                .collect::<Vec<_>>();
            let mut plane = wide.clone();
            forward_irreversible_9_7_f64(&mut plane, config, &mut wide_scratch).unwrap();
            inverse_irreversible_9_7_f64(&mut plane, config, &mut wide_scratch).unwrap();
            for (expected, actual) in wide.iter().zip(&plane) {
                assert!((expected - actual).abs() < 1e-4, "{expected} != {actual}");
            }
        }
        let config = Irreversible97Config {
            width: 2,
            height: 1,
            stride: 2,
            edges: Irreversible97Edges::from_tile_origin(0, 0, 2, 1),
        };
        assert!(matches!(
            forward_irreversible_9_7_f64(&mut [0.0, f64::NAN], config, &mut [0.0; 4]),
            Err(TransformError::NonFiniteSample { index: 1 })
        ));
    }

    /// The transform of red, green, blue and grey, worked from equations G-9
    /// to G-11.
    #[test]
    fn forward_irreversible_color_transform_follows_its_equations() {
        let expected = [
            [299.0, 587.0, 114.0, 1000.0],
            [-168.75, -331.26, 500.0, -0.01],
            [500.0, -418.69, -81.31, 0.0],
        ];
        let mut planes = [
            [1000.0_f64, 0.0, 0.0, 1000.0],
            [0.0, 1000.0, 0.0, 1000.0],
            [0.0, 0.0, 1000.0, 1000.0],
        ];
        let mut single = planes.map(|plane| plane.map(|value| value as f32));
        let [red, green, blue] = &mut planes;
        forward_irreversible_color_transform_f64(red, green, blue).unwrap();
        let [red, green, blue] = &mut single;
        forward_irreversible_color_transform(red, green, blue).unwrap();
        for ((expected, double), single) in expected.iter().zip(&planes).zip(&single) {
            for ((expected, double), single) in expected.iter().zip(double).zip(single) {
                assert!((expected - double).abs() < 1e-9, "{expected} != {double}");
                assert!((expected - f64::from(*single)).abs() < 1e-3);
            }
        }
        assert_eq!(
            forward_irreversible_color_transform_f64(&mut [0.0], &mut [0.0], &mut []),
            Err(TransformError::ComponentLengthMismatch)
        );
    }

    #[test]
    fn f64_inverse_irreversible_color_transform_matches_f32() {
        let mut y = [100.0_f32, -3.5, 0.0];
        let mut cb = [-20.0_f32, 7.25, 1.0];
        let mut cr = [5.0_f32, -1.0, 0.5];
        let (mut wy, mut wcb, mut wcr) = (y.map(f64::from), cb.map(f64::from), cr.map(f64::from));
        inverse_irreversible_color_transform(&mut y, &mut cb, &mut cr).unwrap();
        inverse_irreversible_color_transform_f64(&mut wy, &mut wcb, &mut wcr).unwrap();
        for (single, double) in y
            .iter()
            .chain(&cb)
            .chain(&cr)
            .zip(wy.iter().chain(&wcb).chain(&wcr))
        {
            assert!((f64::from(*single) - double).abs() < 1e-4);
        }
        assert!(matches!(
            inverse_irreversible_color_transform_f64(&mut [0.0], &mut [0.0, 1.0], &mut [0.0]),
            Err(TransformError::ComponentLengthMismatch)
        ));
    }

    #[test]
    fn f64_quantization_step_covers_every_part1_precision() {
        for precision in 1..=31 {
            for gain in 0..=2 {
                let step = IrreversibleQuantizationStep::new(precision.min(31), 0x2a5).unwrap();
                assert_eq!(
                    step.delta_f64(precision, gain).unwrap(),
                    f64::from(step.delta(precision, gain).unwrap())
                );
            }
        }
        let step = IrreversibleQuantizationStep::new(31, 1024).unwrap();
        assert_eq!(step.delta_f64(38, 2).unwrap(), 1.5 * 512.0);
        assert_eq!(step.delta_f64(32, 0).unwrap(), 3.0);
        assert!(step.delta_f64(39, 0).is_err());
        assert!(step.delta_f64(0, 0).is_err());
        assert!(step.delta_f64(32, 3).is_err());
    }
    #[test]
    fn storage_is_told_from_scratch_that_is_too_small() {
        let failure = TransformError::allocation_failed();
        assert!(failure.is_allocation_failure());
        assert!(format!("{failure}").contains("could not be allocated"));
        for other in [
            TransformError::ArithmeticOverflow,
            TransformError::ScratchTooSmall {
                required: 1,
                actual: 0,
            },
        ] {
            assert!(!other.is_allocation_failure(), "{other:?}");
        }
    }
}

#[cfg(test)]
mod vertical_tests {
    use super::*;

    // Include the last two heights covered by the visited bitset and the
    // first height that falls back to column gathering.
    const SHAPES: &[(usize, usize, usize)] = &[
        (1, 1, 1),
        (1, 2, 1),
        (2, 1, 2),
        (3, 4, 5),
        (3, 5, 8),
        (4, 5, 8),
        (6, 7, 11),
        (7, 9, 16),
        (16, 16, 16),
        (17, 19, 32),
        (19, 23, 32),
        (64, 64, 64),
        (33, 65, 128),
        (2, 32_767, 3),
        (3, 32_768, 5),
        (2, 32_769, 3),
    ];

    #[test]
    fn row_major_vertical_5_3_matches_line_reference_bit_for_bit() {
        for &(width, height, stride) in SHAPES {
            for h_first in [TransformBand::Low, TransformBand::High] {
                for v_first in [TransformBand::Low, TransformBand::High] {
                    let edges = Reversible53Edges {
                        horizontal_low_samples: low_sample_count(width, h_first),
                        horizontal_first: h_first,
                        vertical_low_samples: low_sample_count(height, v_first),
                        vertical_first: v_first,
                    };
                    let config = Reversible53Config {
                        width,
                        height,
                        stride,
                        sample_range: ComponentSampleRange::signed(16),
                        edges,
                    };
                    let mut source = vec![0x7fff_i32; (height - 1) * stride + width];
                    for y in 0..height {
                        for x in 0..width {
                            let v = ((y * 131 + x * 37 + 17) % 1021) as i32 - 510;
                            source[y * stride + x] = v;
                        }
                    }

                    // Apply the original line transform to columns, then rows.
                    let mut ref_fwd = source.clone();
                    let max_axis = max_usize(width, height);
                    let mut line = vec![0_i32; max_axis];
                    let mut read = vec![0_i32; max_axis];
                    let mut coeffs = vec![0_i32; max_axis];
                    for x in 0..width {
                        copy_strided_column_to_line(&ref_fwd, stride, x, &mut line[..height]);
                        transform_line_forward(
                            &mut line[..height],
                            edges.vertical_low_samples,
                            edges.vertical_first,
                            &mut read[..height],
                            &mut coeffs[..height],
                        )
                        .unwrap();
                        write_line_to_strided_column(&mut ref_fwd, stride, x, &line[..height]);
                    }
                    for y in 0..height {
                        let start = y * stride;
                        transform_line_forward(
                            &mut ref_fwd[start..start + width],
                            edges.horizontal_low_samples,
                            edges.horizontal_first,
                            &mut read[..width],
                            &mut coeffs[..width],
                        )
                        .unwrap();
                    }

                    let mut scratch = vec![0_i32; config.scratch_len()];
                    let mut fwd_checked = source.clone();
                    forward_reversible_5_3(&mut fwd_checked, config, &mut scratch).unwrap();
                    assert_eq!(fwd_checked, ref_fwd);

                    let mut fwd_bounded = source.clone();
                    forward_reversible_5_3_bounded(&mut fwd_bounded, config, &mut scratch).unwrap();
                    assert_eq!(fwd_bounded, ref_fwd);

                    let mut inv_checked = ref_fwd.clone();
                    inverse_reversible_5_3(&mut inv_checked, config, &mut scratch).unwrap();
                    assert_eq!(inv_checked, source);

                    let mut inv_bounded = ref_fwd.clone();
                    inverse_reversible_5_3_bounded(&mut inv_bounded, config, &mut scratch).unwrap();
                    assert_eq!(inv_bounded, source);
                }
            }
        }
    }

    #[test]
    fn inverse_9_7_lines_match_single_columns_bit_for_bit() {
        // The vertical pass selects neighbours by row and permutes whole rows.
        // Compare it directly with the line loop, including both reflected
        // ends and every short tail of the vectorised interior.
        fn check<T: IrreversibleSample + Default, Bits: Eq + fmt::Debug>(
            input: &[T],
            bits: fn(T) -> Bits,
        ) {
            let len = input.len();
            for first in [TransformBand::Low, TransformBand::High] {
                let low = low_sample_count(len, first);
                let mut column = input.to_vec();
                let mut line = input.to_vec();
                let mut scratch = vec![T::default(); len];
                vertical_inverse_9_7(&mut column, 1, len, 1, low, first, &mut scratch[..1]);
                inverse_irreversible_9_7_line(&mut line, low, first, &mut scratch);
                for (i, (&actual, &expected)) in line.iter().zip(&column).enumerate() {
                    assert_eq!(bits(actual), bits(expected), "{len}, {first:?}, sample {i}");
                }
            }
        }

        for len in (1..=65).chain([4095, 4096, 4097]) {
            let wide: Vec<_> = (0..len)
                .map(|i| (f64::from((i * 97 + 29) % 251) - 125.0) / 7.0)
                .collect();
            let narrow: Vec<_> = wide.iter().map(|&v| v as f32).collect();
            check(&narrow, f32::to_bits);
            check(&wide, f64::to_bits);
        }
    }

    #[test]
    fn row_major_vertical_9_7_matches_line_reference_bit_for_bit() {
        for &(width, height, stride) in SHAPES {
            for h_first in [TransformBand::Low, TransformBand::High] {
                for v_first in [TransformBand::Low, TransformBand::High] {
                    let edges = Irreversible97Edges {
                        horizontal_low_samples: low_sample_count(width, h_first),
                        horizontal_first: h_first,
                        vertical_low_samples: low_sample_count(height, v_first),
                        vertical_first: v_first,
                    };
                    let config = Irreversible97Config {
                        width,
                        height,
                        stride,
                        edges,
                    };
                    let len = (height - 1) * stride + width;
                    let mut src_f32 = vec![999.25_f32; len];
                    let mut src_f64 = vec![999.25_f64; len];
                    for y in 0..height {
                        for x in 0..width {
                            let v = ((y * 97 + x * 41 + 13) % 509) as f64 - 254.25;
                            src_f32[y * stride + x] = v as f32;
                            src_f64[y * stride + x] = v;
                        }
                    }

                    check_irreversible(
                        config,
                        src_f32,
                        forward_irreversible_9_7,
                        inverse_irreversible_9_7,
                        f32::to_bits,
                    );
                    check_irreversible(
                        config,
                        src_f64,
                        forward_irreversible_9_7_f64,
                        inverse_irreversible_9_7_f64,
                        f64::to_bits,
                    );
                }
            }
        }
    }

    fn check_irreversible<T: IrreversibleSample + Default, Bits: Eq + fmt::Debug>(
        config: Irreversible97Config,
        mut plane: Vec<T>,
        forward: impl Fn(&mut [T], Irreversible97Config, &mut [T]) -> Result<(), TransformError>,
        inverse: impl Fn(&mut [T], Irreversible97Config, &mut [T]) -> Result<(), TransformError>,
        bits: impl Fn(T) -> Bits,
    ) {
        let Irreversible97Config {
            width,
            height,
            stride,
            edges,
        } = config;
        let mut expected = plane.clone();
        let mut line = vec![T::default(); height];
        let mut work = vec![T::default(); width.max(height)];
        let mut scratch = vec![T::default(); config.scratch_len()];
        let compare = |actual: &[T], expected: &[T]| {
            for (i, (&a, &b)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(bits(a), bits(b), "{config:?}, sample {i}");
            }
        };
        for x in 0..width {
            copy_strided_f32_column_to_line(&expected, stride, x, &mut line);
            forward_irreversible_9_7_line(
                &mut line,
                edges.vertical_low_samples,
                edges.vertical_first,
                &mut work,
            );
            write_f32_line_to_strided_column(&mut expected, stride, x, &line);
        }
        for row in expected.chunks_mut(stride) {
            forward_irreversible_9_7_line(
                &mut row[..width],
                edges.horizontal_low_samples,
                edges.horizontal_first,
                &mut work,
            );
        }
        forward(&mut plane, config, &mut scratch).unwrap();
        compare(&plane, &expected);

        for row in expected.chunks_mut(stride) {
            inverse_irreversible_9_7_line(
                &mut row[..width],
                edges.horizontal_low_samples,
                edges.horizontal_first,
                &mut work,
            );
        }
        for x in 0..width {
            copy_strided_f32_column_to_line(&expected, stride, x, &mut line);
            inverse_irreversible_9_7_line(
                &mut line,
                edges.vertical_low_samples,
                edges.vertical_first,
                &mut work,
            );
            write_f32_line_to_strided_column(&mut expected, stride, x, &line);
        }
        inverse(&mut plane, config, &mut scratch).unwrap();
        compare(&plane, &expected);
    }

    #[test]
    fn vertical_arithmetic_preserves_wide_sums_and_refuses_overflow() {
        // A single column isolates the vertical pass. The middle element
        // is padding, so even a non-finite value there must be ignored.
        for y0 in [0, 1] {
            let config = Reversible53Config {
                width: 1,
                height: 2,
                stride: 2,
                edges: Reversible53Edges::from_tile_origin(0, y0, 1, 2),
                sample_range: ComponentSampleRange::signed(32),
            };
            for value in [i32::MIN, i32::MAX] {
                let mut plane = [value, 42, value];
                forward_reversible_5_3(&mut plane, config, &mut [0; 6]).unwrap();
                assert_eq!(plane, [value, 42, 0]);
                inverse_reversible_5_3(&mut plane, config, &mut [0; 6]).unwrap();
                assert_eq!(plane, [value, 42, value]);
            }
            for transform in [forward_reversible_5_3, inverse_reversible_5_3] {
                let mut plane = [i32::MAX, 42, i32::MIN];
                assert_eq!(
                    transform(&mut plane, config, &mut [0; 6]),
                    Err(TransformError::ArithmeticOverflow)
                );
                assert_eq!(plane[1], 42);
            }

            let config = Irreversible97Config {
                width: 1,
                height: 2,
                stride: 2,
                edges: Irreversible97Edges::from_tile_origin(0, y0, 1, 2),
            };
            for transform in [forward_irreversible_9_7, inverse_irreversible_9_7] {
                let mut plane = [f32::MAX, f32::NAN, f32::MAX];
                assert_eq!(
                    transform(&mut plane, config, &mut [0.0; 4]),
                    Err(TransformError::NonFiniteSample { index: 0 })
                );
                assert!(plane[1].is_nan());
            }
            for transform in [forward_irreversible_9_7_f64, inverse_irreversible_9_7_f64] {
                let mut plane = [f64::MAX, f64::NAN, f64::MAX];
                assert_eq!(
                    transform(&mut plane, config, &mut [0.0; 4]),
                    Err(TransformError::NonFiniteSample { index: 0 })
                );
                assert!(plane[1].is_nan());
            }
        }
    }
}
