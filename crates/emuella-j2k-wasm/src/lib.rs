//! The WebAssembly package of `emuella-j2k`: inspection, decoding and encoding
//! of raw J2K and HTJ2K codestreams and of JP2 and JPH files, and reading and
//! writing of JPX and Motion JPEG 2000 files, for JavaScript.
//!
//! Every operation calls the public facade, so samples, descriptions and
//! refusals are the facade's. This crate owns only their JavaScript form:
//! option objects, typed arrays, canvas pixels and typed errors.
//! `docs/wasm.md` in the repository states the interface.

mod description;
mod encode;
mod errors;
mod fields;
mod guard;
mod input;
mod jpx;
mod mj2;
mod options;
mod output;
mod samples;
mod values;

use emuella_j2k::{
    InspectOptions, Metadata, UnsupportedFeature, decode, decode_component_info, decode_partial,
    decode_partial_component_info, decode_partial_info, decode_rendered_partial,
    decode_rendered_partial_info, decode_shape, inspect, read_file_icc_profiles,
};
use wasm_bindgen::prelude::*;

use crate::options::Request;

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = include_str!("types.txt");

/// A decoder over one raw J2K or HTJ2K codestream, or one JP2 or JPH file.
///
/// The constructor copies the bytes into the module's memory and inspects them
/// once. `free()` releases that copy, as `using` does, and otherwise the garbage
/// collector does at some later time. Everything that a method returns
/// belongs to JavaScript and stays valid afterwards.
#[wasm_bindgen]
pub struct Decoder {
    bytes: Vec<u8>,
    metadata: Metadata,
}

// Options are taken by value: wasm-bindgen keeps a borrowed argument in one of
// 1,024 places, and a call on a freed decoder throws without giving it back.
// Such a call still loses 128 bytes of the module's stack of 1 MiB.
#[wasm_bindgen]
impl Decoder {
    /// Copy and inspect a whole codestream or file.
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(unchecked_param_type = "ArrayBufferView | ArrayBufferLike")] data: &JsValue,
    ) -> Result<Decoder, JsValue> {
        guard::check()?;
        let bytes = input::copy("data", data)?;
        guard::run(|| {
            let metadata = inspect(&bytes, &InspectOptions::default()).map_err(errors::codec)?;
            Ok(Self { bytes, metadata })
        })
    }

    /// The inspection, as a new object each time.
    #[wasm_bindgen(getter, unchecked_return_type = "ImageMetadata")]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        guard::run(|| Ok(description::metadata(&self.metadata)))
    }

    /// The ICC profiles in the Colour Specification boxes of a JP2 or JPH
    /// file, in the file's order and with the bytes that the file has. A file
    /// without one gives an empty array, and a raw codestream throws an
    /// `UnsupportedError`.
    #[wasm_bindgen(js_name = iccProfiles, unchecked_return_type = "FileIccProfile[]")]
    pub fn icc_profiles(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "FileBoxOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let limits = options::box_limits(&options)?;
        guard::run(|| {
            let profiles = read_file_icc_profiles(&self.bytes, &limits).map_err(errors::codec)?;
            description::list(&profiles, |found| {
                let method = if found.restricted {
                    "restricted_icc"
                } else {
                    "any_icc"
                };
                Ok(description::object(&[
                    ("specification", errors::number(found.specification as u64)),
                    ("method", method.into()),
                    ("profile", output::bytes(found.profile)?),
                ]))
            })
        })
    }

    /// The shape of the whole rendered image, without decoding samples.
    #[wasm_bindgen(js_name = renderedShape, unchecked_return_type = "RenderedShape")]
    pub fn rendered_shape(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "IccOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let options = options::shape_options(&options)?;
        guard::run(|| {
            let shape = decode_shape(&self.bytes, &options).map_err(errors::codec)?;
            Ok(description::shape(&shape))
        })
    }

    /// The image and components that `decode` returns for the same options,
    /// without decoding samples. Rendered channels are described only by the
    /// decoded image, so a rendered request throws the codec's refusal of it,
    /// or otherwise an `UnsupportedError` with feature `component_layout`.
    #[wasm_bindgen(unchecked_return_type = "RequestDescription")]
    pub fn describe(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "DecodeOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let request = Request::read(&options)?;
        guard::run(|| {
            let bytes = self.bytes.as_slice();
            match &request {
                Request::Components(options) => {
                    let image = decode_partial_info(bytes, options).map_err(errors::codec)?;
                    let components =
                        decode_partial_component_info(bytes, options).map_err(errors::codec)?;
                    return Ok(description::request(&image, &components));
                }
                Request::Rendered(options) => {
                    decode_component_info(bytes, options).map_err(errors::codec)?;
                }
                Request::RenderedPartial(options) => {
                    decode_rendered_partial_info(bytes, options).map_err(errors::codec)?;
                }
            }
            Err(errors::unsupported(
                UnsupportedFeature::ComponentLayout,
                "rendered channels are described only by the decoded image",
            ))
        })
    }

    /// Decode to one typed array for each component, of the component's own
    /// width and sign.
    #[wasm_bindgen(unchecked_return_type = "DecodedImage")]
    pub fn decode(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "DecodeOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let request = Request::read(&options)?;
        guard::run(|| output::typed_arrays(self.decoded(&request)?))
    }

    /// Render to 8-bit RGBA pixels for a canvas.
    #[wasm_bindgen(js_name = decodeRgba, unchecked_return_type = "RgbaImage")]
    pub fn decode_rgba(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "RenderOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let request = Request::read_rendered(&options)?;
        guard::run(|| output::rgba(self.decoded(&request)?))
    }

    fn decoded(&self, request: &Request) -> Result<emuella_j2k::Image, JsValue> {
        let bytes = self.bytes.as_slice();
        match request {
            Request::Components(options) => decode_partial(bytes, options),
            Request::Rendered(options) => decode(bytes, options),
            Request::RenderedPartial(options) => decode_rendered_partial(bytes, options),
        }
        .map_err(errors::codec)
    }
}

/// Panic in codec work, for the tests of what follows a panic.
#[cfg(feature = "fault-injection")]
#[wasm_bindgen(js_name = panicForTest)]
pub fn panic_for_test() -> Result<(), JsValue> {
    guard::run(|| panic!("a panic for the test"))
}
