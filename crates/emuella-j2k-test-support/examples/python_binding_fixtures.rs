//! Materialise the Python binding's test inputs and the Rust facade's answers.
//!
//! The inputs and requests are the C ABI's project-authored general-path and
//! container fixtures. `manifest.json` records, for each input, the facade's
//! inspection and whole-image rendered shape and, for each request, the
//! facade's description and decode: the image, the component descriptors and
//! a `.planes` file of packed planes in output order, or the typed exception
//! and refused feature the binding should raise. The values are spelt out
//! here from the facade's records, not through the binding under test. A
//! request of a raw codestream also has, as `source`, the answers of the
//! facade's `SourceDecoder`, and each input that is a file has, as `source`,
//! those of its `SourceFileDecoder`. `support/python_icc.rs` adds a file with an ICC
//! profile and the options that render it.
//! `encode.json` records encodes in the same way; `support/python_encoding.rs`
//! describes it. `jpx.json` records JPX files and what the facade says of them;
//! `support/jpx_answers.rs` describes that. `mj2.json` records Motion JPEG 2000
//! files in the same way, and the calls that write some of them, which
//! `support/mj2_answers.rs` describes. `colour/colour.json` records ICC profiles
//! and the colours that they give, which `support/python_colour.rs` describes.
use std::path::{Path, PathBuf};

use emuella_j2k::{
    ColorModel, ComponentInfo, DecodeMode, DecodeOptions, GridResolution, Image, ImageData,
    ImageInfo, InputFormat, J2kError, Metadata, PartialDecodeOptions, SampleEndian, SliceSource,
    SourceFileDecoder, SupportStatus, UnsupportedFeature,
};
use serde_json::{Value, json};

#[allow(dead_code)]
mod capi {
    include!("../../emuella-j2k-capi/tests/native/general_fixtures.rs");
    include!("../../emuella-j2k-capi/tests/native/container_fixtures.rs");
    include!("../../emuella-j2k-capi/tests/native/jpx_fixtures.rs");
    include!("../../emuella-j2k-capi/tests/native/jpx_answers.rs");
    include!("../../emuella-j2k-capi/tests/native/mj2_fixtures.rs");
    include!("../../emuella-j2k-capi/tests/native/mj2_answers.rs");
    include!("../../emuella-j2k-capi/tests/native/part2_fixtures.rs");
}

#[path = "support/python_colour.rs"]
mod colour;
#[path = "support/python_encoding.rs"]
mod encoding;
#[path = "support/python_icc.rs"]
mod icc;
#[path = "support/icc_profile.rs"]
mod icc_profile;
#[path = "support/jpx_answers.rs"]
mod jpx;
#[path = "support/mj2_answers.rs"]
mod mj2;
#[path = "support/part2_answers.rs"]
mod part2;

fn feature(feature: UnsupportedFeature) -> &'static str {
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
        _ => "other",
    }
}

/// The exception class and refused feature the binding should raise.
fn refusal(error: &J2kError) -> Value {
    let (exception, refused) = match error {
        J2kError::InvalidParameter { .. } | J2kError::BufferTooSmall { .. } => {
            ("InvalidArgumentError", None)
        }
        J2kError::InvalidInput { .. } | J2kError::TruncatedInput { .. } => {
            ("InvalidInputError", None)
        }
        J2kError::Unsupported {
            feature: refused, ..
        } => ("UnsupportedError", Some(feature(*refused))),
        J2kError::Source { .. } => ("SourceError", None),
        J2kError::LimitExceeded { .. } => ("ResourceLimitError", None),
        J2kError::SampleOutOfRange { .. } => ("SampleRangeError", None),
        J2kError::LayerTargetTooSmall { .. } | J2kError::LayerTargetTooHigh { .. } => {
            ("LayerTargetError", None)
        }
        J2kError::Cancelled => ("CancelledError", None),
        _ => ("InternalError", None),
    };
    json!({"error": {"exception": exception, "feature": refused}})
}

fn color_model(model: ColorModel) -> &'static str {
    match model {
        ColorModel::Grayscale => "grayscale",
        ColorModel::Rgb => "rgb",
        ColorModel::Rgba => "rgba",
        ColorModel::RgbaPremultiplied => "rgba_premultiplied",
        ColorModel::YCbCr => "ycbcr",
        ColorModel::Cmyk => "cmyk",
        _ => "unknown",
    }
}

fn component(info: &ComponentInfo) -> Value {
    let format = info.sample_format;
    let container = match format.bits_per_sample {
        0..=8 => 8,
        9..=16 => 16,
        _ => 32,
    };
    let dtype = format!("{}int{container}", if format.signed { "" } else { "u" });
    json!({
        "source_component": info.source_component,
        "width": info.width,
        "height": info.height,
        "x_origin": info.x_origin,
        "y_origin": info.y_origin,
        "horizontal_separation": info.horizontal_separation,
        "vertical_separation": info.vertical_separation,
        "precision": format.bits_per_sample,
        "signed": format.signed,
        "dtype": dtype,
    })
}

fn image(info: &ImageInfo) -> Value {
    json!({
        "width": info.width,
        "height": info.height,
        "components": info.components,
        "precision": info.sample_format.bits_per_sample,
        "signed": info.sample_format.signed,
        "color_model": color_model(info.color_model),
    })
}

fn grid(resolution: Option<&GridResolution>) -> Value {
    resolution.map_or(Value::Null, |resolution| {
        json!({
            "vertical_numerator": resolution.vertical_numerator,
            "vertical_denominator": resolution.vertical_denominator,
            "horizontal_numerator": resolution.horizontal_numerator,
            "horizontal_denominator": resolution.horizontal_denominator,
            "vertical_exponent": resolution.vertical_exponent,
            "horizontal_exponent": resolution.horizontal_exponent,
        })
    })
}

fn info(metadata: &Metadata) -> Value {
    let format = match metadata.format {
        InputFormat::Jp2 => "jp2",
        InputFormat::J2kCodestream => "j2k",
        InputFormat::Jph => "jph",
        InputFormat::Htj2kCodestream => "htj2k",
        _ => "unknown",
    };
    let (support, refused, detail) = match &metadata.support {
        SupportStatus::Supported => ("supported", None, None),
        SupportStatus::Unsupported {
            feature: refused,
            detail,
        } => ("unsupported", Some(feature(*refused)), Some(detail.clone())),
        SupportStatus::Unknown { detail } => ("unknown", None, Some(detail.clone())),
        _ => ("unknown", None, None),
    };
    let container = metadata.container.as_ref().map(|container| {
        let resolution = container.resolution.as_ref();
        json!({
            "brand": container.brand,
            "compatible_brands": container.compatible_brands,
            "codestream_count": container.codestream_count,
            "capture_resolution": grid(resolution.and_then(|value| value.capture.as_ref())),
            "display_resolution":
                grid(resolution.and_then(|value| value.default_display.as_ref())),
        })
    });
    json!({
        "format": format,
        "support": support,
        "unsupported_feature": refused,
        "support_detail": detail,
        "image": metadata.image.as_ref().map(image),
        "codestream": metadata.codestream.as_ref().map(|codestream| {
            match codestream.kind {
                emuella_j2k::CodestreamKind::J2k => "j2k",
                emuella_j2k::CodestreamKind::Htj2k => "htj2k",
                _ => "unknown",
            }
        }),
        "container": container,
    })
}

fn rendered_shape(shape: emuella_j2k::Result<emuella_j2k::DecodeShape>) -> Value {
    match shape {
        Ok(shape) => json!({
            "width": shape.width,
            "height": shape.height,
            "codestream_components": shape.codestream_components,
            "colour_channels": shape.colour_channels,
            "output_components": shape.output_components,
            "precision": shape.sample_format.bits_per_sample,
            "signed": shape.sample_format.signed,
            "color_model": color_model(shape.color_model),
        }),
        Err(error) => refusal(&error),
    }
}

/// The binding's own refusal to describe a rendered request that the facade
/// admits.
fn rendered_undescribed() -> Value {
    json!({"error": {
        "exception": "UnsupportedError",
        "feature": "component_layout",
    }})
}

/// The facade's description of a component-mode request, or for a rendered
/// request its refusal, or the binding's own rendered-description refusal.
fn describe(
    bytes: &[u8],
    rendered: Option<emuella_j2k::Result<()>>,
    options: &emuella_j2k::PartialDecodeOptions,
) -> Value {
    if let Some(rendered) = rendered {
        return match rendered {
            Err(error) => refusal(&error),
            Ok(()) => rendered_undescribed(),
        };
    }
    let described = emuella_j2k::decode_partial_info(bytes, options).and_then(|info| {
        Ok((
            info,
            emuella_j2k::decode_partial_component_info(bytes, options)?,
        ))
    });
    description(described)
}

fn description(described: emuella_j2k::Result<(ImageInfo, Vec<ComponentInfo>)>) -> Value {
    match described {
        Ok((info, components)) => json!({
            "width": info.width,
            "height": info.height,
            "color_model": color_model(info.color_model),
            "components": components.iter().map(component).collect::<Vec<_>>(),
        }),
        Err(error) => refusal(&error),
    }
}

fn rendered_description(described: emuella_j2k::Result<emuella_j2k::RenderedDescription>) -> Value {
    description(described.map(|rendered| (rendered.image, rendered.channels)))
}

/// The facade's decode: the image with its packed planes written to `path`,
/// or its refusal.
fn decoded(result: emuella_j2k::Result<Image>, destination: &Path, name: &str) -> Value {
    let image = match result {
        Ok(image) => image,
        Err(error) => return refusal(&error),
    };
    let ImageData::Planes(planes) = image.data else {
        panic!("{name}: facade output is not planar");
    };
    std::fs::write(destination.join(name), planes.concat()).unwrap();
    let byte_orders = image
        .component_info
        .iter()
        .map(|info| match info.sample_format.byte_order {
            Some(SampleEndian::Big) => "big",
            _ => "little",
        })
        .collect::<Vec<_>>();
    json!({
        "width": image.info.width,
        "height": image.info.height,
        "color_model": color_model(image.info.color_model),
        "components": image.component_info.iter().map(component).collect::<Vec<_>>(),
        "planes": name,
        "byte_orders": byte_orders,
    })
}

/// A request of a file, in the terms of the facade's `SourceFileDecoder`.
enum FileRequest {
    Components(PartialDecodeOptions),
    Rendered(DecodeOptions),
    RenderedPartial(PartialDecodeOptions),
}

impl FileRequest {
    fn describe_rendered(&self, bytes: &[u8]) -> Option<Value> {
        Some(rendered_description(match self {
            Self::Components(_) => return None,
            Self::Rendered(options) => emuella_j2k::decode_rendered_description(bytes, options),
            Self::RenderedPartial(options) => {
                emuella_j2k::decode_rendered_partial_description(bytes, options)
            }
        }))
    }
}

/// The facade's `SourceFileDecoder` over a file, and what it says of it.
struct FileSource<'a> {
    decoder: SourceFileDecoder<SliceSource<'a>>,
    name: String,
    answers: usize,
}

impl<'a> FileSource<'a> {
    fn new(name: &str, bytes: &'a [u8]) -> Self {
        Self {
            decoder: SourceFileDecoder::open(SliceSource::new(bytes)).unwrap(),
            name: name.into(),
            answers: 0,
        }
    }

    fn opened(&self) -> Value {
        json!({
            "info": info(self.decoder.metadata()),
            "rendered_shape": rendered_shape(self.decoder.rendered_shape(&Default::default())),
        })
    }

    fn answer(&mut self, request: &FileRequest, destination: &Path) -> Value {
        let decoder = &self.decoder;
        let undescribed = |refused: Option<J2kError>| match refused {
            Some(error) => refusal(&error),
            None => rendered_undescribed(),
        };
        let (description, rendered, image) = match request {
            FileRequest::Components(options) => (
                description(
                    decoder
                        .partial_info(options)
                        .and_then(|info| Ok((info, decoder.partial_component_info(options)?))),
                ),
                None,
                decoder.decode_partial(options),
            ),
            FileRequest::Rendered(options) => (
                undescribed(decoder.rendered_shape(options).err()),
                Some(rendered_description(decoder.rendered_description(options))),
                decoder.decode_rendered(options),
            ),
            FileRequest::RenderedPartial(options) => (
                undescribed(decoder.rendered_partial_info(options).err()),
                Some(rendered_description(
                    decoder.rendered_partial_description(options),
                )),
                decoder.decode_rendered_partial(options),
            ),
        };
        let name = format!("{}-{}-source.planes", self.name, self.answers);
        self.answers += 1;
        json!({
            "describe": description,
            "describe_rendered": rendered,
            "decode": decoded(image, destination, &name),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn request(
    rendered: bool,
    region: Option<(u32, u32, u32, u32)>,
    tile: Option<(u32, u32)>,
    discard_levels: u8,
    components: &[u16],
    max_quality_layers: u16,
    codestream_domain: bool,
    max_threads: u32,
) -> Value {
    json!({
        "mode": if rendered { "rendered" } else { "components" },
        "region": region.map(|(x, y, width, height)| [x, y, width, height]),
        "tile": tile.map(|(tile_x, tile_y)| [tile_x, tile_y]),
        "reduce": discard_levels,
        "components": (!components.is_empty()).then_some(components),
        "max_quality_layers": (max_quality_layers != 0).then_some(max_quality_layers),
        "component_domain": if codestream_domain { "codestream" } else { "image" },
        "max_threads": (max_threads != 0).then_some(max_threads),
    })
}

fn main() {
    let destination = PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    std::fs::create_dir_all(&destination).unwrap();
    capi::write_missing_packets(&destination);
    encoding::write(&destination);
    colour::write(&destination);
    let mut fixtures = Vec::new();

    for general in capi::general_fixtures().into_iter().chain([
        capi::component_transform_fixture(),
        capi::point_transform_fixture(),
        capi::offset_and_deadzone_fixture(),
        capi::precinct_length_fixture(),
        capi::trellis_fixture(),
        capi::decomposition_fixture(),
        capi::kernel_fixture(),
        capi::precinct_fixture(),
        capi::masking_fixture(),
    ]) {
        let file = format!("{}.j2k", general.name);
        std::fs::write(destination.join(&file), &general.bytes).unwrap();
        let bytes = general.bytes.as_slice();
        let source =
            emuella_j2k::SourceDecoder::open(emuella_j2k::SliceSource::new(bytes)).unwrap();
        let mut cases = Vec::new();
        for (index, case) in capi::GENERAL_CASES.iter().enumerate() {
            let options = case.options();
            cases.push(json!({
                "request": request(
                    false,
                    case.region,
                    case.tile,
                    case.discard_levels,
                    case.components,
                    case.max_quality_layers,
                    case.codestream_domain,
                    case.max_threads,
                ),
                "describe": describe(bytes, None, &options),
                "decode": decoded(
                    emuella_j2k::decode_partial(bytes, &options),
                    &destination,
                    &format!("{}-{index}.planes", general.name),
                ),
                "source": {
                    "describe": description(source.info(&options).and_then(|info| {
                        Ok((info, source.component_info(&options)?))
                    })),
                    "decode": decoded(
                        source.decode(&options),
                        &destination,
                        &format!("{}-{index}-source.planes", general.name),
                    ),
                },
            }));
        }
        // The whole rendered image of a raw codestream, through `decode`.
        let rendered = emuella_j2k::DecodeOptions::default();
        cases.push(json!({
            "request": request(false, None, None, 0, &[], 0, false, 0)
                .as_object()
                .map(|object| {
                    let mut object = object.clone();
                    object.insert("mode".into(), "rendered".into());
                    Value::Object(object)
                })
                .unwrap(),
            "describe": describe(
                bytes,
                Some(emuella_j2k::decode_component_info(bytes, &rendered).map(|_| ())),
                &emuella_j2k::PartialDecodeOptions::default(),
            ),
            "describe_rendered": rendered_description(emuella_j2k::decode_rendered_description(bytes, &rendered)),
            "decode": decoded(
                emuella_j2k::decode(bytes, &rendered),
                &destination,
                &format!("{}-rendered.planes", general.name),
            ),
        }));
        fixtures.push(json!({
            "name": general.name,
            "file": file,
            "info": info(&emuella_j2k::inspect(bytes, &Default::default()).unwrap()),
            "rendered_shape": rendered_shape(emuella_j2k::decode_shape(bytes, &Default::default())),
            "cases": cases,
        }));
    }

    for container in capi::container_fixtures() {
        let file = format!("{}.{}", container.name, container.extension);
        std::fs::write(destination.join(&file), &container.bytes).unwrap();
        let bytes = container.bytes.as_slice();
        let mut source = FileSource::new(container.name, bytes);
        let mut cases = Vec::new();
        for (index, case) in capi::CONTAINER_CASES.iter().enumerate() {
            let options = case.partial_options();
            let whole = DecodeOptions::default()
                .with_mode(DecodeMode::Rendered)
                .with_requested_components(options.components.clone())
                .with_max_quality_layers(options.max_quality_layers)
                .with_limits(options.limits);
            let (rendered, asked) = if !case.rendered {
                (None, FileRequest::Components(options.clone()))
            } else if case.region.is_some() || case.discard_levels != 0 {
                (
                    Some(emuella_j2k::decode_rendered_partial_info(bytes, &options).map(|_| ())),
                    FileRequest::RenderedPartial(options.clone()),
                )
            } else {
                (
                    Some(emuella_j2k::decode_component_info(bytes, &whole).map(|_| ())),
                    FileRequest::Rendered(whole),
                )
            };
            cases.push(json!({
                "request": request(
                    case.rendered,
                    case.region,
                    None,
                    case.discard_levels,
                    case.components,
                    case.max_quality_layers,
                    case.codestream_domain,
                    case.max_threads,
                ),
                "describe": describe(bytes, rendered, &options),
                "describe_rendered": asked.describe_rendered(bytes),
                "decode": decoded(
                    case.facade(bytes),
                    &destination,
                    &format!("{}-{index}.planes", container.name),
                ),
                "source": source.answer(&asked, &destination),
            }));
        }
        fixtures.push(json!({
            "source": source.opened(),
            "name": container.name,
            "file": file,
            "info": info(&emuella_j2k::inspect(bytes, &Default::default()).unwrap()),
            "rendered_shape": rendered_shape(emuella_j2k::decode_shape(bytes, &Default::default())),
            "cases": cases,
        }));
    }

    fixtures.push(icc::fixture(&destination));
    jpx::write(&destination);
    mj2::write(&destination);
    part2::write(&destination);
    std::fs::write(
        destination.join("manifest.json"),
        serde_json::to_string_pretty(&json!({"fixtures": fixtures})).unwrap(),
    )
    .unwrap();
}
