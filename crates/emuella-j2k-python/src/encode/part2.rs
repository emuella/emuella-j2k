//! How Python spells the extensions of ISO/IEC 15444-2 in an encode.
//!
//! The facade says what goes together and refuses the rest. This module turns
//! Python's lists and arrays into the facade's, and refuses only what those
//! cannot hold and lists that go on without end.

use emuella_j2k_codestream::general_encode::MAX_COMPONENTS;
use emuella_j2k_core::{
    GeneralEncodeArray, GeneralEncodeBypassStart, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeDcOffsets, GeneralEncodeDeadzone,
    GeneralEncodeDecomposition, GeneralEncodeGamma, GeneralEncodeIrreversibleKernel,
    GeneralEncodeKernel, GeneralEncodePart2, GeneralEncodePart2Component, GeneralEncodePointTable,
    GeneralEncodePointTransform, GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep,
    GeneralEncodeSplit,
};
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyMemoryView, PyString, PyTuple};

use super::parameters::{as_type, choice, refused};
use crate::dict::{filled, kept, no_storage, stored};
use crate::general::codec_error;

/// Most entries of a list, and most collections of all stages together: more
/// than the facade admits of any.
const MAX_ENTRIES: usize = 1 << 22;
/// Most steps of a kernel, which the facade says too. Each component of an image
/// has a list of them of its own.
const MAX_STEPS: usize = 64;

pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Part2>()?;
    module.add_class::<Part2Component>()?;
    module.add_class::<GammaTransform>()?;
    module.add_class::<TableTransform>()?;
    module.add_class::<Decomposition>()?;
    module.add_class::<ReversibleKernel>()?;
    module.add_class::<IrreversibleKernel>()?;
    module.add_class::<ComponentCollection>()?;
    Ok(())
}

/// Each of at most `most` items of a list, as `read` has it. They are counted as
/// they come, for a list may say that it has fewer.
fn list<'py, T>(
    parameter: &str,
    value: &Bound<'py, PyAny>,
    most: usize,
    read: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Vec<T>> {
    let entries = value.try_iter().map_err(|_| {
        let kind = value.get_type();
        PyTypeError::new_err(format!("`{parameter}` is a list, and not {kind}"))
    })?;
    let mut items = Vec::new();
    for item in entries {
        if items.len() == most {
            return Err(too_many(parameter, most));
        }
        let item = read(&item?)?;
        let room = items.try_reserve(1);
        room.map_err(|_| codec_error(value.py(), no_storage(size_of::<T>())))?;
        items.push(item);
    }
    Ok(items)
}

fn too_many(parameter: &str, most: usize) -> PyErr {
    refused(parameter, &format!("it has more than {most} entries"))
}

/// A whole number of a type that the codestream or the facade has.
pub(super) fn whole<T: TryFrom<i64>>(parameter: &str, value: &Bound<'_, PyAny>) -> PyResult<T> {
    let number = match as_type::<i64>(parameter, "a whole number", value) {
        Err(error) if error.is_instance_of::<PyOverflowError>(value.py()) => None,
        number => T::try_from(number?).ok(),
    };
    number.ok_or_else(|| {
        let bits = 8 * size_of::<T>();
        refused(parameter, &format!("{value} does not fit in {bits} bits"))
    })
}

fn wholes<T: TryFrom<i64>>(parameter: &str, value: &Bound<'_, PyAny>) -> PyResult<Vec<T>> {
    list(parameter, value, MAX_ENTRIES, |item| whole(parameter, item))
}

pub(super) fn real(parameter: &str, value: &Bound<'_, PyAny>) -> PyResult<f64> {
    match as_type::<f64>(parameter, "a number", value) {
        Err(error) if error.is_instance_of::<PyOverflowError>(value.py()) => Err(refused(
            parameter,
            "a whole number is beyond those with 64 bits",
        )),
        number => number,
    }
}

/// The nearest number with 32 bits.
fn single(parameter: &str, value: &Bound<'_, PyAny>) -> PyResult<f32> {
    let number = real(parameter, value)?;
    let nearest = number as f32;
    if number.is_finite() && nearest.is_infinite() {
        return Err(refused(
            parameter,
            &format!("{value} is beyond the numbers with 32 bits"),
        ));
    }
    Ok(nearest)
}

/// Numbers in the type that the codestream has them in.
enum Numbers {
    Unsigned8(Vec<u8>),
    Signed16(Vec<i16>),
    Signed32(Vec<i32>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Unsigned8,
    Signed16,
    Signed32,
    Float32,
    Float64,
}

/// What DC offsets may be.
const OFFSET_KINDS: &[(&str, Kind)] = &[
    ("unsigned_8", Kind::Unsigned8),
    ("signed_16", Kind::Signed16),
    ("float_32", Kind::Float32),
    ("float_64", Kind::Float64),
];
/// What the numbers of a component collection may be.
const ARRAY_KINDS: &[(&str, Kind)] = &[
    ("signed_16", Kind::Signed16),
    ("signed_32", Kind::Signed32),
    ("float_32", Kind::Float32),
    ("float_64", Kind::Float64),
];

impl Numbers {
    /// `(kind, values)`, or an array whose items have the type of a kind. An
    /// array of two dimensions must have the `shape`, if there is one.
    fn new(
        parameter: &str,
        value: &Bound<'_, PyAny>,
        kinds: &[(&str, Kind)],
        shape: Option<[usize; 2]>,
    ) -> PyResult<Self> {
        if let Ok(pair) = value.cast::<PyTuple>() {
            let (kind, values): (String, Bound<'_, PyAny>) =
                as_type(parameter, "a kind and its values", pair)?;
            return Ok(match choice(parameter, &kind, kinds)? {
                Kind::Unsigned8 => Self::Unsigned8(wholes(parameter, &values)?),
                Kind::Signed16 => Self::Signed16(wholes(parameter, &values)?),
                Kind::Signed32 => Self::Signed32(wholes(parameter, &values)?),
                Kind::Float32 => Self::Float32(list(parameter, &values, MAX_ENTRIES, |item| {
                    single(parameter, item)
                })?),
                Kind::Float64 => Self::Float64(list(parameter, &values, MAX_ENTRIES, |item| {
                    real(parameter, item)
                })?),
            });
        }
        let view = PyMemoryView::from(value).map_err(|_| {
            let kind = value.get_type();
            PyTypeError::new_err(format!(
                "`{parameter}` is a kind and its values, or an array, and not {kind}"
            ))
        })?;
        Self::packed(parameter, &view, kinds, shape)
    }

    /// The items of an array.
    fn packed(
        parameter: &str,
        view: &Bound<'_, PyMemoryView>,
        kinds: &[(&str, Kind)],
        shape: Option<[usize; 2]>,
    ) -> PyResult<Self> {
        let own: Vec<usize> = view.getattr("shape")?.extract()?;
        match (&own[..], shape) {
            ([_], _) => {}
            ([rows, columns], Some(shape)) if [*rows, *columns] == shape => {}
            (_, Some([rows, columns])) => {
                return Err(refused(
                    parameter,
                    &format!(
                        "it has the shape {own:?}, and not ({rows}, {columns}), a row for each \
                         output with a weight for each input"
                    ),
                ));
            }
            (_, None) => return Err(refused(parameter, "it has one dimension")),
        }
        if own.iter().product::<usize>() > MAX_ENTRIES {
            return Err(too_many(parameter, MAX_ENTRIES));
        }
        let format: String = view.getattr("format")?.extract()?;
        let bytes: usize = view.getattr("itemsize")?.extract()?;
        let (big_endian, code) = match format.split_at_checked(1) {
            Some((">" | "!", code)) => (true, code),
            Some(("<", code)) => (false, code),
            Some(("@" | "=", code)) => (cfg!(target_endian = "big"), code),
            _ => (cfg!(target_endian = "big"), &format[..]),
        };
        let kind = match (code, bytes) {
            ("B", 1) => Some(Kind::Unsigned8),
            ("h", 2) => Some(Kind::Signed16),
            ("i" | "l", 4) => Some(Kind::Signed32),
            ("f", 4) => Some(Kind::Float32),
            ("d", 8) => Some(Kind::Float64),
            _ => None,
        };
        let kind = kind
            .filter(|kind| kinds.iter().any(|(_, one)| one == kind))
            .ok_or_else(|| {
                let names: Vec<_> = kinds.iter().map(|(name, _)| *name).collect();
                refused(
                    parameter,
                    &format!(
                        "its items have the format '{format}', which is not one of {}",
                        names.join(", ")
                    ),
                )
            })?;
        let packed = view.call_method0("tobytes")?.cast_into::<PyBytes>()?;
        let packed = packed.as_bytes();
        let failed = |error| codec_error(view.py(), error);
        macro_rules! items {
            ($type:ty) => {
                stored(packed.as_chunks().0.iter().map(|item| match big_endian {
                    true => <$type>::from_be_bytes(*item),
                    false => <$type>::from_le_bytes(*item),
                }))
                .map_err(failed)?
            };
        }
        Ok(match kind {
            Kind::Unsigned8 => Self::Unsigned8(kept(packed).map_err(failed)?),
            Kind::Signed16 => Self::Signed16(items!(i16)),
            Kind::Signed32 => Self::Signed32(items!(i32)),
            Kind::Float32 => Self::Float32(items!(f32)),
            Kind::Float64 => Self::Float64(items!(f64)),
        })
    }

    fn dc_offsets(&self) -> GeneralEncodeDcOffsets<'_> {
        match self {
            Self::Unsigned8(values) => GeneralEncodeDcOffsets::Unsigned8(values),
            Self::Signed16(values) => GeneralEncodeDcOffsets::Signed16(values),
            Self::Signed32(_) => unreachable!("`OFFSET_KINDS` does not have it"),
            Self::Float32(values) => GeneralEncodeDcOffsets::Float32(values),
            Self::Float64(values) => GeneralEncodeDcOffsets::Float64(values),
        }
    }

    fn array(&self) -> GeneralEncodeArray<'_> {
        match self {
            Self::Unsigned8(_) => unreachable!("`ARRAY_KINDS` does not have it"),
            Self::Signed16(values) => GeneralEncodeArray::Signed16(values),
            Self::Signed32(values) => GeneralEncodeArray::Signed32(values),
            Self::Float32(values) => GeneralEncodeArray::Float32(values),
            Self::Float64(values) => GeneralEncodeArray::Float64(values),
        }
    }
}

/// The point transform by a gamma. Its first five numbers are fractions in units
/// of 1/65535.
#[pyclass(frozen, module = "emuella_j2k")]
struct GammaTransform(GeneralEncodeGamma);

#[pymethods]
impl GammaTransform {
    #[new]
    #[pyo3(signature = (*, exponent, toe_slope, threshold, continuity_a, continuity_b,
        coded_bits))]
    fn new(
        exponent: u32,
        toe_slope: u32,
        threshold: u32,
        continuity_a: u32,
        continuity_b: u32,
        coded_bits: u8,
    ) -> Self {
        Self(GeneralEncodeGamma::new(
            [exponent, toe_slope, threshold, continuity_a, continuity_b],
            coded_bits,
        ))
    }
}

/// The point transform by a table.
#[pyclass(frozen, module = "emuella_j2k")]
struct TableTransform {
    precision: u8,
    values: Vec<u32>,
    coded_bits: u8,
    coded_signed: bool,
    range: (u32, u32),
}

#[pymethods]
impl TableTransform {
    /// `values` have `precision` bits and lie at equal distances from `minimum`
    /// to `maximum` of the coded range, in units of 1 / (2^32 - 1).
    #[new]
    #[pyo3(signature = (precision, values, coded_bits, *, coded_signed=false, minimum=0,
        maximum=u32::MAX))]
    fn new(
        precision: u8,
        values: &Bound<'_, PyAny>,
        coded_bits: u8,
        coded_signed: bool,
        minimum: u32,
        maximum: u32,
    ) -> PyResult<Self> {
        Ok(Self {
            precision,
            values: wholes("values", values)?,
            coded_bits,
            coded_signed,
            range: (minimum, maximum),
        })
    }
}

impl TableTransform {
    fn describe(&self) -> GeneralEncodePointTable<'_> {
        GeneralEncodePointTable::new(self.precision, &self.values, self.coded_bits)
            .with_range(self.range.0, self.range.1)
            .with_coded_signed(self.coded_signed)
    }
}

#[derive(FromPyObject)]
enum PointTransform {
    Name(String),
    Gamma(Py<GammaTransform>),
    Table(Py<TableTransform>),
}

impl PointTransform {
    fn describe(&self) -> GeneralEncodePointTransform<'_> {
        match self {
            // `Part2Component` admits one name.
            Self::Name(_) => GeneralEncodePointTransform::SignMagnitude,
            Self::Gamma(gamma) => GeneralEncodePointTransform::Gamma(gamma.get().0),
            Self::Table(table) => GeneralEncodePointTransform::Table(table.get().describe()),
        }
    }
}

enum Deadzone {
    Derived(i16),
    Expounded(Vec<i16>),
}

/// How the wavelet transform divides a component.
#[pyclass(frozen, module = "emuella_j2k")]
struct Decomposition {
    splits: Vec<GeneralEncodeSplit>,
    depths: Vec<u8>,
    structure: Vec<GeneralEncodeSplit>,
}

impl Decomposition {
    fn describe(&self) -> GeneralEncodeDecomposition<'_> {
        GeneralEncodeDecomposition::new(&self.splits).with_sub_levels(&self.depths, &self.structure)
    }
}

fn splits(parameter: &str, value: &Bound<'_, PyAny>) -> PyResult<Vec<GeneralEncodeSplit>> {
    list(parameter, value, MAX_ENTRIES, |item| {
        choice(
            parameter,
            &as_type::<String>(parameter, "a split", item)?,
            &[
                ("none", GeneralEncodeSplit::None),
                ("both", GeneralEncodeSplit::Both),
                ("horizontal", GeneralEncodeSplit::Horizontal),
                ("vertical", GeneralEncodeSplit::Vertical),
            ],
        )
    })
}

#[pymethods]
impl Decomposition {
    /// `splits` has the first split of each decomposition level, the finest
    /// first, `depths` how often each level splits at most, and `structure` the
    /// splits below the first ones.
    #[new]
    #[pyo3(signature = (splits, depths=None, structure=None))]
    fn new(
        splits: &Bound<'_, PyAny>,
        depths: Option<&Bound<'_, PyAny>>,
        structure: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        Ok(Self {
            splits: self::splits("splits", splits)?,
            depths: depths.map_or_else(|| Ok(Vec::new()), |depths| wholes("depths", depths))?,
            structure: structure.map_or_else(
                || Ok(Vec::new()),
                |structure| self::splits("structure", structure),
            )?,
        })
    }

    /// The base-2 logarithm of the gain of each sub-band, in the order of the
    /// codestream. A quantisation or a deadzone may have an entry for each.
    #[getter]
    fn sub_band_gains<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let gains = self.describe().sub_band_gains().ok_or_else(|| {
            refused(
                "decomposition",
                "it is one that an encode refuses, with the reason",
            )
        })?;
        PyList::new(py, gains)
    }
}

/// A wavelet kernel whose steps are rounded.
#[pyclass(frozen, module = "emuella_j2k")]
struct ReversibleKernel {
    starts_odd: bool,
    steps: Vec<(u8, i16, Vec<i16>)>,
}

#[pymethods]
impl ReversibleKernel {
    /// `steps` has `(exponent, residue, coefficients)` for each lifting step, in
    /// the order of the codestream, of which a decoder applies the last first.
    /// `starts_odd` is whether that one changes the samples at odd positions.
    #[new]
    #[pyo3(signature = (steps, *, starts_odd=false))]
    fn new(steps: &Bound<'_, PyAny>, starts_odd: bool) -> PyResult<Self> {
        let steps = list("steps", steps, MAX_STEPS, |step| {
            let (exponent, residue, coefficients): (
                Bound<'_, PyAny>,
                Bound<'_, PyAny>,
                Bound<'_, PyAny>,
            ) = as_type(
                "steps",
                "an exponent, a residue and a list of coefficients",
                step,
            )?;
            Ok((
                whole("steps", &exponent)?,
                whole("steps", &residue)?,
                wholes("steps", &coefficients)?,
            ))
        })?;
        Ok(Self { starts_odd, steps })
    }
}

/// A wavelet kernel whose steps are not rounded.
#[pyclass(frozen, module = "emuella_j2k")]
struct IrreversibleKernel {
    starts_odd: bool,
    scale: f64,
    steps: Vec<Vec<f64>>,
}

#[pymethods]
impl IrreversibleKernel {
    /// `steps` has the coefficients of each lifting step, in the order of
    /// `ReversibleKernel`, and `scale` is the gain that they give the low-pass
    /// band.
    #[new]
    #[pyo3(signature = (steps, *, scale, starts_odd=false))]
    fn new(steps: &Bound<'_, PyAny>, scale: &Bound<'_, PyAny>, starts_odd: bool) -> PyResult<Self> {
        Ok(Self {
            starts_odd,
            scale: real("scale", scale)?,
            steps: list("steps", steps, MAX_STEPS, |step| {
                list("steps", step, MAX_ENTRIES, |item| real("steps", item))
            })?,
        })
    }
}

#[derive(FromPyObject)]
enum Kernel {
    Reversible(Py<ReversibleKernel>),
    Irreversible(Py<IrreversibleKernel>),
}

/// The lifting steps of a component's kernel, as the facade takes them.
enum Steps<'a> {
    None,
    Reversible(bool, Vec<GeneralEncodeReversibleStep<'a>>),
    Irreversible(&'a IrreversibleKernel, Vec<&'a [f64]>),
}

impl Kernel {
    fn steps(&self) -> Steps<'_> {
        match self {
            Self::Reversible(kernel) => {
                let kernel = kernel.get();
                let steps = kernel
                    .steps
                    .iter()
                    .map(|(exponent, residue, coefficients)| {
                        GeneralEncodeReversibleStep::new(*exponent, *residue, coefficients)
                    });
                Steps::Reversible(kernel.starts_odd, steps.collect())
            }
            Self::Irreversible(kernel) => {
                let kernel = kernel.get();
                Steps::Irreversible(kernel, kernel.steps.iter().map(Vec::as_slice).collect())
            }
        }
    }
}

impl Steps<'_> {
    fn kernel(&self) -> Option<GeneralEncodeKernel<'_>> {
        match self {
            Self::None => None,
            Self::Reversible(starts_odd, steps) => Some(GeneralEncodeKernel::Reversible(
                GeneralEncodeReversibleKernel::new(*starts_odd, steps),
            )),
            Self::Irreversible(own, steps) => Some(GeneralEncodeKernel::Irreversible(
                GeneralEncodeIrreversibleKernel::new(own.starts_odd, own.scale, steps),
            )),
        }
    }
}

/// The extensions of one component.
#[pyclass(frozen, module = "emuella_j2k")]
struct Part2Component {
    point_transform: Option<PointTransform>,
    deadzone: Option<Deadzone>,
    trellis: bool,
    decomposition: Option<Py<Decomposition>>,
    kernel: Option<Kernel>,
}

#[pymethods]
impl Part2Component {
    /// `point_transform` is `"sign_magnitude"`, a `GammaTransform` or a
    /// `TableTransform`. `deadzone` is one adjustment in units of 2^-15, or a
    /// list with one for each sub-band.
    #[new]
    #[pyo3(signature = (*, point_transform=None, deadzone=None, trellis=false,
        decomposition=None, kernel=None))]
    fn new(
        point_transform: Option<PointTransform>,
        deadzone: Option<&Bound<'_, PyAny>>,
        trellis: bool,
        decomposition: Option<Py<Decomposition>>,
        kernel: Option<Kernel>,
    ) -> PyResult<Self> {
        if let Some(PointTransform::Name(name)) = &point_transform {
            choice("point_transform", name, &[("sign_magnitude", ())])?;
        }
        let deadzone = deadzone.map(|deadzone| match deadzone.try_iter() {
            Ok(_) => wholes("deadzone", deadzone).map(Deadzone::Expounded),
            Err(_) => whole("deadzone", deadzone).map(Deadzone::Derived),
        });
        Ok(Self {
            point_transform,
            deadzone: deadzone.transpose()?,
            trellis,
            decomposition,
            kernel,
        })
    }
}

impl Part2Component {
    fn describe<'a>(&'a self, steps: &'a Steps<'a>) -> GeneralEncodePart2Component<'a> {
        let mut component = GeneralEncodePart2Component::default().with_trellis(self.trellis);
        if let Some(transform) = &self.point_transform {
            component = component.with_point_transform(transform.describe());
        }
        match &self.deadzone {
            None => {}
            Some(Deadzone::Derived(one)) => {
                component = component.with_deadzone(GeneralEncodeDeadzone::Derived(*one));
            }
            Some(Deadzone::Expounded(all)) => {
                component = component.with_deadzone(GeneralEncodeDeadzone::Expounded(all));
            }
        }
        if let Some(decomposition) = &self.decomposition {
            component = component.with_decomposition(decomposition.get().describe());
        }
        if let Some(kernel) = steps.kernel() {
            component = component.with_kernel(kernel);
        }
        component
    }
}

/// The components that a decoder makes of others in one stage.
#[pyclass(frozen, module = "emuella_j2k")]
struct ComponentCollection {
    inputs: Vec<u16>,
    outputs: Vec<u16>,
    array: Option<Numbers>,
    offsets: Option<Numbers>,
}

#[pymethods]
impl ComponentCollection {
    /// `inputs` and `outputs` are numbers of components. `array` has a row for
    /// each output with a weight for each input, and `offsets` a number that is
    /// added to each output. Both are a kind and a list of values, or an array of
    /// numbers.
    #[new]
    #[pyo3(signature = (inputs, outputs, array=None, offsets=None))]
    fn new(
        inputs: &Bound<'_, PyAny>,
        outputs: &Bound<'_, PyAny>,
        array: Option<&Bound<'_, PyAny>>,
        offsets: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let inputs = wholes("inputs", inputs)?;
        let outputs = wholes("outputs", outputs)?;
        let shape = Some([outputs.len(), inputs.len()]);
        let array = array.map(|array| Numbers::new("array", array, ARRAY_KINDS, shape));
        let offsets = offsets.map(|numbers| Numbers::new("offsets", numbers, ARRAY_KINDS, None));
        Ok(Self {
            array: array.transpose()?,
            offsets: offsets.transpose()?,
            inputs,
            outputs,
        })
    }
}

impl ComponentCollection {
    fn describe(&self) -> GeneralEncodeComponentCollection<'_> {
        let mut collection = GeneralEncodeComponentCollection::new(&self.inputs, &self.outputs);
        if let Some(array) = &self.array {
            collection = collection.with_array(array.array());
        }
        if let Some(offsets) = &self.offsets {
            collection = collection.with_offsets(offsets.array());
        }
        collection
    }
}

/// The extensions of ISO/IEC 15444-2 to encode with.
#[pyclass(frozen, module = "emuella_j2k")]
pub(super) struct Part2 {
    bypass_start: Option<GeneralEncodeBypassStart>,
    dc_offsets: Option<Numbers>,
    components: Vec<Py<Part2Component>>,
    component_stages: Vec<Vec<Py<ComponentCollection>>>,
}

#[pymethods]
impl Part2 {
    /// `bypass_start` is the bit-plane, 2 to 4, where the code-block style
    /// `"bypass"` goes over to raw bits. `dc_offsets` has a kind and a number for
    /// each component, or is an array of them. `components` has a
    /// `Part2Component` for each component, or none. `component_stages` has a
    /// list of `ComponentCollection` for each stage, in the order of a decoder.
    #[new]
    #[pyo3(signature = (*, bypass_start=None, dc_offsets=None, components=None,
        component_stages=None))]
    fn new(
        bypass_start: Option<i64>,
        dc_offsets: Option<&Bound<'_, PyAny>>,
        components: Option<&Bound<'_, PyAny>>,
        component_stages: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let bypass_start = bypass_start.map(|start| match start {
            2 => Ok(GeneralEncodeBypassStart::SecondBitplane),
            3 => Ok(GeneralEncodeBypassStart::ThirdBitplane),
            4 => Ok(GeneralEncodeBypassStart::FourthBitplane),
            _ => Err(refused(
                "bypass_start",
                &format!("{start} is not 2, 3 or 4"),
            )),
        });
        let offsets =
            dc_offsets.map(|numbers| Numbers::new("dc_offsets", numbers, OFFSET_KINDS, None));
        let components = components.map(|components| {
            list("components", components, MAX_COMPONENTS, |component| {
                as_type("components", "the extensions of a component", component)
            })
        });
        let stages = component_stages.map(|stages| {
            let left = std::cell::Cell::new(MAX_ENTRIES);
            let parameter = "component_stages";
            list(parameter, stages, MAX_ENTRIES, |stage| {
                list(parameter, stage, MAX_ENTRIES, |collection| {
                    let still = left.get().checked_sub(1);
                    left.set(still.ok_or_else(|| too_many(parameter, MAX_ENTRIES))?);
                    as_type(parameter, "a collection", collection)
                })
            })
        });
        Ok(Self {
            bypass_start: bypass_start.transpose()?,
            dc_offsets: offsets.transpose()?,
            components: components.transpose()?.unwrap_or_default(),
            component_stages: stages.transpose()?.unwrap_or_default(),
        })
    }
}

impl Part2 {
    /// Call `operation` with the facade's description.
    pub(super) fn with<T>(&self, operation: impl FnOnce(GeneralEncodePart2<'_>) -> T) -> T {
        let components: Vec<_> = self.components.iter().map(Py::get).collect();
        let steps: Vec<_> = components
            .iter()
            .map(|component| component.kernel.as_ref().map_or(Steps::None, Kernel::steps))
            .collect();
        let components: Vec<_> = components
            .iter()
            .zip(&steps)
            .map(|(component, steps)| component.describe(steps))
            .collect();
        let collections: Vec<Vec<_>> = self
            .component_stages
            .iter()
            .map(|stage| stage.iter().map(|own| own.get().describe()).collect())
            .collect();
        let stages: Vec<_> = collections
            .iter()
            .map(|collections| GeneralEncodeComponentStage::new(collections))
            .collect();
        let mut part2 = GeneralEncodePart2::default()
            .with_components(&components)
            .with_component_stages(&stages);
        if let Some(offsets) = &self.dc_offsets {
            part2 = part2.with_dc_offsets(offsets.dc_offsets());
        }
        if let Some(start) = self.bypass_start {
            part2 = part2.with_bypass_start(start);
        }
        operation(part2)
    }
}

/// The components that a decorrelation is of.
pub(super) fn indices(value: &Bound<'_, PyAny>) -> PyResult<Vec<u16>> {
    wholes("components", value)
}

/// Arrays that go into a `ComponentCollection` as they are, and variances.
pub(super) fn decorrelation<'py>(
    py: Python<'py>,
    found: &emuella_j2k_core::GeneralEncodeDecorrelation,
    outputs: usize,
) -> PyResult<Bound<'py, PyDict>> {
    let floats = |values: &[f32], shape: &[usize]| {
        let bytes = filled(py, size_of_val(values), |bytes| {
            for (item, one) in bytes.as_chunks_mut().0.iter_mut().zip(values) {
                *item = one.to_ne_bytes();
            }
        })?;
        PyMemoryView::from(&bytes)?
            .call_method1("cast", (PyString::new(py, "f"), PyList::new(py, shape)?))
    };
    let dict = PyDict::new(py);
    let kept = found.array.len() / outputs.max(1);
    dict.set_item("array", floats(&found.array, &[outputs, kept])?)?;
    dict.set_item("offsets", floats(&found.offsets, &[outputs])?)?;
    dict.set_item("variances", &found.variances)?;
    Ok(dict)
}
