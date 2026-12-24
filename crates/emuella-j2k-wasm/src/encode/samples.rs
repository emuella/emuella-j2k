//! Typed arrays as the general encoder's components.
//!
//! An image is described and checked from the types and lengths of its arrays.
//! Only then are the samples copied into the module's memory.

use std::fmt::Display;

use emuella_j2k::{GeneralEncodeCoding, GeneralEncodeComponent, GeneralEncodeRegion, J2kError};
use js_sys::{ArrayBuffer, Reflect, Symbol};
use wasm_bindgen::prelude::*;

use super::parameters::{Encoding, Quantization, coding, quantization};
use crate::errors::{invalid, resource_limit};
use crate::fields::{Fields, choose, reserve};
use crate::input;
use crate::options::MAX_COMPONENTS;

/// How a typed array stores an integer. JavaScript and the module both hold
/// numbers least significant byte first.
#[derive(Clone, Copy)]
struct Item {
    bytes: usize,
    signed: bool,
}

/// A typed array whose samples have not been read.
struct Samples {
    /// What a refusal calls it.
    name: String,
    array: JsValue,
    item: Item,
    /// How many items it had when it was described.
    count: u64,
}

impl Samples {
    fn read(path: &dyn Display, value: &JsValue) -> Result<Self, JsValue> {
        const KINDS: [(&str, Item); 7] = [
            ("Uint8Array", item(1, false)),
            ("Uint8ClampedArray", item(1, false)),
            ("Int8Array", item(1, true)),
            ("Uint16Array", item(2, false)),
            ("Int16Array", item(2, true)),
            ("Uint32Array", item(4, false)),
            ("Int32Array", item(4, true)),
        ];
        let refused = || {
            invalid(&format!(
                "{path} must be a typed array of integers of 8, 16 or 32 bits"
            ))
        };
        if !ArrayBuffer::is_view(value) {
            return Err(refused());
        }
        let kind = Reflect::get(value, &Symbol::to_string_tag())?;
        let item = choose("", &kind, &KINDS).map_err(|_| refused())?;
        let bytes = Reflect::get(value, &JsValue::from_str("byteLength"))?
            .as_f64()
            .ok_or_else(refused)?;
        if bytes > input::MAX_INPUT_BYTES {
            return Err(resource_limit(&format!(
                "{path} has {bytes} bytes and a WebAssembly module can hold {}",
                input::MAX_INPUT_BYTES
            )));
        }
        // Both conversions are exact below that limit, and a length that is
        // not a number of items is the array's own fault.
        let bytes = bytes as u64;
        if !bytes.is_multiple_of(item.bytes as u64) {
            return Err(refused());
        }
        Ok(Self {
            name: path.to_string(),
            array: value.clone(),
            item,
            count: bytes / item.bytes as u64,
        })
    }

    /// Copy the samples, of which there must still be as many.
    fn copy(&self) -> Result<Vec<u8>, JsValue> {
        let bytes = input::copy(&self.name, &self.array)?;
        if bytes.len() as u64 != self.count * self.item.bytes as u64 {
            return Err(invalid(&format!(
                "{} changed its length during the call",
                self.name
            )));
        }
        Ok(bytes)
    }
}

const fn item(bytes: usize, signed: bool) -> Item {
    Item { bytes, signed }
}

/// The samples of a component that are coded before all others.
enum Region {
    Rectangle {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    /// The place of the mask among the image's arrays.
    Mask(usize),
}

/// The parameters of a component that differ from the encoder's.
#[derive(Default)]
struct Own {
    quantization: Option<Quantization>,
    guard_bits: Option<u8>,
    coding: Option<GeneralEncodeCoding>,
    region: Option<Region>,
}

/// One component and its samples in one of the image's arrays.
struct Plane {
    array: usize,
    /// Items from the start of the array to the first sample.
    first: usize,
    /// Items from one sample to the next in a row.
    step: usize,
    width: usize,
    height: usize,
    precision: u8,
    separation: (u8, u8),
    own: Own,
}

/// An image to encode, whose samples have not been read.
pub(super) struct Picture {
    pub(super) size: (u32, u32),
    pub(super) origin: (u32, u32),
    arrays: Vec<Samples>,
    planes: Vec<Plane>,
}

/// The samples of each of a picture's arrays, in the module's memory.
pub(super) struct Copies(Vec<Vec<u8>>);

impl Picture {
    pub(super) fn read(image: &JsValue) -> Result<Self, JsValue> {
        let fields = Fields::read_required(
            "image",
            image,
            &[&[
                "width",
                "height",
                "origin",
                "data",
                "layout",
                "components",
                "precision",
            ]],
        )?;
        let mut picture = Self {
            size: (fields.required("width")?, fields.required("height")?),
            origin: fields.pair("origin", ["x", "y"])?.unwrap_or((0, 0)),
            arrays: Vec::new(),
            planes: Vec::new(),
        };
        let precision = fields.integer("precision")?;
        match (fields.get("data")?, fields.get("components")?) {
            (Some(data), None) => picture.read_data(&fields, &data, precision)?,
            (None, Some(_)) => {
                if fields.get("layout")?.is_some() {
                    return Err(invalid("image.layout is for image.data alone"));
                }
                let mut index = 0;
                fields.list("components", MAX_COMPONENTS, |path, component| {
                    picture.read_component(index, path, component, precision)?;
                    index += 1;
                    Ok(())
                })?;
            }
            _ => {
                return Err(invalid(
                    "image must have either data or components, and not both",
                ));
            }
        }
        Ok(picture)
    }

    /// Add the components of one array that holds the whole image.
    fn read_data(
        &mut self,
        fields: &Fields,
        data: &JsValue,
        precision: Option<u8>,
    ) -> Result<(), JsValue> {
        let planar = fields.choice("layout", &[("interleaved", false), ("planar", true)], false)?;
        let samples = Samples::read(&"image.data", data)?;
        let (width, height) = self.size;
        let pixels = u64::from(width) * u64::from(height);
        let components = if pixels == 0 {
            // For the facade to refuse.
            1
        } else if samples.count > 0 && samples.count.is_multiple_of(pixels) {
            samples.count / pixels
        } else {
            return Err(invalid(&format!(
                "image.data has {} samples, which is not a number of components for {width} \
                 columns and {height} rows",
                samples.count
            )));
        };
        if components > u64::from(MAX_COMPONENTS) {
            return Err(invalid(&format!(
                "image.data holds {components} components, more than {MAX_COMPONENTS}"
            )));
        }
        let precision = sample_precision(&"image.precision", samples.item, precision)?;
        let components = components as usize;
        reserve(&mut self.planes, components)?;
        for component in 0..components {
            let (first, step) = if planar {
                // Each offset lies within the array, whose length fits.
                (component * pixels as usize, 1)
            } else {
                (component, components)
            };
            self.planes.push(Plane {
                array: 0,
                first,
                step,
                width: width as usize,
                height: height as usize,
                precision,
                separation: (1, 1),
                own: Own::default(),
            });
        }
        self.arrays.push(samples);
        Ok(())
    }

    /// Add a component given as a typed array, or as an object that has one
    /// and what the component does not share with the others.
    fn read_component(
        &mut self,
        index: usize,
        path: &dyn Display,
        value: &JsValue,
        shared_precision: Option<u8>,
    ) -> Result<(), JsValue> {
        let path = path.to_string();
        let mut precision = shared_precision;
        let mut separation = (1, 1);
        let mut own = Own::default();
        let mut region = None;
        let samples = if ArrayBuffer::is_view(value) {
            Samples::read(&path, value)?
        } else {
            let fields = Fields::read_required(
                &path,
                value,
                &[&[
                    "samples",
                    "precision",
                    "separation",
                    "quantization",
                    "guardBits",
                    "coding",
                    "region",
                ]],
            )?;
            precision = fields.integer("precision")?.or(precision);
            separation = fields
                .pair("separation", ["horizontal", "vertical"])?
                .unwrap_or(separation);
            own.quantization = quantization(&fields)?;
            own.guard_bits = fields.integer("guardBits")?;
            own.coding = coding(&fields)?;
            region = fields.object("region", &["x", "y", "width", "height", "mask"])?;
            Samples::read(&fields.path("samples"), &fields.get_required("samples")?)?
        };
        let precision = sample_precision(&path, samples.item, precision)?;
        let (width, height) = self.extent(separation);
        // A size or separation of zero is for the facade to refuse.
        if width > 0 && height > 0 && samples.count != width * height {
            return Err(invalid(&format!(
                "component {index} has {height} rows of {width} samples in the image, and {} has \
                 {} samples",
                samples.name, samples.count
            )));
        }
        let array = self.arrays.len();
        self.arrays.push(samples);
        if let Some(region) = region {
            own.region = Some(self.read_region(&region, width * height)?);
        }
        self.planes.push(Plane {
            array,
            first: 0,
            step: 1,
            // Both are at most the count, or the facade refuses the image.
            width: width as usize,
            height: height as usize,
            precision,
            separation,
            own,
        });
        Ok(())
    }

    fn read_region(&mut self, fields: &Fields, samples: u64) -> Result<Region, JsValue> {
        let Some(mask) = fields.get("mask")? else {
            return Ok(Region::Rectangle {
                x: fields.required("x")?,
                y: fields.required("y")?,
                width: fields.required("width")?,
                height: fields.required("height")?,
            });
        };
        for name in ["x", "y", "width", "height"] {
            if fields.get(name)?.is_some() {
                return Err(invalid(&format!(
                    "{} is not for a region with a mask",
                    fields.path(name)
                )));
            }
        }
        let mask = Samples::read(&fields.path("mask"), &mask)?;
        if mask.item.bytes != 1 || mask.count != samples {
            return Err(invalid(&format!(
                "{} must be an array of bytes with one for each of the component's {samples} \
                 samples",
                mask.name
            )));
        }
        self.arrays.push(mask);
        Ok(Region::Mask(self.arrays.len() - 1))
    }

    /// The columns and rows of a component (ISO/IEC 15444-1 equation B-1), or
    /// none for a separation of zero.
    fn extent(&self, (horizontal, vertical): (u8, u8)) -> (u64, u64) {
        let samples = |origin: u32, size: u32, separation: u8| {
            if separation == 0 {
                return 0;
            }
            let separation = u64::from(separation);
            let end = u64::from(origin) + u64::from(size);
            end.div_ceil(separation) - u64::from(origin).div_ceil(separation)
        };
        (
            samples(self.origin.0, self.size.0, horizontal),
            samples(self.origin.1, self.size.1, vertical),
        )
    }

    /// Copy the samples of every array.
    pub(super) fn copies(&self) -> Result<Copies, JsValue> {
        let copies: Result<Vec<_>, _> = self.arrays.iter().map(Samples::copy).collect();
        copies.map(Copies)
    }

    /// Describe the components to the facade, with the samples in `copies`.
    pub(super) fn components<'a>(
        &'a self,
        copies: Option<&'a Copies>,
        encoding: &'a Encoding,
    ) -> Vec<GeneralEncodeComponent<'a>> {
        let bytes = |array: usize| copies.map_or(&[][..], |copies| copies.0[array].as_slice());
        self.planes
            .iter()
            .map(|plane| {
                let item = self.arrays[plane.array].item;
                let own = &plane.own;
                let mut component = GeneralEncodeComponent::new(
                    plane.precision,
                    item.signed,
                    bytes(plane.array)
                        .get(plane.first * item.bytes..)
                        .unwrap_or_default(),
                    // Only an image without samples is so wide.
                    plane.width.saturating_mul(plane.step * item.bytes),
                )
                .with_step_bytes(plane.step * item.bytes)
                .with_separation(plane.separation.0, plane.separation.1)
                .with_quantization(
                    own.quantization
                        .as_ref()
                        .unwrap_or(&encoding.quantization)
                        .describe(),
                );
                if let Some(bits) = own.guard_bits.or(encoding.guard_bits) {
                    component = component.with_guard_bits(bits);
                }
                if let Some(coding) = &own.coding {
                    component = component.with_coding(coding);
                }
                match own.region {
                    None => component,
                    Some(Region::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    }) => component.with_region(GeneralEncodeRegion::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    }),
                    Some(Region::Mask(array)) => component.with_region(GeneralEncodeRegion::Mask {
                        samples: bytes(array),
                        stride_bytes: plane.width,
                    }),
                }
            })
            .collect()
    }

    /// Refuse, as the facade does, a sample whose value the bytes that it
    /// takes do not hold. It takes as many as the precision needs, and an item
    /// may have more.
    pub(super) fn check_spare_bytes(&self, copies: &Copies) -> Result<(), J2kError> {
        for (index, plane) in self.planes.iter().enumerate() {
            let item = self.arrays[plane.array].item;
            let used = usize::from(plane.precision.div_ceil(8));
            if used == 0 || used >= item.bytes {
                continue;
            }
            let samples = copies.0[plane.array]
                .chunks_exact(item.bytes)
                .skip(plane.first)
                .step_by(plane.step)
                .take(plane.width * plane.height);
            for (place, sample) in samples.enumerate() {
                let (taken, spare) = sample.split_at(used);
                let negative = item.signed && taken[used - 1] >= 0x80;
                let fill = if negative { 0xff } else { 0 };
                if spare.iter().any(|byte| *byte != fill) {
                    return Err(J2kError::SampleOutOfRange {
                        // At most `MAX_COMPONENTS` of them.
                        component: index as u16,
                        x: (place % plane.width) as u32,
                        y: (place / plane.width) as u32,
                    });
                }
            }
        }
        Ok(())
    }
}

/// The precision that the caller gives or the array's type implies.
fn sample_precision(path: &dyn Display, item: Item, precision: Option<u8>) -> Result<u8, JsValue> {
    let bits = item.bytes * 8;
    match precision {
        Some(precision) if usize::from(precision) <= bits => Ok(precision),
        Some(precision) => Err(invalid(&format!(
            "{path}: an array of {bits}-bit integers cannot hold a precision of {precision} bits"
        ))),
        None if item.bytes < 4 => Ok(bits as u8),
        None => Err(invalid(&format!(
            "{path}: the precision of an array of {bits}-bit integers must be given"
        ))),
    }
}
