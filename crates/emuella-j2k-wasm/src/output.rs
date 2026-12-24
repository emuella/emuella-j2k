//! Decoded images and encoded bytes as arrays that JavaScript owns.

use std::mem::replace;
use std::ops::Range;

use emuella_j2k::{ColorModel, ComponentInfo, Image, ImageData, ImageInfo, UnsupportedFeature};
use js_sys::{
    Array, Int8Array, Int16Array, Int32Array, Uint8Array, Uint8ClampedArray, Uint16Array,
    Uint32Array,
};
use wasm_bindgen::prelude::*;

use crate::description::{color_model, components, object};
use crate::errors::{allocation_failed, internal, unsupported};
use crate::samples::{Reader, maximum, plane_len, to_8_bits, unpremultiplied};

/// The bytes converted at a time, a multiple of every sample's size.
const CHUNK_BYTES: usize = 64 * 1024;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = ArrayBuffer)]
    type Buffer;

    /// `new ArrayBuffer(length)`, which throws when the engine has no memory.
    #[wasm_bindgen(constructor, js_class = "ArrayBuffer", catch)]
    fn new(length: f64) -> Result<Buffer, JsValue>;
}

/// `count` items of `size` bytes in a new buffer that JavaScript owns.
fn buffer(count: usize, size: usize) -> Result<(JsValue, Uint8Array), JsValue> {
    let refused = || allocation_failed("the JavaScript engine has no memory for the output");
    // Both conversions are exact: the product stays below 2^53.
    let length = count as f64 * size as f64;
    if length > f64::from(u32::MAX) {
        return Err(refused());
    }
    let buffer: JsValue = Buffer::new(length).map_err(|_| refused())?.into();
    let bytes = Uint8Array::new(&buffer);
    Ok((buffer, bytes))
}

/// Copy bytes to an array of their own.
pub(crate) fn bytes(source: &[u8]) -> Result<JsValue, JsValue> {
    let (_, target) = buffer(source.len(), 1)?;
    target.copy_from(source);
    Ok(target.into())
}

/// Copy parts of `source`, which have `length` bytes together, to one array in
/// turn. Parts that follow one another in `source` are copied at once.
pub(crate) fn joined(
    source: &[u8],
    parts: impl Iterator<Item = Range<usize>>,
    length: usize,
) -> Result<JsValue, JsValue> {
    let (_, target) = buffer(length, 1)?;
    let mut copied = 0;
    let mut put = |run: Range<usize>| {
        // The array has at most 2^32 - 1 bytes, and these are some of them.
        let end = copied + run.len() as u32;
        target.subarray(copied, end).copy_from(&source[run]);
        copied = end;
    };
    let mut run = 0..0;
    for part in parts {
        if part.start == run.end {
            run.end = part.end;
        } else {
            put(replace(&mut run, part));
        }
    }
    put(run);
    Ok(target.into())
}

/// Writes bytes in chunks to the start of an array and onwards.
struct Writer {
    target: Uint8Array,
    offset: u32,
    chunk: Vec<u8>,
}

impl Writer {
    fn new(target: Uint8Array) -> Result<Self, JsValue> {
        let mut chunk = Vec::new();
        chunk
            .try_reserve_exact(CHUNK_BYTES)
            .map_err(|_| allocation_failed("the module has no memory to convert the output"))?;
        Ok(Self {
            target,
            offset: 0,
            chunk,
        })
    }

    fn put(&mut self, bytes: [u8; 4]) {
        if self.chunk.len() + bytes.len() > CHUNK_BYTES {
            self.flush();
        }
        self.chunk.extend_from_slice(&bytes);
    }

    fn flush(&mut self) {
        let end = self.offset + self.chunk.len() as u32;
        self.target
            .subarray(self.offset, end)
            .copy_from(&self.chunk);
        self.offset = end;
        self.chunk.clear();
    }
}

fn reader(plane: &[u8], info: &ComponentInfo) -> Result<Reader, JsValue> {
    if plane_len(info) != Some(plane.len()) {
        return Err(internal(
            "a decoded plane's length does not match its description",
        ));
    }
    Reader::new(info.sample_format)
        .ok_or_else(|| internal("a decoded plane's samples are not of 1 to 4 bytes in an order"))
}

/// Copy one plane to a typed array of its own width and sign. A typed array
/// and the module's memory both hold numbers least significant byte first.
fn typed_plane(plane: &[u8], info: &ComponentInfo) -> Result<JsValue, JsValue> {
    let reader = reader(plane, info)?;
    let stored = info.sample_format.bytes_per_sample();
    let size = if stored == 3 { 4 } else { stored };
    let (buffer, bytes) = buffer(plane.len() / stored, size)?;
    if reader.is_native() {
        bytes.copy_from(plane);
    } else if size == 2 {
        let mut writer = Writer::new(bytes)?;
        let mut samples = reader.iter(plane);
        while let Some(first) = samples.next() {
            let [a, b, ..] = first.to_le_bytes();
            match samples.next() {
                Some(second) => {
                    let [c, d, ..] = second.to_le_bytes();
                    writer.put([a, b, c, d]);
                }
                None => {
                    writer.flush();
                    writer.chunk.extend_from_slice(&[a, b]);
                }
            }
        }
        writer.flush();
    } else {
        let mut writer = Writer::new(bytes)?;
        for sample in reader.iter(plane) {
            writer.put(sample.to_le_bytes());
        }
        writer.flush();
    }
    Ok(match (size, info.sample_format.signed) {
        (1, false) => Uint8Array::new(&buffer).into(),
        (1, true) => Int8Array::new(&buffer).into(),
        (2, false) => Uint16Array::new(&buffer).into(),
        (2, true) => Int16Array::new(&buffer).into(),
        (_, false) => Uint32Array::new(&buffer).into(),
        (_, true) => Int32Array::new(&buffer).into(),
    })
}

/// An image, and for each of its planes a description and the bytes.
type Planes = (ImageInfo, Vec<ComponentInfo>, Vec<Vec<u8>>);

fn planes(image: Image) -> Result<Planes, JsValue> {
    let ImageData::Planes(planes) = image.data else {
        return Err(internal("the decoded image is not in planes"));
    };
    if planes.len() != image.component_info.len() {
        return Err(internal(
            "the decoded image has a plane without a description, or the reverse",
        ));
    }
    Ok((image.info, image.component_info, planes))
}

/// The image as one typed array for each component.
pub(crate) fn typed_arrays(image: Image) -> Result<JsValue, JsValue> {
    let (image, described, planes) = planes(image)?;
    let arrays = Array::new();
    // Each plane is freed before the next is copied.
    for (plane, info) in planes.into_iter().zip(&described) {
        arrays.push(&typed_plane(&plane, info)?);
    }
    Ok(object(&[
        ("width", image.width.into()),
        ("height", image.height.into()),
        ("colorModel", color_model(image.color_model)),
        ("components", components(&described)),
        ("planes", arrays.into()),
    ]))
}

/// The rendered image as 8-bit red, green, blue and straight opacity, pixel
/// after pixel, which is what `ImageData` takes.
pub(crate) fn rgba(image: Image) -> Result<JsValue, JsValue> {
    let (image, described, planes) = planes(image)?;
    let layout = |message| unsupported(UnsupportedFeature::ComponentLayout, message);
    let channels = match image.color_model {
        ColorModel::Grayscale => 1,
        ColorModel::Rgb => 3,
        ColorModel::Rgba | ColorModel::RgbaPremultiplied => 4,
        _ => {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "only greyscale, RGB and RGBA renderings become canvas pixels",
            ));
        }
    };
    if planes.len() != channels {
        return Err(layout(
            "the rendering does not have the channels of its colour model",
        ));
    }
    if described
        .iter()
        .any(|info| (info.width, info.height) != (image.width, image.height))
    {
        return Err(layout(
            "the rendered channels are not all of the image's size",
        ));
    }
    if described.iter().any(|info| info.sample_format.signed) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "signed samples have no defined place between black and white",
        ));
    }
    let maxima: Vec<u32> = described
        .iter()
        .map(|info| maximum(info.sample_format.bits_per_sample))
        .collect();
    let pixels = image.width as usize * image.height as usize;
    let (buffer, bytes) = buffer(pixels, 4)?;
    let mut writer = Writer::new(bytes)?;
    let mut samples = Vec::with_capacity(channels);
    for (plane, info) in planes.iter().zip(&described) {
        samples.push(reader(plane, info)?.iter(plane));
    }
    match samples.as_mut_slice() {
        [grey] => {
            for value in grey {
                let level = to_8_bits(value, maxima[0]);
                writer.put([level, level, level, 255]);
            }
        }
        [red, green, blue] => {
            for ((red, green), blue) in red.zip(green).zip(blue) {
                writer.put([
                    to_8_bits(red, maxima[0]),
                    to_8_bits(green, maxima[1]),
                    to_8_bits(blue, maxima[2]),
                    255,
                ]);
            }
        }
        [red, green, blue, alpha] => {
            let colour = |value, maximum, alpha| {
                if image.color_model == ColorModel::RgbaPremultiplied {
                    unpremultiplied(value, maximum, alpha, maxima[3])
                } else {
                    to_8_bits(value, maximum)
                }
            };
            for (((red, green), blue), alpha) in red.zip(green).zip(blue).zip(alpha) {
                writer.put([
                    colour(red, maxima[0], alpha),
                    colour(green, maxima[1], alpha),
                    colour(blue, maxima[2], alpha),
                    to_8_bits(alpha, maxima[3]),
                ]);
            }
        }
        _ => return Err(internal("a colour model has an unexpected channel count")),
    }
    writer.flush();
    Ok(object(&[
        ("width", image.width.into()),
        ("height", image.height.into()),
        ("data", Uint8ClampedArray::new(&buffer).into()),
    ]))
}
