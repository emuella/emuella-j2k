//! The classic Part 1 component-zero admissions. The retired routes for the
//! P0.13 high-component progression and the P0.10 subsampled reversible MCT
//! profiles answered an explicit planar request for component zero with the
//! codestream component before the inverse RCT. Their admission predicates
//! are kept, and the domain adapter serves each request that one admits on
//! the general Part 1 path. The shape adapter keeps the description that the
//! retired routes gave: for P0.10, its 64 by 64 native component plane
//! rather than the reference grid.
use super::*;

/// Whether a request has the form that both admissions take: an explicit
/// planar selection of component zero alone in component mode, without a
/// quality-layer limit or best-effort decode.
pub(super) fn is_component_zero_request(options: &DecodeOptions) -> bool {
    !options.allow_best_effort_backend_decode
        && options.mode == DecodeMode::Components
        && matches!(&options.requested_components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

/// The admitted request's codestream, raw or the primary codestream of a
/// JP2 file, and its shape: the P0.13 admission first, then the P0.10 one.
/// `None` for a request that neither admits.
fn admission<'a>(
    input: &'a [u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<(&'a [u8], DecodeShape)>> {
    if !is_component_zero_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let (width, height, components) =
        if codestream::is_supported_part1_p0_13_high_component_progression_profile(
            codestream_bytes,
            &parsed,
        ) {
            (1, 1, 257)
        } else if codestream::is_supported_part1_p0_10_subsampled_reversible_mct_component_profile(
            codestream_bytes,
            &parsed,
        ) {
            (64, 64, 3)
        } else {
            return Ok(None);
        };
    let sample_format = metadata
        .image
        .as_ref()
        .map(|image| image.sample_format)
        .ok_or_else(sample_size_overflow)?;
    Ok(Some((
        codestream_bytes,
        DecodeShape {
            width,
            height,
            codestream_components: components,
            colour_channels: components,
            output_components: 1,
            sample_format,
            layout: ComponentLayout::Planar,
            byte_order: sample_format.byte_order,
            color_model: ColorModel::Unknown,
            mode: DecodeMode::Components,
        },
    )))
}

/// Whether either admission admits a full-decode request.
pub(super) fn admits(input: &[u8], metadata: &Metadata, options: &DecodeOptions) -> Result<bool> {
    admission(input, metadata, options).map(|admitted| admitted.is_some())
}

/// The shape of an admitted request: component zero's own grid.
pub(super) fn shape(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<DecodeShape>> {
    admission(input, metadata, options).map(|admitted| admitted.map(|(_, shape)| shape))
}

/// Component zero before the inverse RCT, from the domain adapter, for an
/// admitted request. The general path describes the image on the reference
/// grid; the shape adapter describes it as the shape does, on component
/// zero's grid, which for P0.10 is the 64 by 64 native plane. The samples
/// and component descriptors are the general path's.
pub(super) fn decode(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    stop: Option<&AtomicBool>,
) -> Result<Option<Image>> {
    let Some((codestream_bytes, shape)) = admission(input, metadata, options)? else {
        return Ok(None);
    };
    let mut image = decode_component_zero_through_domain_adapter(codestream_bytes, options, stop)?;
    image.info = shape.image_info()?;
    Ok(Some(image))
}
