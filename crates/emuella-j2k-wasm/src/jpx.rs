//! JPX files: what they have, their codestreams, their layers and the pictures
//! that the layers make.
//!
//! The facade's description borrows the bytes of the file, which an object of
//! JavaScript cannot do. The objects here share a copy of the bytes, and read
//! the boxes again for each request, within the same limits. `write` makes a file.

mod describe;
mod write;

use std::cell::RefCell;
use std::rc::Rc;

use emuella_j2k::{
    DecodeOptions, Image, JpxFile as File, JpxFrame, JpxFrameLimits, JpxLimits, JpxPausedFrames,
    compose_jpx_thread, decode_jpx_layer, read_jpx, read_jpx_codestream,
};
use wasm_bindgen::prelude::*;

use crate::description::object;
use crate::errors::{codec, invalid, number};
use crate::fields::{Fields, OPTIONS, narrow};
use crate::options::{LAYER_NAMES, layer};
use crate::{guard, input, output};

const FILE_NAMES: [&str; 2] = ["maxBoxes", "maxBytes"];
const INSTRUCTION_NAMES: [&str; 4] = ["extension", "group", "start", "count"];
const FRAME_NAMES: [&str; 3] = ["maxFrameInstructions", "maxFrameSamples", "maxHeldSamples"];

/// The bytes of a file, and the limits that it is read with.
struct Contents {
    bytes: Vec<u8>,
    limits: JpxLimits,
}

impl Contents {
    fn read(&self) -> Result<File<'_>, JsValue> {
        read_jpx(&self.bytes, &self.limits).map_err(codec)
    }
}

/// A JPX file: any file whose File Type box lists `jpx `.
///
/// The constructor copies the data and reads its boxes. `free()` releases the
/// copy, once the pictures that `compose` gives are released too.
///
/// A file can break some rules of the standard and still be read. `departures`
/// lists them, as does `info`. Look there: nothing else says so.
///
/// `Decoder` also takes such a file when it is a JP2 or JPH file too, and then
/// gives what a reader of those sees, without this list.
#[wasm_bindgen]
pub struct JpxFile {
    contents: Rc<Contents>,
}

impl JpxFile {
    /// Give `describe` the description of the file.
    fn describe(
        &self,
        describe: impl FnOnce(&File<'_>) -> Result<JsValue, JsValue>,
    ) -> Result<JsValue, JsValue> {
        guard::run(|| describe(&self.contents.read()?))
    }

    fn rendered(
        &self,
        index: &JsValue,
        options: &JsValue,
        present: impl FnOnce(Image) -> Result<JsValue, JsValue>,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let index = narrow("index", index)?;
        let options = layer(&Fields::read(OPTIONS, options, &[&LAYER_NAMES])?)?;
        guard::run(|| {
            let file = self.contents.read()?;
            present(decode_jpx_layer(&file, index, &options).map_err(codec)?)
        })
    }
}

// Every argument is taken by value, as `Decoder` takes its options.
#[wasm_bindgen]
impl JpxFile {
    /// Copy a whole file and read its boxes.
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(unchecked_param_type = "ArrayBufferView | ArrayBufferLike")] data: &JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "JpxFileOptions | null")] options: JsValue,
    ) -> Result<JpxFile, JsValue> {
        guard::check()?;
        let fields = Fields::read(OPTIONS, &options, &[&FILE_NAMES])?;
        let mut limits = JpxLimits::default();
        if let Some(maximum) = fields.integer("maxBoxes")? {
            limits = limits.with_max_boxes(maximum);
        }
        if let Some(maximum) = fields.integer("maxBytes")? {
            limits = limits.with_max_bytes(maximum);
        }
        let bytes = input::copy("data", data)?;
        guard::run(|| {
            let contents = Contents { bytes, limits };
            contents.read()?;
            Ok(Self {
                contents: Rc::new(contents),
            })
        })
    }

    /// The rules of the standard that the file breaks, each once. When one has
    /// a `doubt`, no codestream, layer or picture of the file is given.
    #[wasm_bindgen(getter, unchecked_return_type = "JpxDeparture[]")]
    pub fn departures(&self) -> Result<JsValue, JsValue> {
        self.describe(describe::departures)
    }

    /// What the file has: its brands, reader requirements, numbers of
    /// codestreams and layers, composition, layer extensions, data references
    /// and departures.
    #[wasm_bindgen(getter, unchecked_return_type = "JpxFileInfo")]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        self.describe(describe::file)
    }

    /// Where a codestream is, and the image header, component formats, palette
    /// and component mapping that apply to it.
    #[wasm_bindgen(unchecked_return_type = "JpxCodestreamInfo")]
    pub fn codestream(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let index = narrow("index", &index)?;
        self.describe(|file| describe::codestream(file, index))
    }

    /// The codestreams of a compositing layer, and the colour specifications,
    /// channel definitions, opacity, registration, resolution and pixel formats
    /// that apply to it.
    #[wasm_bindgen(unchecked_return_type = "JpxLayerInfo")]
    pub fn layer(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let index = narrow("index", &index)?;
        self.describe(|file| describe::layer(file, index))
    }

    /// The instructions of a set of the composition, or of a compositing group
    /// of a layer extension.
    #[wasm_bindgen(unchecked_return_type = "JpxInstruction[]")]
    pub fn instructions(
        &self,
        #[wasm_bindgen(js_name = "instructionSet", unchecked_param_type = "Integer")]
        instruction_set: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "JpxInstructionOptions | null")]
        options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let index = narrow("instructionSet", &instruction_set)?;
        let fields = Fields::read(OPTIONS, &options, &[&INSTRUCTION_NAMES])?;
        let owner = match (fields.integer("extension")?, fields.integer("group")?) {
            (None, None) => None,
            (Some(extension), Some(group)) => Some((extension, group)),
            _ => return Err(invalid("extension and group are given together")),
        };
        let start = fields.integer("start")?.unwrap_or(0);
        let count = fields.integer("count")?.unwrap_or(usize::MAX);
        self.describe(|file| {
            let set = describe::instruction_set(file, owner, index)?;
            describe::instructions(set, start, count)
        })
    }

    /// The metadata boxes, each before those inside it.
    #[wasm_bindgen(unchecked_return_type = "JpxMetadataBox[]")]
    pub fn metadata(&self) -> Result<JsValue, JsValue> {
        self.describe(describe::metadata)
    }

    /// What the number list at `index` of `metadata()` stands for in a
    /// repetition of the layer extension that it is in: the first without a
    /// `repetition`. `null` when it is not a number list, or when there is no
    /// such repetition.
    #[wasm_bindgen(unchecked_return_type = "JpxEntity[] | null")]
    pub fn entities(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "Integer | null")] repetition: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let index = narrow("index", &index)?;
        let repetition = or_first("repetition", &repetition)?;
        self.describe(|file| {
            file.entities(index, repetition)
                .map_or(Ok(JsValue::NULL), |entities| describe::entities(&entities))
        })
    }

    /// The bytes of a codestream, whole, for a `Decoder`.
    #[wasm_bindgen(js_name = readCodestream, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
    pub fn read_codestream(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let index = narrow("index", &index)?;
        self.describe(|file| output::bytes(&read_jpx_codestream(file, index).map_err(codec)?))
    }

    /// Render a compositing layer, with its palette, channels, opacity,
    /// registration and colour.
    #[wasm_bindgen(js_name = decodeLayer, unchecked_return_type = "DecodedImage")]
    pub fn decode_layer(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "JpxLayerOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        self.rendered(&index, &options, output::typed_arrays)
    }

    /// Render a compositing layer to 8-bit RGBA pixels for a canvas.
    #[wasm_bindgen(js_name = decodeLayerRgba, unchecked_return_type = "RgbaImage")]
    pub fn decode_layer_rgba(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "JpxLayerOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        self.rendered(&index, &options, output::rgba)
    }

    /// The pictures that the layers make together, each rendered when it is
    /// asked for.
    ///
    /// Thread 0, the default, is the composition. The numbers up to
    /// `info.presentationThreads` add what layer extensions have for them.
    pub fn compose(
        &self,
        #[wasm_bindgen(unchecked_optional_param_type = "Integer | null")] thread: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "JpxFrameOptions | null")] options: JsValue,
    ) -> Result<JpxFrames, JsValue> {
        guard::check()?;
        let thread = or_first("thread", &thread)?;
        let fields = Fields::read(OPTIONS, &options, &[&FRAME_NAMES, &LAYER_NAMES])?;
        let (options, limits) = (layer(&fields)?, frame_limits(&fields)?);
        guard::run(|| {
            let paused = self.paused(thread, &options, &limits)?;
            Ok(JpxFrames {
                rest: Rc::new(RefCell::new(Some(Rest {
                    contents: Rc::clone(&self.contents),
                    paused,
                }))),
            })
        })
    }

    fn paused(
        &self,
        thread: usize,
        options: &DecodeOptions,
        limits: &JpxFrameLimits,
    ) -> Result<JpxPausedFrames, JsValue> {
        let file = self.contents.read()?;
        let frames = compose_jpx_thread(&file, thread, options, limits).map_err(codec)?;
        Ok(frames.pause())
    }
}

/// An integer argument that is 0 when it is absent.
fn or_first<T: TryFrom<u64> + Default>(name: &str, value: &JsValue) -> Result<T, JsValue> {
    if value.is_undefined() || value.is_null() {
        return Ok(T::default());
    }
    narrow(name, value)
}

fn frame_limits(fields: &Fields) -> Result<JpxFrameLimits, JsValue> {
    let mut limits = JpxFrameLimits::default();
    if let Some(maximum) = fields.integer("maxFrameInstructions")? {
        limits = limits.with_max_frame_instructions(maximum);
    }
    if let Some(maximum) = fields.integer("maxFrameSamples")? {
        limits = limits.with_max_frame_samples(maximum);
    }
    if let Some(maximum) = fields.integer("maxHeldSamples")? {
        limits = limits.with_max_held_samples(maximum);
    }
    Ok(limits)
}

/// The pictures that are still to come, and the file that they are made from.
struct Rest {
    contents: Rc<Contents>,
    paused: JpxPausedFrames,
}

/// The pictures of a `JpxFile`, from its `compose`, as an iterator.
///
/// It holds the file, one picture and the layers that a later one uses again.
/// The last picture, an error, `return()` and `free()` release them, and so
/// does leaving a `for` loop over it.
#[wasm_bindgen]
pub struct JpxFrames {
    /// `None` once there are no more. A loop over the pictures has an object
    /// of its own, which shares them.
    rest: Rc<RefCell<Option<Rest>>>,
}

impl JpxFrames {
    fn step(
        &self,
        present: impl FnOnce(Image) -> Result<JsValue, JsValue>,
    ) -> Result<JsValue, JsValue> {
        guard::run(|| {
            // An error leaves nothing to go on from.
            let Some(Rest { contents, paused }) = self.rest.take() else {
                return Ok(done());
            };
            let file = contents.read()?;
            let mut frames = paused.resume(&file).map_err(codec)?;
            let Some(frame) = frames.next().transpose().map_err(codec)? else {
                return Ok(done());
            };
            let JpxFrame {
                image,
                duration,
                start,
                ..
            } = frame;
            let paused = frames.pause();
            drop(file);
            let value = object(&[
                ("image", present(image)?),
                ("duration", duration.map_or(JsValue::NULL, number)),
                ("start", start.map_or(JsValue::NULL, number)),
            ]);
            *self.rest.borrow_mut() = Some(Rest { contents, paused });
            Ok(object(&[("done", false.into()), ("value", value)]))
        })
    }
}

fn done() -> JsValue {
    object(&[("done", true.into()), ("value", JsValue::UNDEFINED)])
}

#[wasm_bindgen]
impl JpxFrames {
    /// The next picture, as an iterator gives it.
    #[wasm_bindgen(
        js_name = next,
        unchecked_return_type = "IteratorResult<JpxFrame<DecodedImage>, undefined>"
    )]
    pub fn next_frame(&self) -> Result<JsValue, JsValue> {
        self.step(output::typed_arrays)
    }

    /// The same, as 8-bit RGBA pixels for a canvas.
    #[wasm_bindgen(
        js_name = nextRgba,
        unchecked_return_type = "IteratorResult<JpxFrame<RgbaImage>, undefined>"
    )]
    pub fn next_rgba(&self) -> Result<JsValue, JsValue> {
        self.step(output::rgba)
    }

    /// End the pictures and release what they hold.
    #[wasm_bindgen(js_name = return, unchecked_return_type = "IteratorReturnResult<undefined>")]
    pub fn end(&self) -> Result<JsValue, JsValue> {
        guard::run(|| {
            self.rest.take();
            Ok(done())
        })
    }

    /// An iterator over the same pictures, for a loop.
    #[wasm_bindgen(js_name = "[Symbol.iterator]")]
    pub fn iterator(&self) -> JpxFrames {
        Self {
            rest: Rc::clone(&self.rest),
        }
    }
}
