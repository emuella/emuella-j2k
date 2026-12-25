//! Whole synthesis with the wavelet kernels that ATK defines (ISO/IEC 15444-2
//! Annex G), in place of the 5-3 and 9-7 planes of Part 1.

use super::one_direction;
use super::threads::{Level, Threads};
use super::{Stop, SynthesisLevel};
use crate::part2::decomposition::Split;
use crate::part2::kernel::{Kernel, Real};
use crate::transform::{TransformBand, TransformError};
use crate::{CodestreamError, Marker, Result, UnsupportedConstruct, invalid, unsupported};
use alloc::vec::Vec;

/// A plane of coefficients, and the bands to build in it.
pub(super) struct Run<'a, T> {
    pub(super) plane: &'a mut [T],
    pub(super) stride: usize,
    pub(super) levels: &'a [SynthesisLevel],
    pub(super) threads: &'a Threads,
    /// Checked before each band.
    pub(super) stop: &'a Stop<'a>,
}

/// Synthesise a plane with a reversible `kernel`.
pub(super) fn reversible(kernel: &Kernel, run: Run<'_, i32>, scratch: &mut Vec<i32>) -> Result<()> {
    synthesise(
        run,
        |line, low, first, work| kernel.synthesise_integer(line, low, first, work),
        |sample| sample >> 1,
        None,
        scratch,
        |_| {
            unsupported(
                None,
                Some(Marker::Cod),
                UnsupportedConstruct::SamplePrecision,
                "synthesis with a reversible wavelet kernel that ATK defines needs more than 32 bits",
            )
        },
    )
}

/// Synthesise a plane with an irreversible `kernel`.
pub(super) fn irreversible<T: super::IrreversibleSample + Default>(
    kernel: &Kernel,
    run: Run<'_, T>,
    scratch: &mut Vec<T>,
) -> Result<()> {
    synthesise(
        run,
        |line, low, first, work| kernel.synthesise_real(line, low, first, work),
        |sample| sample * <T as Real>::of(0.5),
        Some(T::is_finite),
        scratch,
        |_| {
            invalid(
                None,
                Some(Marker::Cod),
                "synthesis with an irreversible wavelet kernel that ATK defines produced a non-finite sample",
            )
        },
    )
}

/// Build each band of `run` with `line`, across and then down (ISO/IEC 15444-1
/// F.3.2, F.3.4 and F.3.5), or along the one direction that divides it.
/// `halve` takes the place of `line` for a lone high-pass sample.
fn synthesise<T: Copy + Default + Send + Sync>(
    run: Run<'_, T>,
    line: impl Fn(&mut [T], usize, TransformBand, &mut [T]) -> core::result::Result<(), TransformError>
    + Sync,
    halve: impl Fn(T) -> T,
    finite: Option<fn(&T) -> bool>,
    scratch: &mut Vec<T>,
    failure: impl Fn(TransformError) -> CodestreamError,
) -> Result<()> {
    let edge = |length: usize, odd: bool| {
        if odd {
            (length / 2, TransformBand::High)
        } else {
            (length.div_ceil(2), TransformBand::Low)
        }
    };
    for band in run.levels {
        run.stop.check()?;
        if band.width == 0 || band.height == 0 {
            continue;
        }
        let plane = band.part(run.plane, run.stride)?;
        let level = Level {
            width: band.width,
            height: band.height,
            stride: run.stride,
            horizontal: edge(band.width, band.odd_x),
            vertical: edge(band.height, band.odd_y),
        };
        let mut along = |plane: &mut [T], split| {
            one_direction::synthesise(plane, level, split, &line, &halve, finite, scratch)
        };
        let synthesised = if band.split == Split::Joint {
            run.threads
                .synthesise_level(plane, level, &line, finite)
                .unwrap_or_else(|| {
                    along(plane, Split::Horizontal)?;
                    along(plane, Split::Vertical)
                })
        } else {
            along(plane, band.split)
        };
        synthesised.map_err(|error| super::synthesis_error(error, || failure(error)))?;
    }
    Ok(())
}
