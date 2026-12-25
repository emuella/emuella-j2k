//! Arrays as the general encoder's components.
//!
//! Arrays come through Python's buffer protocol, which numpy arrays and
//! `memoryview` speak alike, so encoding needs no numpy. A `memoryview` packs
//! any strides or order into a copy that no other thread can change, and the
//! encoder reads that without the interpreter lock.

use emuella_j2k_codestream::general_encode::MAX_COMPONENTS;
use emuella_j2k_core::J2kError as CodecError;
use emuella_j2k_core::{GeneralEncodeCoding, GeneralEncodeComponent, GeneralEncodeRegion};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyList, PyMemoryView, PyTuple};

use super::parameters::{Coding, Quantization, QuantizationArgument, choice};
use crate::dict::filled;
use crate::general::invalid;

/// One component of an image: its samples and, where they differ from the
/// encoder's, its sampling and coding, and the region of it that matters most.
#[pyclass(frozen, module = "emuella_j2k")]
pub(super) struct Component {
    samples: Py<PyAny>,
    precision: Option<u8>,
    separation: (u8, u8),
    quantization: Option<Quantization>,
    guard_bits: Option<u8>,
    coding: Option<GeneralEncodeCoding>,
    region: Option<OwnRegion>,
}

/// A region of interest as a `Component` keeps it.
enum OwnRegion {
    Rectangle(GeneralEncodeRegion<'static>),
    /// An array whose items have not been read.
    Mask(Py<PyAny>),
}

impl OwnRegion {
    fn new(region: Bound<'_, PyAny>) -> PyResult<Self> {
        if !region.is_instance_of::<PyTuple>() {
            return Ok(Self::Mask(region.unbind()));
        }
        let (x, y, width, height) = region.extract()?;
        Ok(Self::Rectangle(GeneralEncodeRegion::Rectangle {
            x,
            y,
            width,
            height,
        }))
    }
}

#[pymethods]
impl Component {
    /// `samples` is a two-dimensional integer array; `separation` is the
    /// horizontal and vertical distance between samples on the reference grid.
    /// `region` is `(x, y, width, height)` in the array's own columns and rows,
    /// or an array of booleans or 8-bit integers with its shape, whose items
    /// that are not zero make the region.
    #[new]
    #[pyo3(signature = (samples, *, precision=None, separation=(1, 1), quantization=None,
        guard_bits=None, coding=None, region=None))]
    fn new(
        samples: Py<PyAny>,
        precision: Option<u8>,
        separation: (u8, u8),
        quantization: Option<QuantizationArgument>,
        guard_bits: Option<u8>,
        coding: Option<Coding>,
        region: Option<Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        Ok(Self {
            samples,
            precision,
            separation,
            quantization: quantization.map(Quantization::new).transpose()?,
            guard_bits,
            coding: coding.map(|coding| coding.0),
            region: region.map(OwnRegion::new).transpose()?,
        })
    }
}

/// What an array is given for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Samples,
    Mask,
}

impl Use {
    fn parameter(self) -> &'static str {
        match self {
            Self::Samples => "image",
            Self::Mask => "region",
        }
    }

    /// Whether it may have integers of this many bytes.
    fn allows(self, bytes: usize) -> bool {
        match self {
            Self::Samples => matches!(bytes, 1 | 2 | 4 | 8),
            Self::Mask => bytes == 1,
        }
    }

    fn items(self) -> &'static str {
        match self {
            Self::Samples => "samples must be integers of 8, 16, 32 or 64 bits or booleans",
            Self::Mask => "a mask must have booleans or 8-bit integers",
        }
    }
}

/// How an array stores an integer.
#[derive(Clone, Copy)]
struct Item {
    bytes: usize,
    signed: bool,
    big_endian: bool,
    /// Boolean samples need 0 or 1. A mask already treats any non-zero byte as true.
    normalise_booleans: bool,
    /// The precision of its samples when the caller gives none.
    precision: Option<u8>,
}

impl Item {
    /// Read a format of the `struct` module, as the buffer protocol gives it.
    fn new(array: Use, format: &str, bytes: usize) -> PyResult<Self> {
        let (order, code) = match format.split_at_checked(1) {
            Some((order @ ("@" | "=" | "<" | ">" | "!"), code)) => (order, code),
            _ => ("@", format),
        };
        let signed = matches!(code, "b" | "h" | "i" | "l" | "q" | "n");
        let unsigned = matches!(code, "B" | "H" | "I" | "L" | "Q" | "N");
        let boolean = code == "?" && bytes == 1;
        if !(signed || unsigned || boolean) || !array.allows(bytes) {
            return Err(invalid(&format!(
                "invalid parameter `{}`: {}, not items of format '{format}'",
                array.parameter(),
                array.items()
            )));
        }
        Ok(Self {
            bytes,
            signed,
            big_endian: match order {
                "<" => false,
                ">" | "!" => true,
                _ => cfg!(target_endian = "big"),
            },
            normalise_booleans: array == Use::Samples && boolean,
            precision: match bytes {
                1 if boolean => Some(1),
                1 => Some(8),
                2 => Some(16),
                _ => None,
            },
        })
    }
}

/// An array whose items have not been read.
struct Array<'py> {
    view: Bound<'py, PyMemoryView>,
    shape: Vec<usize>,
    item: Item,
}

impl<'py> Array<'py> {
    fn new(array: Use, items: &Bound<'py, PyAny>) -> PyResult<Self> {
        let view = PyMemoryView::from(items)?;
        let item = Item::new(
            array,
            &view.getattr("format")?.extract::<String>()?,
            view.getattr("itemsize")?.extract()?,
        )?;
        let shape: Vec<usize> = view.getattr("shape")?.extract()?;
        // The offsets below then all fit too.
        if shape.contains(&0)
            || shape
                .iter()
                .try_fold(item.bytes, |bytes, side| bytes.checked_mul(*side))
                .is_none()
        {
            return Err(invalid(&format!(
                "invalid parameter `{}`: an array of shape {shape:?} has no samples or too many",
                array.parameter()
            )));
        }
        Ok(Self { view, shape, item })
    }

    fn copy(&self) -> PyResult<Bound<'py, PyBytes>> {
        let packed = self.view.call_method0("tobytes")?.cast_into::<PyBytes>()?;
        // A memoryview packs the original bytes. Any non-zero byte represents
        // true, regardless of the precision chosen for the codestream.
        let bytes = packed.as_bytes();
        if self.item.normalise_booleans && bytes.iter().any(|&byte| byte > 1) {
            return filled(self.view.py(), bytes.len(), |samples| {
                for (sample, &byte) in samples.iter_mut().zip(bytes) {
                    *sample = u8::from(byte != 0);
                }
            });
        }
        Ok(packed)
    }
}

/// Where a component's samples are in a packed array, counted in items.
#[derive(Clone, Copy)]
struct Place {
    width: usize,
    height: usize,
    /// From the start of the array to the first sample.
    first: usize,
    /// From one sample to the next in a row.
    step: usize,
    /// From one row to the next.
    stride: usize,
}

/// A region of interest, whose mask is one of the image's arrays.
#[derive(Clone, Copy)]
enum PlaneRegion {
    Rectangle(GeneralEncodeRegion<'static>),
    Mask(usize),
}

/// One component and its samples in one of the image's arrays.
struct Plane<'py> {
    array: usize,
    place: Place,
    precision: u8,
    /// Its own parameters, if it was given as a `Component`.
    component: Option<Bound<'py, Component>>,
    region: Option<PlaneRegion>,
}

impl Plane<'_> {
    fn separation(&self) -> (u8, u8) {
        self.component
            .as_ref()
            .map_or((1, 1), |component| component.get().separation)
    }
}

/// An image to encode, whose samples have not been read.
pub(crate) struct Picture<'py> {
    pub(super) size: (u32, u32),
    pub(super) origin: (u32, u32),
    arrays: Vec<Array<'py>>,
    planes: Vec<Plane<'py>>,
}

impl<'py> Picture<'py> {
    pub(crate) fn new(
        image: &Bound<'py, PyAny>,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
    ) -> PyResult<Self> {
        let channels_last = choice("layout", layout, &[("HWC", true), ("CHW", false)])?;
        let mut picture = Self {
            size: (0, 0),
            origin,
            arrays: Vec::new(),
            planes: Vec::new(),
        };
        if let Ok(components) = image.cast::<PyList>() {
            picture.push_all(components.iter(), components.len(), precision)?;
        } else if let Ok(components) = image.cast::<PyTuple>() {
            picture.push_all(components.iter(), components.len(), precision)?;
        } else if image.is_instance_of::<Component>() {
            picture.push(image, precision)?;
        } else {
            picture.push_array(image, channels_last, precision)?;
        }
        picture.size = match size {
            Some(size) => size,
            None => picture.full_size()?,
        };
        Ok(picture)
    }

    /// The image area that a component without subsampling fills.
    fn full_size(&self) -> PyResult<(u32, u32)> {
        let plane = self
            .planes
            .iter()
            .find(|plane| plane.separation() == (1, 1))
            .ok_or_else(|| {
                invalid(
                    "invalid parameter `size`: it must be given when no component has a sample at \
                     every point of the reference grid",
                )
            })?;
        u32::try_from(plane.place.width)
            .ok()
            .zip(u32::try_from(plane.place.height).ok())
            .ok_or_else(|| {
                invalid(
                    "invalid parameter `image`: an array has more than 2^32 - 1 rows or columns",
                )
            })
    }

    fn push_all(
        &mut self,
        components: impl Iterator<Item = Bound<'py, PyAny>>,
        count: usize,
        precision: Option<u8>,
    ) -> PyResult<()> {
        check_count(count)?;
        components
            .into_iter()
            .try_for_each(|component| self.push(&component, precision))
    }

    /// Add a component from a two-dimensional array or a `Component`.
    fn push(&mut self, component: &Bound<'py, PyAny>, precision: Option<u8>) -> PyResult<()> {
        let described = component.cast::<Component>().ok();
        let array = Array::new(
            Use::Samples,
            described
                .map(|component| component.get().samples.bind(component.py()))
                .unwrap_or(component),
        )?;
        let [height, width] = array.shape[..] else {
            return Err(shape_error(
                "a component's array has the shape (height, width)",
                &array.shape,
            ));
        };
        let precision = described
            .and_then(|component| component.get().precision)
            .or(precision);
        let index = self.arrays.len();
        let mut mask = None;
        let region = match described.and_then(|component| component.get().region.as_ref()) {
            None => None,
            Some(OwnRegion::Rectangle(rectangle)) => Some(PlaneRegion::Rectangle(*rectangle)),
            Some(OwnRegion::Mask(items)) => {
                let items = Array::new(Use::Mask, items.bind(component.py()))?;
                if items.shape != array.shape {
                    return Err(invalid(&format!(
                        "invalid parameter `region`: the mask has the shape {:?}, and its \
                         component {:?}",
                        items.shape, array.shape
                    )));
                }
                mask = Some(items);
                Some(PlaneRegion::Mask(index + 1))
            }
        };
        self.planes.push(Plane {
            array: index,
            component: described.cloned(),
            region,
            precision: sample_precision(array.item, precision)?,
            place: Place {
                width,
                height,
                first: 0,
                step: 1,
                stride: width,
            },
        });
        self.arrays.push(array);
        self.arrays.extend(mask);
        Ok(())
    }

    /// Add the components of one array of two or three dimensions.
    fn push_array(
        &mut self,
        image: &Bound<'py, PyAny>,
        channels_last: bool,
        precision: Option<u8>,
    ) -> PyResult<()> {
        let array = Array::new(Use::Samples, image)?;
        let (components, height, width) = match array.shape[..] {
            [height, width] => (1, height, width),
            [height, width, components] if channels_last => (components, height, width),
            [components, height, width] => (components, height, width),
            _ => {
                return Err(shape_error(
                    "an image's array has two or three dimensions",
                    &array.shape,
                ));
            }
        };
        check_count(components)?;
        let precision = sample_precision(array.item, precision)?;
        let interleaved = channels_last && array.shape.len() == 3;
        for component in 0..components {
            let (first, step, stride) = if interleaved {
                (component, components, width * components)
            } else {
                (component * width * height, 1, width)
            };
            self.planes.push(Plane {
                array: self.arrays.len(),
                component: None,
                region: None,
                precision,
                place: Place {
                    width,
                    height,
                    first,
                    step,
                    stride,
                },
            });
        }
        self.arrays.push(array);
        Ok(())
    }

    /// Refuse an array of another shape than its component has in the image
    /// (ISO/IEC 15444-1 equation B-1), of which the facade would read a part.
    pub(crate) fn check_shapes(&self) -> PyResult<()> {
        let samples = |origin: u32, size: u32, separation: u8| {
            let separation = u64::from(separation);
            let end = u64::from(origin) + u64::from(size);
            end.div_ceil(separation) - u64::from(origin).div_ceil(separation)
        };
        for (index, plane) in self.planes.iter().enumerate() {
            let (horizontal, vertical) = plane.separation();
            if horizontal == 0 || vertical == 0 {
                // For the facade to refuse.
                continue;
            }
            let width = samples(self.origin.0, self.size.0, horizontal);
            let height = samples(self.origin.1, self.size.1, vertical);
            if (width, height) != (plane.place.width as u64, plane.place.height as u64) {
                return Err(invalid(&format!(
                    "invalid parameter `image`: component {index} has {height} rows of {width} \
                     samples in the image, and its array {} of {}",
                    plane.place.height, plane.place.width
                )));
            }
        }
        Ok(())
    }

    /// Copy the items of every array, packed in row-major order.
    pub(super) fn copies(&self) -> PyResult<Vec<Bound<'py, PyBytes>>> {
        self.arrays.iter().map(Array::copy).collect()
    }

    /// Describe the components to the facade, with the samples in `copies`.
    pub(super) fn components<'a>(
        &'a self,
        copies: Option<&'a [Bound<'_, PyBytes>]>,
        defaults: &Defaults<'a>,
    ) -> Components<'a> {
        let mut components = Components {
            described: Vec::with_capacity(self.planes.len()),
            spare: Vec::new(),
        };
        for (index, plane) in self.planes.iter().enumerate() {
            let item = self.arrays[plane.array].item;
            let used = usize::from(plane.precision.div_ceil(8));
            let packed = |array: usize| copies.map_or(&[][..], |copies| copies[array].as_bytes());
            let samples = packed(plane.array)
                .get(plane.place.first * item.bytes..)
                .unwrap_or_default();
            // The facade takes samples of the bytes their precision needs,
            // which come last in a wider big-endian item.
            let skipped = if item.big_endian {
                item.bytes - used
            } else {
                0
            };
            let own = plane.component.as_ref().map(Bound::get);
            let (horizontal, vertical) = plane.separation();
            let mut component = GeneralEncodeComponent::new(
                plane.precision,
                item.signed,
                samples.get(skipped..).unwrap_or_default(),
                plane.place.stride * item.bytes,
            )
            .with_step_bytes(plane.place.step * item.bytes)
            .with_big_endian(item.big_endian)
            .with_separation(horizontal, vertical)
            .with_quantization(
                own.and_then(|own| own.quantization.as_ref())
                    .unwrap_or(defaults.quantization)
                    .describe(),
            );
            if let Some(bits) = own.and_then(|own| own.guard_bits).or(defaults.guard_bits) {
                component = component.with_guard_bits(bits);
            }
            if let Some(coding) = own.and_then(|own| own.coding.as_ref()) {
                component = component.with_coding(coding);
            }
            match plane.region {
                None => {}
                Some(PlaneRegion::Rectangle(rectangle)) => {
                    component = component.with_region(rectangle);
                }
                Some(PlaneRegion::Mask(array)) => {
                    component = component.with_region(GeneralEncodeRegion::Mask {
                        samples: packed(array),
                        stride_bytes: plane.place.width,
                    });
                }
            }
            components.described.push(component);
            if used < item.bytes && !samples.is_empty() {
                components.spare.push(Spare {
                    component: index,
                    samples,
                    item,
                    used,
                    place: plane.place,
                });
            }
        }
        components
    }
}

fn check_count(components: usize) -> PyResult<()> {
    if components > MAX_COMPONENTS {
        return Err(invalid(&format!(
            "invalid parameter `image`: it has {components} components, more than {MAX_COMPONENTS}"
        )));
    }
    Ok(())
}

fn shape_error(message: &str, shape: &[usize]) -> PyErr {
    invalid(&format!(
        "invalid parameter `image`: {message}, not {shape:?}"
    ))
}

/// The precision the caller gives or the array's type implies.
fn sample_precision(item: Item, precision: Option<u8>) -> PyResult<u8> {
    let bits = item.bytes * 8;
    match precision.or(item.precision) {
        Some(precision) if usize::from(precision) <= bits => Ok(precision),
        Some(precision) => Err(invalid(&format!(
            "invalid parameter `precision`: {bits}-bit items cannot hold {precision} bits"
        ))),
        None => Err(invalid(&format!(
            "invalid parameter `precision`: it must be given for {bits}-bit items"
        ))),
    }
}

/// How to code the components that do not say.
pub(super) struct Defaults<'a> {
    pub(super) quantization: &'a Quantization,
    pub(super) guard_bits: Option<u8>,
}

/// The components as the facade takes them, and those whose items have bytes
/// that it does not take.
pub(super) struct Components<'a> {
    pub(super) described: Vec<GeneralEncodeComponent<'a>>,
    spare: Vec<Spare<'a>>,
}

/// A component with items wider than the samples that the facade takes.
struct Spare<'a> {
    component: usize,
    /// The packed array from the component's first item.
    samples: &'a [u8],
    item: Item,
    /// The bytes of an item that the facade takes.
    used: usize,
    place: Place,
}

impl Components<'_> {
    /// Refuse, as the facade does, a sample whose value the bytes that it
    /// takes do not hold.
    pub(super) fn check_spare_bytes(&self) -> Result<(), CodecError> {
        self.spare.iter().try_for_each(Spare::check)
    }
}

impl Spare<'_> {
    fn check(&self) -> Result<(), CodecError> {
        let bytes = self.item.bytes;
        for y in 0..self.place.height {
            for x in 0..self.place.width {
                let start = (y * self.place.stride + x * self.place.step) * bytes;
                let item = &self.samples[start..start + bytes];
                let (spare, sign) = if self.item.big_endian {
                    let (spare, taken) = item.split_at(bytes - self.used);
                    (spare, taken[0])
                } else {
                    let (taken, spare) = item.split_at(self.used);
                    (spare, taken[self.used - 1])
                };
                let fill = if self.item.signed && sign >= 0x80 {
                    0xff
                } else {
                    0
                };
                if spare.iter().any(|byte| *byte != fill) {
                    return Err(CodecError::SampleOutOfRange {
                        // At most `MAX_COMPONENTS` of them.
                        component: self.component as u16,
                        x: x as u32,
                        y: y as u32,
                    });
                }
            }
        }
        Ok(())
    }
}
