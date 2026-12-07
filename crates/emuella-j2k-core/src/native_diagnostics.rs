//! Bounded production-route diagnostics; ordinary decode owns all behaviour.
use super::*;

/// Actual native packing branch executed by the shared core output builder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NativePackingRoute {
    #[default]
    Unrecorded,
    PlanarMove,
    SinglePlaneMove,
    RgbU8,
    RgbU16,
    GenericInterleaved,
}

/// Route of the established full-decode order that produced an image.
///
/// [`decode`] tries the bounded JP2 and HTJ2K routes, then the named Part 1
/// component routes, then the profile-scoped cascade, and only then the
/// general Part 1 path. This names which of them returned the image, for
/// qualification records; it does not change admission or output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeRoute {
    Jp2Presentation,
    Jp2HighPrecisionGreyscale,
    Jp2Sycc420,
    AlgorithmicHtj2k,
    Part1P0_13HighComponentProgression,
    Part1P0_10SubsampledReversibleMct,
    ProfileScoped,
    GeneralPart1,
}

impl DecodeRoute {
    /// Stable lowercase name for records and logs.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Jp2Presentation => "jp2-presentation",
            Self::Jp2HighPrecisionGreyscale => "jp2-high-precision-greyscale",
            Self::Jp2Sycc420 => "jp2-sycc-420",
            Self::AlgorithmicHtj2k => "algorithmic-htj2k",
            Self::Part1P0_13HighComponentProgression => "part1-p0-13-high-component-progression",
            Self::Part1P0_10SubsampledReversibleMct => "part1-p0-10-subsampled-reversible-mct",
            Self::ProfileScoped => "profile-scoped",
            Self::GeneralPart1 => "general-part1",
        }
    }
}

/// [`decode`] that also reports which route produced the image.
///
/// The request is admitted and decoded exactly as [`decode`] would, and the
/// image is the same.
///
/// # Errors
/// Returns the error [`decode`] returns for the same input and options.
pub fn decode_with_route(input: &[u8], options: &DecodeOptions) -> Result<(Image, DecodeRoute)> {
    decode_impl_routed(input, options, None)
}

/// [`decode_partial`] that also reports which route produced the image:
/// [`DecodeRoute::GeneralPart1`] when the general Part 1 path served the
/// request and [`DecodeRoute::ProfileScoped`] for every other partial route.
///
/// The request is admitted and decoded exactly as [`decode_partial`] would,
/// and the image is the same.
///
/// # Errors
/// Returns the error [`decode_partial`] returns for the same input and options.
pub fn decode_partial_with_route(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<(Image, DecodeRoute)> {
    decode_partial_routed(input, options)
}

/// Whether the codestream and image domains differ for `components` of
/// `input`: whether the selection includes one of the first three components
/// of a codestream with at least three components in which some tile signals
/// the multiple component transformation (ISO/IEC 15444-1:2024 Annex G,
/// pages 153–155). Where they do not differ, the image components that
/// [`decode`] returns are the codestream components.
///
/// # Errors
/// Returns `Unsupported` with `InputFormat` for an input without a JPEG 2000
/// or HTJ2K codestream, and the codestream error for a malformed one.
#[cfg(feature = "std")]
pub fn component_domains_differ(input: &[u8], components: &ComponentSelection) -> Result<bool> {
    let metadata = inspect(input, &InspectOptions::default())?;
    let codestream_bytes = match primary_part1_codestream_bytes(input, &metadata)? {
        Some(bytes) => bytes,
        None => primary_htj2k_codestream_bytes(input, &metadata)?.ok_or_else(|| {
            unsupported(
                UnsupportedFeature::InputFormat,
                "component domains are defined only for a JPEG 2000 or HTJ2K codestream",
            )
        })?,
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let coupled = match components {
        ComponentSelection::All => true,
        ComponentSelection::Indices(indices) => indices.iter().any(|index| *index < 3),
    };
    if !coupled || parsed.siz.component_count() < 3 {
        return Ok(false);
    }
    codestream::signals_component_transform(codestream_bytes, &parsed).map_err(map_codestream_error)
}

/// One-worker full-core stage observation. Detailed checked Tier-1 operations
/// are unavailable here; the codestream's separate checked profiler retains them.
#[derive(Debug, Default)]
pub struct NativeDecodeTimings {
    pub total_ns: u128,
    pub core_preparation_ns: u128,
    /// Component metadata and the shared output builder, including packing.
    pub output_construction_ns: u128,
    pub packing_ns: u128,
    pub packing_route: NativePackingRoute,
    pub codestream: codestream::DecodeStageTimings,
}

/// Profile ordinary full core decode for raw native lossless D2 at one worker.
///
/// Requires all unsigned U8/U16 grey/RGB components or eight U16 bands, native
/// component mode, no layer limit and the documented frozen D2 coding profile.
/// The original full decode, admission, adaptive Tier-1, fused conversion and
/// native packing implementation is shared. Unsupported profiles fail explicitly.
/// Timings perturb execution and are not an uninstrumented throughput result.
#[cfg(feature = "std")]
pub fn decode_native_d2_profiled(
    input: &[u8],
    options: &DecodeOptions,
) -> Result<(Image, NativeDecodeTimings)> {
    if options.mode != DecodeMode::Components
        || options.requested_components != ComponentSelection::All
        || options.max_quality_layers.is_some()
        || options.allow_best_effort_backend_decode
        || !input.starts_with(&[0xff, 0x4f])
        || codestream::parallel_worker_count().is_some_and(|workers| workers != 1)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "production diagnostics require raw full native component decode and exactly one worker",
        ));
    }
    let start = std::time::Instant::now();
    let mut timings = NativeDecodeTimings::default();
    let image = decode_impl(input, options, Some(&mut timings))?;
    if !timings.codestream.production_one_worker {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "production diagnostics require the bounded classic lossless D2 route",
        ));
    }
    timings.total_ns = start.elapsed().as_nanos();
    Ok((image, timings))
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    #[test]
    fn shared_pan_output_moves_the_original_plane() {
        let samples = vec![17; 64];
        let pointer = samples.as_ptr();
        let decoded = codestream::DecodedImage {
            width: 8,
            height: 8,
            bits_per_sample: 8,
            signed: false,
            components: vec![codestream::DecodedComponent { samples }],
        };
        let options = DecodeOptions {
            mode: DecodeMode::Components,
            target_layout: ComponentLayout::Interleaved,
            ..Default::default()
        };
        let mut timings = NativeDecodeTimings::default();
        let image = decoded_baseline_to_image_with_component_info_impl(
            decoded,
            &options,
            None,
            Some(&mut timings),
        )
        .unwrap();
        let ImageData::Interleaved(samples) = image.data else {
            panic!("interleaved PAN expected")
        };
        assert_eq!(samples.as_ptr(), pointer);
        assert_eq!(timings.packing_route, NativePackingRoute::SinglePlaneMove);
    }
}
