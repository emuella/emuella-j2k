//! General decode for Python: inspection, whole-image and partial component
//! decode, and rendered decode of raw Part 1 and HTJ2K codestreams and JP2
//! and JPH files.
//!
//! Every operation calls the facade's in-memory functions on a private copy
//! of the input, so arrays hold the samples those functions return. This
//! module owns only the Python representation: request translation, sample
//! conversion to numpy arrays and typed exceptions. It adds no codec
//! behaviour.

use emuella_j2k_core::J2kError as CodecError;
use emuella_j2k_core::{
    CodestreamKind, ColorModel, ComponentDomain, ComponentInfo, ComponentLayout,
    ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions, DecodeShape, GridResolution,
    IccRenderingIntent, Image, ImageData, ImageInfo, InputFormat, InspectOptions, Metadata,
    PartialDecodeOptions, Region, ResolutionLevel, SampleEndian, SampleFormat, SupportStatus,
    TileSelection, UnsupportedFeature, decode, decode_component_info, decode_partial,
    decode_partial_component_info, decode_partial_info, decode_rendered_description,
    decode_rendered_partial, decode_rendered_partial_description, decode_rendered_partial_info,
    decode_shape, inspect,
};
use numpy::{IntoPyArray, PyArrayMethods};
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

use crate::dict::{kept, stored};

pyo3::create_exception!(
    emuella_j2k,
    J2kError,
    PyException,
    "Base class of the typed errors that the codec's classes and functions raise."
);
pyo3::create_exception!(
    emuella_j2k,
    InvalidArgumentError,
    J2kError,
    "A request argument or option combination is invalid."
);
pyo3::create_exception!(
    emuella_j2k,
    SampleRangeError,
    InvalidArgumentError,
    "A sample to encode is outside its component's precision. The attributes \
     `component`, `x` and `y` give its component, column and row."
);
pyo3::create_exception!(
    emuella_j2k,
    LayerTargetError,
    InvalidArgumentError,
    "A quality layer cannot meet its target. The attribute `layer` counts from \
     0 and `target` is its number. `needed` is the bytes that its headers alone \
     take, or None; `reached` is the ratio, in thousandths of a decibel, that \
     it has with every coding pass, or None."
);
pyo3::create_exception!(
    emuella_j2k,
    InvalidInputError,
    J2kError,
    "The input is damaged, malformed or truncated; decoding fails closed."
);
pyo3::create_exception!(
    emuella_j2k,
    UnsupportedError,
    J2kError,
    "The input or request is outside what the codec decodes. The `feature` \
     attribute names the refused category, or defaults to None for a user-created exception."
);
pyo3::create_exception!(
    emuella_j2k,
    SourceError,
    J2kError,
    "Reading the codec's input source failed."
);
pyo3::create_exception!(
    emuella_j2k,
    ResourceLimitError,
    J2kError,
    "The request needs more than a limit allows, or there was no storage for it."
);
pyo3::create_exception!(
    emuella_j2k,
    AllocationFailedError,
    ResourceLimitError,
    "There was no storage for the work, whatever the limits allow."
);
pyo3::create_exception!(
    emuella_j2k,
    CancelledError,
    J2kError,
    "A `CancelFlag` stopped the encode or decode."
);
pyo3::create_exception!(
    emuella_j2k,
    InternalError,
    J2kError,
    "An internal consistency check failed."
);

/// Register the general decode classes and exceptions on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<Decoder>()?;
    module.add_class::<DecodedImage>()?;
    module.add("J2kError", py.get_type::<J2kError>())?;
    module.add(
        "InvalidArgumentError",
        py.get_type::<InvalidArgumentError>(),
    )?;
    module.add("SampleRangeError", py.get_type::<SampleRangeError>())?;
    module.add("LayerTargetError", py.get_type::<LayerTargetError>())?;
    module.add("InvalidInputError", py.get_type::<InvalidInputError>())?;
    let unsupported = py.get_type::<UnsupportedError>();
    unsupported.setattr("feature", py.None())?;
    module.add("UnsupportedError", unsupported)?;
    module.add("SourceError", py.get_type::<SourceError>())?;
    module.add("ResourceLimitError", py.get_type::<ResourceLimitError>())?;
    module.add(
        "AllocationFailedError",
        py.get_type::<AllocationFailedError>(),
    )?;
    module.add("CancelledError", py.get_type::<CancelledError>())?;
    module.add("InternalError", py.get_type::<InternalError>())?;
    Ok(())
}

/// Map a facade error to its typed exception by variant.
pub(crate) fn codec_error(py: Python<'_>, error: CodecError) -> PyErr {
    let message = error.to_string();
    match error {
        CodecError::InvalidParameter { .. } | CodecError::BufferTooSmall { .. } => {
            InvalidArgumentError::new_err(message)
        }
        CodecError::InvalidInput { .. } | CodecError::TruncatedInput { .. } => {
            InvalidInputError::new_err(message)
        }
        CodecError::Unsupported { feature, .. } => unsupported(py, feature_name(feature), message),
        CodecError::Source { .. } => SourceError::new_err(message),
        CodecError::LimitExceeded { .. } => ResourceLimitError::new_err(message),
        CodecError::AllocationFailed { .. } => AllocationFailedError::new_err(message),
        CodecError::SampleOutOfRange { component, x, y } => with_attributes(
            py,
            SampleRangeError::new_err(message),
            &[
                ("component", Some(component.into())),
                ("x", Some(x.into())),
                ("y", Some(y.into())),
            ],
        ),
        CodecError::LayerTargetTooSmall {
            layer,
            needed,
            target,
        } => with_attributes(
            py,
            LayerTargetError::new_err(message),
            &[
                ("layer", Some(layer.into())),
                ("target", Some(target)),
                ("needed", Some(needed)),
                ("reached", None),
            ],
        ),
        CodecError::LayerTargetTooHigh {
            layer,
            reached,
            target,
        } => with_attributes(
            py,
            LayerTargetError::new_err(message),
            &[
                ("layer", Some(layer.into())),
                ("target", Some(target.into())),
                ("needed", None),
                ("reached", Some(reached.into())),
            ],
        ),
        CodecError::Cancelled => CancelledError::new_err(message),
        // `InternalInvariant`, and any variant a later core release adds.
        _ => InternalError::new_err(message),
    }
}

fn with_attributes(py: Python<'_>, error: PyErr, attributes: &[(&str, Option<u64>)]) -> PyErr {
    let value = error.value(py);
    match attributes
        .iter()
        .try_for_each(|(name, number)| value.setattr(*name, *number))
    {
        Ok(()) => error,
        Err(failure) => failure,
    }
}

pub(crate) fn unsupported(py: Python<'_>, feature: &'static str, message: String) -> PyErr {
    let error = UnsupportedError::new_err(message);
    match error.value(py).setattr("feature", feature) {
        Ok(()) => error,
        Err(failure) => failure,
    }
}

pub(crate) fn invalid(message: &str) -> PyErr {
    InvalidArgumentError::new_err(message.to_owned())
}

/// A refusal of damaged input.
pub(crate) fn malformed(message: &str) -> PyErr {
    InvalidInputError::new_err(message.to_owned())
}

pub(crate) fn internal(message: &str) -> PyErr {
    InternalError::new_err(message.to_owned())
}

fn feature_name(feature: UnsupportedFeature) -> &'static str {
    match feature {
        UnsupportedFeature::InputFormat => "input_format",
        UnsupportedFeature::OutputFormat => "output_format",
        UnsupportedFeature::ContainerBox => "container_box",
        UnsupportedFeature::MarkerSegment => "marker_segment",
        UnsupportedFeature::ProgressionOrder => "progression_order",
        UnsupportedFeature::WaveletTransform => "wavelet_transform",
        UnsupportedFeature::EntropyCoder => "entropy_coder",
        UnsupportedFeature::ColorModel => "color_model",
        UnsupportedFeature::ComponentLayout => "component_layout",
        UnsupportedFeature::PartialDecodeMode => "partial_decode_mode",
        UnsupportedFeature::IncrementalInput => "incremental_input",
        // A feature added by a later core release has no dedicated name yet.
        _ => "other",
    }
}

fn color_model_name(model: ColorModel) -> &'static str {
    match model {
        ColorModel::Grayscale => "grayscale",
        ColorModel::Rgb => "rgb",
        ColorModel::Rgba => "rgba",
        ColorModel::RgbaPremultiplied => "rgba_premultiplied",
        ColorModel::YCbCr => "ycbcr",
        ColorModel::Cmyk => "cmyk",
        // Unknown, and any model a later core release adds.
        _ => "unknown",
    }
}

fn format_name(format: InputFormat) -> &'static str {
    match format {
        InputFormat::Jp2 => "jp2",
        InputFormat::J2kCodestream => "j2k",
        InputFormat::Jph => "jph",
        InputFormat::Htj2kCodestream => "htj2k",
        // Unknown, and any format a later core release adds.
        _ => "unknown",
    }
}

/// The numpy dtype that holds samples of `format`: the stored width rounded
/// up to 8, 16 or 32 bits, with the format's signedness.
fn dtype_name(format: SampleFormat) -> &'static str {
    match (format.bytes_per_sample(), format.signed) {
        (1, false) => "uint8",
        (1, true) => "int8",
        (2, false) => "uint16",
        (2, true) => "int16",
        (_, false) => "uint32",
        (_, true) => "int32",
    }
}

/// A translated request: native components, the whole rendered image, or a
/// rendered window or reduction.
pub(crate) enum Request {
    Components(PartialDecodeOptions),
    Rendered(DecodeOptions),
    RenderedPartial(PartialDecodeOptions),
}

/// Translate the arguments that every request takes. The facade checks region
/// bounds, tile positions, reductions, component indices, layer limits and
/// limit values itself and refuses them typed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn partial_options(
    region: Option<(u32, u32, u32, u32)>,
    tile: Option<(u32, u32)>,
    reduce: u8,
    components: Option<Vec<u16>>,
    max_quality_layers: Option<u16>,
    component_domain: &str,
    max_threads: Option<usize>,
    max_output_samples: Option<u64>,
) -> PyResult<PartialDecodeOptions> {
    let component_domain = match component_domain {
        "image" => ComponentDomain::Image,
        "codestream" => ComponentDomain::Codestream,
        _ => return Err(invalid("component_domain must be 'image' or 'codestream'")),
    };
    let mut limits = DecodeLimits::default();
    if let Some(max_threads) = max_threads {
        limits = limits.with_max_threads(max_threads);
    }
    if let Some(max_output_samples) = max_output_samples {
        limits = limits.with_max_output_samples(max_output_samples);
    }
    Ok(PartialDecodeOptions::default()
        .with_region(region.map(|(x, y, width, height)| Region {
            x,
            y,
            width,
            height,
        }))
        .with_tile(tile.map(|(tile_x, tile_y)| TileSelection { tile_x, tile_y }))
        .with_resolution(match reduce {
            0 => ResolutionLevel::Full,
            discard_levels => ResolutionLevel::Reduced { discard_levels },
        })
        .with_components(components.map_or(ComponentSelection::All, ComponentSelection::Indices))
        .with_max_quality_layers(max_quality_layers)
        .with_component_domain(component_domain)
        .with_limits(limits))
}

/// A rendering with the facade's options for ICC profiles.
pub(crate) fn rendered_options(
    any_icc_profile: Option<&str>,
    icc_black_point_compensation: bool,
) -> PyResult<DecodeOptions> {
    let intent = any_icc_profile
        .map(|intent| match intent {
            "perceptual" => Ok(IccRenderingIntent::Perceptual),
            "media_relative_colorimetric" => Ok(IccRenderingIntent::MediaRelativeColorimetric),
            "saturation" => Ok(IccRenderingIntent::Saturation),
            "icc_absolute_colorimetric" => Ok(IccRenderingIntent::IccAbsoluteColorimetric),
            _ => Err(invalid(
                "any_icc_profile must be 'perceptual', 'media_relative_colorimetric', \
                 'saturation' or 'icc_absolute_colorimetric'",
            )),
        })
        .transpose()?;
    Ok(DecodeOptions::default()
        .with_any_icc_profile(intent)
        .with_icc_black_point_compensation(icc_black_point_compensation))
}

/// Choose the facade's operation for `partial` in `mode`. A rendering of the
/// whole image or of a part takes the options of `rendered`.
pub(crate) fn request(
    mode: &str,
    partial: PartialDecodeOptions,
    rendered: DecodeOptions,
) -> PyResult<Request> {
    let whole = partial.region.is_none()
        && partial.tile.is_none()
        && partial.resolution == ResolutionLevel::Full;
    match mode {
        "components" => Ok(Request::Components(partial)),
        "rendered" if !whole => Ok(Request::RenderedPartial(
            partial
                .with_any_icc_profile(rendered.any_icc_profile)
                .with_icc_black_point_compensation(rendered.icc_black_point_compensation),
        )),
        "rendered" if partial.component_domain != ComponentDomain::Image => Err(invalid(
            "a whole-image rendered request uses the image component domain",
        )),
        "rendered" => Ok(Request::Rendered(
            rendered
                .with_mode(DecodeMode::Rendered)
                .with_requested_components(partial.components)
                .with_max_quality_layers(partial.max_quality_layers)
                .with_target_layout(ComponentLayout::Planar)
                .with_limits(partial.limits),
        )),
        _ => Err(invalid("mode must be 'components' or 'rendered'")),
    }
}

/// The refusal to describe a rendered request that the facade admits.
pub(crate) fn undescribed(py: Python<'_>) -> PyErr {
    unsupported(
        py,
        "component_layout",
        "use describe_rendered() for rendered channels".into(),
    )
}

/// Describe the shape of a whole rendered image.
pub(crate) fn shape_dict<'py>(
    py: Python<'py>,
    shape: &DecodeShape,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("width", shape.width)?;
    dict.set_item("height", shape.height)?;
    dict.set_item("codestream_components", shape.codestream_components)?;
    dict.set_item("colour_channels", shape.colour_channels)?;
    dict.set_item("output_components", shape.output_components)?;
    dict.set_item("precision", shape.sample_format.bits_per_sample)?;
    dict.set_item("signed", shape.sample_format.signed)?;
    dict.set_item("color_model", color_model_name(shape.color_model))?;
    Ok(dict)
}

/// Describe native components or rendered channels in output order.
pub(crate) fn description<'py>(
    py: Python<'py>,
    image: &ImageInfo,
    components: &[ComponentInfo],
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("width", image.width)?;
    dict.set_item("height", image.height)?;
    dict.set_item("color_model", color_model_name(image.color_model))?;
    dict.set_item("components", component_list(py, components)?)?;
    Ok(dict)
}

fn component_dict<'py>(py: Python<'py>, info: &ComponentInfo) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("source_component", info.source_component)?;
    dict.set_item("width", info.width)?;
    dict.set_item("height", info.height)?;
    dict.set_item("x_origin", info.x_origin)?;
    dict.set_item("y_origin", info.y_origin)?;
    dict.set_item("horizontal_separation", info.horizontal_separation)?;
    dict.set_item("vertical_separation", info.vertical_separation)?;
    dict.set_item("precision", info.sample_format.bits_per_sample)?;
    dict.set_item("signed", info.sample_format.signed)?;
    dict.set_item("dtype", dtype_name(info.sample_format))?;
    Ok(dict)
}

fn component_list<'py>(
    py: Python<'py>,
    components: &[ComponentInfo],
) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for component in components {
        list.append(component_dict(py, component)?)?;
    }
    Ok(list)
}

fn image_dict<'py>(py: Python<'py>, info: &ImageInfo) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("width", info.width)?;
    dict.set_item("height", info.height)?;
    dict.set_item("components", info.components)?;
    dict.set_item("precision", info.sample_format.bits_per_sample)?;
    dict.set_item("signed", info.sample_format.signed)?;
    dict.set_item("color_model", color_model_name(info.color_model))?;
    Ok(dict)
}

pub(crate) fn grid_dict<'py>(
    py: Python<'py>,
    resolution: Option<&GridResolution>,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some(resolution) = resolution else {
        return Ok(None);
    };
    let dict = PyDict::new(py);
    dict.set_item("vertical_numerator", resolution.vertical_numerator)?;
    dict.set_item("vertical_denominator", resolution.vertical_denominator)?;
    dict.set_item("horizontal_numerator", resolution.horizontal_numerator)?;
    dict.set_item("horizontal_denominator", resolution.horizontal_denominator)?;
    dict.set_item("vertical_exponent", resolution.vertical_exponent)?;
    dict.set_item("horizontal_exponent", resolution.horizontal_exponent)?;
    Ok(Some(dict))
}

pub(crate) fn metadata_dict<'py>(
    py: Python<'py>,
    metadata: &Metadata,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    dict.set_item("format", format_name(metadata.format))?;
    let (support, feature, detail) = match &metadata.support {
        SupportStatus::Supported => ("supported", None, None),
        SupportStatus::Unsupported { feature, detail } => (
            "unsupported",
            Some(feature_name(*feature)),
            Some(detail.as_str()),
        ),
        SupportStatus::Unknown { detail } => ("unknown", None, Some(detail.as_str())),
        // A status a later core release adds.
        _ => ("unknown", None, None),
    };
    dict.set_item("support", support)?;
    dict.set_item("unsupported_feature", feature)?;
    dict.set_item("support_detail", detail)?;
    dict.set_item(
        "image",
        metadata
            .image
            .as_ref()
            .map(|image| image_dict(py, image))
            .transpose()?,
    )?;
    dict.set_item(
        "codestream",
        metadata
            .codestream
            .as_ref()
            .map(|codestream| match codestream.kind {
                CodestreamKind::J2k => "j2k",
                CodestreamKind::Htj2k => "htj2k",
                // A kind a later core release adds.
                _ => "unknown",
            }),
    )?;
    let container = match &metadata.container {
        None => None,
        Some(container) => {
            let item = PyDict::new(py);
            item.set_item("brand", container.brand.as_deref())?;
            item.set_item("compatible_brands", container.compatible_brands.clone())?;
            item.set_item("codestream_count", container.codestream_count)?;
            let resolution = container.resolution.as_ref();
            item.set_item(
                "capture_resolution",
                grid_dict(py, resolution.and_then(|value| value.capture.as_ref()))?,
            )?;
            item.set_item(
                "display_resolution",
                grid_dict(
                    py,
                    resolution.and_then(|value| value.default_display.as_ref()),
                )?,
            )?;
            Some(item)
        }
    };
    dict.set_item("container", container)?;
    Ok(dict)
}

/// Read the stored bits of one multi-byte sample before interpreting its sign.
fn sample_bits(sample: &[u8], order: SampleEndian) -> u32 {
    let fold = |value: u32, &byte: &u8| (value << 8) | u32::from(byte);
    match order {
        SampleEndian::Big => sample.iter().fold(0, fold),
        SampleEndian::Little => sample.iter().rev().fold(0, fold),
    }
}

/// Convert one packed plane into a two-dimensional numpy array of its
/// component's dtype, reading each sample in the component's byte order and
/// sign-extending signed samples from their stored width.
fn plane_array<'py>(
    py: Python<'py>,
    bytes: Vec<u8>,
    info: &ComponentInfo,
) -> PyResult<Bound<'py, PyAny>> {
    let format = info.sample_format;
    let size = format.bytes_per_sample();
    let width = usize::try_from(info.width).map_err(|_| internal("plane width overflows"))?;
    let height = usize::try_from(info.height).map_err(|_| internal("plane height overflows"))?;
    let expected = width
        .checked_mul(height)
        .and_then(|samples| samples.checked_mul(size))
        .ok_or_else(|| internal("plane size overflows the address space"))?;
    if bytes.len() != expected {
        return Err(internal(
            "decoded plane length does not match its component descriptor",
        ));
    }
    let order = match (size, format.byte_order) {
        (_, Some(order)) => order,
        (1, None) => SampleEndian::Little, // Unused for single-byte samples.
        _ => return Err(internal("a multi-byte sample format has no byte order")),
    };
    let shape = [height, width];
    let unsigned = |sample: &[u8]| sample_bits(sample, order);
    let failed = |error| codec_error(py, error);
    let array = match (size, format.signed) {
        (1, false) => bytes.into_pyarray(py).reshape(shape)?.into_any(),
        (1, true) => bytes
            .into_iter()
            .map(|sample| sample as i8)
            .collect::<Vec<_>>()
            .into_pyarray(py)
            .reshape(shape)?
            .into_any(),
        (2, false) => stored(
            bytes
                .chunks_exact(size)
                .map(|sample| unsigned(sample) as u16),
        )
        .map_err(failed)?
        .into_pyarray(py)
        .reshape(shape)?
        .into_any(),
        (2, true) => stored(
            bytes
                .chunks_exact(size)
                .map(|sample| unsigned(sample) as u16 as i16),
        )
        .map_err(failed)?
        .into_pyarray(py)
        .reshape(shape)?
        .into_any(),
        (3 | 4, false) => stored(bytes.chunks_exact(size).map(unsigned))
            .map_err(failed)?
            .into_pyarray(py)
            .reshape(shape)?
            .into_any(),
        (3 | 4, true) => stored(bytes.chunks_exact(size).map(|sample| {
            let shift = 32 - 8 * sample.len() as u32;
            ((unsigned(sample) << shift) as i32) >> shift
        }))
        .map_err(failed)?
        .into_pyarray(py)
        .reshape(shape)?
        .into_any(),
        _ => return Err(internal("sample width is outside 8 to 32 bits")),
    };
    Ok(array)
}

/// A decoder over one raw Part 1 or HTJ2K codestream, or one JP2 or JPH file.
///
/// `Decoder(data)` copies `data` and inspects it once; damaged input raises
/// `InvalidInputError`. Each request then runs the facade's in-memory decode
/// on that copy without holding the GIL. Requests share these keyword
/// arguments:
///
/// - `mode`: `"components"` (default) for native codestream components, or
///   `"rendered"` for the presentation the facade admits;
/// - `region`: `(x, y, width, height)` on the full-resolution reference grid,
///   relative to the image origin; or `tile`: `(tile_x, tile_y)`;
/// - `reduce`: the number of resolution levels to discard;
/// - `components`: a sequence of source component indices, in output order;
/// - `max_quality_layers`: a positive leading-layer limit;
/// - `component_domain`: `"image"` (default) or `"codestream"`;
/// - `max_threads` and `max_output_samples`: decode limits;
/// - `any_icc_profile`: the intent with which to render the image or a part of
///   it through an ICC profile that Part 1 readers need not support,
///   `"perceptual"`, `"media_relative_colorimetric"`, `"saturation"` or
///   `"icc_absolute_colorimetric"`; without it, such a profile is refused;
/// - `icc_black_point_compensation`: whether that rendering maps the profile's
///   black to that of the output.
#[pyclass(frozen, module = "emuella_j2k")]
pub(crate) struct Decoder {
    bytes: Vec<u8>,
    metadata: Metadata,
}

#[pymethods]
impl Decoder {
    #[new]
    fn new(py: Python<'_>, data: &[u8]) -> PyResult<Self> {
        let bytes = kept(data).map_err(|error| codec_error(py, error))?;
        let metadata = py
            .detach(|| inspect(&bytes, &InspectOptions::default()))
            .map_err(|error| codec_error(py, error))?;
        Ok(Self { bytes, metadata })
    }

    /// The inspection: format, rendering support, image, codestream kind and
    /// container properties, as a new dictionary.
    #[getter]
    fn info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        metadata_dict(py, &self.metadata)
    }

    /// The whole-image rendered output shape, without decoding samples.
    #[pyo3(signature = (*, any_icc_profile=None, icc_black_point_compensation=false))]
    fn rendered_shape<'py>(
        &self,
        py: Python<'py>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let options = rendered_options(any_icc_profile, icc_black_point_compensation)?;
        let shape = py
            .detach(|| decode_shape(&self.bytes, &options))
            .map_err(|error| codec_error(py, error))?;
        shape_dict(py, &shape)
    }

    /// Describe the channels of `decode(mode="rendered", ...)` in output
    /// order without reconstructing pixels. Packet or palette-index damage
    /// can still prevent decoding.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, any_icc_profile=None, icc_black_point_compensation=false))]
    fn describe_rendered<'py>(
        &self,
        py: Python<'py>,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let request = request(
            "rendered",
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let rendered = py
            .detach(|| match &request {
                Request::Rendered(options) => decode_rendered_description(&self.bytes, options),
                Request::RenderedPartial(options) => {
                    decode_rendered_partial_description(&self.bytes, options)
                }
                Request::Components(_) => unreachable!("rendered mode requested"),
            })
            .map_err(|error| codec_error(py, error))?;
        description(py, &rendered.image, &rendered.channels)
    }

    /// Describe the image and components a component-mode `decode` with the
    /// same arguments returns, without decoding samples. A rendered request
    /// retains its previous refusal. Use `describe_rendered` for those channels.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, mode="components", region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, any_icc_profile=None, icc_black_point_compensation=false))]
    fn describe<'py>(
        &self,
        py: Python<'py>,
        mode: &str,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let request = request(
            mode,
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let bytes = self.bytes.as_slice();
        let described = py.detach(|| match &request {
            Request::Components(options) => Ok(Some((
                decode_partial_info(bytes, options)?,
                decode_partial_component_info(bytes, options)?,
            ))),
            Request::Rendered(options) => {
                decode_component_info(bytes, options)?;
                Ok(None)
            }
            Request::RenderedPartial(options) => {
                decode_rendered_partial_info(bytes, options)?;
                Ok(None)
            }
        });
        let Some((image, components)) = described.map_err(|error| codec_error(py, error))? else {
            return Err(undescribed(py));
        };
        description(py, &image, &components)
    }

    /// Decode one request into a `DecodedImage` whose planes are numpy arrays.
    ///
    /// Component mode calls the facade's `decode_partial`; rendered mode calls
    /// its `decode` for the whole image, or `decode_rendered_partial` for a
    /// window or reduction. Refusals raise typed exceptions: rendering any-ICC
    /// colour without `any_icc_profile`, for example, raises
    /// `UnsupportedError` with feature `"color_model"`.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, mode="components", region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, any_icc_profile=None, icc_black_point_compensation=false))]
    fn decode(
        &self,
        py: Python<'_>,
        mode: &str,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<DecodedImage> {
        let request = request(
            mode,
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let bytes = self.bytes.as_slice();
        let image = py
            .detach(|| match &request {
                Request::Components(options) => decode_partial(bytes, options),
                Request::Rendered(options) => decode(bytes, options),
                Request::RenderedPartial(options) => decode_rendered_partial(bytes, options),
            })
            .map_err(|error| codec_error(py, error))?;
        DecodedImage::new(py, image)
    }
}

/// The result of a `decode`: one two-dimensional numpy array per output
/// component, in output order, with the descriptors that size them.
#[pyclass(frozen, module = "emuella_j2k")]
pub(crate) struct DecodedImage {
    width: u32,
    height: u32,
    color_model: &'static str,
    components: Vec<ComponentInfo>,
    planes: Py<PyTuple>,
}

impl DecodedImage {
    pub(crate) fn new(py: Python<'_>, image: Image) -> PyResult<Self> {
        let ImageData::Planes(planes) = image.data else {
            return Err(internal("facade decode returned a non-planar image"));
        };
        if planes.len() != image.component_info.len() {
            return Err(internal(
                "facade decode returned a plane count unlike its descriptors",
            ));
        }
        let arrays = planes
            .into_iter()
            .zip(&image.component_info)
            .map(|(plane, info)| plane_array(py, plane, info))
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Self {
            width: image.info.width,
            height: image.info.height,
            color_model: color_model_name(image.info.color_model),
            components: image.component_info,
            planes: PyTuple::new(py, arrays)?.unbind(),
        })
    }
}

#[pymethods]
impl DecodedImage {
    /// The image width the facade reports for the decoded window.
    #[getter]
    fn width(&self) -> u32 {
        self.width
    }

    /// The image height the facade reports for the decoded window.
    #[getter]
    fn height(&self) -> u32 {
        self.height
    }

    /// The colour model of the decoded output.
    #[getter]
    fn color_model(&self) -> &'static str {
        self.color_model
    }

    /// One descriptor dictionary per plane in output order.
    #[getter]
    fn components<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        component_list(py, &self.components)
    }

    /// One `(height, width)` numpy array per output component.
    #[getter]
    fn planes(&self, py: Python<'_>) -> Py<PyTuple> {
        self.planes.clone_ref(py)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_samples_follow_the_declared_byte_order() {
        // Owned planes currently use little-endian storage. Supply both
        // orders here to exercise the other branch independently of the host.
        for (bytes, big, little) in [
            (&[0x81, 0x23][..], 0x8123, 0x2381),
            (&[0x81, 0x23, 0x45], 0x812345, 0x452381),
            (&[0x81, 0x23, 0x45, 0x67], 0x81234567, 0x67452381),
        ] {
            assert_eq!(sample_bits(bytes, SampleEndian::Big), big);
            assert_eq!(sample_bits(bytes, SampleEndian::Little), little);
        }
    }
}
