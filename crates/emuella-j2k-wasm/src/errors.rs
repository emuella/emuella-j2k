//! The facade's refusals and this package's own, as JavaScript errors.
//!
//! Every error is an `Error` whose `name` is the kind. Some kinds have
//! properties besides, such as the `feature` of an `UnsupportedError`.

use emuella_j2k::{J2kError, UnsupportedFeature};
use js_sys::{JsString, Object, Reflect};
use wasm_bindgen::prelude::*;

pub(crate) const INVALID_ARGUMENT: &str = "InvalidArgumentError";
const SAMPLE_RANGE: &str = "SampleRangeError";
const LAYER_TARGET: &str = "LayerTargetError";
const INVALID_INPUT: &str = "InvalidInputError";
const UNSUPPORTED: &str = "UnsupportedError";
const RESOURCE_LIMIT: &str = "ResourceLimitError";
const INTERNAL: &str = "InternalError";

#[wasm_bindgen]
extern "C" {
    /// `Error`, with a message that need not pass through the module's memory.
    #[wasm_bindgen(js_name = Error)]
    type NamedError;

    #[wasm_bindgen(constructor, js_class = "Error")]
    fn new(message: &JsValue) -> NamedError;
}

/// Set a property of an object that this package made.
pub(crate) fn set(object: &JsValue, name: &str, value: &JsValue) {
    // `Reflect.set` fails only on something that is not an object.
    let _ = Reflect::set(object, &JsValue::from_str(name), value);
}

pub(crate) fn error(name: &str, message: &JsValue) -> JsValue {
    let error = JsValue::from(NamedError::new(message));
    set(&error, "name", &JsValue::from_str(name));
    error
}

pub(crate) fn invalid(message: &str) -> JsValue {
    error(INVALID_ARGUMENT, &JsValue::from_str(message))
}

/// An invalid argument whose message quotes text that the caller supplied,
/// cut to a length that a message can hold.
pub(crate) fn invalid_quoting(message: &str, text: &JsString) -> JsValue {
    let message = JsString::from(message).concat(&text.slice(0, 80));
    error(INVALID_ARGUMENT, &message)
}

pub(crate) fn unsupported(feature: UnsupportedFeature, message: &str) -> JsValue {
    let error = error(UNSUPPORTED, &JsValue::from_str(message));
    set(&error, "feature", &JsValue::from_str(feature_name(feature)));
    error
}

/// A limit that would be exceeded.
pub(crate) fn resource_limit(message: &str) -> JsValue {
    resource(message, false)
}

/// Storage that the module or the browser could not have.
pub(crate) fn allocation_failed(message: &str) -> JsValue {
    resource(message, true)
}

fn resource(message: &str, allocation_failed: bool) -> JsValue {
    let error = error(RESOURCE_LIMIT, &JsValue::from_str(message));
    set(&error, "allocationFailed", &allocation_failed.into());
    error
}

pub(crate) fn internal(message: &str) -> JsValue {
    error(INTERNAL, &JsValue::from_str(message))
}

/// Map a facade error by its variant. `InternalInvariant`, the variants of
/// operations that this package does not offer, and any variant that a later
/// release adds are internal errors here.
pub(crate) fn codec(failure: J2kError) -> JsValue {
    let message = failure.to_string();
    let with = |name, properties: &[(&str, JsValue)]| {
        let error = error(name, &JsValue::from_str(&message));
        for (property, value) in properties {
            set(&error, property, value);
        }
        error
    };
    let name = match failure {
        J2kError::InvalidParameter { .. } | J2kError::BufferTooSmall { .. } => INVALID_ARGUMENT,
        J2kError::InvalidInput { .. } | J2kError::TruncatedInput { .. } => INVALID_INPUT,
        J2kError::Unsupported { feature, .. } => return unsupported(feature, &message),
        J2kError::LimitExceeded { .. } => return resource_limit(&message),
        J2kError::AllocationFailed { .. } => return allocation_failed(&message),
        J2kError::SampleOutOfRange { component, x, y } => {
            return with(
                SAMPLE_RANGE,
                &[
                    ("component", component.into()),
                    ("x", x.into()),
                    ("y", y.into()),
                ],
            );
        }
        J2kError::LayerTargetTooSmall {
            layer,
            needed,
            target,
        } => {
            return with(
                LAYER_TARGET,
                &[
                    ("layer", layer.into()),
                    ("target", number(target)),
                    ("needed", number(needed)),
                    ("reached", JsValue::NULL),
                ],
            );
        }
        J2kError::LayerTargetTooHigh {
            layer,
            reached,
            target,
        } => {
            return with(
                LAYER_TARGET,
                &[
                    ("layer", layer.into()),
                    ("target", target.into()),
                    ("needed", JsValue::NULL),
                    ("reached", reached.into()),
                ],
            );
        }
        _ => INTERNAL,
    };
    error(name, &JsValue::from_str(&message))
}

/// A count of bytes, samples, code-blocks or milliseconds as a number.
///
/// What an encode refuses or needs is counted from arrays that JavaScript
/// holds, so it stays far below 2^53 and the conversion is exact. So is every
/// place in a file that the module holds. A JPX file can name a place in
/// another file, or a time, beyond that: the nearest number then stands for it.
pub(crate) fn number(count: u64) -> JsValue {
    JsValue::from_f64(count as f64)
}

pub(crate) fn feature_name(feature: UnsupportedFeature) -> &'static str {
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
        // A feature added by a later release has no name of its own yet.
        _ => "other",
    }
}

/// An error that carries the failure which stopped the module.
pub(crate) fn stopped_by(message: &str, cause: &JsValue) -> JsValue {
    let error = internal(message);
    let _ = Reflect::define_property(
        error.unchecked_ref::<Object>(),
        &JsValue::from_str("cause"),
        &cause_descriptor(cause),
    );
    error
}

fn cause_descriptor(cause: &JsValue) -> Object {
    let descriptor = Object::new();
    set(&descriptor, "value", cause);
    set(&descriptor, "writable", &JsValue::TRUE);
    set(&descriptor, "configurable", &JsValue::TRUE);
    descriptor
}
