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
mod part2;
mod samples;

use emuella_j2k::{
    GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodeRequirements, GeneralEncodeStep, J2kError, encode_general_file,
    encode_general_with, general_encode_component_depths, general_encode_decorrelation,
    general_encode_requirements,
};
use wasm_bindgen::prelude::*;

use crate::description::{list, object};
use crate::errors::{codec, invalid, number};
use crate::fields::{narrow, real};
use crate::{guard, input, output};
use file::File;
use parameters::Encoding;
use part2::{Decomposition, Room};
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

/// The base-2 logarithm of the gain of each sub-band that a decomposition
/// makes, in the order of the codestream.
#[wasm_bindgen(js_name = subBandGains, unchecked_return_type = "number[]")]
pub fn sub_band_gains(
    #[wasm_bindgen(unchecked_param_type = "Decomposition")] decomposition: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let decomposition = Decomposition::read(&Room::new(), "decomposition", &decomposition)?;
    guard::run(|| {
        let gains = decomposition.describe().sub_band_gains();
        let gains = gains.ok_or_else(|| invalid("an encode refuses this decomposition"))?;
        numbers(&gains)
    })
}

/// The step from which those of every sub-band derive, given alone as a
/// `quantization`, that is nearest to `size` in sample values.
///
/// `size` is that of the finest level before the gain of its sub-bands, which
/// multiplies it by 2 or 4, and each coarser level has half the size of the one
/// before. Without decomposition, `size` is that of LL. The step that is
/// returned, and written, is that of LL. `bitsPerSample` is the precision of the
/// component, or what `componentDepths` gives with extensions of Part 2.
#[wasm_bindgen(js_name = derivedStepForSize, unchecked_return_type = "{ exponent: number; mantissa: number }")]
pub fn derived_step_for_size(
    #[wasm_bindgen(unchecked_param_type = "number")] size: JsValue,
    #[wasm_bindgen(js_name = bitsPerSample, unchecked_param_type = "Integer")]
    bits_per_sample: JsValue,
    #[wasm_bindgen(js_name = decompositionLevels, unchecked_param_type = "Integer")]
    decomposition_levels: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let size = real("size", &size)?;
    let bits = narrow("bitsPerSample", &bits_per_sample)?;
    let levels = narrow("decompositionLevels", &decomposition_levels)?;
    guard::run(|| {
        let step = GeneralEncodeStep::derived_for_size(size, bits, levels)
            .map_err(|error| invalid(&format!("`size` {size}: {error}")))?;
        Ok(object(&[
            ("exponent", step.exponent().into()),
            ("mantissa", step.mantissa().into()),
        ]))
    })
}

/// The bits of each component that the codestream of an image has, which its
/// quantisation goes by. No sample is read.
#[wasm_bindgen(js_name = componentDepths, unchecked_return_type = "number[]")]
pub fn component_depths(
    #[wasm_bindgen(unchecked_param_type = "EncodeImage")] image: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "EncodeOptions | null")] options: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let picture = Picture::read(&image)?;
    let encoding = Encoding::read(&options)?;
    guard::run(|| {
        let depths = encoding.describe(&picture, None, |image, _, markers| {
            general_encode_component_depths(image, &markers.part2)
        });
        numbers(&depths?.map_err(codec)?)
    })
}

/// The array and offsets, for a collection of a component stage, that give
/// `components` of an image back from the `kept` components that hold most of
/// what varies in them.
#[wasm_bindgen(unchecked_return_type = "Decorrelation")]
pub fn decorrelation(
    #[wasm_bindgen(unchecked_param_type = "EncodeImage")] image: JsValue,
    #[wasm_bindgen(unchecked_param_type = "Integer[]")] components: JsValue,
    #[wasm_bindgen(unchecked_param_type = "Integer")] kept: JsValue,
    #[wasm_bindgen(unchecked_optional_param_type = "EncodeOptions | null")] options: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let picture = Picture::read(&image)?;
    let components = part2::indices(&Room::new(), "components", &components)?;
    let kept: u32 = narrow("kept", &kept)?;
    let encoding = Encoding::read(&options)?;
    let copies = picture.copies()?;
    guard::run(|| {
        picture.check_spare_bytes(&copies).map_err(codec)?;
        let found = encoding.describe(&picture, Some(&copies), |image, _, markers| {
            let (part2, control) = (&markers.part2, &encoding.control);
            general_encode_decorrelation(image, part2, &components, kept as usize, control)
        });
        let found = found?.map_err(codec)?;
        let floats = |values: &[f32]| {
            Ok::<_, JsValue>(object(&[
                ("kind", "float_32".into()),
                ("values", numbers(values)?),
            ]))
        };
        Ok(object(&[
            ("array", floats(&found.array)?),
            ("offsets", floats(&found.offsets)?),
            ("variances", numbers(&found.variances)?),
        ]))
    })
}

fn numbers<T: Copy + Into<f64>>(values: &[T]) -> Result<JsValue, JsValue> {
    list(values, |one| Ok(JsValue::from_f64((*one).into())))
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
        .describe(picture, None, general_encode_requirements)?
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
        })??;
        present(&bytes)
    })
}
