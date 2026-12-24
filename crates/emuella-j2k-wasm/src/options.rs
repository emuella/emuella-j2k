//! The options of a decode.
//!
//! The names are the Python binding's in camel case, and the values and
//! defaults are the same. The facade checks bounds, indices and combinations
//! itself.

use emuella_j2k::{
    ComponentDomain, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions,
    FileMetadataLimits, IccRenderingIntent, PartialDecodeOptions, Region, ResolutionLevel,
    TileSelection,
};
use wasm_bindgen::prelude::*;

use crate::errors::invalid;
use crate::fields::{Fields, OPTIONS, narrow};

/// The default for `maxOutputSamples`. The facade's own default allows
/// intermediate storage that a 32-bit address space may not have.
pub(crate) const DEFAULT_MAX_OUTPUT_SAMPLES: u64 = 128 * 1024 * 1024;

/// The most components that a codestream can have.
pub(crate) const MAX_COMPONENTS: u32 = 16_384;

const ICC_NAMES: [&str; 2] = ["anyIccProfile", "iccBlackPointCompensation"];
/// The options of what renders whole layers of a JPX file.
pub(crate) const LAYER_NAMES: [&str; 3] = ["maxOutputSamples", ICC_NAMES[0], ICC_NAMES[1]];
const REQUEST_NAMES: [&str; 7] = [
    "region",
    "tile",
    "reduce",
    "components",
    "maxQualityLayers",
    "componentDomain",
    "maxOutputSamples",
];

/// A request, as the facade operation that answers it.
pub(crate) enum Request {
    Components(PartialDecodeOptions),
    Rendered(DecodeOptions),
    RenderedPartial(PartialDecodeOptions),
}

impl Request {
    /// Read the options of `describe` and `decode`.
    pub(crate) fn read(options: &JsValue) -> Result<Self, JsValue> {
        Self::read_with(options, &[]).map(|(request, _)| request)
    }

    /// The same, where the options may have the names `more` too.
    pub(crate) fn read_with(options: &JsValue, more: &[&str]) -> Result<(Self, Fields), JsValue> {
        let known: &[&[&str]] = &[&["mode"], &REQUEST_NAMES, &ICC_NAMES, more];
        let fields = Fields::read(OPTIONS, options, known)?;
        let mode = fields.choice("mode", &[("components", false), ("rendered", true)], false)?;
        let partial = partial(&fields)?;
        let icc = icc(&fields)?;
        let request = if mode {
            rendered(partial, &icc)?
        } else {
            Self::Components(partial)
        };
        Ok((request, fields))
    }

    /// Read the options of `decodeRgba`, which always renders.
    pub(crate) fn read_rendered(options: &JsValue) -> Result<Self, JsValue> {
        Self::read_rendered_with(options, &[]).map(|(request, _)| request)
    }

    /// The same, where the options may have the names `more` too.
    pub(crate) fn read_rendered_with(
        options: &JsValue,
        more: &[&str],
    ) -> Result<(Self, Fields), JsValue> {
        let fields = Fields::read(OPTIONS, options, &[&REQUEST_NAMES, &ICC_NAMES, more])?;
        let request = rendered(partial(&fields)?, &icc(&fields)?)?;
        Ok((request, fields))
    }
}

/// Read the options of `renderedShape`.
pub(crate) fn shape_options(options: &JsValue) -> Result<DecodeOptions, JsValue> {
    icc(&Fields::read(OPTIONS, options, &[&ICC_NAMES])?)
}

/// Read the options `LAYER_NAMES`.
pub(crate) fn layer(fields: &Fields) -> Result<DecodeOptions, JsValue> {
    Ok(icc(fields)?
        .with_mode(DecodeMode::Rendered)
        .with_target_layout(ComponentLayout::Planar)
        .with_limits(limits(fields)?))
}

/// Choose the facade's rendering for the whole image or for a part of it.
fn rendered(partial: PartialDecodeOptions, icc: &DecodeOptions) -> Result<Request, JsValue> {
    let whole = partial.region.is_none()
        && partial.tile.is_none()
        && partial.resolution == ResolutionLevel::Full;
    if !whole {
        return Ok(Request::RenderedPartial(
            partial
                .with_any_icc_profile(icc.any_icc_profile)
                .with_icc_black_point_compensation(icc.icc_black_point_compensation),
        ));
    }
    if partial.component_domain != ComponentDomain::Image {
        return Err(invalid(
            "a whole-image rendered request uses the image component domain",
        ));
    }
    Ok(Request::Rendered(
        icc.clone()
            .with_mode(DecodeMode::Rendered)
            .with_requested_components(partial.components)
            .with_max_quality_layers(partial.max_quality_layers)
            .with_target_layout(ComponentLayout::Planar)
            .with_limits(partial.limits),
    ))
}

fn partial(fields: &Fields) -> Result<PartialDecodeOptions, JsValue> {
    let region = fields.object("region", &["x", "y", "width", "height"])?;
    let region = region
        .map(|region| {
            Ok::<_, JsValue>(Region {
                x: region.required("x")?,
                y: region.required("y")?,
                width: region.required("width")?,
                height: region.required("height")?,
            })
        })
        .transpose()?;
    let tile = fields.object("tile", &["tileX", "tileY"])?;
    let tile = tile
        .map(|tile| {
            Ok::<_, JsValue>(TileSelection {
                tile_x: tile.required("tileX")?,
                tile_y: tile.required("tileY")?,
            })
        })
        .transpose()?;
    let reduce: u8 = fields.integer("reduce")?.unwrap_or(0);
    Ok(PartialDecodeOptions::default()
        .with_region(region)
        .with_tile(tile)
        .with_resolution(match reduce {
            0 => ResolutionLevel::Full,
            discard_levels => ResolutionLevel::Reduced { discard_levels },
        })
        .with_components(components(fields)?)
        .with_max_quality_layers(fields.integer("maxQualityLayers")?)
        .with_component_domain(fields.choice(
            "componentDomain",
            &[
                ("image", ComponentDomain::Image),
                ("codestream", ComponentDomain::Codestream),
            ],
            ComponentDomain::Image,
        )?)
        .with_limits(limits(fields)?))
}

fn limits(fields: &Fields) -> Result<DecodeLimits, JsValue> {
    // One thread: a module of this package cannot start another.
    Ok(DecodeLimits::default()
        .with_max_threads(1)
        .with_max_output_samples(
            fields
                .integer("maxOutputSamples")?
                .unwrap_or(DEFAULT_MAX_OUTPUT_SAMPLES),
        ))
}

fn components(fields: &Fields) -> Result<ComponentSelection, JsValue> {
    let indices = fields.list("components", MAX_COMPONENTS, |path, index| {
        narrow(path, index)
    })?;
    Ok(indices.map_or(ComponentSelection::All, ComponentSelection::Indices))
}

fn icc(fields: &Fields) -> Result<DecodeOptions, JsValue> {
    let intent = fields.choice(
        "anyIccProfile",
        &[
            ("perceptual", Some(IccRenderingIntent::Perceptual)),
            (
                "media_relative_colorimetric",
                Some(IccRenderingIntent::MediaRelativeColorimetric),
            ),
            ("saturation", Some(IccRenderingIntent::Saturation)),
            (
                "icc_absolute_colorimetric",
                Some(IccRenderingIntent::IccAbsoluteColorimetric),
            ),
        ],
        None,
    )?;
    Ok(DecodeOptions::default()
        .with_any_icc_profile(intent)
        .with_icc_black_point_compensation(fields.flag("iccBlackPointCompensation")?))
}

/// The limits on the boxes that are read from a JP2 or JPH file.
pub(crate) fn box_limits(options: &JsValue) -> Result<FileMetadataLimits, JsValue> {
    let fields = Fields::read(OPTIONS, options, &[&["maxBoxes", "maxBytes"]])?;
    let mut limits = FileMetadataLimits::default();
    if let Some(maximum) = fields.integer("maxBoxes")? {
        limits = limits.with_max_boxes(maximum);
    }
    if let Some(maximum) = fields.integer("maxBytes")? {
        limits = limits.with_max_bytes(maximum);
    }
    Ok(limits)
}
