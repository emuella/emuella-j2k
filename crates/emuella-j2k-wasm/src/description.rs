//! The facade's descriptions as JavaScript objects.
//!
//! Every number here is at most 2^32 - 1, so a JavaScript number holds it
//! exactly.

use emuella_j2k::{
    CodestreamKind, ColorModel, ComponentInfo, DecodeShape, GridResolution, ImageInfo, InputFormat,
    Metadata, SampleFormat, SupportStatus,
};
use js_sys::{Array, Object};
use wasm_bindgen::prelude::*;

use crate::errors::{feature_name, set};

/// An object of `fields`, in order.
pub(crate) fn object(fields: &[(&str, JsValue)]) -> JsValue {
    let object = JsValue::from(Object::new());
    for (name, value) in fields {
        set(&object, name, value);
    }
    object
}

/// Each of `items` as `describe` has it.
pub(crate) fn list<T>(
    items: impl IntoIterator<Item = T>,
    describe: impl Fn(T) -> Result<JsValue, JsValue>,
) -> Result<JsValue, JsValue> {
    let list = Array::new();
    for item in items {
        list.push(&describe(item)?);
    }
    Ok(list.into())
}

/// `null`, or what `describe` makes of the value.
pub(crate) fn or_null<T>(
    value: Option<T>,
    describe: impl FnOnce(T) -> Result<JsValue, JsValue>,
) -> Result<JsValue, JsValue> {
    value.map_or(Ok(JsValue::NULL), describe)
}

/// `null`, or a value that is a number, a string or a boolean.
pub(crate) fn optional<T: Into<JsValue>>(value: Option<T>) -> JsValue {
    value.map_or(JsValue::NULL, Into::into)
}

/// The bytes of a brand, a type or another short code, a character each.
pub(crate) fn code<const N: usize>(code: [u8; N]) -> JsValue {
    JsValue::from_str(&code.map(char::from).iter().collect::<String>())
}

fn text(value: Option<&str>) -> JsValue {
    value.map_or(JsValue::NULL, JsValue::from_str)
}

pub(crate) fn color_model(model: ColorModel) -> JsValue {
    JsValue::from_str(match model {
        ColorModel::Grayscale => "grayscale",
        ColorModel::Rgb => "rgb",
        ColorModel::Rgba => "rgba",
        ColorModel::RgbaPremultiplied => "rgba_premultiplied",
        ColorModel::YCbCr => "ycbcr",
        ColorModel::Cmyk => "cmyk",
        // `Unknown`, and any model that a later release adds.
        _ => "unknown",
    })
}

/// The kind of typed array that holds samples of `format`.
pub(crate) fn array_name(format: SampleFormat) -> &'static str {
    match (format.bytes_per_sample(), format.signed) {
        (1, false) => "Uint8Array",
        (1, true) => "Int8Array",
        (2, false) => "Uint16Array",
        (2, true) => "Int16Array",
        (_, false) => "Uint32Array",
        (_, true) => "Int32Array",
    }
}

fn component(info: &ComponentInfo) -> JsValue {
    object(&[
        (
            "sourceComponent",
            info.source_component.map_or(JsValue::NULL, JsValue::from),
        ),
        ("width", info.width.into()),
        ("height", info.height.into()),
        ("xOrigin", info.x_origin.into()),
        ("yOrigin", info.y_origin.into()),
        ("horizontalSeparation", info.horizontal_separation.into()),
        ("verticalSeparation", info.vertical_separation.into()),
        ("precision", info.sample_format.bits_per_sample.into()),
        ("signed", info.sample_format.signed.into()),
        ("arrayType", array_name(info.sample_format).into()),
    ])
}

pub(crate) fn components(components: &[ComponentInfo]) -> JsValue {
    components.iter().map(component).collect::<Array>().into()
}

/// The image and components of a component-mode request.
pub(crate) fn request(image: &ImageInfo, described: &[ComponentInfo]) -> JsValue {
    object(&[
        ("width", image.width.into()),
        ("height", image.height.into()),
        ("colorModel", color_model(image.color_model)),
        ("components", components(described)),
    ])
}

pub(crate) fn shape(shape: &DecodeShape) -> JsValue {
    object(&[
        ("width", shape.width.into()),
        ("height", shape.height.into()),
        ("codestreamComponents", shape.codestream_components.into()),
        ("colourChannels", shape.colour_channels.into()),
        ("outputComponents", shape.output_components.into()),
        ("precision", shape.sample_format.bits_per_sample.into()),
        ("signed", shape.sample_format.signed.into()),
        ("colorModel", color_model(shape.color_model)),
    ])
}

fn image(info: &ImageInfo) -> JsValue {
    object(&[
        ("width", info.width.into()),
        ("height", info.height.into()),
        ("components", info.components.into()),
        ("precision", info.sample_format.bits_per_sample.into()),
        ("signed", info.sample_format.signed.into()),
        ("colorModel", color_model(info.color_model)),
    ])
}

pub(crate) fn grid(resolution: Option<&GridResolution>) -> JsValue {
    let Some(resolution) = resolution else {
        return JsValue::NULL;
    };
    object(&[
        ("verticalNumerator", resolution.vertical_numerator.into()),
        (
            "verticalDenominator",
            resolution.vertical_denominator.into(),
        ),
        (
            "horizontalNumerator",
            resolution.horizontal_numerator.into(),
        ),
        (
            "horizontalDenominator",
            resolution.horizontal_denominator.into(),
        ),
        ("verticalExponent", resolution.vertical_exponent.into()),
        ("horizontalExponent", resolution.horizontal_exponent.into()),
    ])
}

pub(crate) fn metadata(metadata: &Metadata) -> JsValue {
    let format = match metadata.format {
        InputFormat::Jp2 => "jp2",
        InputFormat::J2kCodestream => "j2k",
        InputFormat::Jph => "jph",
        InputFormat::Htj2kCodestream => "htj2k",
        // `Unknown`, and any format that a later release adds.
        _ => "unknown",
    };
    let (support, feature, detail) = match &metadata.support {
        SupportStatus::Supported => ("supported", None, None),
        SupportStatus::Unsupported { feature, detail } => (
            "unsupported",
            Some(feature_name(*feature)),
            Some(detail.as_str()),
        ),
        SupportStatus::Unknown { detail } => ("unknown", None, Some(detail.as_str())),
        // A status that a later release adds.
        _ => ("unknown", None, None),
    };
    let codestream = metadata
        .codestream
        .as_ref()
        .map(|codestream| match codestream.kind {
            CodestreamKind::J2k => "j2k",
            CodestreamKind::Htj2k => "htj2k",
            // A kind that a later release adds.
            _ => "unknown",
        });
    let container = metadata.container.as_ref().map(|container| {
        let resolution = container.resolution.as_ref();
        object(&[
            ("brand", text(container.brand.as_deref())),
            (
                "compatibleBrands",
                container
                    .compatible_brands
                    .iter()
                    .map(|brand| JsValue::from_str(brand))
                    .collect::<Array>()
                    .into(),
            ),
            ("codestreamCount", container.codestream_count.into()),
            (
                "captureResolution",
                grid(resolution.and_then(|value| value.capture.as_ref())),
            ),
            (
                "displayResolution",
                grid(resolution.and_then(|value| value.default_display.as_ref())),
            ),
        ])
    });
    object(&[
        ("format", format.into()),
        ("support", support.into()),
        ("unsupportedFeature", text(feature)),
        ("supportDetail", text(detail)),
        (
            "image",
            metadata.image.as_ref().map_or(JsValue::NULL, image),
        ),
        ("codestream", text(codestream)),
        ("container", container.unwrap_or(JsValue::NULL)),
    ])
}
