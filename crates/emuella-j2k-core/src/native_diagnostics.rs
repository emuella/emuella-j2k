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

/// Route of the established decode order that produced an image.
///
/// [`decode`] tries the bounded JP2 and HTJ2K routes, then the named Part 1
/// component routes, then the owned baseline, and only then the general
/// Part 1 path. [`decode_partial`] tries the bounded HTJ2K partial routes,
/// then the bounded Part 1 partial routes, ending with the compatibility
/// crop, and only then the general Part 1 path. Each bounded route, and each
/// distinguished branch of one, has its own variant and stable name, so that
/// qualification records name the exact route; reporting it does not change
/// admission or output.
///
/// The rendered sYCC partial route, the direct selective write of
/// [`decode_into`] and the prepared Part 1 decoder are reached only through
/// entry points that report no route, so they have no variant here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeRoute {
    /// The bounded JP2 presentation (palette, component mapping, channel
    /// definitions, 8-bit output).
    Jp2Presentation,
    /// The direct high-precision JP2 greyscale rendering.
    Jp2HighPrecisionGreyscale,
    /// The full sYCC 4:2:0 JP2 rendering.
    Jp2Sycc420,
    /// The native HTJ2K high-component route.
    HtHighComponent,
    /// The native HTJ2K component grid.
    HtNativeComponentGrid,
    /// The native two-level irreversible HTJ2K full decode.
    HtLossyFull,
    /// The native lossless HTJ2K decode, including its parallel form.
    HtLosslessNative,
    /// The named Part 1 P0.13 high-component progression route.
    Part1P0_13HighComponentProgression,
    /// The named Part 1 P0.10 subsampled reversible MCT route.
    Part1P0_10SubsampledReversibleMct,
    /// The owned Part 1 and HTJ2K baseline profiles.
    OwnedBaseline,
    /// The native HTJ2K ROI and tile windows.
    HtRoiWindow,
    /// The native lossy HTJ2K unsigned 16-bit greyscale spatial and reduced
    /// partial routes.
    HtLossyPartial,
    /// The reduced HTJ2K heterogeneous ROI component.
    HtReducedRoi,
    /// The reduced HTJ2K heterogeneous reversible component at reduction
    /// five.
    HtReducedHeterogeneousReversible,
    /// The reduced HTJ2K sampled scalar-derived component at reduction three.
    HtReducedScalarDerived,
    /// The reduced HTJ2K six-level irreversible transformed component at
    /// reduction three.
    HtReducedSixLevelIrreversibleMct,
    /// The reduced HTJ2K two-level reversible transformed component.
    HtReducedTwoLevelReversibleMct,
    /// The reduced HTJ2K two-level irreversible single component.
    HtReducedTwoLevelIrreversible,
    /// The HTJ2K codestream-domain component-zero dispatch.
    HtCodestreamComponentZero,
    /// The Part 1 P0.08 heterogeneous reversible reduced route.
    Part1P0_08HeterogeneousReversible,
    /// The Part 1 P0.07 progression-change window route.
    Part1P0_07ProgressionChange,
    /// The reduced Part 1 reversible MCT component shape.
    Part1ReducedReversibleMct,
    /// The reduced Part 1 irreversible MCT component shape.
    Part1ReducedIrreversibleMct,
    /// The reduced Part 1 heterogeneous irreversible component shape.
    Part1ReducedHeterogeneousIrreversible,
    /// The reduced Part 1 ROI irreversible component shape.
    Part1ReducedRoiIrreversible,
    /// The selective Part 1 discard and partial routes.
    Part1Selective,
    /// The Part 1 multi-tile greyscale region route.
    Part1MultitileRegion,
    /// The partial compatibility route, which crops a whole-image decode.
    CompatibilityCrop,
    /// The general Part 1 path, or the general presentation of its
    /// components.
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
            Self::HtHighComponent => "ht-high-component",
            Self::HtNativeComponentGrid => "ht-native-component-grid",
            Self::HtLossyFull => "ht-lossy-full",
            Self::HtLosslessNative => "ht-lossless-native",
            Self::Part1P0_13HighComponentProgression => "part1-p0-13-high-component-progression",
            Self::Part1P0_10SubsampledReversibleMct => "part1-p0-10-subsampled-reversible-mct",
            Self::OwnedBaseline => "owned-baseline",
            Self::HtRoiWindow => "ht-roi-window",
            Self::HtLossyPartial => "ht-lossy-partial",
            Self::HtReducedRoi => "ht-reduced-roi",
            Self::HtReducedHeterogeneousReversible => "ht-reduced-heterogeneous-reversible",
            Self::HtReducedScalarDerived => "ht-reduced-scalar-derived",
            Self::HtReducedSixLevelIrreversibleMct => "ht-reduced-six-level-irreversible-mct",
            Self::HtReducedTwoLevelReversibleMct => "ht-reduced-two-level-reversible-mct",
            Self::HtReducedTwoLevelIrreversible => "ht-reduced-two-level-irreversible",
            Self::HtCodestreamComponentZero => "ht-codestream-component-zero",
            Self::Part1P0_08HeterogeneousReversible => "part1-p0-08-heterogeneous-reversible",
            Self::Part1P0_07ProgressionChange => "part1-p0-07-progression-change",
            Self::Part1ReducedReversibleMct => "part1-reduced-reversible-mct",
            Self::Part1ReducedIrreversibleMct => "part1-reduced-irreversible-mct",
            Self::Part1ReducedHeterogeneousIrreversible => {
                "part1-reduced-heterogeneous-irreversible"
            }
            Self::Part1ReducedRoiIrreversible => "part1-reduced-roi-irreversible",
            Self::Part1Selective => "part1-selective",
            Self::Part1MultitileRegion => "part1-multitile-region",
            Self::CompatibilityCrop => "compatibility-crop",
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

/// [`decode_partial`] that also reports which route produced the image.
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

/// Decode a component request through the general Part 1 path alone, never
/// trying a bounded route, so that qualification can compare the general
/// path with whichever route [`decode_partial_with_route`] reports.
///
/// The request is the codestream of `input` (a raw J2K or HTJ2K codestream,
/// or the first codestream of a JP2 or JPH file) admitted by
/// `plan_general_part1_codestream` and decoded by the general Part 1 request
/// with the options' components, component domain, resolution reduction,
/// region or tile and quality-layer limit. The image is described as
/// [`decode_partial`] describes the general path's output. Where the general
/// path refuses the codestream or the request, the request fails; nothing
/// falls back to another route.
///
/// # Errors
/// Returns `Unsupported` with `PartialDecodeMode` when the general Part 1
/// admission refuses the codestream, `Unsupported` with `InputFormat` for an
/// input without a codestream, and otherwise the error the general path
/// returns for the request.
pub fn decode_partial_general_part1(input: &[u8], options: &PartialDecodeOptions) -> Result<Image> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    if options.max_quality_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    enforce_partial_decode_limits(input, options, DecodeMode::Components)?;
    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    let codestream_bytes = primary_codestream_bytes(input, &metadata)?.ok_or_else(|| {
        unsupported(
            UnsupportedFeature::InputFormat,
            "the general Part 1 path decodes only a JPEG 2000 or HTJ2K codestream",
        )
    })?;
    let (parsed, admission) = general.into_admitted(codestream_bytes)?.ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "the general Part 1 admission refuses this codestream",
        )
    })?;
    let image = general_part1_request_region(&parsed, options).ok_or(J2kError::InvalidParameter {
        parameter: "region",
        message: "the region or tile is empty, outside the image, outside the tile grid or given with the other",
    })?;
    let indices = requested_codestream_component_indices(input, &metadata, &options.components)?;
    let plan = plan_admitted_general_part1_partial(
        codestream_bytes,
        Cow::Owned(parsed),
        Cow::Owned(admission),
        indices,
        image,
        options,
    )?;
    decode_general_part1_plan(input, &metadata, plan, options)
}

/// Render a request through the general presentation alone, never trying a
/// bounded route, so that qualification can compare the general
/// presentation with whichever route [`decode_with_route`] reports.
///
/// The request is validated as [`decode`] validates it. The general
/// presentation then renders the components that the general Part 1 path
/// decodes from the input's codestream, as it does for a rendered request
/// that every established route refuses. Where it does not render the input,
/// the request fails; nothing falls back to another route.
///
/// # Errors
/// Returns `InvalidParameter` for a request outside [`DecodeMode::Rendered`],
/// `Unsupported` with `ContainerBox` when the general presentation does not
/// render the input, and otherwise the error validation or the general
/// presentation returns.
pub fn decode_general_presentation(input: &[u8], options: &DecodeOptions) -> Result<Image> {
    if options.mode != DecodeMode::Rendered {
        return Err(J2kError::InvalidParameter {
            parameter: "mode",
            message: "the general presentation serves only rendered requests",
        });
    }
    let (metadata, general) = inspect_full_decode_request(input, options)?;
    general_presentation::for_request(input, &metadata, options, general)?
        .ok_or_else(|| {
            unsupported(
                UnsupportedFeature::ContainerBox,
                "the general presentation does not render this input",
            )
        })?
        .decode(options)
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

#[cfg(test)]
mod route_name_tests {
    use super::DecodeRoute;

    /// Route names are distinct lowercase record tokens.
    #[test]
    fn route_names_are_distinct_lowercase_tokens() {
        use DecodeRoute::*;
        let routes = [
            Jp2Presentation,
            Jp2HighPrecisionGreyscale,
            Jp2Sycc420,
            HtHighComponent,
            HtNativeComponentGrid,
            HtLossyFull,
            HtLosslessNative,
            Part1P0_13HighComponentProgression,
            Part1P0_10SubsampledReversibleMct,
            OwnedBaseline,
            HtRoiWindow,
            HtLossyPartial,
            HtReducedRoi,
            HtReducedHeterogeneousReversible,
            HtReducedScalarDerived,
            HtReducedSixLevelIrreversibleMct,
            HtReducedTwoLevelReversibleMct,
            HtReducedTwoLevelIrreversible,
            HtCodestreamComponentZero,
            Part1P0_08HeterogeneousReversible,
            Part1P0_07ProgressionChange,
            Part1ReducedReversibleMct,
            Part1ReducedIrreversibleMct,
            Part1ReducedHeterogeneousIrreversible,
            Part1ReducedRoiIrreversible,
            Part1Selective,
            Part1MultitileRegion,
            CompatibilityCrop,
            GeneralPart1,
        ];
        let mut names = routes.map(DecodeRoute::name).to_vec();
        for name in &names {
            assert!(
                name.bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
                "{name}"
            );
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), routes.len());
    }
}

#[cfg(all(test, feature = "std"))]
mod general_only_tests {
    use super::*;

    fn rgb(format: OutputFormat, decomposition_levels: u8) -> Vec<u8> {
        let (width, height) = (16_u32, 12_u32);
        let samples = (0..width * height * 3)
            .map(|n| (n * 37 % 251) as u8)
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            width,
            height,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        encode(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: width as usize * 3,
            },
            &EncodeOptions::default()
                .with_format(format)
                .with_decomposition_levels(decomposition_levels),
        )
        .unwrap()
    }

    #[test]
    fn general_part1_requests_match_the_general_route_without_a_bounded_route() {
        for format in [OutputFormat::J2kCodestream, OutputFormat::Jp2] {
            let input = rgb(format, 2);
            for options in [
                PartialDecodeOptions::default(),
                PartialDecodeOptions {
                    components: ComponentSelection::Indices(vec![2, 0]),
                    resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                    ..PartialDecodeOptions::default()
                },
                PartialDecodeOptions {
                    region: Some(Region {
                        x: 3,
                        y: 2,
                        width: 9,
                        height: 7,
                    }),
                    max_quality_layers: Some(1),
                    target_layout: ComponentLayout::Planar,
                    ..PartialDecodeOptions::default()
                },
                PartialDecodeOptions {
                    components: ComponentSelection::Indices(vec![0]),
                    component_domain: ComponentDomain::Codestream,
                    ..PartialDecodeOptions::default()
                },
            ] {
                let forced = decode_partial_general_part1(&input, &options).unwrap();
                let (routed, route) = decode_partial_with_route(&input, &options).unwrap();
                // Whichever route the established order chooses, the general
                // path gives the same image for these project-authored inputs.
                assert_eq!(forced, routed, "{format:?} {options:?} via {route:?}");
            }
        }
    }

    #[test]
    fn general_part1_requests_fail_rather_than_fall_back() {
        let input = rgb(OutputFormat::J2kCodestream, 1);
        assert!(matches!(
            decode_partial_general_part1(&[], &PartialDecodeOptions::default()),
            Err(J2kError::TruncatedInput { .. })
        ));
        assert!(matches!(
            decode_partial_general_part1(
                &input,
                &PartialDecodeOptions {
                    max_quality_layers: Some(0),
                    ..PartialDecodeOptions::default()
                }
            ),
            Err(J2kError::InvalidParameter { .. })
        ));
        assert!(matches!(
            decode_partial_general_part1(
                &input,
                &PartialDecodeOptions {
                    region: Some(Region {
                        x: 16,
                        y: 0,
                        width: 1,
                        height: 1,
                    }),
                    ..PartialDecodeOptions::default()
                }
            ),
            Err(J2kError::InvalidParameter {
                parameter: "region",
                ..
            })
        ));
        assert!(
            decode_partial_general_part1(
                &input,
                &PartialDecodeOptions {
                    resolution: ResolutionLevel::Reduced { discard_levels: 2 },
                    ..PartialDecodeOptions::default()
                }
            )
            .is_err()
        );
        assert!(
            decode_partial_general_part1(b"not a codestream", &PartialDecodeOptions::default())
                .is_err()
        );
        let mut truncated = input.clone();
        truncated.truncate(input.len() - 9);
        assert!(
            decode_partial_general_part1(&truncated, &PartialDecodeOptions::default()).is_err()
        );
    }

    #[test]
    fn general_presentation_renders_alone_or_fails() {
        let jp2 = rgb(OutputFormat::Jp2, 1);
        let rendered = DecodeOptions::default();
        let (established, route) = decode_with_route(&jp2, &rendered).unwrap();
        assert_ne!(route, DecodeRoute::GeneralPart1);
        assert_eq!(
            decode_general_presentation(&jp2, &rendered).unwrap(),
            established
        );
        assert!(matches!(
            decode_general_presentation(
                &jp2,
                &DecodeOptions {
                    mode: DecodeMode::Components,
                    ..DecodeOptions::default()
                }
            ),
            Err(J2kError::InvalidParameter {
                parameter: "mode",
                ..
            })
        ));
        assert!(decode_general_presentation(&[], &rendered).is_err());
        let mut truncated = jp2.clone();
        truncated.truncate(jp2.len() - 9);
        assert!(decode_general_presentation(&truncated, &rendered).is_err());
    }
}
