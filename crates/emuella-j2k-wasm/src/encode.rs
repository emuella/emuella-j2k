//! General encoding for JavaScript: typed arrays to raw codestreams and to JP2
//! and JPH files, and codestreams to files. `movie` writes Motion JPEG 2000
//! files.
//!
//! Every operation calls the facade's `encode_general` family, so the bytes
//! are the ones those functions return. This module owns only the JavaScript
//! form of the parameters. None of its functions leaves anything in the
//! module's memory, except that a movie to write keeps its tables there.

mod file;
mod movie;
mod parameters;
mod samples;

use emuella_j2k::{
    GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodeRequirements, J2kError, encode_general_file, encode_general_with,
    general_encode_requirements,
};
use wasm_bindgen::prelude::*;

use crate::description::object;
use crate::errors::{codec, number};
use crate::{guard, input, output};
use file::File;
use parameters::Encoding;
use samples::Picture;

/// Encode an image as a raw J2K or HTJ2K codestream.
#[wasm_bindgen(unchecked_return_type = "Uint8Array<ArrayBuffer>")]
pub fn encode(
    #[wasm_bindgen(unchecked_param_type = "EncodeImage")] image: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "EncodeOptions | null")] options: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let picture = Picture::read(&image)?;
    let encoding = Encoding::read(&options)?;
    coded(
        &picture,
        &encoding,
        |image, options, markers, control| {
            encode_general_with(image, options, markers, control).map_err(codec)
        },
        output::bytes,
    )
}

/// Encode an image in a JP2 or JPH file.
#[wasm_bindgen(js_name = encodeFile, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
pub fn encode_file(
    #[wasm_bindgen(unchecked_param_type = "EncodeImage")] image: JsValue,
    #[wasm_bindgen(unchecked_param_type = "FileOptions")] file: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "EncodeOptions | null")] options: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let picture = Picture::read(&image)?;
    let file = File::read(&file)?;
    let encoding = Encoding::read(&options)?;
    coded(
        &picture,
        &encoding,
        |image, options, markers, control| {
            file.describe(|file| encode_general_file(image, options, markers, control, file))
                .map_err(codec)
        },
        output::bytes,
    )
}

/// What an image needs to be encoded, with every check that comes before its
/// samples. No sample is read.
#[wasm_bindgen(js_name = encodeRequirements, unchecked_return_type = "EncodeRequirements")]
pub fn encode_requirements(
    #[wasm_bindgen(unchecked_param_type = "EncodeImage")] image: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "EncodeOptions | null")] options: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let picture = Picture::read(&image)?;
    let encoding = Encoding::read(&options)?;
    guard::run(|| {
        let needs = requirements(&picture, &encoding)?;
        Ok(object(&[
            ("componentSamples", number(needs.component_samples)),
            ("codeBlocks", number(needs.code_blocks)),
            ("workingBytes", number(needs.working_bytes)),
        ]))
    })
}

/// Wrap a complete raw codestream in a JP2 or JPH file, its bytes unchanged.
#[wasm_bindgen(js_name = wrapCodestream, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
pub fn wrap_codestream(
    #[wasm_bindgen(unchecked_param_type = "ArrayBufferView | ArrayBufferLike")] codestream: JsValue,
    #[wasm_bindgen(unchecked_param_type = "FileOptions")] file: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let file = File::read(&file)?;
    let codestream = input::copy("codestream", &codestream)?;
    guard::run(|| {
        let bytes = file
            .describe(|file| emuella_j2k::wrap_codestream(&codestream, file))
            .map_err(codec)?;
        output::bytes(&bytes)
    })
}

/// The most bytes that a cinema profile lets an image's codestream and one
/// component have.
#[wasm_bindgen(js_name = profileLimits, unchecked_return_type = "ProfileLimits")]
pub fn profile_limits(
    #[wasm_bindgen(unchecked_param_type = "CinemaProfile")] profile: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let profile = parameters::profile("profile", &profile)?;
    // A limit that a number cannot hold is above any codestream.
    let limit = |bytes: Option<u64>| {
        bytes
            .filter(|bytes| *bytes < 1 << 53)
            .map_or(JsValue::NULL, number)
    };
    guard::run(|| {
        Ok(object(&[
            ("maxFrameBytes", limit(profile.max_frame_bytes())),
            ("maxComponentBytes", limit(profile.max_component_bytes())),
        ]))
    })
}

/// Check everything but the samples.
fn requirements(
    picture: &Picture,
    encoding: &Encoding,
) -> Result<GeneralEncodeRequirements, JsValue> {
    encoding
        .describe(picture, None, general_encode_requirements)
        .map_err(codec)
}

/// Encode an image with `code`, on a copy of its samples, and give the result
/// to `present`.
fn coded(
    picture: &Picture,
    encoding: &Encoding,
    code: impl FnOnce(
        &GeneralEncodeImage<'_>,
        &GeneralEncodeOptions,
        &GeneralEncodeMarkers<'_>,
        &GeneralEncodeControl<'_>,
    ) -> Result<Vec<u8>, JsValue>,
    present: impl FnOnce(&[u8]) -> Result<JsValue, JsValue>,
) -> Result<JsValue, JsValue> {
    let control = &encoding.control;
    guard::run(|| {
        let needs = requirements(picture, encoding)?;
        if needs.working_bytes > control.max_working_bytes {
            // The facade's own refusal, before the samples are copied.
            return Err(codec(J2kError::LimitExceeded {
                limit: "max_working_bytes",
                requested: needs.working_bytes,
                maximum: control.max_working_bytes,
            }));
        }
        Ok(())
    })?;
    let copies = picture.copies()?;
    guard::run(|| {
        picture.check_spare_bytes(&copies).map_err(codec)?;
        let bytes = encoding.describe(picture, Some(&copies), |image, options, markers| {
            code(image, options, markers, control)
        })?;
        present(&bytes)
    })
}
