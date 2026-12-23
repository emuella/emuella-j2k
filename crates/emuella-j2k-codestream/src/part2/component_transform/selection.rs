//! The part of a plan that a request needs.
//!
//! [`ComponentTransforms::select`] walks the stages of each plan backwards
//! from the image components that a request returns, and keeps the
//! collections, the steps and the codestream components that they depend on.
//! It runs once for a request, so that no tile searches the components again.

use alloc::collections::{BTreeMap, btree_map::Entry};
use alloc::vec;
use alloc::vec::Vec;

use super::{
    Collection, ComponentTransforms, NULL_ROW, Operator, Sampling, TransformPlan, factors,
};
use crate::{CodestreamError, Result};

/// A set of the positions below a length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bits(Vec<u64>);

impl Bits {
    pub(super) fn new(length: usize) -> Self {
        Self(vec![0; length.div_ceil(64)])
    }

    pub(super) fn contains(&self, position: usize) -> bool {
        self.0[position / 64] >> (position % 64) & 1 == 1
    }

    pub(super) fn insert(&mut self, position: usize) {
        self.0[position / 64] |= 1 << (position % 64);
    }

    pub(super) fn extend(&mut self, other: &[u64]) {
        for (word, other) in self.0.iter_mut().zip(other) {
            *word |= other;
        }
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }

    /// The positions in the set, in order.
    fn positions(&self) -> Vec<u16> {
        let mut positions = Vec::new();
        for (index, word) in self.0.iter().enumerate() {
            let mut rest = *word;
            while rest != 0 {
                positions.push((index * 64) as u16 + rest.trailing_zeros() as u16);
                rest &= rest - 1;
            }
        }
        positions
    }
}

/// For each row of an array, the columns that hold a non-zero element.
/// Collections share an array, so a selection never reads its elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Masks {
    words: usize,
    bits: Vec<u64>,
}

impl Masks {
    pub(super) fn new(columns: usize) -> Self {
        Self {
            words: columns.div_ceil(64).max(1),
            bits: Vec::new(),
        }
    }

    pub(super) fn bytes(rows: usize, columns: usize) -> usize {
        columns
            .div_ceil(64)
            .max(1)
            .saturating_mul(rows)
            .saturating_mul(size_of::<u64>())
    }

    /// Add a row that needs the columns where `needed`.
    pub(super) fn push(&mut self, needed: impl Iterator<Item = bool>) {
        let start = self.bits.len();
        self.bits.resize(start + self.words, 0);
        for (column, needed) in needed.enumerate() {
            self.bits[start + column / 64] |= u64::from(needed) << (column % 64);
        }
    }

    pub(super) fn row(&self, row: usize) -> &[u64] {
        &self.bits[row * self.words..][..self.words]
    }
}

/// The parts of the plans of a codestream that one request needs.
#[derive(Debug, Default)]
pub(crate) struct Selections {
    /// The image components that the request returns, by the sampling factors
    /// that every tile gives them.
    outputs: BTreeMap<(u8, u8), Vec<u16>>,
    selections: BTreeMap<u32, Selection>,
}

/// The part of one plan that a request needs.
#[derive(Debug)]
pub(crate) struct Selection {
    /// The codestream components that the request reads, in order.
    coded: Vec<u16>,
    /// Each of them with its position in `coded`, by sampling.
    pub(super) inputs: Vec<(Sampling, u16, u16)>,
    /// What each stage of the plan does for the request.
    pub(super) stages: Vec<StageSelection>,
    /// The operations that one sample position costs on every grid, and those
    /// that it costs on the grid of each sampling.
    common_operations: u64,
    operations: BTreeMap<(u8, u8), u64>,
}

#[derive(Debug, Default)]
pub(super) struct StageSelection {
    /// The null components that a later stage or the request reads.
    pub(super) nulls: Vec<u16>,
    /// The collections in use, by sampling.
    pub(super) collections: Vec<CollectionSelection>,
}

/// The positions of one collection that a request needs.
#[derive(Debug)]
pub(super) struct CollectionSelection {
    pub(super) sampling: Sampling,
    /// Its index in the stage.
    pub(super) collection: usize,
    /// The positions among its inputs that it reads, and those among its
    /// outputs that a later stage or the request reads.
    pub(super) inputs: Vec<u16>,
    pub(super) outputs: Vec<u16>,
    pub(super) steps: Steps,
}

/// The steps of an operator that the outputs of a collection need.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Steps {
    /// Those that `inputs` and `outputs` imply.
    Implied,
    /// Those of a [`super::Lifting`].
    Lifting(Vec<u16>),
    /// Those of a [`super::Wavelet`].
    Wavelet(super::wavelet::Ranks),
}

/// The items of `items`, which are in order of their sampling, that belong to
/// `sampling`.
pub(super) fn on<T>(items: &[T], sampling: Sampling, of: impl Fn(&T) -> Sampling) -> &[T] {
    let start = items.partition_point(|item| of(item) < sampling);
    let end = start + items[start..].partition_point(|item| of(item) == sampling);
    &items[start..end]
}

impl ComponentTransforms {
    /// What `plans` must do to return the image components `selected`.
    pub(crate) fn select(
        &self,
        selected: &[u16],
        plans: impl Iterator<Item = u32>,
    ) -> Result<Selections> {
        let mut outputs = BTreeMap::<_, Vec<u16>>::new();
        let mut wanted = Bits::new(self.image_siz.components.len());
        for index in selected {
            let component = self
                .image_siz
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            if !wanted.contains(usize::from(*index)) {
                wanted.insert(usize::from(*index));
                outputs.entry(factors(component)).or_default().push(*index);
            }
        }
        let mut selections = BTreeMap::new();
        for index in plans {
            if let Entry::Vacant(selection) = selections.entry(index) {
                selection.insert(self.plan(index)?.select(wanted.clone())?);
            }
        }
        Ok(Selections {
            outputs,
            selections,
        })
    }
}

impl Selections {
    pub(crate) fn selection(&self, plan: u32) -> Result<&Selection> {
        self.selections
            .get(&plan)
            .ok_or(CodestreamError::SizeOverflow)
    }

    /// The image components that the request returns, each once, by their
    /// sampling factors.
    pub(crate) fn outputs(&self) -> &BTreeMap<(u8, u8), Vec<u16>> {
        &self.outputs
    }

    /// The codestream components that some tile of the request reads.
    pub(crate) fn coded(&self) -> impl Iterator<Item = u16> + '_ {
        self.selections
            .values()
            .flat_map(|selection| &selection.coded)
            .copied()
    }
}

impl Selection {
    /// The codestream components that the transform reads, in order.
    pub(crate) fn coded(&self) -> &[u16] {
        &self.coded
    }

    /// The codestream components that the transform reads on one grid.
    pub(crate) fn coded_on(&self, sampling: (u8, u8)) -> usize {
        on(&self.inputs, Some(sampling), |input| input.0).len()
    }

    /// The operations that transforming `samples` positions of components
    /// with `sampling` costs in one tile: a multiply-add for each array
    /// element or lifting neighbour, and one for each component moved.
    pub(crate) fn operations(&self, sampling: (u8, u8), samples: u64) -> u64 {
        self.operations
            .get(&sampling)
            .map_or(0, |cost| *cost)
            .saturating_add(self.common_operations)
            .saturating_mul(samples)
    }
}

impl TransformPlan {
    /// The part of the plan that the image components `wanted` depend on.
    fn select(&self, mut wanted: Bits) -> Result<Selection> {
        let mut stages = Vec::new();
        let mut common = 0_u64;
        let mut operations = BTreeMap::new();
        for (position, stage) in self.stages.iter().enumerate().rev() {
            let components = match position.checked_sub(1) {
                Some(before) => self.stages[before].rows.len(),
                None => self.inputs.len(),
            };
            let mut read = Bits::new(components);
            let mut selected = StageSelection::default();
            selected.nulls.extend(
                stage
                    .nulls
                    .iter()
                    .filter(|null| wanted.contains(**null))
                    .map(|null| *null as u16),
            );
            // Each stage looks up the collections of a grid in every run.
            common = common
                .saturating_add(1)
                .saturating_add(selected.nulls.len() as u64);
            for (index, collection) in stage.collections.iter().enumerate() {
                let Some((selection, cost)) = collection.select(index, &wanted)? else {
                    continue;
                };
                for input in &selection.inputs {
                    read.insert(usize::from(collection.inputs[usize::from(*input)]));
                }
                let sum = match collection.sampling {
                    Some(sampling) => operations.entry(sampling).or_insert(0),
                    None => &mut common,
                };
                *sum = sum.saturating_add(cost);
                selected.collections.push(selection);
            }
            selected
                .collections
                .sort_by_key(|collection| collection.sampling);
            stages.push(selected);
            wanted = read;
        }
        stages.reverse();
        let coded = wanted.positions();
        let mut inputs = coded
            .iter()
            .zip(0_u16..)
            .map(|(index, slot)| {
                let row = self.inputs.get(usize::from(*index)).unwrap_or(&NULL_ROW);
                (row.sampling, *index, slot)
            })
            .collect::<Vec<_>>();
        inputs.sort_unstable();
        Ok(Selection {
            coded,
            inputs,
            stages,
            common_operations: common,
            operations,
        })
    }
}

impl Collection {
    /// The positions that the components `wanted` need of the collection,
    /// `index` in its stage, and the operations that they cost for each
    /// sample, or `None` when it makes none of them.
    fn select(&self, index: usize, wanted: &Bits) -> Result<Option<(CollectionSelection, u64)>> {
        let mut needed = Bits::new(self.outputs.len());
        for (position, output) in self.outputs.iter().enumerate() {
            if wanted.contains(usize::from(*output)) {
                needed.insert(position);
            }
        }
        if needed.is_empty() {
            return Ok(None);
        }
        let outputs = needed.positions();
        let count = outputs.len() as u64;
        let same = || {
            let inputs = outputs
                .iter()
                .copied()
                .filter(|position| usize::from(*position) < self.inputs.len());
            inputs.collect::<Vec<_>>()
        };
        let (inputs, steps, elements) = match &self.operator {
            Operator::Copy
            | Operator::IntegerOffsets(_)
            | Operator::Matrix { matrix: None, .. } => (same(), Steps::Implied, 0),
            Operator::Matrix {
                matrix: Some(matrix),
                ..
            } => {
                let mut read = Bits::new(self.inputs.len());
                for output in &outputs {
                    read.extend(matrix.masks.row(usize::from(*output)));
                }
                let inputs = read.positions();
                let elements = count * inputs.len() as u64;
                (inputs, Steps::Implied, elements)
            }
            Operator::Dependency { array, .. } => {
                for component in (0..self.inputs.len()).rev() {
                    if needed.contains(component) {
                        needed.extend(array.masks.row(component));
                    }
                }
                let inputs = needed.positions();
                let elements = inputs.iter().map(|input| u64::from(*input)).sum();
                (inputs, Steps::Implied, elements)
            }
            Operator::Lifting { steps, .. } => {
                let selected = steps.select(&mut needed);
                let elements = steps.cost(&selected);
                (needed.positions(), Steps::Lifting(selected), elements)
            }
            Operator::Wavelet { wavelet, .. } => {
                let (ranks, elements) = wavelet.select(&mut needed)?;
                // An input is its coefficient's position in the band order.
                let inputs = (0..self.inputs.len())
                    .filter(|input| needed.contains(wavelet.position(*input)))
                    .map(|input| input as u16)
                    .collect();
                (inputs, Steps::Wavelet(ranks), elements)
            }
        };
        let cost = elements
            .saturating_add(1 + count)
            .saturating_add(inputs.len() as u64);
        Ok(Some((
            CollectionSelection {
                sampling: self.sampling,
                collection: index,
                inputs,
                outputs,
                steps,
            },
            cost,
        )))
    }
}
