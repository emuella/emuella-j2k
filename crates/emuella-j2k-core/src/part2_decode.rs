//! Decoding of raw codestreams that use the extensions of ISO/IEC
//! 15444-2:2021 which the general source path decodes: the variable DC
//! offsets, variable scalar quantisation, trellis coded quantisation,
//! arbitrary decomposition styles, whole-sample symmetric wavelet kernels,
//! multiple component transformations and non-linear point transformations of
//! Annexes B, C, D, F, G, J and K, precinct lengths, precinct-dependent
//! quantisation, the block coder extension of Annex P and the visual masking of
//! Annex E.
//!
//! The Part 1 parse that the other routes start with refuses every Part 2
//! extension by name, so each entry point asks [`open`] first and hands such
//! a codestream to the general source path. See
//! `docs/part2-offsets-and-deadzones.md`,
//! `docs/part2-trellis-quantisation.md`,
//! `docs/part2-arbitrary-decomposition.md`, `docs/part2-symmetric-kernels.md`,
//! `docs/part2-block-coder.md`, `docs/part2-precinct-quantisation.md`,
//! `docs/part2-visual-masking.md`, `docs/part2-component-transforms.md` and
//! `docs/part2-point-transforms.md`.

use super::*;
use crate::codestream::part2::{self, Part2Extension};

/// Whether the capabilities `rsiz` signal Part 2. No further bit declares
/// precinct lengths (Table A.2), so only the headers tell whether this module
/// decodes the codestream.
pub(super) fn declares(rsiz: u16) -> bool {
    rsiz & 0x8000 != 0
}

/// A codestream with Part 2 extensions, open for decoding.
pub(super) struct Part2Decoder<'a>(pub(super) codestream::GeneralPart1Source<SliceSource<'a>>);

/// Open `input` when it is a raw codestream that uses Part 2 extensions and
/// only those that this module decodes. Otherwise return `None`, which leaves
/// it to the established routes and their refusals. Unless Rsiz signals Part 2
/// this reads no further than SIZ.
pub(super) fn open(input: &[u8]) -> Result<Option<Part2Decoder<'_>>> {
    let declared = input.get(..8).is_some_and(|start| {
        start[..4] == [0xff, 0x4f, 0xff, 0x51] && declares(u16::from_be_bytes([start[6], start[7]]))
    });
    if !declared {
        return Ok(None);
    }
    let signalling = match part2::parse_part2_signalling(input) {
        Ok(Some(signalling)) => signalling,
        Err(error) if error.is_allocation_failure() => return Err(map_codestream_error(error)),
        Ok(None) | Err(_) => return Ok(None),
    };
    open_signalled(input, &signalling)
}

/// [`open`] for a codestream whose signalling is parsed.
pub(super) fn open_signalled<'a>(
    input: &'a [u8],
    signalling: &part2::Part2Signalling,
) -> Result<Option<Part2Decoder<'a>>> {
    let decoded = |used: &part2::Part2Use| {
        matches!(
            used.extension,
            Part2Extension::MultipleComponentTransform
                | Part2Extension::NonLinearPointTransform
                | Part2Extension::VariableDcOffset
                | Part2Extension::VariableScalarQuantisation
                | Part2Extension::TrellisCodedQuantisation
                | Part2Extension::ArbitraryDecomposition
                | Part2Extension::WholeSampleSymmetricKernel
                | Part2Extension::PrecinctLengths
                | Part2Extension::PrecinctDependentQuantisation
                | Part2Extension::BlockCoderExtensions
                | Part2Extension::VisualMasking
        )
    };
    if signalling.uses.is_empty() || !signalling.uses.iter().all(decoded) {
        return Ok(None);
    }
    codestream::GeneralPart1Source::open(SliceSource::new(input), Part1SourceIndexLimits::default())
        .map(|source| Some(Part2Decoder(source)))
        .map_err(map_codestream_error)
}

impl Part2Decoder<'_> {
    #[cfg(feature = "std")]
    pub(super) fn is_htj2k(&self) -> bool {
        self.0.codestream().kind == codestream::CodestreamKind::Htj2k
    }

    /// Plan a partial request, which this path serves in component mode.
    pub(super) fn plan_partial(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<GeneralPart1Partial<'_>> {
        plan_general_source_request(&self.0, options)
    }

    pub(super) fn decode_partial(
        &self,
        options: &PartialDecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        self.decode_plan(self.plan_partial(options)?, options, stop)
    }

    pub(super) fn decode_partial_into(
        &self,
        options: &PartialDecodeOptions,
        target: &mut ImageViewMut<'_>,
        storage: Option<&codestream::GeneralPart1Storage>,
    ) -> Result<()> {
        let options = options.clone().with_target_layout(target.layout());
        let plan = self.plan_partial(&options)?;
        self.decode_plan_into(plan, &options, target, storage)
    }

    /// Describe a rendered request, which takes one component as greyscale and
    /// three as RGB, on the image grid, as other raw codestreams render.
    fn rendered<'p>(&self, mut plan: GeneralPart1Partial<'p>) -> Result<GeneralPart1Partial<'p>> {
        general_presentation::refuse_raw_count(plan.info.components)?;
        for component in &mut plan.component_info {
            general_presentation::refuse_subsampling(
                component.horizontal_separation,
                component.vertical_separation,
            )?;
            component.source_component = None;
        }
        general_presentation::refuse_registration(self.0.header_bytes(), self.0.codestream())?;
        Ok(plan)
    }

    /// Plan a rendered part: every component of the part on the image grid.
    fn plan_rendered_partial(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<GeneralPart1Partial<'_>> {
        refuse_rendered_codestream_domain(options)?;
        refuse_rendered_partial_selection(options)?;
        self.rendered(self.plan_partial(options)?)
    }

    pub(super) fn rendered_partial_info(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<ImageInfo> {
        self.plan_rendered_partial(options).map(|plan| plan.info)
    }

    pub(super) fn rendered_partial_description(
        &self,
        options: &PartialDecodeOptions,
    ) -> Result<RenderedDescription> {
        self.plan_rendered_partial(options)
            .map(rendered_description)
    }

    pub(super) fn decode_rendered_partial(
        &self,
        options: &PartialDecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        self.decode_plan(self.plan_rendered_partial(options)?, options, stop)
    }

    pub(super) fn decode_rendered_partial_into(
        &self,
        options: &PartialDecodeOptions,
        target: &mut ImageViewMut<'_>,
    ) -> Result<()> {
        let plan = self.plan_rendered_partial(options)?;
        refuse_mixed_formats(&plan)?;
        self.decode_plan_into(plan, options, target, None)
    }

    /// Plan a full decode.
    fn plan(
        &self,
        input: &[u8],
        options: &DecodeOptions,
    ) -> Result<(GeneralPart1Partial<'_>, PartialDecodeOptions)> {
        validate_full_decode_options(input, options)?;
        let partial = PartialDecodeOptions::default()
            .with_components(options.requested_components.clone())
            .with_max_quality_layers(options.max_quality_layers)
            .with_target_layout(options.target_layout)
            .with_limits(options.limits);
        let mut plan = self.plan_partial(&partial)?;
        if options.mode == DecodeMode::Rendered {
            plan = self.rendered(plan)?;
        }
        Ok((plan, partial))
    }

    pub(super) fn decode(
        &self,
        input: &[u8],
        options: &DecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        let (plan, partial) = self.plan(input, options)?;
        self.decode_plan(plan, &partial, stop)
    }

    pub(super) fn decode_into(
        &self,
        input: &[u8],
        options: &DecodeOptions,
        target: &mut ImageViewMut<'_>,
        storage: Option<&codestream::GeneralPart1Storage>,
    ) -> Result<()> {
        let options = options.clone().with_target_layout(target.layout());
        let (plan, partial) = self.plan(input, &options)?;
        if options.mode == DecodeMode::Rendered {
            refuse_mixed_formats(&plan)?;
        }
        self.decode_plan_into(plan, &partial, target, storage)
    }

    pub(super) fn shape(&self, input: &[u8], options: &DecodeOptions) -> Result<DecodeShape> {
        let (plan, _) = self.plan(input, options)?;
        let components = self.0.admission().image_siz().component_count();
        Ok(DecodeShape {
            width: plan.info.width,
            height: plan.info.height,
            codestream_components: components,
            colour_channels: components,
            output_components: plan.info.components,
            sample_format: plan.info.sample_format,
            layout: options.target_layout,
            byte_order: plan.info.sample_format.byte_order,
            color_model: plan.info.color_model,
            mode: options.mode,
        })
    }

    pub(super) fn rendered_description(
        &self,
        input: &[u8],
        options: &DecodeOptions,
    ) -> Result<RenderedDescription> {
        let (plan, _) = self.plan(input, options)?;
        Ok(rendered_description(plan))
    }

    pub(super) fn component_info(
        &self,
        input: &[u8],
        options: &DecodeOptions,
    ) -> Result<Vec<ComponentInfo>> {
        self.plan(input, options)
            .map(|(plan, _)| plan.component_info)
    }

    fn decode_plan(
        &self,
        plan: GeneralPart1Partial<'_>,
        options: &PartialDecodeOptions,
        stop: Option<&AtomicBool>,
    ) -> Result<Image> {
        decode_general_source_plan(&self.0, plan, options, stop).map(|(image, _)| image)
    }

    fn decode_plan_into(
        &self,
        plan: GeneralPart1Partial<'_>,
        options: &PartialDecodeOptions,
        target: &mut ImageViewMut<'_>,
        storage: Option<&codestream::GeneralPart1Storage>,
    ) -> Result<()> {
        plan.validate_target(target)?;
        decode_general_source_plan_into(&self.0, plan, options, target, None, storage).map(drop)
    }
}

/// Keep the absolute grid origins that the raw Part 2 decoder returns.
fn rendered_description(plan: GeneralPart1Partial<'_>) -> RenderedDescription {
    RenderedDescription {
        image: plan.info,
        channels: plan.component_info,
    }
}

/// One target description gives one sample format to every rendered channel.
fn refuse_mixed_formats(plan: &GeneralPart1Partial<'_>) -> Result<()> {
    let mixed = plan
        .component_info
        .iter()
        .any(|component| component.sample_format != plan.info.sample_format);
    if mixed {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "caller-owned output requires one sample format across the rendered channels",
        ));
    }
    Ok(())
}
