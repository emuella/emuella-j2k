//! The extensions of ISO/IEC 15444-2 that a codestream is to use, from short
//! options for the simple ones and from a file for any.

mod text;

use super::values::{choice, list};
use crate::arguments::{Arguments, number, set};
use crate::read_input;
use emuella_j2k_core::{
    GeneralEncodeArray, GeneralEncodeBypassStart, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeDcOffsets, GeneralEncodeDeadzone,
    GeneralEncodeDecomposition, GeneralEncodeGamma, GeneralEncodeIrreversibleKernel,
    GeneralEncodeKernel, GeneralEncodePart2, GeneralEncodePart2Component, GeneralEncodePointTable,
    GeneralEncodePointTransform, GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep,
    GeneralEncodeSplit,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The options of a command line that choose extensions.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Part2Options {
    file: Option<PathBuf>,
    given: Extensions,
}

/// What options, or a file, or both ask for.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Extensions {
    bypass_start: Option<GeneralEncodeBypassStart>,
    dc_offsets: Option<Offsets>,
    /// The collections of each stage.
    stages: Vec<Vec<Collection>>,
    /// For every component without its own.
    every: Own,
    components: BTreeMap<usize, Own>,
}

/// What a component may have of its own.
#[derive(Clone, Debug, Default, PartialEq)]
struct Own {
    point_transform: Option<PointTransform>,
    /// One adjustment for every sub-band, or one for each.
    deadzone: Option<Vec<i16>>,
    trellis: Option<bool>,
    decomposition: Option<Decomposition>,
    kernel: Option<Kernel>,
}

#[derive(Clone, Debug, PartialEq)]
enum PointTransform {
    None,
    SignMagnitude,
    Gamma(GeneralEncodeGamma),
    Table(Table),
}

#[derive(Clone, Debug, PartialEq)]
struct Table {
    precision: u8,
    values: Vec<u32>,
    coded_bits: u8,
    coded_signed: bool,
    range: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Decomposition {
    splits: Vec<GeneralEncodeSplit>,
    depths: Vec<u8>,
    structure: Vec<GeneralEncodeSplit>,
}

#[derive(Clone, Debug, PartialEq)]
enum Kernel {
    None,
    Reversible {
        starts_odd: bool,
        /// The exponent, the residue and the coefficients of each.
        steps: Vec<(u8, i16, Vec<i16>)>,
    },
    Irreversible {
        starts_odd: bool,
        scale: f64,
        steps: Vec<Vec<f64>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Collection {
    inputs: Vec<u16>,
    outputs: Vec<u16>,
    array: Option<Array>,
    offsets: Option<Array>,
}

/// Numbers of the type in which the codestream has them.
#[derive(Clone, Debug, PartialEq)]
enum Offsets {
    Unsigned8(Vec<u8>),
    Signed16(Vec<i16>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

/// As [`Offsets`], of a component stage.
#[derive(Clone, Debug, PartialEq)]
enum Array {
    Signed16(Vec<i16>),
    Signed32(Vec<i32>),
    Float32(Vec<f32>),
    Float64(Vec<f64>),
}

const SPLITS: [(&str, GeneralEncodeSplit); 4] = [
    ("none", GeneralEncodeSplit::None),
    ("both", GeneralEncodeSplit::Both),
    ("horizontal", GeneralEncodeSplit::Horizontal),
    ("vertical", GeneralEncodeSplit::Vertical),
];

impl Part2Options {
    /// Take the value of the option `name`, if it is one of these. It is of
    /// `component`, or of all.
    pub(super) fn take(
        &mut self,
        component: Option<usize>,
        name: &str,
        arguments: &mut Arguments,
    ) -> Result<bool, String> {
        match name {
            "--part2" => {
                let path = arguments.value(name)?.into();
                set(&mut self.file, name, path)?;
            }
            "--bypass-start" => {
                let value = bypass_start(&arguments.value(name)?, name)?;
                set(&mut self.given.bypass_start, name, value)?;
            }
            "--dc-offsets" => {
                let value = arguments.value(name)?;
                let (kind, values) = value.split_once(':').ok_or_else(|| {
                    format!("{name}: {value:?} is not a type, a colon and numbers")
                })?;
                let value = Offsets::new(kind, values.split(','), name)?;
                set(&mut self.given.dc_offsets, name, value)?;
            }
            "--point-transform" => {
                let value = point_transform(&arguments.value(name)?, name)?;
                set(&mut self.given.of(component).point_transform, name, value)?;
            }
            "--deadzone" => {
                let value = list(&arguments.value(name)?, |item| signed(item, name))?;
                set(&mut self.given.of(component).deadzone, name, value)?;
            }
            "--trellis" => {
                let value = on_or_off(&arguments.value(name)?, name)?;
                set(&mut self.given.of(component).trellis, name, value)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The file that extensions are read from.
    pub(super) fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Everything that is asked for, with what the file has.
    pub(super) fn read(&self) -> Result<Extensions, String> {
        let Some(path) = self.file() else {
            return Ok(self.given.clone());
        };
        let text = String::from_utf8(read_input(path)?)
            .map_err(|_| "it is not text in UTF-8".to_owned())
            .and_then(|text| text::read(&text))
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        self.given
            .clone()
            .with(text)
            .map_err(|name| format!("--{name} and {} give the same setting", path.display()))
    }
}

/// `one`, or the `other`, or the name of what both are.
fn either<T>(
    one: Option<T>,
    other: Option<T>,
    name: &'static str,
) -> Result<Option<T>, &'static str> {
    match (one, other) {
        (Some(_), Some(_)) => Err(name),
        (one, other) => Ok(one.or(other)),
    }
}

impl Extensions {
    fn of(&mut self, component: Option<usize>) -> &mut Own {
        match component {
            None => &mut self.every,
            Some(component) => self.components.entry(component).or_default(),
        }
    }

    /// These and those of a file, or the name of a setting that both have.
    fn with(mut self, file: Self) -> Result<Self, &'static str> {
        self.bypass_start = either(self.bypass_start, file.bypass_start, "bypass-start")?;
        self.dc_offsets = either(self.dc_offsets, file.dc_offsets, "dc-offsets")?;
        self.stages = file.stages;
        self.every = self.every.with(file.every)?;
        for (component, own) in file.components {
            let given = self.components.remove(&component).unwrap_or_default();
            self.components.insert(component, given.with(own)?);
        }
        Ok(self)
    }

    /// The last component that has something of its own.
    pub(super) fn last_component(&self) -> Option<usize> {
        self.components.keys().next_back().copied()
    }

    /// How many of the `count` components of an image are entries of the
    /// codestream's components too.
    pub(super) fn coded_components(&self, count: usize) -> usize {
        let inputs = self.stages.first().map(|stage| {
            let inputs = stage.iter().flat_map(|collection| &collection.inputs);
            inputs.max().map_or(0, |last| usize::from(*last) + 1)
        });
        inputs.map_or(count, |inputs| inputs.min(count))
    }

    pub(super) fn has_stages(&self) -> bool {
        !self.stages.is_empty()
    }

    /// Whether what is coded of a component is signed, when it has no stages.
    pub(super) fn coded_signed(&self, component: usize, signed: bool) -> bool {
        match self.own(component, |own| own.point_transform.as_ref()) {
            Some(PointTransform::Table(table)) => table.coded_signed,
            _ => signed,
        }
    }

    /// The setting of a component, or else the one of all.
    fn own<'a, T>(&'a self, component: usize, setting: impl Fn(&'a Own) -> Option<T>) -> Option<T> {
        let own = self.components.get(&component).and_then(&setting);
        own.or_else(|| setting(&self.every))
    }

    /// The lists of steps and collections, which the encoder borrows, for an
    /// image of `count` components.
    pub(super) fn lent(&self, count: usize) -> Lent<'_> {
        let collections = self.stages.iter().map(|stage| {
            let collections = stage.iter().map(Collection::borrowed);
            collections.collect()
        });
        let coded = self.coded_components(count);
        Lent {
            extensions: self,
            coded,
            kernels: (0..count)
                .map(|index| self.coding(index, coded, |own| own.kernel.as_ref()))
                .map(|kernel| kernel.and_then(Kernel::lent))
                .collect(),
            collections: collections.collect(),
        }
    }

    /// A setting for how a component of the codestream is coded, of which it
    /// has the first `coded`. What holds for all does not hold for others.
    fn coding<'a, T>(
        &'a self,
        component: usize,
        coded: usize,
        setting: impl Fn(&'a Own) -> Option<T>,
    ) -> Option<T> {
        if component < coded {
            self.own(component, setting)
        } else {
            self.components.get(&component).and_then(setting)
        }
    }
}

impl Own {
    fn with(self, file: Self) -> Result<Self, &'static str> {
        Ok(Self {
            point_transform: either(
                self.point_transform,
                file.point_transform,
                "point-transform",
            )?,
            deadzone: either(self.deadzone, file.deadzone, "deadzone")?,
            trellis: either(self.trellis, file.trellis, "trellis")?,
            decomposition: file.decomposition,
            kernel: file.kernel,
        })
    }
}

/// What the encoder borrows through a second list.
#[derive(Debug)]
pub(super) struct Lent<'a> {
    extensions: &'a Extensions,
    coded: usize,
    kernels: Vec<Option<LentKernel<'a>>>,
    collections: Vec<Vec<GeneralEncodeComponentCollection<'a>>>,
}

#[derive(Debug)]
enum LentKernel<'a> {
    Reversible(bool, Vec<GeneralEncodeReversibleStep<'a>>),
    Irreversible(bool, f64, Vec<&'a [f64]>),
}

/// The two lists of [`GeneralEncodePart2`].
#[derive(Debug)]
pub(super) struct Lists<'a> {
    extensions: &'a Extensions,
    components: Vec<GeneralEncodePart2Component<'a>>,
    stages: Vec<GeneralEncodeComponentStage<'a>>,
}

impl Lent<'_> {
    pub(super) fn lists(&self) -> Lists<'_> {
        let components = self.kernels.iter().enumerate().map(|(index, kernel)| {
            let mut component = GeneralEncodePart2Component::default();
            let all = self.extensions;
            if let Some(transform) = all.own(index, |own| own.point_transform.as_ref()) {
                component = component.with_point_transform(transform.borrowed());
            }
            match all
                .coding(index, self.coded, |own| own.deadzone.as_deref())
                .unwrap_or_default()
            {
                [] => {}
                [one] => component = component.with_deadzone(GeneralEncodeDeadzone::Derived(*one)),
                each => component = component.with_deadzone(GeneralEncodeDeadzone::Expounded(each)),
            }
            if let Some(trellis) = all.coding(index, self.coded, |own| own.trellis) {
                component = component.with_trellis(trellis);
            }
            if let Some(decomposition) =
                all.coding(index, self.coded, |own| own.decomposition.as_ref())
            {
                component = component.with_decomposition(decomposition.borrowed());
            }
            match kernel {
                None => component,
                Some(kernel) => component.with_kernel(kernel.borrowed()),
            }
        });
        let stages = self.collections.iter();
        Lists {
            extensions: self.extensions,
            components: components.collect(),
            stages: stages
                .map(|collections| GeneralEncodeComponentStage::new(collections))
                .collect(),
        }
    }
}

impl Lists<'_> {
    pub(super) fn part2(&self) -> GeneralEncodePart2<'_> {
        let mut part2 = GeneralEncodePart2::default()
            .with_components(&self.components)
            .with_component_stages(&self.stages);
        if let Some(offsets) = &self.extensions.dc_offsets {
            part2 = part2.with_dc_offsets(offsets.borrowed());
        }
        match self.extensions.bypass_start {
            None => part2,
            Some(start) => part2.with_bypass_start(start),
        }
    }
}

impl PointTransform {
    fn borrowed(&self) -> GeneralEncodePointTransform<'_> {
        match self {
            Self::None => GeneralEncodePointTransform::None,
            Self::SignMagnitude => GeneralEncodePointTransform::SignMagnitude,
            Self::Gamma(gamma) => GeneralEncodePointTransform::Gamma(*gamma),
            Self::Table(table) => {
                let mut borrowed =
                    GeneralEncodePointTable::new(table.precision, &table.values, table.coded_bits)
                        .with_coded_signed(table.coded_signed);
                if let Some((minimum, maximum)) = table.range {
                    borrowed = borrowed.with_range(minimum, maximum);
                }
                GeneralEncodePointTransform::Table(borrowed)
            }
        }
    }
}

impl Decomposition {
    fn borrowed(&self) -> GeneralEncodeDecomposition<'_> {
        GeneralEncodeDecomposition::new(&self.splits).with_sub_levels(&self.depths, &self.structure)
    }
}

impl Kernel {
    fn lent(&self) -> Option<LentKernel<'_>> {
        match self {
            Self::None => None,
            Self::Reversible { starts_odd, steps } => {
                let steps = steps.iter().map(|(exponent, residue, coefficients)| {
                    GeneralEncodeReversibleStep::new(*exponent, *residue, coefficients)
                });
                Some(LentKernel::Reversible(*starts_odd, steps.collect()))
            }
            Self::Irreversible {
                starts_odd,
                scale,
                steps,
            } => {
                let steps = steps.iter().map(Vec::as_slice).collect();
                Some(LentKernel::Irreversible(*starts_odd, *scale, steps))
            }
        }
    }
}

impl LentKernel<'_> {
    fn borrowed(&self) -> GeneralEncodeKernel<'_> {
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

impl Collection {
    fn borrowed(&self) -> GeneralEncodeComponentCollection<'_> {
        let mut borrowed = GeneralEncodeComponentCollection::new(&self.inputs, &self.outputs);
        if let Some(array) = &self.array {
            borrowed = borrowed.with_array(array.borrowed());
        }
        if let Some(offsets) = &self.offsets {
            borrowed = borrowed.with_offsets(offsets.borrowed());
        }
        borrowed
    }
}

impl Offsets {
    fn new<'a>(
        kind: &str,
        values: impl Iterator<Item = &'a str>,
        name: &str,
    ) -> Result<Self, String> {
        match kind {
            "unsigned-8" => all(values, |item| number(item, name)).map(Self::Unsigned8),
            "signed-16" => all(values, |item| signed(item, name)).map(Self::Signed16),
            "float-32" => all(values, |item| decimal(item, name)).map(Self::Float32),
            "float-64" => all(values, |item| decimal(item, name)).map(Self::Float64),
            _ => Err(format!(
                "{name}: {kind:?} is not one of unsigned-8, signed-16, float-32, float-64"
            )),
        }
    }

    fn borrowed(&self) -> GeneralEncodeDcOffsets<'_> {
        match self {
            Self::Unsigned8(values) => GeneralEncodeDcOffsets::Unsigned8(values),
            Self::Signed16(values) => GeneralEncodeDcOffsets::Signed16(values),
            Self::Float32(values) => GeneralEncodeDcOffsets::Float32(values),
            Self::Float64(values) => GeneralEncodeDcOffsets::Float64(values),
        }
    }
}

impl Array {
    fn new<'a>(
        kind: &str,
        values: impl Iterator<Item = &'a str>,
        name: &str,
    ) -> Result<Self, String> {
        match kind {
            "signed-16" => all(values, |item| signed(item, name)).map(Self::Signed16),
            "signed-32" => all(values, |item| signed(item, name)).map(Self::Signed32),
            "float-32" => all(values, |item| decimal(item, name)).map(Self::Float32),
            "float-64" => all(values, |item| decimal(item, name)).map(Self::Float64),
            _ => Err(format!(
                "{name}: {kind:?} is not one of signed-16, signed-32, float-32, float-64"
            )),
        }
    }

    fn borrowed(&self) -> GeneralEncodeArray<'_> {
        match self {
            Self::Signed16(values) => GeneralEncodeArray::Signed16(values),
            Self::Signed32(values) => GeneralEncodeArray::Signed32(values),
            Self::Float32(values) => GeneralEncodeArray::Float32(values),
            Self::Float64(values) => GeneralEncodeArray::Float64(values),
        }
    }
}

/// Each of `values`, read by `item`.
fn all<'a, T>(
    values: impl Iterator<Item = &'a str>,
    item: impl FnMut(&'a str) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    values.map(item).collect()
}

fn bypass_start(value: &str, name: &str) -> Result<GeneralEncodeBypassStart, String> {
    let choices = [
        ("2", GeneralEncodeBypassStart::SecondBitplane),
        ("3", GeneralEncodeBypassStart::ThirdBitplane),
        ("4", GeneralEncodeBypassStart::FourthBitplane),
    ];
    choice(value, name, &choices)
}

fn on_or_off(value: &str, name: &str) -> Result<bool, String> {
    choice(value, name, &[("on", true), ("off", false)])
}

/// `none`, `sign-magnitude` or `gamma:E,S,T,A,B:BITS`.
fn point_transform(value: &str, name: &str) -> Result<PointTransform, String> {
    match value {
        "none" => return Ok(PointTransform::None),
        "sign-magnitude" => return Ok(PointTransform::SignMagnitude),
        _ => {}
    }
    let gamma = value.strip_prefix("gamma:");
    let (parameters, bits) = gamma.and_then(|rest| rest.split_once(':')).ok_or_else(|| {
        format!("{name}: {value:?} is not none, sign-magnitude or gamma:E,S,T,A,B:BITS")
    })?;
    let parameters = list(parameters, |item| number(item, name))?;
    let parameters = parameters
        .try_into()
        .map_err(|_| format!("{name}: gamma takes five numbers and the bits"))?;
    let gamma = GeneralEncodeGamma::new(parameters, number(bits, name)?);
    Ok(PointTransform::Gamma(gamma))
}

/// A whole number that may be below zero.
fn signed<T: std::str::FromStr>(value: &str, name: &str) -> Result<T, String> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
        .ok_or_else(|| format!("{name}: {value:?} is not a whole number in its range"))
}

/// The number of the type that is nearest to a decimal one, which may have an
/// exponent. One that is too large is infinite, which the encoder refuses.
fn decimal<T: std::str::FromStr>(value: &str, name: &str) -> Result<T, String> {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte))
        .then(|| value.parse().ok())
        .flatten()
        .ok_or_else(|| format!("{name}: {value:?} is not a decimal number"))
}
