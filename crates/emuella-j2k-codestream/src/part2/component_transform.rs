//! The array-based inverse multiple component transformation (ISO/IEC
//! 15444-2:2021 Annex J), resolved from parsed signalling and applied to the
//! spatially reconstructed components of a tile.
//!
//! [`Resolver`] turns the CBD, MCT, MCC, MCO and COD
//! segments in force for each tile into a [`TransformPlan`]: stages of
//! component collections whose arrays are checked once and shared between
//! tiles. [`TransformPlan::evaluate`] evaluates a plan in short runs of samples,
//! because each output sample depends only on the samples at its own position.
//!
//! The dependency transform (J.3.1.2) and the wavelet-based transforms
//! (J.3.2) are refused by name where a tile uses them. The readings chosen
//! where Annex J misprints an equation or is silent are recorded in
//! `docs/part2-component-transforms.md`.

use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use super::segments::{
    CBD, MCC, MCO, MCT, Part2ArrayKind, Part2ComponentTransform, Part2Elements, Part2McCollection,
    Part2McOperator, Part2SegmentContent,
};
use super::{Part2Header, Part2Signalling};
use crate::general_part1::round_ties_even_f64_to_i64;
use crate::{
    CodestreamError, ComponentParameters, Marker, Result, SizMarker, UnsupportedConstruct, invalid,
    unsupported,
};

/// The bytes that the plans of a codestream may take together. MCO can name a
/// collection up to 255 times and every tile can override it, so the plans may
/// be far larger than the marker segments. Every index that resolution reads
/// costs at least a byte, so this bounds its work too.
const MAX_PLAN_BYTES: usize = 64 << 20;

/// What an allocation may cost beyond its contents.
const ALLOCATION_BYTES: usize = 32;

/// The operations that the transforms of one request may cost
/// ([`TransformPlan::operations`]). A full matrix over the largest admitted
/// request reaches it at about 1,000 components.
pub(crate) const MAX_COMPONENT_TRANSFORM_OPERATIONS: u64 = 1 << 38;

/// The largest magnitude that a reversible sample may take: far outside every
/// admitted component, and small enough that sums of two samples fit `i64`.
const MAX_REVERSIBLE_MAGNITUDE: u64 = 1 << 61;

/// The samples of eight bytes, 8 MiB in all, that one thread may hold while it
/// transforms ([`StorageShape`]).
const RUN_STORAGE_SAMPLES: usize = 1 << 20;

/// The shortest run that a plan must leave room for within
/// [`RUN_STORAGE_SAMPLES`], and the longest that a thread transforms at once.
const MIN_RUN_SAMPLES: usize = 16;
const MAX_RUN_SAMPLES: usize = 1024;

/// The subsampling factors of a component, or `None` for a null component,
/// whose zeros lie on any grid.
type Sampling = Option<(u8, u8)>;

/// The multiple component transforms of a codestream's tiles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComponentTransforms {
    /// SIZ with the reconstructed image components in place of the
    /// codestream components (J.2.1).
    image_siz: SizMarker,
    plans: Vec<TransformPlan>,
}

// Resolution refuses array elements that are not finite.
impl Eq for ComponentTransforms {}

/// The transformation stages of one or more tiles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TransformPlan {
    /// What each codestream component holds.
    inputs: Vec<Row>,
    stages: Vec<Stage>,
    /// The operations that one sample position costs on every grid, and those
    /// that it costs on the grid of each sampling.
    common_operations: u64,
    operations: BTreeMap<(u8, u8), u64>,
}

/// What one intermediate component holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    sampling: Sampling,
    /// Whether the samples are real rather than integer.
    real: bool,
}

/// The zeros of a null component.
const NULL_ROW: Row = Row {
    sampling: None,
    real: false,
};

#[derive(Debug, Clone, PartialEq)]
struct Stage {
    collections: Vec<Collection>,
    /// What each output intermediate component holds.
    rows: Vec<Row>,
    /// The output components that no collection fills.
    nulls: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
struct Collection {
    sampling: Sampling,
    inputs: Vec<u16>,
    outputs: Vec<u16>,
    operator: Operator,
}

#[derive(Debug, Clone, PartialEq)]
enum Operator {
    /// Null arrays: outputs beyond the inputs are zero.
    Copy,
    /// Integer samples plus integer offsets.
    IntegerOffsets(Vec<i64>),
    /// Equation J-2. A null transformation array is an identity.
    Matrix {
        matrix: Option<Arc<Vec<f64>>>,
        offsets: Option<Vec<f64>>,
    },
    /// Equations J-4 to J-6.
    Lifting {
        steps: Arc<Lifting>,
        offsets: Option<Vec<i64>>,
    },
}

/// The checked array of a reversible decorrelation transform.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lifting {
    components: usize,
    /// `components + 1` rows of `components` elements.
    elements: Vec<i64>,
    /// For each row, the sum of its magnitudes without the adjusted element.
    magnitudes: Vec<u64>,
}

/// Whether `marker` starts a segment that Annex A adds for component
/// transforms alone.
pub(crate) fn is_segment(marker: Marker) -> bool {
    [MCT, MCC, MCO, CBD].contains(&marker)
}

fn factors(component: &ComponentParameters) -> (u8, u8) {
    (
        component.horizontal_separation,
        component.vertical_separation,
    )
}

fn refused(offset: usize, marker: Marker, message: &'static str) -> CodestreamError {
    unsupported(
        Some(offset),
        Some(marker),
        UnsupportedConstruct::Part2Capabilities,
        message,
    )
}

fn malformed(offset: usize, marker: Marker, message: &'static str) -> CodestreamError {
    invalid(Some(offset), Some(marker), message)
}

/// The definitions in one header, by the index that refers to them, each with
/// its marker segment's offset, which also identifies it.
#[derive(Default)]
struct Definitions<'a> {
    arrays: BTreeMap<(u8, u8), (usize, &'a Part2Elements)>,
    collections: BTreeMap<u8, (usize, &'a [Part2McCollection])>,
    order: Option<(usize, &'a [u8])>,
    coding: Option<(usize, Part2ComponentTransform)>,
}

impl<'a> Definitions<'a> {
    fn new(header: &'a Part2Header) -> Self {
        let mut definitions = Self::default();
        for segment in &header.segments {
            match &segment.content {
                Part2SegmentContent::TransformArray {
                    index,
                    kind,
                    elements,
                } => {
                    definitions
                        .arrays
                        .insert((*kind as u8, *index), (segment.offset, elements));
                }
                Part2SegmentContent::ComponentCollections { index, collections } => {
                    definitions
                        .collections
                        .insert(*index, (segment.offset, collections));
                }
                Part2SegmentContent::ComponentTransformOrder(order) => {
                    definitions.order = Some((segment.offset, order));
                }
                Part2SegmentContent::CodingStyle(style) => {
                    if let Some(transform) = style.component_transform {
                        definitions.coding = Some((segment.offset, transform));
                    }
                }
                _ => {}
            }
        }
        definitions
    }

    /// Whether the header replaces any part of a transformation.
    fn transforms(&self) -> bool {
        !self.arrays.is_empty() || !self.collections.is_empty() || self.order.is_some()
    }
}

/// The definitions in force for one tile: those of its first tile-part header
/// before those of the main header (A.3.7 to A.3.9).
#[derive(Clone, Copy)]
struct InForce<'a, 'b> {
    tile: Option<&'b Definitions<'a>>,
    main: &'b Definitions<'a>,
}

impl<'a, 'b> InForce<'a, 'b> {
    fn get<T>(&self, pick: impl Fn(&'b Definitions<'a>) -> Option<T>) -> Option<T> {
        self.tile.and_then(&pick).or_else(|| pick(self.main))
    }
}

/// Resolves plans for the tiles of one codestream.
pub(crate) struct Resolver<'a> {
    siz: &'a SizMarker,
    main: Definitions<'a>,
    tiles: BTreeMap<u16, Definitions<'a>>,
    image_siz: SizMarker,
    /// The sampling factors of every codestream component, when they agree.
    common_sampling: Sampling,
    /// Whether the reconstructed components are described exactly as the
    /// codestream components, so that a tile may go untransformed.
    image_is_coded: bool,
    /// The plans of tiles without definitions of their own, by the kind of
    /// samples that each codestream component holds.
    shared: BTreeMap<Vec<bool>, u32>,
    matrices: BTreeMap<usize, Arc<Vec<f64>>>,
    liftings: BTreeMap<usize, Arc<Lifting>>,
    plans: Vec<TransformPlan>,
    /// The sampling factors of each image component, once a plan sets them.
    sampled: bool,
    /// The bytes charged for `plans` ([`Builder::charge`]).
    plan_bytes: usize,
}

impl<'a> Resolver<'a> {
    /// Read the image components from CBD.
    pub(crate) fn new(signalling: &'a Part2Signalling) -> Result<Self> {
        let siz = &signalling.siz;
        let depths = signalling.component_depths().ok_or(invalid(
            None,
            Some(CBD),
            "a codestream that uses multiple component transforms must hold a CBD marker segment",
        ))?;
        let first = siz
            .components
            .first()
            .ok_or(CodestreamError::SizeOverflow)?;
        let common_sampling = siz
            .components
            .iter()
            .all(|component| factors(component) == factors(first))
            .then(|| factors(first));
        let mut image_siz = siz.clone();
        image_siz.components = depths
            .iter()
            .map(|depth| ComponentParameters {
                bits_per_sample: depth.bits_per_sample,
                signed: depth.signed,
                horizontal_separation: first.horizontal_separation,
                vertical_separation: first.vertical_separation,
            })
            .collect();
        if depths.iter().any(|depth| depth.bits_per_sample > 32) {
            return Err(unsupported(
                None,
                Some(CBD),
                UnsupportedConstruct::SamplePrecision,
                "reconstructed image components above 32 bits are not implemented",
            ));
        }
        let image_is_coded = depths.len() == siz.components.len()
            && depths
                .iter()
                .zip(&siz.components)
                .all(|(depth, component)| {
                    depth.bits_per_sample == component.bits_per_sample
                        && depth.signed == component.signed
                });
        Ok(Self {
            siz,
            main: Definitions::new(&signalling.main),
            tiles: signalling
                .tile_parts
                .iter()
                .filter(|header| header.tile_part_index == 0)
                .filter_map(|header| Some((header.tile_index?, Definitions::new(header))))
                .collect(),
            image_siz,
            common_sampling,
            image_is_coded,
            shared: BTreeMap::new(),
            matrices: BTreeMap::new(),
            liftings: BTreeMap::new(),
            plans: Vec::new(),
            sampled: false,
            plan_bytes: 0,
        })
    }

    /// The plan of tile `tile_index`, whose component `n` has irreversible
    /// wavelet coefficients where `irreversible[n]`. `None` leaves the tile to
    /// Part 1, whose component transform its COD may still select.
    pub(crate) fn tile(&mut self, tile_index: u16, irreversible: &[bool]) -> Result<Option<u32>> {
        let own = self.tiles.remove(&tile_index);
        let in_force = InForce {
            tile: own.as_ref(),
            main: &self.main,
        };
        let (offset, coding) = in_force.get(|header| header.coding).ok_or(invalid(
            None,
            Some(Marker::Cod),
            "COD is required in the main header",
        ))?;
        let array = match coding {
            Part2ComponentTransform::None | Part2ComponentTransform::Part1 => false,
            Part2ComponentTransform::Array => true,
            Part2ComponentTransform::Wavelet | Part2ComponentTransform::ArrayAndWavelet => {
                return Err(refused(offset, Marker::Cod, WAVELET_REFUSAL));
            }
        };
        let order = in_force.get(|header| header.order);
        if array && order.is_none() {
            return Err(malformed(
                offset,
                Marker::Cod,
                "COD selects array-based component transforms, but no MCO marker segment applies to the tile",
            ));
        }
        let Some((offset, order)) = order.filter(|(_, order)| !order.is_empty()) else {
            // J.2.1: the image components are the codestream components.
            if !self.image_is_coded {
                return Err(refused(
                    offset,
                    Marker::Cod,
                    "a tile without a component transform is decoded only where CBD describes the codestream components as SIZ does",
                ));
            }
            let samplings = self
                .siz
                .components
                .iter()
                .map(|component| Some(factors(component)));
            self.place(offset, Marker::Cod, samplings)?;
            return Ok(None);
        };
        if !array {
            return Err(refused(
                offset,
                MCO,
                "transformation stages for a tile whose COD selects no array-based component transform are ambiguous",
            ));
        }
        let overrides = own.as_ref().is_some_and(Definitions::transforms);
        if !overrides && let Some(plan) = self.shared.get(irreversible) {
            return Ok(Some(*plan));
        }
        let mut builder = Builder {
            in_force,
            matrices: &mut self.matrices,
            liftings: &mut self.liftings,
            plan_bytes: &mut self.plan_bytes,
        };
        let inputs = self
            .siz
            .components
            .iter()
            .zip(irreversible)
            .map(|(component, real)| Row {
                sampling: Some(factors(component)),
                real: *real,
            })
            .collect::<Vec<_>>();
        if irreversible.len() != self.siz.components.len() {
            return Err(CodestreamError::SizeOverflow);
        }
        let plan = builder.plan(inputs, offset, order, self.image_siz.components.len())?;
        self.place(offset, MCO, plan.outputs().iter().map(|row| row.sampling))?;
        let index = u32::try_from(self.plans.len()).map_err(|_| CodestreamError::SizeOverflow)?;
        self.plans.push(plan);
        if !overrides {
            self.shared.insert(irreversible.to_vec(), index);
        }
        Ok(Some(index))
    }

    /// Give every image component the sampling factors that a tile leaves it
    /// with. SIZ gives factors to codestream components alone, and CBD none,
    /// so they follow from the collections.
    fn place(
        &mut self,
        offset: usize,
        marker: Marker,
        samplings: impl Iterator<Item = Sampling>,
    ) -> Result<()> {
        for (component, sampling) in self.image_siz.components.iter_mut().zip(samplings) {
            let sampling = sampling.or(self.common_sampling).ok_or(refused(
                offset,
                marker,
                "a null image component has no defined sampling when the codestream components differ in theirs",
            ))?;
            if self.sampled && sampling != factors(component) {
                return Err(refused(
                    offset,
                    marker,
                    "tiles give an image component different sampling factors",
                ));
            }
            (
                component.horizontal_separation,
                component.vertical_separation,
            ) = sampling;
        }
        self.sampled = true;
        Ok(())
    }

    /// The resolved transforms of every tile given to [`Self::tile`].
    pub(crate) fn finish(self) -> ComponentTransforms {
        ComponentTransforms {
            image_siz: self.image_siz,
            plans: self.plans,
        }
    }
}

const WAVELET_REFUSAL: &str =
    "the Part 2 wavelet-based component transformation (ISO/IEC 15444-2 J.3.2) is not implemented";
const DEPENDENCY_REFUSAL: &str =
    "the Part 2 dependency transformation (ISO/IEC 15444-2 J.3.1.2) is not implemented";

struct Builder<'a, 'b> {
    in_force: InForce<'a, 'b>,
    matrices: &'b mut BTreeMap<usize, Arc<Vec<f64>>>,
    liftings: &'b mut BTreeMap<usize, Arc<Lifting>>,
    plan_bytes: &'b mut usize,
}

impl Builder<'_, '_> {
    /// Account for storage before it is allocated: `elements` of `size` bytes
    /// each, in `allocations`.
    fn charge(&mut self, allocations: usize, elements: usize, size: usize) -> Result<()> {
        *self.plan_bytes = elements
            .saturating_mul(size)
            .saturating_add(allocations * ALLOCATION_BYTES)
            .saturating_add(*self.plan_bytes);
        if *self.plan_bytes > MAX_PLAN_BYTES {
            return Err(unsupported(
                None,
                Some(MCC),
                UnsupportedConstruct::Part2Capabilities,
                "the tiles of the codestream define more component transforms than the decoder resolves",
            ));
        }
        Ok(())
    }

    fn plan(
        &mut self,
        inputs: Vec<Row>,
        order_offset: usize,
        order: &[u8],
        image_components: usize,
    ) -> Result<TransformPlan> {
        // The plan in a vector that may grow to twice its length, a node of
        // its map of operations, its stages, and its inputs, whose kinds may
        // also be the key that shares it.
        self.charge(4, 2, size_of::<TransformPlan>())?;
        self.charge(1, order.len(), size_of::<Stage>())?;
        self.charge(2, inputs.len(), size_of::<Row>() + size_of::<bool>())?;
        let mut stages = Vec::new();
        stages
            .try_reserve_exact(order.len())
            .map_err(|_| CodestreamError::SizeOverflow)?;
        let definitions = order
            .iter()
            .map(|index| {
                self.in_force
                    .get(|header| header.collections.get(index).copied())
                    .ok_or(malformed(
                        order_offset,
                        MCO,
                        "MCO names a component collection that no MCC marker segment defines for the tile",
                    ))
            })
            .collect::<Result<Vec<_>>>()?;
        for (position, (offset, collections)) in definitions.iter().enumerate() {
            // NI_k (Equation J-1): the components that a stage reads.
            let outputs = match definitions.get(position + 1) {
                Some((_, next)) => read_components(next),
                None => image_components,
            };
            let available = stages
                .last()
                .map_or(inputs.as_slice(), |stage: &Stage| stage.rows.as_slice());
            let stage = self.stage(*offset, collections, available, outputs)?;
            stages.push(stage);
        }
        let plan = TransformPlan::new(inputs, stages);
        if plan.storage_shape().run_length().is_none() {
            return Err(refused(
                order_offset,
                MCO,
                "the component transforms of a tile need more working storage than the decoder allows a thread",
            ));
        }
        Ok(plan)
    }

    /// One MCC marker segment as a stage from `available` to `outputs`
    /// intermediate components (J.2.2 and J.2.3).
    fn stage(
        &mut self,
        offset: usize,
        collections: &[Part2McCollection],
        available: &[Row],
        outputs: usize,
    ) -> Result<Stage> {
        self.charge(1, available.len(), size_of::<bool>())?;
        self.charge(
            2,
            outputs,
            2 * (size_of::<Option<Row>>() + size_of::<usize>()),
        )?;
        self.charge(1, collections.len(), size_of::<Collection>())?;
        let mut touched = vec![false; available.len()];
        let mut rows = vec![None; outputs];
        let mut resolved = Vec::new();
        resolved
            .try_reserve_exact(collections.len())
            .map_err(|_| CodestreamError::SizeOverflow)?;
        for collection in collections {
            // Its inputs, outputs and offsets, and its entry in the map of
            // operations.
            self.charge(3, collection.inputs.len(), size_of::<u16>())?;
            self.charge(
                1,
                collection.outputs.len(),
                size_of::<u16>() + collection.offsets.map_or(0, |_| size_of::<f64>()),
            )?;
            let mut sampling = None;
            let mut real = false;
            for input in &collection.inputs {
                let index = usize::from(*input);
                let row = available.get(index).ok_or(malformed(
                    offset,
                    MCC,
                    "a component collection reads a component beyond those available to its stage",
                ))?;
                touched[index] = true;
                real |= row.real;
                match (sampling, row.sampling) {
                    (_, None) => {}
                    (None, some) => sampling = some,
                    (Some(known), Some(other)) if known == other => {}
                    _ => {
                        return Err(malformed(
                            offset,
                            MCC,
                            "the input components of a collection must share their sampling factors",
                        ));
                    }
                }
            }
            let operator = self.operator(offset, collection, real)?;
            for (position, output) in collection.outputs.iter().enumerate() {
                let row = rows.get_mut(usize::from(*output)).ok_or(malformed(
                    offset,
                    MCC,
                    "a component collection writes a component beyond those that the next stage or CBD declares",
                ))?;
                *row = Some(Row {
                    sampling,
                    real: match &operator {
                        Operator::Matrix { .. } => true,
                        Operator::IntegerOffsets(_) | Operator::Lifting { .. } => false,
                        Operator::Copy => collection
                            .inputs
                            .get(position)
                            .and_then(|input| available.get(usize::from(*input)))
                            .is_some_and(|row| row.real),
                    },
                });
            }
            resolved.push(Collection {
                sampling,
                inputs: collection.inputs.clone(),
                outputs: collection.outputs.clone(),
                operator,
            });
        }
        if touched.contains(&false) {
            return Err(malformed(
                offset,
                MCC,
                "every component available to a transformation stage must be the input of a collection",
            ));
        }
        Ok(Stage {
            collections: resolved,
            nulls: rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.is_none())
                .map(|(index, _)| index)
                .collect(),
            rows: rows
                .into_iter()
                .map(|row| row.unwrap_or(NULL_ROW))
                .collect(),
        })
    }

    /// The transform of one collection, whose inputs hold real samples where
    /// `real` (J.3.1).
    fn operator(
        &mut self,
        offset: usize,
        collection: &Part2McCollection,
        real: bool,
    ) -> Result<Operator> {
        let (kind, array, reversible) = match collection.operator {
            Part2McOperator::Decorrelation { array, reversible } => {
                (Part2ArrayKind::Decorrelation, array, reversible)
            }
            Part2McOperator::Dependency { array, reversible } => {
                (Part2ArrayKind::Dependency, array, reversible)
            }
            Part2McOperator::Wavelet { .. } => {
                return Err(refused(offset, MCC, WAVELET_REFUSAL));
            }
        };
        if array.is_none() && collection.offsets.is_none() {
            return Ok(Operator::Copy);
        }
        if array.is_some() && kind == Part2ArrayKind::Dependency {
            return Err(refused(offset, MCC, DEPENDENCY_REFUSAL));
        }
        if reversible && real {
            return Err(refused(
                offset,
                MCC,
                "a reversible component transform of irreversibly transformed samples is not defined",
            ));
        }
        let in_force = self.in_force;
        let find = |kind, index| {
            in_force
                .get(|header| header.arrays.get(&(kind as u8, index)).copied())
                .ok_or(malformed(
                    offset,
                    MCC,
                    "a component collection names an array that no MCT marker segment defines for the tile",
                ))
        };
        let (inputs, outputs) = (collection.inputs.len(), collection.outputs.len());
        let offsets = collection
            .offsets
            .map(|index| find(Part2ArrayKind::Offset, index))
            .transpose()?;
        if let Some((at, elements)) = offsets
            && elements.len() != outputs
        {
            return Err(malformed(
                at,
                MCT,
                "an offset array must hold one element for each output of its collection",
            ));
        }
        let array = array.map(|index| find(kind, index)).transpose()?;
        // An array is converted once, however many collections name it.
        if reversible {
            let offsets = offsets
                .map(|(at, elements)| integers(at, elements))
                .transpose()?;
            let Some((at, elements)) = array else {
                return Ok(offsets.map_or(Operator::Copy, Operator::IntegerOffsets));
            };
            let steps = match self.liftings.entry(at) {
                Entry::Occupied(entry) => Arc::clone(entry.get()),
                Entry::Vacant(entry) => {
                    Arc::clone(entry.insert(Arc::new(Lifting::new(at, elements, inputs)?)))
                }
            };
            if steps.components != inputs || inputs != outputs {
                return Err(malformed(at, MCT, LIFTING_COUNT));
            }
            return Ok(Operator::Lifting { steps, offsets });
        }
        let offsets = offsets
            .map(|(at, elements)| reals(at, elements))
            .transpose()?;
        let Some((at, elements)) = array else {
            return Ok(Operator::Matrix {
                matrix: None,
                offsets,
            });
        };
        if Some(elements.len()) != inputs.checked_mul(outputs) {
            return Err(malformed(
                at,
                MCT,
                "an irreversible decorrelation array must hold one element for each pair of an output and an input",
            ));
        }
        let matrix = match self.matrices.entry(at) {
            Entry::Occupied(entry) => Arc::clone(entry.get()),
            Entry::Vacant(entry) => Arc::clone(entry.insert(Arc::new(reals(at, elements)?))),
        };
        Ok(Operator::Matrix {
            matrix: Some(matrix),
            offsets,
        })
    }
}

/// One more than the largest component that a stage reads (Equation J-1).
fn read_components(collections: &[Part2McCollection]) -> usize {
    collections
        .iter()
        .flat_map(|collection| &collection.inputs)
        .max()
        .map_or(0, |largest| usize::from(*largest) + 1)
}

/// Array elements of any type that the decoder reads, as real numbers.
fn reals(at: usize, elements: &Part2Elements) -> Result<Vec<f64>> {
    let elements = match elements {
        Part2Elements::I16(elements) => elements.iter().copied().map(f64::from).collect(),
        Part2Elements::I32(elements) => elements.iter().copied().map(f64::from).collect(),
        Part2Elements::F32(elements) => elements.iter().copied().map(f64::from).collect(),
        Part2Elements::F64(elements) => elements.clone(),
        _ => {
            return Err(refused(
                at,
                MCT,
                "the element type of an MCT array is not implemented",
            ));
        }
    };
    if elements.iter().any(|element: &f64| !element.is_finite()) {
        return Err(malformed(at, MCT, "an MCT array element is not finite"));
    }
    Ok(elements)
}

/// The integer elements that a reversible transform needs (J.3.1.1.3).
fn integers(at: usize, elements: &Part2Elements) -> Result<Vec<i64>> {
    match elements {
        Part2Elements::I16(elements) => Ok(elements.iter().copied().map(i64::from).collect()),
        Part2Elements::I32(elements) => Ok(elements.iter().copied().map(i64::from).collect()),
        _ => Err(malformed(
            at,
            MCT,
            "a reversible component transform needs integer array elements",
        )),
    }
}

const LIFTING_COUNT: &str = "a reversible decorrelation array must hold one row more than its collection has components, and as many columns";

impl Lifting {
    /// Check the elements against the number of components (J.3.1.1.3): each
    /// step divides by a positive power of two, and the last one also by the
    /// negative of one.
    fn new(at: usize, elements: &Part2Elements, components: usize) -> Result<Self> {
        if Some(elements.len()) != components.checked_mul(components + 1) {
            return Err(malformed(at, MCT, LIFTING_COUNT));
        }
        let elements = integers(at, elements)?;
        let mut magnitudes = Vec::with_capacity(components + 1);
        for (step, row) in elements.chunks_exact(components).enumerate() {
            let target = Self::target(components, step);
            let divisor = row[target];
            let size = if step == components {
                divisor.unsigned_abs()
            } else {
                u64::try_from(divisor).unwrap_or(0)
            };
            if !size.is_power_of_two() {
                return Err(malformed(
                    at,
                    MCT,
                    "a reversible decorrelation step must divide by a power of two",
                ));
            }
            magnitudes.push(
                row.iter()
                    .map(|element| element.unsigned_abs())
                    .sum::<u64>()
                    - size,
            );
        }
        Ok(Self {
            components,
            elements,
            magnitudes,
        })
    }

    /// The component that `step` adjusts: the last to the first, then the
    /// last again.
    fn target(components: usize, step: usize) -> usize {
        if step == components {
            components - 1
        } else {
            components - 1 - step
        }
    }

    /// Apply Equations J-4 and J-5 to `run` samples of each component, in
    /// `rows` of `stride` samples. `largest` bounds every magnitude in them.
    fn apply(
        &self,
        rows: &mut [i64],
        stride: usize,
        run: usize,
        mut largest: u64,
        sums: &mut [i64],
    ) -> Result<()> {
        for (step, (elements, magnitude)) in self
            .elements
            .chunks_exact(self.components)
            .zip(&self.magnitudes)
            .enumerate()
        {
            let target = Self::target(self.components, step);
            let shift = elements[target].unsigned_abs().trailing_zeros();
            // Half of a divisor of one leaves the floor of an integer sum.
            let half = (1_i64 << shift) >> 1;
            let negate = elements[target] < 0;
            let fits = u128::from(*magnitude) * u128::from(largest) + half.unsigned_abs() as u128
                <= u128::from(MAX_REVERSIBLE_MAGNITUDE);
            if fits {
                let sums = &mut sums[..run];
                sums.fill(half);
                for (component, element) in elements.iter().enumerate() {
                    if component != target && *element != 0 {
                        let row = &rows[component * stride..][..run];
                        for (sum, sample) in sums.iter_mut().zip(row) {
                            *sum += element * sample;
                        }
                    }
                }
                let row = &mut rows[target * stride..][..run];
                for (sample, sum) in row.iter_mut().zip(sums) {
                    let adjusted = *sample - (*sum >> shift);
                    *sample = if negate { -adjusted } else { adjusted };
                }
            } else {
                for position in 0..run {
                    let mut sum = i128::from(half);
                    for (component, element) in elements.iter().enumerate() {
                        if component != target {
                            sum += i128::from(*element)
                                * i128::from(rows[component * stride + position]);
                        }
                    }
                    let sample = &mut rows[target * stride + position];
                    let adjusted = i128::from(*sample) - (sum >> shift);
                    *sample = i64::try_from(if negate { -adjusted } else { adjusted })
                        .map_err(|_| reversible_overflow())?;
                }
            }
            largest = largest.max(largest_magnitude(&rows[target * stride..][..run])?);
        }
        Ok(())
    }
}

fn reversible_overflow() -> CodestreamError {
    unsupported(
        None,
        Some(MCC),
        UnsupportedConstruct::SamplePrecision,
        "a reversible component transform leaves the supported sample range",
    )
}

/// The largest magnitude in `samples`, refusing one beyond
/// [`MAX_REVERSIBLE_MAGNITUDE`]. The check depends on each sample alone, so a
/// decode fails alike however its samples are divided.
fn largest_magnitude(samples: &[i64]) -> Result<u64> {
    let largest = samples
        .iter()
        .fold(0, |largest, sample| sample.unsigned_abs().max(largest));
    if largest > MAX_REVERSIBLE_MAGNITUDE {
        return Err(reversible_overflow());
    }
    Ok(largest)
}

/// The reconstructed codestream components of one tile.
#[derive(Clone, Copy)]
pub(crate) struct CodedPlanes<'a> {
    /// The sorted indices of the components that the planes hold.
    pub(crate) components: &'a [u16],
    /// The samples of each component that the 5-3 transform reconstructs.
    pub(crate) reversible: &'a [Vec<i32>],
    /// The samples of each component that the 9-7 transform reconstructs.
    pub(crate) irreversible: &'a [Vec<f64>],
}

/// One image component's packed samples for a run.
pub(crate) struct ImageRun<'a> {
    pub(crate) component: u16,
    pub(crate) parameters: ComponentParameters,
    pub(crate) samples: &'a mut [u8],
}

/// The samples of each intermediate component in one run, held as integers or
/// as real numbers.
struct Rows {
    stride: usize,
    integers: Vec<i64>,
    reals: Vec<f64>,
}

impl Rows {
    fn new(count: usize, stride: usize, integer: bool, real: bool) -> Result<Self> {
        let samples = count
            .checked_mul(stride)
            .ok_or(CodestreamError::SizeOverflow)?;
        Ok(Self {
            stride,
            integers: zeros(if integer { samples } else { 0 })?,
            reals: zeros(if real { samples } else { 0 })?,
        })
    }

    fn integer(&mut self, row: usize, run: usize) -> &mut [i64] {
        &mut self.integers[row * self.stride..][..run]
    }

    fn real(&mut self, row: usize, run: usize) -> &mut [f64] {
        &mut self.reals[row * self.stride..][..run]
    }
}

/// The runs of samples that a thread holds at once to evaluate a plan.
#[derive(Debug, Clone, Copy, Default)]
struct StorageShape {
    /// The most components that any stage reads or writes.
    rows: usize,
    /// Whether any component holds integers, and whether any holds real
    /// numbers.
    integer: bool,
    real: bool,
    /// The most inputs, repeated ones included, that a reversible and an
    /// irreversible array transform gather.
    lifted: usize,
    multiplied: usize,
}

impl StorageShape {
    /// The runs that [`Self::reserve`] allocates: every component before and
    /// after a stage in each number type in use, the gathered inputs, and the
    /// sums of a reversible step.
    fn runs(&self) -> usize {
        let types = usize::from(self.integer) + usize::from(self.real);
        self.rows
            .saturating_mul(2 * types)
            .saturating_add(self.lifted)
            .saturating_add(usize::from(self.lifted != 0))
            .saturating_add(self.multiplied)
    }

    /// The longest run that keeps the storage within [`RUN_STORAGE_SAMPLES`],
    /// or `None` when not even [`MIN_RUN_SAMPLES`] fit.
    fn run_length(&self) -> Option<usize> {
        let length = RUN_STORAGE_SAMPLES / self.runs().max(1);
        (length >= MIN_RUN_SAMPLES).then_some(length.min(MAX_RUN_SAMPLES))
    }

    /// The storage of one thread that transforms `samples` positions.
    fn reserve(&self, samples: usize) -> Result<Storage> {
        let stride = self
            .run_length()
            .ok_or(CodestreamError::SizeOverflow)?
            .min(samples.max(1));
        Ok(Storage {
            stride,
            current: Rows::new(self.rows, stride, self.integer, self.real)?,
            next: Rows::new(self.rows, stride, self.integer, self.real)?,
            scratch: CollectionScratch {
                integers: zeros(self.lifted * stride)?,
                reals: zeros(self.multiplied * stride)?,
                sums: zeros(if self.lifted == 0 { 0 } else { stride })?,
            },
        })
    }
}

/// All that one thread allocates to evaluate a plan.
struct Storage {
    /// The samples of a run.
    stride: usize,
    current: Rows,
    next: Rows,
    scratch: CollectionScratch,
}

fn zeros<T: Copy + Default>(samples: usize) -> Result<Vec<T>> {
    let mut storage = Vec::new();
    storage
        .try_reserve_exact(samples)
        .map_err(|_| CodestreamError::SizeOverflow)?;
    storage.resize(samples, T::default());
    Ok(storage)
}

impl ComponentTransforms {
    pub(crate) fn image_siz(&self) -> &SizMarker {
        &self.image_siz
    }

    pub(crate) fn plan(&self, index: u32) -> Result<&TransformPlan> {
        self.plans
            .get(usize::try_from(index).map_err(|_| CodestreamError::SizeOverflow)?)
            .ok_or(CodestreamError::SizeOverflow)
    }

    /// The codestream components that share their sampling factors with one of
    /// the image components `selected`, whose transforms read no other. `siz`
    /// is the codestream's own.
    pub(crate) fn coded_components(&self, siz: &SizMarker, selected: &[u16]) -> Vec<u16> {
        let samplings = self.samplings(selected);
        (0..siz.component_count())
            .zip(&siz.components)
            .filter(|(_, component)| samplings.contains(&factors(component)))
            .map(|(index, _)| index)
            .collect()
    }

    /// The distinct sampling factors of the image components `selected`.
    pub(crate) fn samplings(&self, selected: &[u16]) -> BTreeSet<(u8, u8)> {
        selected
            .iter()
            .filter_map(|index| self.image_siz.components.get(usize::from(*index)))
            .map(factors)
            .collect()
    }
}

impl TransformPlan {
    fn outputs(&self) -> &[Row] {
        self.stages
            .last()
            .map_or(self.inputs.as_slice(), |stage| stage.rows.as_slice())
    }

    fn new(inputs: Vec<Row>, stages: Vec<Stage>) -> Self {
        let mut common = 0_u64;
        let mut operations = BTreeMap::new();
        for stage in &stages {
            // A run passes over every collection, though it transforms only
            // those on its own grid.
            let passed = stage.collections.len() + stage.nulls.len();
            common = common.saturating_add(u64::try_from(passed).unwrap_or(u64::MAX));
            for collection in &stage.collections {
                let elements = match &collection.operator {
                    Operator::Matrix {
                        matrix: Some(matrix),
                        ..
                    } => matrix.len(),
                    Operator::Lifting { steps, .. } => steps.elements.len(),
                    _ => 0,
                };
                let cost = elements
                    .saturating_add(collection.inputs.len())
                    .saturating_add(collection.outputs.len());
                let sum = match collection.sampling {
                    Some(sampling) => operations.entry(sampling).or_insert(0),
                    None => &mut common,
                };
                *sum = sum.saturating_add(u64::try_from(cost).unwrap_or(u64::MAX));
            }
        }
        Self {
            inputs,
            stages,
            common_operations: common,
            operations,
        }
    }

    /// The operations that transforming `samples` positions of components
    /// with `sampling` costs in one tile: a multiply-add for each array
    /// element, one operation for each component moved, and the storage of
    /// every intermediate component once.
    pub(crate) fn operations(&self, sampling: (u8, u8), samples: u64) -> u64 {
        if samples == 0 {
            return 0;
        }
        let rows = u64::try_from(self.rows()).unwrap_or(u64::MAX);
        self.operations
            .get(&sampling)
            .map_or(0, |cost| *cost)
            .saturating_add(self.common_operations)
            .saturating_mul(samples)
            .saturating_add(self.common_operations)
            .saturating_add(rows)
    }

    /// The most components that any stage reads or writes.
    fn rows(&self) -> usize {
        self.stages
            .iter()
            .map(|stage| stage.rows.len())
            .fold(self.inputs.len(), usize::max)
    }

    /// The working storage that every thread needs.
    fn storage_shape(&self) -> StorageShape {
        let mut shape = StorageShape {
            rows: self.rows(),
            ..StorageShape::default()
        };
        let stages = self.stages.iter().flat_map(|stage| &stage.rows);
        for row in self.inputs.iter().chain(stages) {
            shape.real |= row.real;
            shape.integer |= !row.real;
        }
        for collection in self.stages.iter().flat_map(|stage| &stage.collections) {
            let gathered = match collection.operator {
                Operator::Matrix { .. } => &mut shape.multiplied,
                Operator::Lifting { .. } => &mut shape.lifted,
                Operator::Copy | Operator::IntegerOffsets(_) => continue,
            };
            *gathered = collection.inputs.len().max(*gathered);
        }
        shape
    }

    /// Transform `samples` positions, from `start`, of the components that
    /// have `sampling` into the image components of `outputs`, which must all
    /// have it too. `check` runs before each short run and stops the
    /// transform when it fails.
    pub(crate) fn evaluate(
        &self,
        sampling: (u8, u8),
        coded: CodedPlanes<'_>,
        start: usize,
        samples: usize,
        outputs: &mut [ImageRun<'_>],
        check: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        let Storage {
            stride,
            mut current,
            mut next,
            mut scratch,
        } = self.storage_shape().reserve(samples)?;
        let mut position = 0;
        while position < samples {
            check()?;
            let run = stride.min(samples - position);
            self.load(sampling, coded, start + position, run, &mut current)?;
            let mut available = self.inputs.as_slice();
            for stage in &self.stages {
                for null in &stage.nulls {
                    next.integer(*null, run).fill(0);
                }
                for collection in &stage.collections {
                    if collection.on(sampling) {
                        collection.apply(available, &mut current, &mut next, run, &mut scratch)?;
                    }
                }
                core::mem::swap(&mut current, &mut next);
                available = &stage.rows;
            }
            for output in &mut *outputs {
                let index = usize::from(output.component);
                let row = available.get(index).ok_or(CodestreamError::SizeOverflow)?;
                let bytes = usize::from(output.parameters.bits_per_sample.div_ceil(8));
                let packed = output
                    .samples
                    .get_mut(position * bytes..(position + run) * bytes)
                    .ok_or(CodestreamError::SizeOverflow)?;
                if row.real {
                    let samples = current.real(index, run).iter();
                    pack(
                        &output.parameters,
                        samples.map(|sample| round_ties_even_f64_to_i64(*sample)),
                        packed,
                    )?;
                } else {
                    let samples = current.integer(index, run).iter();
                    pack(
                        &output.parameters,
                        samples.map(|sample| Ok(*sample)),
                        packed,
                    )?;
                }
            }
            position += run;
        }
        Ok(())
    }

    /// Copy one run of the codestream components with `sampling`.
    fn load(
        &self,
        sampling: (u8, u8),
        coded: CodedPlanes<'_>,
        start: usize,
        run: usize,
        rows: &mut Rows,
    ) -> Result<()> {
        for (index, row) in self.inputs.iter().enumerate() {
            if row.sampling != Some(sampling) {
                continue;
            }
            let slot = u16::try_from(index)
                .ok()
                .and_then(|index| coded.components.binary_search(&index).ok())
                .ok_or(CodestreamError::SizeOverflow)?;
            if row.real {
                let plane = coded
                    .irreversible
                    .get(slot)
                    .and_then(|plane| plane.get(start..)?.get(..run))
                    .ok_or(CodestreamError::SizeOverflow)?;
                rows.real(index, run).copy_from_slice(plane);
            } else {
                let plane = coded
                    .reversible
                    .get(slot)
                    .and_then(|plane| plane.get(start..)?.get(..run))
                    .ok_or(CodestreamError::SizeOverflow)?;
                for (sample, coded) in rows.integer(index, run).iter_mut().zip(plane) {
                    *sample = i64::from(*coded);
                }
            }
        }
        Ok(())
    }
}

/// Clip samples to the range of `component` and pack them in little-endian
/// bytes, extending the sign of a signed one. The DC level shift of ISO/IEC
/// 15444-1 G.1 does not apply: the offsets of the transform replace it.
fn pack(
    component: &ComponentParameters,
    samples: impl Iterator<Item = Result<i64>>,
    packed: &mut [u8],
) -> Result<()> {
    let bits = component.bits_per_sample;
    let (minimum, maximum) = if component.signed {
        (-(1_i64 << (bits - 1)), (1_i64 << (bits - 1)) - 1)
    } else {
        (0, (1_i64 << bits) - 1)
    };
    let bytes = usize::from(bits.div_ceil(8));
    for (sample, packed) in samples.zip(packed.chunks_exact_mut(bytes)) {
        packed.copy_from_slice(&sample?.clamp(minimum, maximum).to_le_bytes()[..bytes]);
    }
    Ok(())
}

/// The inputs of one collection, gathered in its own order.
struct CollectionScratch {
    integers: Vec<i64>,
    reals: Vec<f64>,
    sums: Vec<i64>,
}

impl Collection {
    /// Whether the collection contributes to components with `sampling`. One
    /// with null inputs alone contributes to all.
    fn on(&self, sampling: (u8, u8)) -> bool {
        self.sampling.is_none_or(|own| own == sampling)
    }

    fn apply(
        &self,
        available: &[Row],
        current: &mut Rows,
        next: &mut Rows,
        run: usize,
        scratch: &mut CollectionScratch,
    ) -> Result<()> {
        let stride = current.stride;
        match &self.operator {
            Operator::Copy => {
                for (position, output) in self.outputs.iter().enumerate() {
                    let output = usize::from(*output);
                    match self.inputs.get(position).map(|input| usize::from(*input)) {
                        Some(input) if available[input].real => next
                            .real(output, run)
                            .copy_from_slice(current.real(input, run)),
                        Some(input) => next
                            .integer(output, run)
                            .copy_from_slice(current.integer(input, run)),
                        None => next.integer(output, run).fill(0),
                    }
                }
            }
            Operator::IntegerOffsets(offsets) => {
                for ((input, output), offset) in self.inputs.iter().zip(&self.outputs).zip(offsets)
                {
                    let output = next.integer(usize::from(*output), run);
                    let input = current.integer(usize::from(*input), run);
                    for (output, input) in output.iter_mut().zip(input) {
                        *output = *input + offset;
                    }
                    largest_magnitude(output)?;
                }
            }
            Operator::Matrix { matrix, offsets } => {
                for (input, gathered) in self
                    .inputs
                    .iter()
                    .map(|input| usize::from(*input))
                    .zip(scratch.reals.chunks_exact_mut(stride))
                {
                    if available[input].real {
                        gathered[..run].copy_from_slice(current.real(input, run));
                    } else {
                        for (gathered, sample) in
                            gathered.iter_mut().zip(current.integer(input, run))
                        {
                            *gathered = *sample as f64;
                        }
                    }
                }
                for (position, output) in self.outputs.iter().enumerate() {
                    let output = next.real(usize::from(*output), run);
                    output.fill(offsets.as_ref().map_or(0.0, |offsets| offsets[position]));
                    let mut add = |input: usize, element: f64| {
                        let input = &scratch.reals[input * stride..][..run];
                        for (output, sample) in output.iter_mut().zip(input) {
                            *output += element * sample;
                        }
                    };
                    match matrix {
                        Some(matrix) => {
                            let columns = self.inputs.len();
                            let elements = &matrix[position * columns..][..columns];
                            for (input, element) in elements.iter().enumerate() {
                                if *element != 0.0 {
                                    add(input, *element);
                                }
                            }
                        }
                        None if position < self.inputs.len() => add(position, 1.0),
                        None => {}
                    }
                }
            }
            Operator::Lifting { steps, offsets } => {
                let mut largest = 0;
                for (input, gathered) in self
                    .inputs
                    .iter()
                    .zip(scratch.integers.chunks_exact_mut(stride))
                {
                    let samples = current.integer(usize::from(*input), run);
                    largest = largest.max(largest_magnitude(samples)?);
                    gathered[..run].copy_from_slice(samples);
                }
                steps.apply(
                    &mut scratch.integers,
                    stride,
                    run,
                    largest,
                    &mut scratch.sums,
                )?;
                for (position, output) in self.outputs.iter().enumerate() {
                    let output = next.integer(usize::from(*output), run);
                    let offset = offsets.as_ref().map_or(0, |offsets| offsets[position]);
                    let lifted = &scratch.integers[position * stride..][..run];
                    for (output, sample) in output.iter_mut().zip(lifted) {
                        *output = sample + offset;
                    }
                    largest_magnitude(output)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
