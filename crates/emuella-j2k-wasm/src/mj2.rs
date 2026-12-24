//! Motion JPEG 2000 files: what they have, their samples, what a track shows
//! at a time, and their frames. `encode::movie` writes them.
//!
//! The facade's description borrows the bytes of the file, which an object of
//! JavaScript cannot do. The object here has a copy of the bytes, and reads the
//! boxes again for each request.

mod describe;

use emuella_j2k::{Image, J2kError, Mj2Movie as Movie, Mj2Picture, Mj2Track};
use wasm_bindgen::prelude::*;

use crate::description::or_null;
use crate::errors::{codec, invalid};
use crate::fields::{Fields, narrow};
use crate::options::Request;
use crate::{guard, input, output};

const PICTURE: &[&str] = &["picture"];
const NO_SAMPLE: &str = "the track has no sample of this number";

/// How many bytes `samples` have together, which is refused above `maximum`.
fn length_within<'a>(
    mut samples: impl Iterator<Item = &'a [u8]>,
    maximum: usize,
) -> Result<usize, JsValue> {
    samples.try_fold(0, |length: usize, sample| {
        let length = length.saturating_add(sample.len());
        if length > maximum {
            return Err(codec(J2kError::LimitExceeded {
                limit: "mj2_sample_bytes",
                requested: length as u64,
                maximum: maximum as u64,
            }));
        }
        Ok(length)
    })
}

/// A Motion JPEG 2000 file: any file whose File Type box lists `mjp2`.
///
/// The constructor copies the whole file and reads the boxes that describe it.
/// `free()` releases the copy. Each request reads those boxes again, and no
/// frame but the one that it is for.
#[wasm_bindgen]
pub struct Mj2Movie {
    bytes: Vec<u8>,
}

impl Mj2Movie {
    /// Give `describe` the description of the file.
    fn describe(
        &self,
        describe: impl FnOnce(&Movie<'_>) -> Result<JsValue, JsValue>,
    ) -> Result<JsValue, JsValue> {
        guard::run(|| describe(&Movie::read(&self.bytes).map_err(codec)?))
    }

    /// Give `describe` the track `id`.
    fn with_track(
        &self,
        id: u32,
        describe: impl FnOnce(&Mj2Track<'_>) -> Result<JsValue, JsValue>,
    ) -> Result<JsValue, JsValue> {
        self.describe(|movie| {
            let track = movie.track(id);
            describe(track.ok_or_else(|| invalid("the movie has no track of this number"))?)
        })
    }

    fn decoded(
        &self,
        [track, index]: [&JsValue; 2],
        (request, options): (Request, Fields),
        present: impl FnOnce(Image) -> Result<JsValue, JsValue>,
    ) -> Result<JsValue, JsValue> {
        let picture = options.choice(
            "picture",
            &[
                ("frame", Mj2Picture::Frame),
                ("first_field", Mj2Picture::FirstField),
                ("second_field", Mj2Picture::SecondField),
                ("top_field", Mj2Picture::TopField),
                ("bottom_field", Mj2Picture::BottomField),
            ],
            Mj2Picture::Frame,
        )?;
        let (track, index) = (narrow("track", track)?, narrow("index", index)?);
        self.with_track(track, |track| {
            let frame = track.frame(index).map_err(codec)?;
            let frame = frame.ok_or_else(|| invalid("the track has no frame of this number"))?;
            let image = match &request {
                Request::Components(options) => frame.decode_partial(picture, options),
                Request::Rendered(options) => frame.decode(picture, options),
                Request::RenderedPartial(options) => {
                    frame.decode_rendered_partial(picture, options)
                }
            };
            present(image.map_err(codec)?)
        })
    }
}

// Every argument is taken by value, as `Decoder` takes its options.
#[wasm_bindgen]
impl Mj2Movie {
    /// Copy a whole file and read the boxes that describe it.
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(unchecked_param_type = "ArrayBufferView | ArrayBufferLike")] data: &JsValue,
    ) -> Result<Mj2Movie, JsValue> {
        guard::check()?;
        let bytes = input::copy("data", data)?;
        guard::run(|| {
            Movie::read(&bytes).map_err(codec)?;
            Ok(Self { bytes })
        })
    }

    /// The movie and all of its tracks, as a new object each time.
    #[wasm_bindgen(getter, unchecked_return_type = "Mj2MovieInfo")]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        self.describe(describe::movie)
    }

    /// The track with this number, which is its `id` and not its place.
    #[wasm_bindgen(unchecked_return_type = "Mj2TrackInfo")]
    pub fn track(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] id: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        self.with_track(narrow("id", &id)?, describe::track)
    }

    /// Where a sample of a track is in the file, how many bytes it has and when
    /// it is decoded and shown. Samples count from 0 in decoding order.
    #[wasm_bindgen(unchecked_return_type = "Mj2Sample")]
    pub fn sample(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let (track, index) = (narrow("track", &track)?, narrow("index", &index)?);
        self.with_track(track, |track| {
            let sample = track.sample(index).map_err(codec)?;
            describe::sample(&sample.ok_or_else(|| invalid(NO_SAMPLE))?)
        })
    }

    /// The bytes of `count` samples of a track from sample `first` on, or of
    /// that one, one after another: values of audio, or the boxes of a frame.
    /// Samples that have more bytes together than the file, which share some,
    /// are refused.
    #[wasm_bindgen(js_name = sampleData, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
    pub fn sample_data(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] first: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "Integer | null")] count: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let (track, first) = (narrow("track", &track)?, narrow("first", &first)?);
        let count: u32 = if count.is_undefined() || count.is_null() {
            1
        } else {
            narrow("count", &count)?
        };
        self.with_track(track, |track| {
            let samples = track.samples_from(first).map_err(codec)?;
            let length = track.sample_count().unwrap_or(0);
            if length.checked_sub(first).is_none_or(|left| count > left) {
                return Err(invalid(&format!(
                    "{count} samples from {first} are not in a track of {length}"
                )));
            }
            let samples = samples.take(count as usize);
            let length = length_within(samples.clone().map(|one| one.data), self.bytes.len())?;
            let places = samples.map(|one| {
                let start = one.offset as usize;
                start..start + one.data.len()
            });
            output::joined(&self.bytes, places, length)
        })
    }

    /// The sample that a track shows `time` units of `1 / timescale` seconds
    /// after the start of the movie, by the track's edits, or `null` where it
    /// shows nothing.
    #[wasm_bindgen(js_name = sampleAt, unchecked_return_type = "Mj2Presented | null")]
    pub fn sample_at(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] time: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] timescale: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let (track, time) = (narrow("track", &track)?, narrow("time", &time)?);
        let timescale = narrow("timescale", &timescale)?;
        self.with_track(track, |track| {
            let presented = track.sample_at(time, timescale).map_err(codec)?;
            or_null(presented.as_ref(), describe::presented)
        })
    }

    /// Decode a frame of a track, or one of its two fields, as
    /// `Decoder.decode` does an image.
    #[wasm_bindgen(unchecked_return_type = "DecodedImage")]
    pub fn decode(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "Mj2DecodeOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let request = Request::read_with(&options, PICTURE)?;
        self.decoded([&track, &index], request, output::typed_arrays)
    }

    /// Render a frame, or one of its two fields, to 8-bit RGBA pixels for a
    /// canvas.
    #[wasm_bindgen(js_name = decodeRgba, unchecked_return_type = "RgbaImage")]
    pub fn decode_rgba(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] index: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "Mj2RenderOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let request = Request::read_rendered_with(&options, PICTURE)?;
        self.decoded([&track, &index], request, output::rgba)
    }
}
