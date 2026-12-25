//! The inverse multiple component transformations (ISO/IEC 15444-2:2021
//! Annex J), array-based and wavelet-based, resolved from parsed signalling
//! and applied to the spatially reconstructed components of a tile.
//!
//! [`Resolver`] turns the CBD, MCT, MCC, MCO and COD
//! segments in force for each tile into a [`TransformPlan`]: stages of
//! component collections whose arrays are checked once and shared between
//! tiles. [`ComponentTransforms::select`] finds the parts of the plans that a
//! request depends on, and [`TransformPlan::evaluate`] evaluates those in
//! short runs of samples, because each output sample depends only on the
//! samples at its own position.
//!
//! A wavelet-based transform may use a wavelet kernel that ATK defines.
//! The readings chosen where Annex J misprints an equation or is silent are
//! recorded in `docs/part2-component-transforms.md`.

use crate::{HeaderItems, HeaderMap};
use alloc::collections::BTreeMap;
use alloc::collections::btree_map::Entry;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use super::segments::{
    CBD, MCC, MCO, MCT, Part2ArrayKind, Part2ComponentTransform, Part2Elements, Part2Kernel,
    Part2McCollection, Part2McOperator, Part2SegmentContent, Part2WaveletReference,
};
use super::{Part2Header, Part2Signalling};
use crate::general_part1::round_ties_even_f64_to_i64;
use crate::{
    CodestreamError, ComponentParameters, Marker, Result, SizMarker, UnsupportedConstruct, invalid,
    unsupported,
};

mod lifting;
mod selection;
mod wavelet;

use super::kernel::Kernel;
use lifting::{DEPENDENCY_COUNT, Layout, Lifting, dependency_elements, dependency_row};
use selection::{CollectionSelection, Masks, Steps, on};
pub(crate) use selection::{Selection, Selections};
use wavelet::{Filter, Wavelet};

/// The bytes that the plans of a codestream may take together. MCO can name a
/// collection up to 255 times and every tile can override it, so the plans may
/// be far larger than the marker segments. Every index that resolution reads
/// costs at least a byte, so this bounds its work too.
const MAX_PLAN_BYTES: usize = 64 << 20;

/// What an allocation may cost beyond its contents.
const ALLOCATION_BYTES: usize = 32;

/// The operations that the transforms of one request may cost
/// ([`Selection::operations`]). A full matrix over the largest admitted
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
    /// The working storage that every thread needs.
    shape: StorageShape,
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
        matrix: Option<Array>,
        offsets: Option<Vec<f64>>,
    },
    /// Equations J-11 and J-12, whose offsets precede the transform.
    Dependency {
        array: Array,
        offsets: Option<Vec<f64>>,
    },
    /// Equations J-4 to J-6, whose offsets follow the transform, and
    /// Equations J-13 to J-15, whose offsets precede it.
    Lifting {
        steps: Arc<Lifting>,
        offsets: Option<Vec<i64>>,
    },
    /// Equations J-17 to J-21, whose offsets follow the transform.
    Wavelet { wavelet: Wavelet, offsets: Offsets },
}

/// The elements of an irreversible array, and where each row holds non-zero
/// ones.
#[derive(Debug, Clone, PartialEq)]
struct Array {
    elements: Arc<Vec<f64>>,
    masks: Arc<Masks>,
}

/// The offsets of a wavelet-based transform, in the type of its samples.
#[derive(Debug, Clone, PartialEq)]
enum Offsets {
    None,
    Integers(Vec<i64>),
    Reals(Vec<f64>),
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
    arrays: HeaderMap<(u8, u8), (usize, &'a Part2Elements)>,
    collections: HeaderMap<u8, (usize, &'a [Part2McCollection])>,
    /// Whether a wavelet-based transform names a kernel that ATK defines.
    names_kernel: bool,
    kernels: HeaderMap<u8, (usize, &'a Part2Kernel)>,
    order: Option<(usize, &'a [u8])>,
    coding: Option<(usize, Part2ComponentTransform)>,
}

impl<'a> Definitions<'a> {
    fn new(header: &'a Part2Header) -> Result<Self> {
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
                        .set((*kind as u8, *index), (segment.offset, elements))?;
                }
                Part2SegmentContent::Kernel(kernel) => {
                    definitions
                        .kernels
                        .set(kernel.index, (segment.offset, kernel))?;
                }
                Part2SegmentContent::ComponentCollections { index, collections } => {
                    definitions.names_kernel |= collections.iter().any(|collection| {
                        matches!(
                            collection.operator,
                            Part2McOperator::Wavelet {
                                wavelet: Part2WaveletReference::Kernel(_),
                                ..
                            }
                        )
                    });
                    definitions
                        .collections
                        .set(*index, (segment.offset, collections))?;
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
        Ok(definitions)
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

/// The kinds of component transform that a COD selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Kinds {
    array: bool,
    wavelet: bool,
}

/// The arrays converted so far, by the offset of the marker segment that
/// holds each, so that every tile and collection that names one shares it.
#[derive(Default)]
struct Arrays {
    reals: BTreeMap<usize, Arc<Vec<f64>>>,
    /// The masks of an array for each count of columns that it is read with.
    masks: BTreeMap<(usize, usize), Arc<Masks>>,
    liftings: BTreeMap<usize, Arc<Lifting>>,
    filters: BTreeMap<FilterSource, Arc<Filter>>,
}

/// What defines the filter of a wavelet-based transform.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FilterSource {
    Irreversible97,
    Reversible53,
    /// The ATK marker segment at this offset.
    Segment(usize),
}

/// Resolves plans for the tiles of one codestream.
pub(crate) struct Resolver<'a> {
    siz: &'a SizMarker,
    main: Definitions<'a>,
    tiles: HeaderMap<u16, Option<Definitions<'a>>>,
    image_siz: SizMarker,
    /// The sampling factors of every codestream component, when they agree.
    common_sampling: Sampling,
    /// Whether the reconstructed components are described exactly as the
    /// codestream components, so that a tile may go untransformed.
    image_is_coded: bool,
    /// The plans of tiles without definitions of their own, by the kinds of
    /// transform that COD selects and the kind of samples that each codestream
    /// component holds.
    shared: BTreeMap<Kinds, BTreeMap<Vec<bool>, u32>>,
    arrays: Arrays,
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
        let components = depths
            .iter()
            .map(|depth| ComponentParameters {
                bits_per_sample: depth.bits_per_sample,
                signed: depth.signed,
                horizontal_separation: first.horizontal_separation,
                vertical_separation: first.vertical_separation,
            })
            .collect_header()?;
        let image_siz = SizMarker { components, ..*siz };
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
        let mut tiles = HeaderMap::default();
        for header in &signalling.tile_parts {
            if let Some(tile) = header.tile_index
                && header.tile_part_index == 0
            {
                tiles.set(tile, Some(Definitions::new(header)?))?;
            }
        }
        Ok(Self {
            siz,
            main: Definitions::new(&signalling.main)?,
            tiles,
            image_siz,
            common_sampling,
            image_is_coded,
            shared: BTreeMap::new(),
            arrays: Arrays::default(),
            plans: Vec::new(),
            sampled: false,
            plan_bytes: 0,
        })
    }

    /// The plan of tile `tile_index`, whose component `n` has irreversible
    /// wavelet coefficients where `irreversible[n]`. `None` leaves the tile to
    /// Part 1, whose component transform its COD may still select.
    pub(crate) fn tile(&mut self, tile_index: u16, irreversible: &[bool]) -> Result<Option<u32>> {
        let own = self.tiles.get_mut(&tile_index).and_then(Option::take);
        let in_force = InForce {
            tile: own.as_ref(),
            main: &self.main,
        };
        let (offset, coding) = in_force.get(|header| header.coding).ok_or(invalid(
            None,
            Some(Marker::Cod),
            "COD is required in the main header",
        ))?;
        let kinds = Kinds {
            array: matches!(
                coding,
                Part2ComponentTransform::Array | Part2ComponentTransform::ArrayAndWavelet
            ),
            wavelet: matches!(
                coding,
                Part2ComponentTransform::Wavelet | Part2ComponentTransform::ArrayAndWavelet
            ),
        };
        let transformed = kinds.array || kinds.wavelet;
        let order = in_force.get(|header| header.order);
        if transformed && order.is_none() {
            return Err(malformed(
                offset,
                Marker::Cod,
                "COD selects Part 2 component transforms, but no MCO marker segment applies to the tile",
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
        if !transformed {
            return Err(refused(
                offset,
                MCO,
                "transformation stages for a tile whose COD selects no Part 2 component transform are ambiguous",
            ));
        }
        let overrides = own.as_ref().is_some_and(|own| {
            own.transforms() || self.main.names_kernel && !own.kernels.is_empty()
        });
        let shared = self.shared.get(&kinds);
        if !overrides && let Some(plan) = shared.and_then(|plans| plans.get(irreversible)) {
            return Ok(Some(*plan));
        }
        let mut builder = Builder {
            in_force,
            kinds,
            arrays: &mut self.arrays,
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
            self.shared
                .entry(kinds)
                .or_default()
                .insert(irreversible.to_vec(), index);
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

const KIND_REFUSAL: &str =
    "a transformation stage of a kind that the COD of its tile does not select is ambiguous";

struct Builder<'a, 'b> {
    in_force: InForce<'a, 'b>,
    kinds: Kinds,
    arrays: &'b mut Arrays,
    plan_bytes: &'b mut usize,
}

impl<'a> Builder<'a, '_> {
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
        // The plan in a vector that may grow to twice its length, its stages,
        // and its inputs, whose kinds may also be the key that shares it.
        self.charge(4, 2, size_of::<TransformPlan>())?;
        self.charge(1, order.len(), size_of::<Stage>())?;
        self.charge(2, inputs.len(), size_of::<Row>() + size_of::<bool>())?;
        let mut stages = Vec::new();
        stages
            .try_reserve_exact(order.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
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
        let shape = StorageShape::of(&inputs, &stages);
        if shape.run_length().is_none() {
            return Err(refused(
                order_offset,
                MCO,
                "the component transforms of a tile need more working storage than the decoder allows a thread",
            ));
        }
        Ok(TransformPlan {
            inputs,
            stages,
            shape,
        })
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
            .map_err(|_| CodestreamError::allocation_failed())?;
        for collection in collections {
            // Its inputs, outputs and offsets.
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
                        Operator::Matrix { .. } | Operator::Dependency { .. } => true,
                        Operator::IntegerOffsets(_) | Operator::Lifting { .. } => false,
                        Operator::Wavelet { wavelet, .. } => !wavelet.reversible(),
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
    /// `real` (J.3).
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
            Part2McOperator::Wavelet {
                wavelet,
                levels,
                origin,
            } => return self.wavelet(offset, collection, real, wavelet, levels, origin),
        };
        if array.is_none() && collection.offsets.is_none() {
            return Ok(Operator::Copy);
        }
        if !self.kinds.array {
            return Err(refused(offset, MCC, KIND_REFUSAL));
        }
        if reversible && real {
            return Err(refused(offset, MCC, REVERSIBLE_REFUSAL));
        }
        let (inputs, outputs) = (collection.inputs.len(), collection.outputs.len());
        let offsets = self.offsets(offset, collection)?;
        let array = array
            .map(|index| self.find(offset, kind, index))
            .transpose()?;
        // An array is converted once, however many collections name it.
        if reversible {
            let offsets = offsets
                .map(|(at, elements)| integers(at, elements))
                .transpose()?;
            let Some((at, elements)) = array else {
                return Ok(offsets.map_or(Operator::Copy, Operator::IntegerOffsets));
            };
            let layout = match kind {
                Part2ArrayKind::Dependency => Layout::Dependency,
                _ => Layout::Decorrelation,
            };
            if !self.arrays.liftings.contains_key(&at) {
                self.charge(1, Lifting::mask_bytes(inputs), 1)?;
                let lifting = Lifting::new(at, elements, layout, inputs)?;
                self.arrays.liftings.insert(at, Arc::new(lifting));
            }
            let steps = Arc::clone(&self.arrays.liftings[&at]);
            steps
                .fits(layout, inputs)
                .map_err(|message| malformed(at, MCT, message))?;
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
        if kind == Part2ArrayKind::Dependency {
            if Some(elements.len()) != dependency_elements(inputs) {
                return Err(malformed(at, MCT, DEPENDENCY_COUNT));
            }
            return Ok(Operator::Dependency {
                array: self.array(at, elements, inputs, inputs, dependency_row)?,
                offsets,
            });
        }
        if Some(elements.len()) != inputs.checked_mul(outputs) {
            return Err(malformed(
                at,
                MCT,
                "an irreversible decorrelation array must hold one element for each pair of an output and an input",
            ));
        }
        Ok(Operator::Matrix {
            matrix: Some(self.array(at, elements, outputs, inputs, |elements, row| {
                &elements[row * inputs..][..inputs]
            })?),
            offsets,
        })
    }

    /// The wavelet-based transform of one collection (J.3.2).
    fn wavelet(
        &mut self,
        offset: usize,
        collection: &Part2McCollection,
        real: bool,
        wavelet: Part2WaveletReference,
        levels: u8,
        origin: u32,
    ) -> Result<Operator> {
        if !self.kinds.wavelet {
            return Err(refused(offset, MCC, KIND_REFUSAL));
        }
        let filter = self.filter(offset, wavelet)?;
        let reversible = filter.reversible;
        if reversible && real {
            return Err(refused(offset, MCC, REVERSIBLE_REFUSAL));
        }
        let offsets = match self.offsets(offset, collection)? {
            None => Offsets::None,
            Some((at, elements)) if reversible => Offsets::Integers(integers(at, elements)?),
            Some((at, elements)) => Offsets::Reals(reals(at, elements)?),
        };
        self.charge(1, collection.inputs.len(), size_of::<u16>())?;
        Ok(Operator::Wavelet {
            wavelet: Wavelet::new(filter, levels, origin, collection.inputs.len())?,
            offsets,
        })
    }

    /// The filter that a wavelet-based transform of the stage at `offset`
    /// names.
    fn filter(&mut self, offset: usize, wavelet: Part2WaveletReference) -> Result<Arc<Filter>> {
        let (source, kernel) = match wavelet {
            Part2WaveletReference::Irreversible97 => (FilterSource::Irreversible97, None),
            Part2WaveletReference::Reversible53 => (FilterSource::Reversible53, None),
            Part2WaveletReference::Kernel(index) => {
                let (at, kernel) = self
                    .in_force
                    .get(|header| header.kernels.get(&index).copied())
                    .ok_or(malformed(
                        offset,
                        MCC,
                        "a component collection names a wavelet kernel that no ATK marker segment defines for the tile",
                    ))?;
                (FilterSource::Segment(at), Some((at, kernel)))
            }
        };
        if let Some(filter) = self.arrays.filters.get(&source) {
            return Ok(Arc::clone(filter));
        }
        let filter = Arc::new(match kernel {
            Some((at, kernel)) => {
                let kernel = Kernel::new(kernel, at)?;
                self.charge(2, 2, kernel.retained_bytes())?;
                Filter::new(&kernel)
            }
            None => Filter::part1(source == FilterSource::Reversible53),
        });
        self.arrays.filters.insert(source, Arc::clone(&filter));
        Ok(filter)
    }

    /// The array that `index` names for a collection of the stage at
    /// `offset`, with the offset of its marker segment.
    fn find(
        &self,
        offset: usize,
        kind: Part2ArrayKind,
        index: u8,
    ) -> Result<(usize, &'a Part2Elements)> {
        self.in_force
            .get(|header| header.arrays.get(&(kind as u8, index)).copied())
            .ok_or(malformed(
                offset,
                MCC,
                "a component collection names an array that no MCT marker segment defines for the tile",
            ))
    }

    /// The offset array of a collection, one element for each output.
    fn offsets(
        &self,
        offset: usize,
        collection: &Part2McCollection,
    ) -> Result<Option<(usize, &'a Part2Elements)>> {
        let Some(index) = collection.offsets else {
            return Ok(None);
        };
        let (at, elements) = self.find(offset, Part2ArrayKind::Offset, index)?;
        if elements.len() != collection.outputs.len() {
            return Err(malformed(
                at,
                MCT,
                "an offset array must hold one element for each output of its collection",
            ));
        }
        Ok(Some((at, elements)))
    }

    /// The real elements of the array at `at`, read as `rows` rows of up to
    /// `columns` elements that `row` finds.
    fn array(
        &mut self,
        at: usize,
        elements: &Part2Elements,
        rows: usize,
        columns: usize,
        row: impl Fn(&[f64], usize) -> &[f64],
    ) -> Result<Array> {
        let elements = match self.arrays.reals.entry(at) {
            Entry::Occupied(entry) => Arc::clone(entry.get()),
            Entry::Vacant(entry) => Arc::clone(entry.insert(Arc::new(reals(at, elements)?))),
        };
        if !self.arrays.masks.contains_key(&(at, columns)) {
            self.charge(1, Masks::bytes(rows, columns), 1)?;
            let mut masks = Masks::new(columns);
            for index in 0..rows {
                masks.push(row(&elements, index).iter().map(|element| *element != 0.0));
            }
            self.arrays.masks.insert((at, columns), Arc::new(masks));
        }
        Ok(Array {
            elements,
            masks: Arc::clone(&self.arrays.masks[&(at, columns)]),
        })
    }
}

const REVERSIBLE_REFUSAL: &str =
    "a reversible component transform of irreversibly transformed samples is not defined";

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

/// The integer elements that a reversible transform needs (J.3.1.1.3 and
/// J.3.1.2.3).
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
    /// The samples of each component that the 5-3 transform reconstructs, in
    /// the order of [`Selection::coded`].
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StorageShape {
    /// The most components that any stage reads or writes.
    rows: usize,
    /// Whether any component holds integers, and whether any holds real
    /// numbers.
    integer: bool,
    real: bool,
    /// The most inputs, repeated ones included, that a reversible and an
    /// irreversible transform gather.
    lifted: usize,
    multiplied: usize,
}

impl StorageShape {
    /// What the `stages` of a plan with the components `inputs` need.
    fn of(inputs: &[Row], stages: &[Stage]) -> Self {
        let mut shape = Self::default();
        for rows in core::iter::once(inputs).chain(stages.iter().map(|stage| &stage.rows[..])) {
            shape.rows = shape.rows.max(rows.len());
            for row in rows {
                shape.real |= row.real;
                shape.integer |= !row.real;
            }
        }
        for collection in stages.iter().flat_map(|stage| &stage.collections) {
            let gathered = match &collection.operator {
                Operator::Matrix { .. } | Operator::Dependency { .. } => &mut shape.multiplied,
                Operator::Lifting { .. } => &mut shape.lifted,
                Operator::Wavelet { wavelet, .. } if wavelet.reversible() => &mut shape.lifted,
                Operator::Wavelet { .. } => &mut shape.multiplied,
                Operator::Copy | Operator::IntegerOffsets(_) => continue,
            };
            *gathered = collection.inputs.len().max(*gathered);
        }
        shape
    }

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
pub(crate) struct Storage {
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
        .map_err(|_| CodestreamError::allocation_failed())?;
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
}

impl TransformPlan {
    fn outputs(&self) -> &[Row] {
        self.stages
            .last()
            .map_or(self.inputs.as_slice(), |stage| stage.rows.as_slice())
    }

    /// The storage of one thread that transforms `samples` positions.
    pub(crate) fn storage(&self, samples: usize) -> Result<Storage> {
        self.shape.reserve(samples)
    }

    /// The samples that [`Self::storage`] clears.
    pub(crate) fn storage_samples(&self, samples: usize) -> usize {
        self.shape
            .run_length()
            .map_or(0, |length| length.min(samples) * self.shape.runs())
    }

    /// Transform `samples` positions, from `start`, of the components that
    /// have `sampling` into the image components of `outputs`, which must all
    /// have it too and belong to `selection`. `check` runs before each short
    /// run and stops the transform when it fails.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn evaluate(
        &self,
        selection: &Selection,
        sampling: (u8, u8),
        coded: CodedPlanes<'_>,
        start: usize,
        samples: usize,
        outputs: &mut [ImageRun<'_>],
        storage: &mut Storage,
        check: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        let Storage {
            stride,
            current,
            next,
            scratch,
        } = storage;
        let mut position = 0;
        while position < samples {
            check()?;
            let run = (*stride).min(samples - position);
            let inputs = on(&selection.inputs, Some(sampling), |input| input.0);
            self.load(inputs, coded, start + position, run, current)?;
            let mut available = self.inputs.as_slice();
            for (stage, selected) in self.stages.iter().zip(&selection.stages) {
                for null in &selected.nulls {
                    next.integer(usize::from(*null), run).fill(0);
                }
                // Collections of null components alone contribute to every
                // grid.
                for sampling in [None, Some(sampling)] {
                    for selected in on(&selected.collections, sampling, |own| own.sampling) {
                        stage.collections[selected.collection]
                            .apply(selected, available, current, next, run, scratch)?;
                    }
                }
                core::mem::swap(current, next);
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

    /// Copy one run of the codestream components `inputs`, each with its
    /// slot in `coded`.
    fn load(
        &self,
        inputs: &[(Sampling, u16, u16)],
        coded: CodedPlanes<'_>,
        start: usize,
        run: usize,
        rows: &mut Rows,
    ) -> Result<()> {
        for (_, component, slot) in inputs {
            let (index, slot) = (usize::from(*component), usize::from(*slot));
            let row = self
                .inputs
                .get(index)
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

impl CollectionScratch {
    /// Copy one run of the integer inputs in `components` of `current`, each
    /// to the row that goes with it. Return the largest magnitude.
    fn gather_integers(
        &mut self,
        components: impl Iterator<Item = (usize, usize)>,
        current: &mut Rows,
        run: usize,
    ) -> Result<u64> {
        let stride = current.stride;
        let mut largest = 0;
        for (row, component) in components {
            let samples = current.integer(component, run);
            largest = largest.max(largest_magnitude(samples)?);
            self.integers[row * stride..][..run].copy_from_slice(samples);
        }
        Ok(largest)
    }

    /// The same for the inputs of an irreversible transform.
    fn gather_reals(
        &mut self,
        components: impl Iterator<Item = (usize, usize)>,
        available: &[Row],
        current: &mut Rows,
        run: usize,
    ) {
        for (row, component) in components {
            let gathered = &mut self.reals[row * current.stride..][..run];
            if available[component].real {
                gathered.copy_from_slice(current.real(component, run));
            } else {
                for (gathered, sample) in gathered.iter_mut().zip(current.integer(component, run)) {
                    *gathered = *sample as f64;
                }
            }
        }
    }
}

/// Copy each integer of `samples` plus `offset` to `output`.
fn shift_integers(output: &mut [i64], samples: &[i64], offset: i64) -> Result<()> {
    for (output, sample) in output.iter_mut().zip(samples) {
        *output = sample + offset;
    }
    largest_magnitude(output).map(|_| ())
}

impl Collection {
    /// Write the outputs of `selected` for one run.
    fn apply(
        &self,
        selected: &CollectionSelection,
        available: &[Row],
        current: &mut Rows,
        next: &mut Rows,
        run: usize,
        scratch: &mut CollectionScratch,
    ) -> Result<()> {
        let stride = current.stride;
        // The positions that the request needs, each with its component.
        let inputs = selected.inputs.iter().map(|position| {
            let position = usize::from(*position);
            (position, usize::from(self.inputs[position]))
        });
        let outputs = selected.outputs.iter().map(|position| {
            let position = usize::from(*position);
            (position, usize::from(self.outputs[position]))
        });
        match &self.operator {
            Operator::Copy => {
                for (position, output) in outputs {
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
                for (position, output) in outputs {
                    let input = current.integer(usize::from(self.inputs[position]), run);
                    shift_integers(next.integer(output, run), input, offsets[position])?;
                }
            }
            Operator::Matrix { matrix, offsets } => {
                scratch.gather_reals(inputs, available, current, run);
                for (position, output) in outputs {
                    let output = next.real(output, run);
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
                            let elements = &matrix.elements[position * columns..][..columns];
                            for input in &selected.inputs {
                                let element = elements[usize::from(*input)];
                                if element != 0.0 {
                                    add(usize::from(*input), element);
                                }
                            }
                        }
                        None if position < self.inputs.len() => add(position, 1.0),
                        None => {}
                    }
                }
            }
            Operator::Dependency { array, offsets } => {
                scratch.gather_reals(inputs, available, current, run);
                // W_j = Y_j + sum of t_ji W_i over i < j, where Y_j is the input
                // plus its offset.
                for position in &selected.inputs {
                    let position = usize::from(*position);
                    let (earlier, rest) = scratch.reals.split_at_mut(position * stride);
                    let row = &mut rest[..run];
                    if let Some(offsets) = offsets {
                        row.iter_mut()
                            .for_each(|sample| *sample += offsets[position]);
                    }
                    let elements = dependency_row(&array.elements, position);
                    for (element, input) in elements.iter().zip(earlier.chunks_exact(stride)) {
                        if *element != 0.0 {
                            for (sample, input) in row.iter_mut().zip(input) {
                                *sample += element * input;
                            }
                        }
                    }
                }
                for (position, output) in outputs {
                    next.real(output, run)
                        .copy_from_slice(&scratch.reals[position * stride..][..run]);
                }
            }
            Operator::Lifting { steps, offsets } => {
                let Steps::Lifting(needed) = &selected.steps else {
                    return Err(CodestreamError::SizeOverflow);
                };
                let mut largest = scratch.gather_integers(inputs, current, run)?;
                let offset =
                    |position: usize| offsets.as_ref().map_or(0, |offsets| offsets[position]);
                let before = steps.layout() == Layout::Dependency;
                if before {
                    for position in &selected.inputs {
                        let position = usize::from(*position);
                        let row = &mut scratch.integers[position * stride..][..run];
                        row.iter_mut()
                            .for_each(|sample| *sample += offset(position));
                        largest = largest.max(largest_magnitude(row)?);
                    }
                }
                steps.apply(
                    needed,
                    &mut scratch.integers,
                    stride,
                    run,
                    largest,
                    &mut scratch.sums,
                )?;
                for (position, output) in outputs {
                    let samples = &scratch.integers[position * stride..][..run];
                    let after = if before { 0 } else { offset(position) };
                    shift_integers(next.integer(output, run), samples, after)?;
                }
            }
            Operator::Wavelet { wavelet, offsets } => {
                let Steps::Wavelet(ranks) = &selected.steps else {
                    return Err(CodestreamError::SizeOverflow);
                };
                let coefficients =
                    inputs.map(|(input, component)| (wavelet.position(input), component));
                if wavelet.reversible() {
                    scratch.gather_integers(coefficients, current, run)?;
                    wavelet.apply_integer(ranks, &mut scratch.integers, stride, run)?;
                } else {
                    scratch.gather_reals(coefficients, available, current, run);
                    wavelet.apply_real(ranks, &mut scratch.reals, stride, run);
                }
                for (position, output) in outputs {
                    let samples = position * stride..position * stride + run;
                    if wavelet.reversible() {
                        let offset = match offsets {
                            Offsets::Integers(offsets) => offsets[position],
                            _ => 0,
                        };
                        let samples = &scratch.integers[samples];
                        shift_integers(next.integer(output, run), samples, offset)?;
                    } else {
                        let offset = match offsets {
                            Offsets::Reals(offsets) => offsets[position],
                            _ => 0.0,
                        };
                        let output = next.real(output, run);
                        for (output, sample) in output.iter_mut().zip(&scratch.reals[samples]) {
                            *output = sample + offset;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
