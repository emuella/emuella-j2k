//! How JavaScript spells the encoding extensions of ISO/IEC 15444-2.
//!
//! [`Part2`] owns what the caller gave. The facade borrows lists of parts that
//! borrow lists themselves, so [`Lent`] and [`Lists`] hold those, one level
//! each.

use std::cell::Cell;
use std::fmt::Display;

use emuella_j2k::{
    GeneralEncodeArray, GeneralEncodeBypassStart, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeDcOffsets, GeneralEncodeDeadzone,
    GeneralEncodeDecomposition, GeneralEncodeGamma, GeneralEncodeIrreversibleKernel,
    GeneralEncodeKernel, GeneralEncodePart2, GeneralEncodePart2Component, GeneralEncodePointTable,
    GeneralEncodePointTransform, GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep,
    GeneralEncodeSplit,
};
use wasm_bindgen::prelude::*;

use crate::errors::invalid;
use crate::fields::{Fields, choose, is_list, list, listed, narrow, narrow_signed, real};

/// Most entries of all lists of one encode together, each counted as often as
/// something names it. The facade bounds each list itself, and the elements of
/// all arrays at half of this.
const MAX_ENTRIES: u32 = 1 << 22;

/// As many entries does a component, a stage or a collection count, since each
/// takes more storage than a number.
const OBJECT: u32 = 16;

const SPLITS: [(&str, GeneralEncodeSplit); 4] = [
    ("none", GeneralEncodeSplit::None),
    ("both", GeneralEncodeSplit::Both),
    ("horizontal", GeneralEncodeSplit::Horizontal),
    ("vertical", GeneralEncodeSplit::Vertical),
];

/// The extensions that an encode uses, or none.
#[derive(Default)]
pub(super) struct Part2 {
    bypass_start: Option<GeneralEncodeBypassStart>,
    dc_offsets: Option<Offsets>,
    components: Vec<Component>,
    stages: Vec<Vec<Collection>>,
}

/// The parts of [`Part2`] that the facade takes as lists of borrowed parts.
pub(super) struct Lent<'a> {
    kernels: Vec<Option<LentKernel<'a>>>,
    collections: Vec<Vec<GeneralEncodeComponentCollection<'a>>>,
}

/// The lists themselves, of parts that refer to those of [`Lent`].
pub(super) struct Lists<'a> {
    components: Vec<GeneralEncodePart2Component<'a>>,
    stages: Vec<GeneralEncodeComponentStage<'a>>,
}

impl Part2 {
    pub(super) fn read(fields: &Fields) -> Result<Self, JsValue> {
        let room = &Room::new();
        let names = ["bypassStart", "dcOffsets", "components", "componentStages"];
        let Some(fields) = fields.object("part2", &names)? else {
            return Ok(Self::default());
        };
        Ok(Self {
            bypass_start: bypass_start(&fields)?,
            dc_offsets: given(&fields, "dcOffsets", |path, one| {
                Offsets::read(room, path, one)
            })?,
            components: room.optional(&fields, "components", |path, one| {
                Component::read(room, &path.to_string(), one)
            })?,
            stages: room.optional(&fields, "componentStages", |path, stage| {
                room.take(OBJECT)?;
                room.list(path, stage, |path, one| {
                    Collection::read(room, &path.to_string(), one)
                })
            })?,
        })
    }

    pub(super) fn lent(&self) -> Result<Lent<'_>, JsValue> {
        let kernels = self.components.iter();
        let kernels = kernels.map(|one| one.kernel.as_ref().map(Kernel::lent).transpose());
        let stages = self.stages.iter();
        let collections = stages.map(|stage| listed(stage.iter().map(|one| Ok(one.describe()))));
        Ok(Lent {
            kernels: listed(kernels)?,
            collections: listed(collections)?,
        })
    }

    pub(super) fn lists<'a>(&'a self, lent: &'a Lent<'a>) -> Result<Lists<'a>, JsValue> {
        let components = self.components.iter().zip(&lent.kernels);
        let stages = lent.collections.iter();
        Ok(Lists {
            components: listed(components.map(|(one, kernel)| Ok(one.describe(kernel.as_ref()))))?,
            stages: listed(stages.map(|stage| Ok(GeneralEncodeComponentStage::new(stage))))?,
        })
    }

    pub(super) fn describe<'a>(&'a self, lists: &'a Lists<'a>) -> GeneralEncodePart2<'a> {
        let mut part2 = GeneralEncodePart2::default()
            .with_components(&lists.components)
            .with_component_stages(&lists.stages);
        if let Some(start) = self.bypass_start {
            part2 = part2.with_bypass_start(start);
        }
        if let Some(offsets) = &self.dc_offsets {
            part2 = part2.with_dc_offsets(offsets.describe());
        }
        part2
    }
}

/// What `read` makes of the option `name`, or nothing without one.
fn given<T>(
    fields: &Fields,
    name: &str,
    read: impl FnOnce(&str, &JsValue) -> Result<T, JsValue>,
) -> Result<Option<T>, JsValue> {
    fields
        .get(name)?
        .map(|value| read(&fields.path(name), &value))
        .transpose()
}

/// How many entries the lists of an encode may still have.
pub(super) struct Room(Cell<u32>);

impl Room {
    pub(super) fn new() -> Self {
        Self(Cell::new(MAX_ENTRIES))
    }

    fn list<T>(
        &self,
        path: &dyn Display,
        value: &JsValue,
        mut read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
    ) -> Result<Vec<T>, JsValue> {
        list(path, value, MAX_ENTRIES, |path, one| {
            self.take(1)?;
            read(path, one)
        })
    }

    fn take(&self, entries: u32) -> Result<(), JsValue> {
        let left = self.0.get().checked_sub(entries).ok_or_else(|| {
            invalid(&format!(
                "the lists of part2 must have at most {MAX_ENTRIES} entries together"
            ))
        })?;
        self.0.set(left);
        Ok(())
    }

    /// The items of the array `name`, which the caller must give.
    fn required<T>(
        &self,
        fields: &Fields,
        name: &str,
        read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
    ) -> Result<Vec<T>, JsValue> {
        self.list(&fields.path(name), &fields.get_required(name)?, read)
    }

    /// The items of the array `name`, or none without it.
    fn optional<T>(
        &self,
        fields: &Fields,
        name: &str,
        read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
    ) -> Result<Vec<T>, JsValue> {
        given(fields, name, |path, value| self.list(&path, value, read))
            .map(Option::unwrap_or_default)
    }
}

fn bypass_start(fields: &Fields) -> Result<Option<GeneralEncodeBypassStart>, JsValue> {
    Ok(Some(match fields.integer::<u8>("bypassStart")? {
        None => return Ok(None),
        Some(2) => GeneralEncodeBypassStart::SecondBitplane,
        Some(3) => GeneralEncodeBypassStart::ThirdBitplane,
        Some(4) => GeneralEncodeBypassStart::FourthBitplane,
        Some(_) => {
            return Err(invalid(&format!(
                "{} must be 2, 3 or 4",
                fields.path("bypassStart")
            )));
        }
    }))
}

/// What one component uses.
struct Component {
    transform: PointTransform,
    deadzone: Option<Deadzone>,
    trellis: bool,
    decomposition: Option<Decomposition>,
    kernel: Option<Kernel>,
}

enum Deadzone {
    Derived(i16),
    Expounded(Vec<i16>),
}

impl Deadzone {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        Ok(if is_list(value)? {
            Self::Expounded(room.list(&path, value, |path, one| narrow_signed(path, one))?)
        } else {
            Self::Derived(narrow_signed(path, value)?)
        })
    }
}

impl Component {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        room.take(OBJECT)?;
        let names = [
            "pointTransform",
            "deadzone",
            "trellis",
            "decomposition",
            "kernel",
        ];
        let fields = Fields::read_required(path, value, &[&names])?;
        Ok(Self {
            transform: given(&fields, "pointTransform", |path, one| {
                PointTransform::read(room, path, one)
            })?
            .unwrap_or(PointTransform::None),
            deadzone: given(&fields, "deadzone", |path, one| {
                Deadzone::read(room, path, one)
            })?,
            trellis: fields.flag("trellis")?,
            decomposition: given(&fields, "decomposition", |path, one| {
                Decomposition::read(room, path, one)
            })?,
            kernel: given(&fields, "kernel", |path, one| Kernel::read(room, path, one))?,
        })
    }

    fn describe<'a>(
        &'a self,
        kernel: Option<&'a LentKernel<'a>>,
    ) -> GeneralEncodePart2Component<'a> {
        let mut component = GeneralEncodePart2Component::default()
            .with_point_transform(self.transform.describe())
            .with_trellis(self.trellis);
        match &self.deadzone {
            None => {}
            Some(Deadzone::Derived(one)) => {
                component = component.with_deadzone(GeneralEncodeDeadzone::Derived(*one));
            }
            Some(Deadzone::Expounded(each)) => {
                component = component.with_deadzone(GeneralEncodeDeadzone::Expounded(each));
            }
        }
        if let Some(decomposition) = &self.decomposition {
            component = component.with_decomposition(decomposition.describe());
        }
        match kernel {
            None => component,
            Some(kernel) => component.with_kernel(kernel.describe()),
        }
    }
}

enum PointTransform {
    None,
    SignMagnitude,
    Gamma(GeneralEncodeGamma),
    Table {
        precision: u8,
        values: Vec<u32>,
        coded_bits: u8,
        coded_signed: bool,
        range: (u32, u32),
    },
}

impl PointTransform {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        if value.is_string() {
            choose(path, value, &[("sign_magnitude", ())])?;
            return Ok(Self::SignMagnitude);
        }
        let gamma = [
            "exponent",
            "toeSlope",
            "threshold",
            "continuityA",
            "continuityB",
        ];
        let table = ["precision", "values", "codedSigned", "minimum", "maximum"];
        let common = ["kind", "codedBits"];
        let kind = Fields::read_required(path, value, &[&common, &gamma, &table])?;
        if kind.required_choice("kind", &[("gamma", true), ("table", false)])? {
            let fields = Fields::read_required(path, value, &[&common, &gamma])?;
            let [e, s, t, a, b] = gamma.map(|name| fields.required(name));
            let bits = fields.required("codedBits")?;
            return Ok(Self::Gamma(GeneralEncodeGamma::new(
                [e?, s?, t?, a?, b?],
                bits,
            )));
        }
        let fields = Fields::read_required(path, value, &[&common, &table])?;
        Ok(Self::Table {
            precision: fields.required("precision")?,
            values: room.required(&fields, "values", |path, one| narrow(path, one))?,
            coded_bits: fields.required("codedBits")?,
            coded_signed: fields.flag("codedSigned")?,
            range: (
                fields.integer("minimum")?.unwrap_or(0),
                fields.integer("maximum")?.unwrap_or(u32::MAX),
            ),
        })
    }

    fn describe(&self) -> GeneralEncodePointTransform<'_> {
        match self {
            Self::None => GeneralEncodePointTransform::None,
            Self::SignMagnitude => GeneralEncodePointTransform::SignMagnitude,
            Self::Gamma(gamma) => GeneralEncodePointTransform::Gamma(*gamma),
            Self::Table {
                precision,
                values,
                coded_bits,
                coded_signed,
                range: (minimum, maximum),
            } => GeneralEncodePointTransform::Table(
                GeneralEncodePointTable::new(*precision, values, *coded_bits)
                    .with_range(*minimum, *maximum)
                    .with_coded_signed(*coded_signed),
            ),
        }
    }
}

/// How to divide a component into sub-bands.
pub(super) struct Decomposition {
    splits: Vec<GeneralEncodeSplit>,
    depths: Vec<u8>,
    structure: Vec<GeneralEncodeSplit>,
}

impl Decomposition {
    pub(super) fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        let fields = Fields::read_required(path, value, &[&["splits", "depths", "structure"]])?;
        let split = |path: &dyn Display, one: &JsValue| choose(path, one, &SPLITS);
        Ok(Self {
            splits: room.required(&fields, "splits", split)?,
            depths: room.optional(&fields, "depths", |path, one| narrow(path, one))?,
            structure: room.optional(&fields, "structure", split)?,
        })
    }

    pub(super) fn describe(&self) -> GeneralEncodeDecomposition<'_> {
        GeneralEncodeDecomposition::new(&self.splits).with_sub_levels(&self.depths, &self.structure)
    }
}

enum Kernel {
    Reversible {
        starts_odd: bool,
        steps: Vec<ReversibleStep>,
    },
    Irreversible {
        starts_odd: bool,
        scale: f64,
        steps: Vec<Vec<f64>>,
    },
}

struct ReversibleStep {
    exponent: u8,
    residue: i16,
    coefficients: Vec<i16>,
}

enum LentKernel<'a> {
    Reversible(bool, Vec<GeneralEncodeReversibleStep<'a>>),
    Irreversible(bool, f64, Vec<&'a [f64]>),
}

impl Kernel {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        let common = ["kind", "startsOdd", "steps"];
        let kind = Fields::read_required(path, value, &[&common, &["scale"]])?;
        let kinds = [("reversible", true), ("irreversible", false)];
        if kind.required_choice("kind", &kinds)? {
            let fields = Fields::read_required(path, value, &[&common])?;
            return Ok(Self::Reversible {
                starts_odd: fields.flag("startsOdd")?,
                steps: room.required(&fields, "steps", |path, one| {
                    ReversibleStep::read(room, &path.to_string(), one)
                })?,
            });
        }
        Ok(Self::Irreversible {
            starts_odd: kind.flag("startsOdd")?,
            scale: real(kind.path("scale"), &kind.get_required("scale")?)?,
            steps: room.required(&kind, "steps", |path, one| {
                room.list(path, one, |path, one| real(path, one))
            })?,
        })
    }

    fn lent(&self) -> Result<LentKernel<'_>, JsValue> {
        Ok(match self {
            Self::Reversible { starts_odd, steps } => {
                let steps = steps.iter().map(|one| {
                    let (exponent, residue) = (one.exponent, one.residue);
                    Ok(GeneralEncodeReversibleStep::new(
                        exponent,
                        residue,
                        &one.coefficients,
                    ))
                });
                LentKernel::Reversible(*starts_odd, listed(steps)?)
            }
            Self::Irreversible {
                starts_odd,
                scale,
                steps,
            } => {
                let steps = steps.iter().map(|one| Ok(one.as_slice()));
                LentKernel::Irreversible(*starts_odd, *scale, listed(steps)?)
            }
        })
    }
}

impl ReversibleStep {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        let names = ["exponent", "residue", "coefficients"];
        let fields = Fields::read_required(path, value, &[&names])?;
        Ok(Self {
            exponent: fields.required("exponent")?,
            residue: narrow_signed(fields.path("residue"), &fields.get_required("residue")?)?,
            coefficients: room.required(&fields, "coefficients", |path, one| {
                narrow_signed(path, one)
            })?,
        })
    }
}

impl LentKernel<'_> {
    fn describe(&self) -> GeneralEncodeKernel<'_> {
        match self {
            Self::Reversible(starts_odd, steps) => GeneralEncodeKernel::Reversible(
                GeneralEncodeReversibleKernel::new(*starts_odd, steps),
            ),
            Self::Irreversible(starts_odd, scale, steps) => GeneralEncodeKernel::Irreversible(
                GeneralEncodeIrreversibleKernel::new(*starts_odd, *scale, steps),
            ),
        }
    }
}

/// Components that are made of others together.
struct Collection {
    inputs: Vec<u16>,
    outputs: Vec<u16>,
    array: Option<Array>,
    offsets: Option<Array>,
}

impl Collection {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        room.take(OBJECT)?;
        let names = ["inputs", "outputs", "array", "offsets"];
        let fields = Fields::read_required(path, value, &[&names])?;
        let components = |name| indices(room, &fields.path(name), &fields.get_required(name)?);
        Ok(Self {
            inputs: components("inputs")?,
            outputs: components("outputs")?,
            array: given(&fields, "array", |path, one| Array::read(room, path, one))?,
            offsets: given(&fields, "offsets", |path, one| Array::read(room, path, one))?,
        })
    }

    fn describe(&self) -> GeneralEncodeComponentCollection<'_> {
        let mut collection = GeneralEncodeComponentCollection::new(&self.inputs, &self.outputs);
        if let Some(array) = &self.array {
            collection = collection.with_array(array.describe());
        }
        if let Some(offsets) = &self.offsets {
            collection = collection.with_offsets(offsets.describe());
        }
        collection
    }
}

/// The numbers of components.
pub(super) fn indices(room: &Room, path: &str, value: &JsValue) -> Result<Vec<u16>, JsValue> {
    room.list(&path, value, |path, one| narrow(path, one))
}

/// DC offsets of the image, in the type that their `kind` names.
enum Offsets {
    Unsigned8(Vec<u8>),
    Signed16(Vec<i16>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

/// An array of a collection, or its offsets, in the type of their `kind`.
enum Array {
    Signed16(Vec<i16>),
    Signed32(Vec<i32>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

#[derive(Clone, Copy)]
enum Kind {
    Unsigned8,
    Signed16,
    Signed32,
    Float32,
    Float64,
}

const KINDS: [(&str, Kind); 5] = [
    ("unsigned_8", Kind::Unsigned8),
    ("signed_16", Kind::Signed16),
    ("signed_32", Kind::Signed32),
    ("float_32", Kind::Float32),
    ("float_64", Kind::Float64),
];

/// An object with a `kind` and `values`.
fn numbers(path: &str, value: &JsValue) -> Result<Fields, JsValue> {
    Fields::read_required(path, value, &[&["kind", "values"]])
}

fn whole<T: TryFrom<i64>>(room: &Room, fields: &Fields) -> Result<Vec<T>, JsValue> {
    room.required(fields, "values", |path, one| narrow_signed(path, one))
}

/// The nearest number of 32 bits to each, infinite beyond the largest.
fn floats(room: &Room, fields: &Fields) -> Result<Vec<f32>, JsValue> {
    room.required(fields, "values", |path, one| {
        real(path, one).map(|one| one as f32)
    })
}

fn doubles(room: &Room, fields: &Fields) -> Result<Vec<f64>, JsValue> {
    room.required(fields, "values", |path, one| real(path, one))
}

impl Offsets {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        let fields = numbers(path, value)?;
        let kinds = [KINDS[0], KINDS[1], KINDS[3], KINDS[4]];
        Ok(match fields.required_choice("kind", &kinds)? {
            Kind::Float32 => Self::Float32(floats(room, &fields)?),
            Kind::Float64 => Self::Float64(doubles(room, &fields)?),
            Kind::Unsigned8 => {
                Self::Unsigned8(room.required(&fields, "values", |path, one| narrow(path, one))?)
            }
            _ => Self::Signed16(whole(room, &fields)?),
        })
    }

    fn describe(&self) -> GeneralEncodeDcOffsets<'_> {
        match self {
            Self::Unsigned8(values) => GeneralEncodeDcOffsets::Unsigned8(values),
            Self::Signed16(values) => GeneralEncodeDcOffsets::Signed16(values),
            Self::Float32(values) => GeneralEncodeDcOffsets::Float32(values),
            Self::Float64(values) => GeneralEncodeDcOffsets::Float64(values),
        }
    }
}

impl Array {
    fn read(room: &Room, path: &str, value: &JsValue) -> Result<Self, JsValue> {
        let fields = numbers(path, value)?;
        Ok(match fields.required_choice("kind", &KINDS[1..])? {
            Kind::Float32 => Self::Float32(floats(room, &fields)?),
            Kind::Float64 => Self::Float64(doubles(room, &fields)?),
            Kind::Signed32 => Self::Signed32(whole(room, &fields)?),
            _ => Self::Signed16(whole(room, &fields)?),
        })
    }

    fn describe(&self) -> GeneralEncodeArray<'_> {
        match self {
            Self::Signed16(values) => GeneralEncodeArray::Signed16(values),
            Self::Signed32(values) => GeneralEncodeArray::Signed32(values),
            Self::Float32(values) => GeneralEncodeArray::Float32(values),
            Self::Float64(values) => GeneralEncodeArray::Float64(values),
        }
    }
}
