//! Irreversible array-based component decorrelation (ISO/IEC 15444-2 Annex J,
//! J.2.1 and J.3.1.1): the codestream has other components than the image, and
//! arrays make the image's from them in stages.
//!
//! The caller gives what a decoder does. [`Plan`] works out what the encoder
//! must do for it: it composes the stages into one matrix and one offset for
//! each image component, inverts the matrix by least squares, and gives each
//! codestream component the depth that holds whatever the image can make of
//! it. The rest of the encoder then takes the codestream components as if they
//! were the image's, and has their samples from [`Planes`].
//!
//! Clauses and PDF pages in this module are those of ISO/IEC 15444-2:2021,
//! retrieval revision `cfb91bb6371f797e23b4a589faa555746fef4be6`.
//! `docs/part2-encoding.md` records the model and the readings chosen.

use alloc::vec::Vec;
use core::mem::size_of;

use super::{
    Execution, GeneralEncodeComponent, GeneralEncodeError, GeneralEncodeImage, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodeProfile, MAX_COMPONENTS, MAX_PRECISION, Part, Rect, Result, Source, Store,
    TileGrid, check_grid, check_limit, check_plane, invalid, load_samples, numbered, put_u16,
    reserve, to_usize,
};
use crate::part2::Part2ComponentDepth;

const MCT: u16 = 0xff74;
const MCC: u16 = 0xff75;
const MCO: u16 = 0xff77;
const CBD: u16 = 0xff78;

/// Imcc and Imct number stages and arrays from 1 to 255.
const MAX_NUMBER: usize = 255;
/// Qmcc counts the collections of a stage up to one less than there may be
/// components (Table A.34, PDF page 44).
const MAX_COLLECTIONS: u64 = 16_383;
/// The most array elements, component indices and collections of all stages
/// together, and the most weights that their product may have.
const MAX_ELEMENTS: u64 = 1 << 21;
/// The most multiplications that composing the stages may take, and inverting
/// the product: 1024 components that all depend on one another.
const MAX_WORK: u64 = 1 << 30;
/// How much smaller than a column of the matrix the part of it may be, as a
/// ratio of squares, that no other column accounts for.
const LEAST_INDEPENDENCE: f64 = 1.0 / (1_u64 << 52) as f64;
/// How far arithmetic alone may move a decoded sample, before quantisation.
const MOST_ERROR: f64 = 1.0 / 64.0;
/// Half the distance from one to the next `f64`.
const ROUNDING: f64 = 1.0 / (1_u64 << 53) as f64;
/// Samples transformed between two checks of the stop flag.
const RUN: usize = 1 << 12;

const STAGES: &str = "component_stages";

/// The elements of an array of a component collection, in one of the four types
/// of Table A.33 (PDF page 42), which is the one written.
///
/// Every element must be finite. Two of these are equal when they have the same
/// bytes in the codestream.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum GeneralEncodeArray<'a> {
    /// Signed 16-bit integers.
    Signed16(&'a [i16]),
    /// Signed 32-bit integers.
    Signed32(&'a [i32]),
    /// 32-bit floating point.
    Float32(&'a [f32]),
    /// 64-bit floating point.
    Float64(&'a [f64]),
}

impl PartialEq for GeneralEncodeArray<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Signed16(own), Self::Signed16(other)) => own == other,
            (Self::Signed32(own), Self::Signed32(other)) => own == other,
            (Self::Float32(own), Self::Float32(other)) => own
                .iter()
                .map(|value| value.to_bits())
                .eq(other.iter().map(|value| value.to_bits())),
            (Self::Float64(own), Self::Float64(other)) => own
                .iter()
                .map(|value| value.to_bits())
                .eq(other.iter().map(|value| value.to_bits())),
            _ => false,
        }
    }
}

impl Eq for GeneralEncodeArray<'_> {}

impl GeneralEncodeArray<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Signed16(elements) => elements.len(),
            Self::Signed32(elements) => elements.len(),
            Self::Float32(elements) => elements.len(),
            Self::Float64(elements) => elements.len(),
        }
    }

    /// An element of an admitted array.
    fn at(&self, place: usize) -> f64 {
        match self {
            Self::Signed16(elements) => elements[place].into(),
            Self::Signed32(elements) => elements[place].into(),
            Self::Float32(elements) => elements[place].into(),
            Self::Float64(elements) => elements[place],
        }
    }

    fn is_finite(&self) -> bool {
        match self {
            Self::Signed16(_) | Self::Signed32(_) => true,
            Self::Float32(elements) => elements.iter().all(|element| element.is_finite()),
            Self::Float64(elements) => elements.iter().all(|element| element.is_finite()),
        }
    }

    /// The element type in Imct (Table A.33), and the bytes of an element.
    const fn element_type(&self) -> (u16, usize) {
        match self {
            Self::Signed16(_) => (0, 2),
            Self::Signed32(_) => (1, 4),
            Self::Float32(_) => (2, 4),
            Self::Float64(_) => (3, 8),
        }
    }

    fn put(&self, places: core::ops::Range<usize>, output: &mut Vec<u8>) {
        match self {
            Self::Signed16(elements) => elements[places]
                .iter()
                .for_each(|element| output.extend(element.to_be_bytes())),
            Self::Signed32(elements) => elements[places]
                .iter()
                .for_each(|element| output.extend(element.to_be_bytes())),
            Self::Float32(elements) => elements[places]
                .iter()
                .for_each(|element| output.extend(element.to_be_bytes())),
            Self::Float64(elements) => elements[places]
                .iter()
                .for_each(|element| output.extend(element.to_be_bytes())),
        }
    }
}

/// Components that a decoder makes from others: each output is the sum of the
/// inputs, each times an element of the array, plus an offset (Equation J-2,
/// PDF page 137).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeComponentCollection<'a> {
    /// The components that go in, by their index among those that the stage
    /// has: the codestream's in the first stage, or what the stage before made.
    pub inputs: &'a [u16],
    /// The components that come out, by their index among those that the next
    /// stage has, or among the image's in the last stage.
    pub outputs: &'a [u16],
    /// The weight of each input in each output: those of the first output, in
    /// the order of `inputs`, then those of the second, and so on. `None` makes
    /// each output the input of the same place, and zero where there is none.
    pub array: Option<GeneralEncodeArray<'a>>,
    /// What to add to each output, or `None` for nothing.
    pub offsets: Option<GeneralEncodeArray<'a>>,
}

impl<'a> GeneralEncodeComponentCollection<'a> {
    /// A collection that hands its inputs on as its outputs.
    #[must_use]
    pub const fn new(inputs: &'a [u16], outputs: &'a [u16]) -> Self {
        Self {
            inputs,
            outputs,
            array: None,
            offsets: None,
        }
    }

    /// Returns this collection with `array` set.
    #[must_use]
    pub const fn with_array(mut self, array: GeneralEncodeArray<'a>) -> Self {
        self.array = Some(array);
        self
    }

    /// Returns this collection with `offsets` set.
    #[must_use]
    pub const fn with_offsets(mut self, offsets: GeneralEncodeArray<'a>) -> Self {
        self.offsets = Some(offsets);
        self
    }

    fn offset(&self, row: usize) -> f64 {
        self.offsets.map_or(0.0, |offsets| offsets.at(row))
    }

    /// The inputs that an output is made of, each with its weight.
    fn row(&self, row: usize) -> impl Iterator<Item = (usize, f64)> {
        let inputs = self.inputs;
        let places = match self.array {
            Some(_) => 0..inputs.len(),
            None => row.min(inputs.len())..(row + 1).min(inputs.len()),
        };
        let array = self.array;
        places
            .map(move |place| {
                let weight = array.map_or(1.0, |array| array.at(row * inputs.len() + place));
                (usize::from(inputs[place]), weight)
            })
            .filter(|(_, weight)| *weight != 0.0)
    }
}

/// One transformation stage of a decoder: component collections that take the
/// components it has, and together make those of the next stage, or of the
/// image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeComponentStage<'a> {
    /// The collections, of which there may be 16,383. Each component that the
    /// stage has goes into one or more, and none comes out of two.
    pub collections: &'a [GeneralEncodeComponentCollection<'a>],
}

impl<'a> GeneralEncodeComponentStage<'a> {
    /// A stage of `collections`.
    #[must_use]
    pub const fn new(collections: &'a [GeneralEncodeComponentCollection<'a>]) -> Self {
        Self { collections }
    }
}

/// The depth, in bits, of each component that the codestream has for `image`
/// with `part2`. Sample planes may be empty.
///
/// Component stages give the codestream signed components whose depths hold
/// whatever the image's can make of them, or are one short of its highest value
/// where that is just half the range of the depth. A step of
/// [`GeneralEncodeStep`](super::GeneralEncodeStep) is relative to that depth, so
/// components of the same exponent and mantissa have steps of the same size
/// where their depths are the same, and twice as large for each bit more.
///
/// # Errors
/// As [`encode_with_markers`](super::encode_with_markers) for the stages.
pub fn component_depths(
    image: &GeneralEncodeImage<'_>,
    part2: &GeneralEncodePart2<'_>,
) -> Result<Vec<u8>> {
    let execution = Execution::new(&super::GeneralEncodeControl::default())?;
    let options = GeneralEncodeOptions::default();
    let mut depths = Vec::new();
    if part2.component_stages.is_empty() {
        reserve(&mut depths, image.components.len())?;
        depths.extend(
            numbered(image)
                .map(|(index, _)| part2.coded(index, image, &options).depth.bits_per_sample),
        );
        return Ok(depths);
    }
    if image.components.is_empty() || image.components.len() > MAX_COMPONENTS {
        return Err(invalid(
            "component count",
            "an image has 1 to 16384 components",
        ));
    }
    let plan = Plan::resolve(image, part2, &execution)?;
    reserve(&mut depths, plan.components.len())?;
    depths.extend(plan.components.iter().map(|own| own.bits_per_sample));
    Ok(depths)
}

/// The rows of a matrix without its zeros.
struct Rows<'e> {
    /// Where each row starts and ends in `weights`.
    spans: Store<'e, (usize, usize)>,
    /// A column and its weight.
    weights: Store<'e, (u16, f64)>,
}

impl Rows<'_> {
    fn row(&self, index: usize) -> &[(u16, f64)] {
        let (start, end) = self.spans[index];
        &self.weights[start..end]
    }

    fn len(&self) -> usize {
        self.spans.len()
    }
}

/// Storage for a plan, with the most that it held at once.
struct Room<'e> {
    execution: &'e Execution<'e>,
    peak: usize,
}

impl<'e> Room<'e> {
    /// Room for exactly `count` items, which must not grow.
    fn of<T>(&mut self, count: usize) -> Result<Store<'e, T>> {
        let mut store = Store::new(self.execution);
        store.room(count)?;
        self.peak = self.peak.max(self.execution.held());
        Ok(store)
    }

    fn filled<T: Clone>(&mut self, count: usize, item: T) -> Result<Store<'e, T>> {
        let mut store = self.of(count)?;
        store.resize(count, item);
        Ok(store)
    }
}

/// Sets of components that are joined two at a time.
struct Sets<'e>(Store<'e, u16>);

impl<'e> Sets<'e> {
    fn new(room: &mut Room<'e>, count: usize) -> Result<Self> {
        let mut parents = room.of(count)?;
        parents.extend((0_u16..).take(count));
        Ok(Self(parents))
    }

    /// The least component of a set.
    fn first(&mut self, component: u16) -> u16 {
        let mut component = component;
        loop {
            let parent = self.0[usize::from(component)];
            if parent == component {
                return component;
            }
            let above = self.0[usize::from(parent)];
            self.0[usize::from(component)] = above;
            component = above;
        }
    }

    fn join(&mut self, one: u16, other: u16) {
        let (one, other) = (self.first(one), self.first(other));
        self.0[usize::from(one.max(other))] = one.min(other);
    }
}

/// What the stages make of an image, and the encoder of its samples.
pub(super) struct Plan<'e> {
    /// The image, and the extensions asked for.
    pub(super) image: GeneralEncodeImage<'e>,
    pub(super) part2: GeneralEncodePart2<'e>,
    /// The codestream's components, whose samples [`Planes`] has.
    components: Store<'e, GeneralEncodeComponent<'e>>,
    /// What each of them uses of Part 2 besides, or none.
    extensions: Store<'e, GeneralEncodePart2Component<'e>>,
    /// The codestream components in each image component.
    inverse: Rows<'e>,
    /// The image components in each codestream component, whose samples are as
    /// [`load_samples`] gives them, and what to add then.
    forward: Rows<'e>,
    constants: Store<'e, f64>,
    /// The square of the range of each codestream component that errors in the
    /// image count in fractions of.
    ranges: Store<'e, f64>,
    /// The codestream component that is the first to need an image component,
    /// or their number where none is, and that image component, in order.
    loads: Store<'e, (u16, u16)>,
    /// The last to need one, and that image component, in order.
    drops: Store<'e, (u16, u16)>,
    /// The arrays of all collections, and those of their offsets.
    arrays: [Numbered<'e>; 2],
    /// The working bytes held while this was made, at their most, and since.
    pub(super) peak: usize,
    pub(super) kept: usize,
}

impl<'e> Plan<'e> {
    /// The plan of an image that has stages, or `None` for one without. It
    /// makes every check of the image's planes that needs no sample, and every
    /// one of the stages.
    pub(super) fn new(
        image: &GeneralEncodeImage<'e>,
        options: &GeneralEncodeOptions,
        markers: &GeneralEncodeMarkers<'e>,
        execution: &'e Execution<'e>,
    ) -> Result<Option<Self>> {
        let part2 = markers.part2;
        if part2.component_stages.is_empty() {
            return Ok(None);
        }
        let grid = check_grid(image, options)?;
        part2.check(image, options, markers.quality_layers)?;
        if part2.dc_offsets.is_some() {
            // Annex B (PDF page 53) and J.2 (page 130).
            return Err(invalid(
                "dc_offsets",
                "component stages have offsets of their own in the place of DC offsets",
            ));
        }
        if options.component_transform {
            // Table A.8 (PDF page 29).
            return Err(invalid(
                "component_transform",
                "component stages take the place of the component transform of Part 1",
            ));
        }
        if options.profile != GeneralEncodeProfile::Unrestricted {
            return Err(invalid(
                "part2",
                "a cinema profile has no extension of Part 2",
            ));
        }
        for (index, component) in numbered(image) {
            let bits = part2.coded(index, image, options).depth.bits_per_sample;
            check_plane(index, component, bits, false, &grid)?;
        }
        let plan = Self::resolve(image, &part2, execution)?;
        let count = plan.components.len();
        for (index, component) in numbered(image) {
            let refuse = |parameter, message| {
                Err(GeneralEncodeError::InvalidParameter {
                    parameter,
                    component: Some(index),
                    message,
                })
            };
            if usize::from(index) < count {
                if component.quantization.is_reversible() {
                    return refuse(
                        "quantization",
                        "component stages make values between whole numbers, which need the irreversible transform",
                    );
                }
                continue;
            }
            if component.region.is_some() {
                return refuse("region", NO_COMPONENT);
            }
            if let Some(own) = part2.components.get(usize::from(index)) {
                if own.deadzone.is_used() {
                    return refuse("deadzone", NO_COMPONENT);
                }
                if own.trellis {
                    return refuse("trellis", NO_COMPONENT);
                }
                if own.decomposition.is_some() {
                    return refuse("decomposition", NO_COMPONENT);
                }
                if own.kernel.is_some() {
                    return refuse("kernel", NO_COMPONENT);
                }
            }
        }
        if count < image.components.len()
            && matches!(
                markers.quality_layers,
                GeneralEncodeLayers::PsnrMillidecibels(_)
            )
        {
            return Err(invalid(
                "quality_layers",
                "layers of a target quality do not count what fewer components than the image's leave out of it",
            ));
        }
        Ok(Some(plan))
    }

    /// The image of the codestream's components, and what goes beside it, for
    /// the rest of the encoder.
    pub(super) fn coded<'s>(
        &'s self,
        markers: &GeneralEncodeMarkers<'s>,
    ) -> (GeneralEncodeImage<'s>, GeneralEncodeMarkers<'s>) {
        let image = GeneralEncodeImage {
            components: &self.components,
            ..self.image
        };
        let part2 = GeneralEncodePart2 {
            bypass_start: self.part2.bypass_start,
            ..GeneralEncodePart2::default().with_components(&self.extensions)
        };
        (image, markers.with_part2(part2))
    }

    /// Work the stages out for an image whose count of components is admitted.
    fn resolve(
        image: &GeneralEncodeImage<'e>,
        part2: &GeneralEncodePart2<'e>,
        execution: &'e Execution<'e>,
    ) -> Result<Self> {
        let stages = part2.component_stages;
        let mut room = Room { execution, peak: 0 };
        let count = check_structure(stages, image.components.len())?;
        let options = GeneralEncodeOptions::default();
        let arrays = [
            Numbered::new(&mut room, stages, |own| own.array)?,
            Numbered::new(&mut room, stages, |own| own.offsets)?,
        ];
        let mut depths = room.of(image.components.len())?;
        for (index, _) in numbered(image) {
            let depth = part2.coded(index, image, &options).depth;
            if !(1..=MAX_PRECISION).contains(&depth.bits_per_sample) {
                return Err(GeneralEncodeError::InvalidParameter {
                    parameter: "bits_per_sample",
                    component: Some(index),
                    message: "precision must be 1 to 27 bits",
                });
            }
            depths.push(depth);
        }
        let separations = separations(&mut room, stages, image, count)?;
        let (inverse, offsets) = compose(&mut room, stages, count)?;
        let forward = invert(&mut room, &inverse, count)?;
        let mut constants = room.of(count)?;
        let mut farthest = room.of(count)?;
        for component in 0..count {
            execution.check()?;
            let (constant, far) = extent(forward.row(component), &depths, &offsets);
            constants.push(constant);
            farthest.push(far);
        }
        let error = arithmetic_error(&mut room, stages, &farthest)?
            + inversion_error(&mut room, &inverse, &forward, &farthest)?;
        // Not a number is no better.
        if error.is_nan() || error > MOST_ERROR {
            return Err(invalid(
                STAGES,
                "the arrays are too near ones without an inverse, or too uneven, for the image to come back",
            ));
        }
        let mut components = room.of(count)?;
        for ((index, own), far) in numbered(image).zip(&*farthest) {
            let bits_per_sample = signed_depth(*far).ok_or(GeneralEncodeError::InvalidParameter {
                parameter: STAGES,
                component: Some(index),
                message: "the image makes values of more than 27 bits of a codestream component",
            })?;
            let (horizontal_separation, vertical_separation) = separations[usize::from(index)];
            components.push(GeneralEncodeComponent {
                bits_per_sample,
                signed: true,
                horizontal_separation,
                vertical_separation,
                samples: &[],
                stride_bytes: usize::MAX,
                step_bytes: None,
                big_endian: false,
                ..*own
            });
        }
        let mut extensions = room.of(count.min(part2.components.len()))?;
        extensions.extend(
            part2
                .components
                .iter()
                .take(count)
                .map(|own| own.with_point_transform(super::GeneralEncodePointTransform::None)),
        );
        let ranges = ranges(&mut room, &inverse, &depths, count)?;
        let (loads, drops) = uses(&mut room, &forward, depths.len())?;
        drop((depths, offsets, farthest, separations));
        Ok(Self {
            image: *image,
            part2: *part2,
            components,
            extensions,
            inverse,
            forward,
            constants,
            ranges,
            loads,
            drops,
            arrays,
            peak: room.peak,
            kept: execution.held(),
        })
    }

    /// The square of the range that errors in a codestream component count in
    /// fractions of, so that they count as those that they make in the image.
    pub(super) fn range(&self, component: u16) -> f64 {
        self.ranges[usize::from(component)]
    }

    /// The squared error in the image component `index` when each codestream
    /// component has its error of `errors`, none of which depends on another.
    pub(super) fn image_error(&self, index: usize, errors: impl Fn(usize) -> f64) -> f64 {
        self.inverse
            .row(index)
            .iter()
            .map(|&(component, weight)| weight * weight * errors(component.into()))
            .sum()
    }

    /// The bytes that a tile's planes take at their most.
    pub(super) fn plane_bytes(&self, tile: Rect) -> u64 {
        let samples = |component: &GeneralEncodeComponent<'_>| {
            let rect = tile.sampled(component.separation());
            rect.width() * rect.height()
        };
        let own = |image: u16| 4 * samples(&self.image.components[usize::from(image)]);
        let (mut loads, mut drops) = (self.loads.iter().peekable(), self.drops.iter().peekable());
        let (mut held, mut most) = (0_u64, 0_u64);
        for (number, component) in (0_u16..).zip(&*self.components) {
            while let Some((_, image)) = loads.next_if(|(by, _)| *by == number) {
                held += own(*image);
            }
            let samples = samples(component);
            // The sums in 64 bits.
            most = most.max(held + 8 * samples);
            while let Some((_, image)) = drops.next_if(|(by, _)| *by == number) {
                held -= own(*image);
            }
            // And the indices beside them.
            most = most.max(held + 12 * samples);
        }
        loads.fold(most, |most, (_, image)| most.max(own(*image)))
    }

    /// The bytes that [`put_segments`](Self::put_segments) writes.
    pub(super) fn segment_bytes(&self) -> usize {
        let stages = self.part2.component_stages;
        let arrays: usize = self
            .arrays
            .iter()
            .flat_map(|numbered| numbered.arrays.iter())
            .map(|array| {
                let bytes = array.len() * array.element_type().1;
                bytes + 10 * series(bytes).0
            })
            .sum();
        let collections: usize = stages
            .iter()
            .map(|stage| {
                let bytes = collection_bytes(stage);
                bytes + 11 * series(bytes).0
            })
            .sum();
        let depths = 6 + self.image.components.len();
        depths + arrays + collections + 5 + stages.len() + self.part2.segment_bytes(&self.image)
    }

    /// Write CBD, MCT, MCC and MCO (A.3.6 to A.3.9, PDF pages 40 to 46), and
    /// what the image's components have besides.
    pub(super) fn put_segments(&self, output: &mut Vec<u8>) {
        self.put_depths(output);
        let stages = self.part2.component_stages;
        for (numbered, kind) in self.arrays.iter().zip(1_u16..) {
            for (array, number) in numbered.arrays.iter().zip(1_u16..) {
                put_array(output, array, kind << 8 | number);
            }
        }
        let [matrices, offsets] = &self.arrays;
        let mut names = matrices.numbers.iter().zip(offsets.numbers.iter());
        for (stage, number) in stages.iter().zip(1_u8..=255) {
            put_stage(output, stage, number, &mut names);
        }
        put_u16(output, MCO);
        put_u16(output, 3 + stages.len() as u16);
        output.push(stages.len() as u8);
        output.extend((1_u8..=255).take(stages.len()));
        self.part2.put_segments(output, &self.image);
    }

    /// CBD (PDF pages 40 and 41): the depths that the last stage makes.
    fn put_depths(&self, output: &mut Vec<u8>) {
        let options = GeneralEncodeOptions::default();
        let depth = |(index, _)| {
            let depth = self.part2.coded(index, &self.image, &options).depth;
            (depth.bits_per_sample - 1) | (u8::from(depth.signed) << 7)
        };
        let mut depths = numbered(&self.image).map(depth);
        let count = self.image.components.len() as u16;
        put_u16(output, CBD);
        let first = depths.next().unwrap_or(0);
        if depths.all(|other| other == first) {
            put_u16(output, 5);
            put_u16(output, 1 << 15 | count);
            output.push(first);
        } else {
            put_u16(output, 4 + count);
            put_u16(output, count);
            output.extend(numbered(&self.image).map(depth));
        }
    }
}

const NO_COMPONENT: &str =
    "the codestream has fewer components than the image, and none of this index";

/// Check the stages' counts and indices (J.2.2 and J.2.3, PDF pages 132 to
/// 136), and the elements. Returns the count of codestream components.
fn check_structure(
    stages: &[GeneralEncodeComponentStage<'_>],
    image_components: usize,
) -> Result<usize> {
    let refuse = |message| Err(invalid(STAGES, message));
    check_limit("component stages", stages.len() as u64, MAX_NUMBER as u64)?;
    // Every slice may be the same one, so lengths come before contents.
    let mut elements = 0_u64;
    for stage in stages {
        if stage.collections.is_empty() {
            return refuse("a stage needs a component collection");
        }
        let collections = stage.collections.len() as u64;
        check_limit("collections of a stage", collections, MAX_COLLECTIONS)?;
        elements = elements.saturating_add(collections);
        check_limit("array elements", elements, MAX_ELEMENTS)?;
        for collection in stage.collections {
            let (inputs, outputs) = (collection.inputs.len(), collection.outputs.len());
            if inputs == 0 || outputs == 0 {
                return refuse("a component collection needs an input and an output");
            }
            if inputs > MAX_COMPONENTS || outputs > MAX_COMPONENTS {
                return refuse("a component collection has at most 16384 inputs and outputs");
            }
            if collection
                .array
                .is_some_and(|array| array.len() != inputs * outputs)
            {
                return refuse("an array needs an element for each input of each output");
            }
            if collection
                .offsets
                .is_some_and(|offsets| offsets.len() != outputs)
            {
                return refuse("there must be an offset for each output, or none");
            }
            let own = inputs
                + outputs
                + collection.array.map_or(0, |array| array.len())
                + collection.offsets.map_or(0, |offsets| offsets.len());
            elements = elements.saturating_add(own as u64);
            check_limit("array elements", elements, MAX_ELEMENTS)?;
        }
    }
    let inputs = |stage: &GeneralEncodeComponentStage<'_>| {
        let highest = stage
            .collections
            .iter()
            .flat_map(|collection| collection.inputs)
            .max();
        highest.map_or(0, |highest| usize::from(*highest) + 1)
    };
    let mut seen = Vec::new();
    for (place, stage) in stages.iter().enumerate() {
        let available = inputs(stage);
        if available > MAX_COMPONENTS {
            return refuse("a stage has at most 16384 components");
        }
        seen.clear();
        reserve(&mut seen, available)?;
        seen.resize(available, false);
        for &input in stage
            .collections
            .iter()
            .flat_map(|collection| collection.inputs)
        {
            seen[usize::from(input)] = true;
        }
        if seen.contains(&false) {
            return refuse("every component that a stage has must go into a collection");
        }
        let next = stages.get(place + 1);
        let made = next.map_or(image_components, inputs);
        seen.clear();
        reserve(&mut seen, made)?;
        seen.resize(made, false);
        for &output in stage
            .collections
            .iter()
            .flat_map(|collection| collection.outputs)
        {
            let Some(seen) = seen.get_mut(usize::from(output)) else {
                return refuse(match next {
                    Some(_) => "a stage makes a component that the next one does not take",
                    None => "the last stage makes a component that the image does not have",
                });
            };
            if core::mem::replace(seen, true) {
                return refuse("two collections of a stage must not make the same component");
            }
        }
        if next.is_none() && seen.contains(&false) {
            return refuse("the last stage must make every component of the image");
        }
        for collection in stage.collections {
            let arrays = [collection.array, collection.offsets];
            if !arrays.iter().flatten().all(GeneralEncodeArray::is_finite) {
                return refuse("every element of an array must be finite");
            }
        }
    }
    let count = stages.first().map_or(0, inputs);
    if count > image_components {
        return refuse("the codestream must not have more components than the image");
    }
    Ok(count)
}

/// The sampling separations of each codestream component: those of the image
/// components that they are joined with. The inputs of a collection have the
/// same dimensions (J.2.3, PDF page 134), and so have its outputs.
fn separations<'e>(
    room: &mut Room<'e>,
    stages: &[GeneralEncodeComponentStage<'_>],
    image: &GeneralEncodeImage<'_>,
    count: usize,
) -> Result<Store<'e, (u8, u8)>> {
    let mut sets = Sets::new(room, count)?;
    // A codestream component that each component shares its sampling with, if
    // it is not a null one.
    let mut like = room.of(count)?;
    like.extend((0_u16..).take(count).map(Some));
    for stage in stages {
        room.execution.check()?;
        let outputs = stage.collections.iter().flat_map(|own| own.outputs).max();
        let made = outputs.map_or(0, |highest| usize::from(*highest) + 1);
        let mut next = room.filled(made, None)?;
        for collection in stage.collections {
            // What the stage before left out is null too.
            let get = |input: &u16| like.get(usize::from(*input)).copied().flatten();
            let mut inputs = collection.inputs.iter().filter_map(get);
            let first = inputs.next();
            if let Some(first) = first {
                inputs.for_each(|other| sets.join(first, other));
            }
            for &output in collection.outputs {
                next[usize::from(output)] = first;
            }
        }
        like = next;
    }
    let mut found = room.filled(count, None)?;
    for ((index, component), like) in numbered(image).zip(&*like) {
        let refuse = |message| {
            Err(GeneralEncodeError::InvalidParameter {
                parameter: STAGES,
                component: Some(index),
                message,
            })
        };
        let Some(like) = like else {
            return refuse("the stages make an image component of nothing");
        };
        let own = component.separation();
        let place = &mut found[usize::from(sets.first(*like))];
        if place.is_some_and(|other| other != own) {
            return refuse("components that a collection joins must share their sampling");
        }
        *place = Some(own);
    }
    let mut separations = room.of(count)?;
    for component in (0_u16..).take(count) {
        let place = usize::from(sets.first(component));
        // Every component goes on to the image, since each stage takes all.
        separations.push(found[place].ok_or(GeneralEncodeError::Internal {
            message: "a codestream component has no image component",
        })?);
    }
    Ok(separations)
}

/// The product of the stages: the weights of the codestream components in each
/// image component, and an offset for each.
fn compose<'e>(
    room: &mut Room<'e>,
    stages: &[GeneralEncodeComponentStage<'_>],
    count: usize,
) -> Result<(Rows<'e>, Store<'e, f64>)> {
    let mut rows = Rows {
        spans: room.of(count)?,
        weights: room.of(count)?,
    };
    rows.spans
        .extend((0..count).map(|component| (component, component + 1)));
    rows.weights
        .extend((0_u16..).take(count).map(|component| (component, 1.0)));
    let mut offsets = room.filled(count, 0.0)?;
    let mut sums = room.filled(count, 0.0)?;
    // The last row to have a weight of each component, numbered from one.
    let mut marks = room.filled(count, 0_u32)?;
    let mut touched = room.of::<u16>(count)?;
    let mut work = 0_u64;
    for stage in stages {
        let outputs = stage.collections.iter().flat_map(|own| own.outputs).max();
        let made = outputs.map_or(0, |highest| usize::from(*highest) + 1);
        // The collection and the row of it that makes each component.
        let mut makers = room.filled(made, None)?;
        for collection in stage.collections {
            for (row, &output) in collection.outputs.iter().enumerate() {
                makers[usize::from(output)] = Some((collection, row));
            }
        }
        let made_of = |component: usize| {
            let maker: Option<(&GeneralEncodeComponentCollection<'_>, usize)> = makers[component];
            maker
                .into_iter()
                .flat_map(|(collection, row)| collection.row(row))
                // What the stage before left out is null.
                .filter(|(input, _)| *input < rows.len())
        };
        let mut weights = 0_u64;
        marks.fill(0);
        for (component, mark) in (0..made).zip(1_u32..) {
            room.execution.check()?;
            for (input, _) in made_of(component) {
                work += rows.row(input).len() as u64;
            }
            check_limit("products of component arrays", work, MAX_WORK)?;
            for (input, _) in made_of(component) {
                for &(coded, _) in rows.row(input) {
                    let last = core::mem::replace(&mut marks[usize::from(coded)], mark);
                    weights += u64::from(last != mark);
                }
            }
            check_limit("array elements", weights, MAX_ELEMENTS)?;
        }
        let mut next = Rows {
            spans: room.of(made)?,
            weights: room.of(to_usize(weights)?)?,
        };
        let mut next_offsets = room.of(made)?;
        marks.fill(0);
        for (component, mark) in (0..made).zip(1_u32..) {
            room.execution.check()?;
            touched.clear();
            let mut offset = makers[component].map_or(0.0, |(collection, row)| {
                GeneralEncodeComponentCollection::offset(collection, row)
            });
            for (input, weight) in made_of(component) {
                offset += weight * offsets[input];
                for &(coded, own) in rows.row(input) {
                    let place = usize::from(coded);
                    if core::mem::replace(&mut marks[place], mark) != mark {
                        sums[place] = 0.0;
                        touched.push(coded);
                    }
                    sums[place] += weight * own;
                }
            }
            touched.sort_unstable();
            let start = next.weights.len();
            let own = touched
                .iter()
                .map(|&coded| (coded, sums[usize::from(coded)]));
            next.weights
                .extend(own.filter(|(_, weight)| *weight != 0.0));
            next.spans.push((start, next.weights.len()));
            next_offsets.push(offset);
        }
        rows = next;
        offsets = next_offsets;
    }
    Ok((rows, offsets))
}

/// The matrix that makes the codestream components of the image's: the inverse
/// of `inverse`, or the nearest thing to it by least squares where there are
/// fewer codestream components. Components that do not depend on one another
/// are inverted apart.
fn invert<'e>(room: &mut Room<'e>, inverse: &Rows<'_>, count: usize) -> Result<Rows<'e>> {
    let singular = || {
        invalid(
            STAGES,
            "the arrays make the same image of different codestream components, so they have no inverse",
        )
    };
    let mut sets = Sets::new(room, count)?;
    for row in 0..inverse.len() {
        if let [(first, _), others @ ..] = inverse.row(row) {
            others
                .iter()
                .for_each(|(other, _)| sets.join(*first, *other));
        }
    }
    // The components of each set in order, and its place among the sets, with
    // the image components that it has.
    let mut coded = room.of(count)?;
    coded.extend((0_u16..).take(count).map(|own| (sets.first(own), own)));
    coded.sort_unstable();
    let mut image = room.of(inverse.len())?;
    for (row, index) in (0..inverse.len()).zip(0_u16..) {
        if let Some((first, _)) = inverse.row(row).first() {
            image.push((sets.first(*first), index));
        }
    }
    image.sort_unstable();
    let blocks = || {
        let mut image = image.iter().as_slice();
        coded
            .chunk_by(|one, other| one.0 == other.0)
            .map(move |columns| {
                let set = columns[0].0;
                let rows = image.partition_point(|(own, _)| *own == set);
                let (own, others) = image.split_at(rows);
                image = others;
                (columns, own)
            })
    };
    let (mut work, mut weights, mut largest) = (0_u64, 0, (0, 0));
    for (columns, rows) in blocks() {
        if rows.len() < columns.len() {
            return Err(singular());
        }
        let own = rows.len() * columns.len();
        weights += own;
        work += own as u64 * columns.len() as u64;
        check_limit("products of component arrays", work, MAX_WORK)?;
        largest = (largest.0.max(own), largest.1.max(columns.len()));
    }
    let mut forward = Rows {
        spans: room.filled(count, (0, 0))?,
        weights: room.of(weights)?,
    };
    let mut values = room.filled(largest.0, 0.0)?;
    let mut upper = room.filled(largest.1 * largest.1, 0.0)?;
    let mut squares = room.filled(largest.1, 0.0)?;
    // The place of each component among those of its set.
    let mut places = room.filled(count, 0_usize)?;
    for (columns, rows) in blocks() {
        let (width, height) = (columns.len(), rows.len());
        for (place, (_, own)) in columns.iter().enumerate() {
            places[usize::from(*own)] = place;
        }
        // One column after another.
        let values = &mut values[..width * height];
        values.fill(0.0);
        for (row, (_, index)) in rows.iter().enumerate() {
            for (own, weight) in inverse.row(usize::from(*index)) {
                values[places[usize::from(*own)] * height + row] = *weight;
            }
        }
        invert_block(
            room.execution,
            values,
            height,
            &mut upper[..width * width],
            &mut squares[..width],
        )?
        .ok_or_else(singular)?;
        for ((_, own), row) in columns.iter().zip(values.chunks(height)) {
            let start = forward.weights.len();
            forward.weights.extend(
                rows.iter()
                    .zip(row)
                    .filter(|(_, weight)| **weight != 0.0)
                    .map(|((_, index), weight)| (*index, *weight)),
            );
            forward.spans[usize::from(*own)] = (start, forward.weights.len());
        }
    }
    Ok(forward)
}

/// Turn the columns of a matrix, one after another in `values` and each of
/// `height`, into the rows of its left inverse by least squares, or return
/// `None` if the columns depend on one another.
///
/// Gram and Schmidt's method, run twice over each column, leaves columns that
/// are orthogonal but not of unit length, and an upper triangle with a unit
/// diagonal that makes the matrix of them. It takes no square root, which
/// `core` lacks.
fn invert_block(
    execution: &Execution<'_>,
    values: &mut [f64],
    height: usize,
    upper: &mut [f64],
    squares: &mut [f64],
) -> Result<Option<()>> {
    let width = squares.len();
    upper.fill(0.0);
    for column in 0..width {
        execution.check()?;
        let (before, own) = values.split_at_mut(column * height);
        let own = &mut own[..height];
        let length = dot(own, own);
        for _ in 0..2 {
            for (earlier, other) in before.chunks(height).enumerate() {
                let share = dot(other, own) / squares[earlier];
                upper[earlier * width + column] += share;
                subtract(own, share, other);
            }
        }
        let left = dot(own, own);
        // Neither is true of what is not a number.
        if !(left.is_finite() && left > length * LEAST_INDEPENDENCE) {
            return Ok(None);
        }
        squares[column] = left;
    }
    for column in (0..width).rev() {
        execution.check()?;
        let (own, later) = values[column * height..].split_at_mut(height);
        for value in &mut *own {
            *value /= squares[column];
        }
        for (after, other) in (column + 1..width).zip(later.chunks(height)) {
            subtract(own, upper[column * width + after], other);
        }
    }
    Ok(Some(()))
}

fn dot(one: &[f64], other: &[f64]) -> f64 {
    let mut sums = [0.0; 4];
    let ((ones, rest), (others, others_rest)) = (one.as_chunks::<4>(), other.as_chunks::<4>());
    let rest: f64 = rest.iter().zip(others_rest).map(|(a, b)| a * b).sum();
    for (ones, others) in ones.iter().zip(others) {
        for (sum, (one, other)) in sums.iter_mut().zip(ones.iter().zip(others)) {
            *sum += one * other;
        }
    }
    sums.iter().sum::<f64>() + rest
}

fn subtract(from: &mut [f64], share: f64, other: &[f64]) {
    for (value, other) in from.iter_mut().zip(other) {
        *value -= share * other;
    }
}

/// What to add to a codestream component that `row` makes of samples as
/// [`load_samples`] gives them, and how far it can then be from zero.
fn extent(row: &[(u16, f64)], depths: &[Part2ComponentDepth], offsets: &[f64]) -> (f64, f64) {
    let half = |index: u16| depths[usize::from(index)].half() as f64;
    let (mut constant, mut below, mut above) = (0.0, 0.0, 0.0);
    for &(index, weight) in row {
        // The Part 1 level shift does not go with component arrays (J.2, PDF
        // page 130), and the samples are less it.
        let shift = if depths[usize::from(index)].signed {
            0.0
        } else {
            half(index)
        };
        constant += weight * (shift - offsets[usize::from(index)]);
        let ends = [weight * -half(index), weight * (half(index) - 1.0)];
        below += ends[0].min(ends[1]);
        above += ends[0].max(ends[1]);
    }
    (constant, (constant + above).max(-(constant + below)))
}

/// The least depth of signed samples whose lowest value is `far` or more from
/// zero. The highest is one nearer, so a value of just `far` above zero is past
/// it, which a decoder that clips no codestream component gives back all the
/// same. What rounding adds to a value does not take another bit.
fn signed_depth(far: f64) -> Option<u8> {
    let far = far * (1.0 - 1.0 / f64::from(1 << 30));
    (1..=MAX_PRECISION).find(|bits| far <= f64::from(1_u32 << (bits - 1)))
}

/// A bound on what rounding in `f64` does to any image component when the
/// stages run one after another, and to their product.
fn arithmetic_error<'e>(
    room: &mut Room<'e>,
    stages: &[GeneralEncodeComponentStage<'_>],
    farthest: &[f64],
) -> Result<f64> {
    let magnitude = |value: f64| value.max(-value);
    // How far from zero each component is, and from what it should be.
    let mut last = room.of(farthest.len())?;
    last.extend(farthest.iter().map(|far| (*far, 0.0)));
    for stage in stages {
        let outputs = stage.collections.iter().flat_map(|own| own.outputs).max();
        let made = outputs.map_or(0, |highest| usize::from(*highest) + 1);
        let mut next = room.filled(made, (0.0, 0.0))?;
        for collection in stage.collections {
            room.execution.check()?;
            for (row, &output) in collection.outputs.iter().enumerate() {
                let mut far = magnitude(collection.offset(row));
                let (mut error, mut terms) = (0.0, 2.0);
                for (input, weight) in collection.row(row) {
                    let (own, off) = last.get(input).copied().unwrap_or((0.0, 0.0));
                    far += magnitude(weight) * own;
                    error += magnitude(weight) * off;
                    terms += 1.0;
                }
                next[usize::from(output)] = (far, error + terms * ROUNDING * far);
            }
        }
        last = next;
    }
    // Once for the decoder's stages, and once for their product here.
    Ok(last.iter().fold(0.0, |most: f64, (_, error)| {
        // `max` would pass over what is not a number.
        if error.is_nan() {
            *error
        } else {
            most.max(2.0 * error)
        }
    }))
}

/// How far any image component is from what it should be because `forward` is
/// not quite the inverse of `inverse`.
fn inversion_error<'e>(
    room: &mut Room<'e>,
    inverse: &Rows<'_>,
    forward: &Rows<'_>,
    farthest: &[f64],
) -> Result<f64> {
    let magnitude = |value: f64| value.max(-value);
    let mut sums = room.filled(farthest.len(), 0.0)?;
    let mut errors = room.of(farthest.len())?;
    for component in 0..farthest.len() {
        room.execution.check()?;
        // The row of the product, which should be one here and zero elsewhere.
        for &(index, weight) in forward.row(component) {
            for &(coded, own) in inverse.row(index.into()) {
                sums[usize::from(coded)] += weight * own;
            }
        }
        sums[component] -= 1.0;
        let mut error = 0.0;
        for &(index, _) in forward.row(component) {
            for &(coded, _) in inverse.row(index.into()) {
                let sum = core::mem::replace(&mut sums[usize::from(coded)], 0.0);
                error += magnitude(sum) * farthest[usize::from(coded)];
            }
        }
        // One that no weight has.
        error += magnitude(core::mem::replace(&mut sums[component], 0.0)) * farthest[component];
        errors.push(error);
    }
    let of_image = |index| {
        let row = inverse.row(index).iter();
        row.map(|&(coded, weight)| magnitude(weight) * errors[usize::from(coded)])
            .sum::<f64>()
    };
    Ok((0..inverse.len()).map(of_image).fold(0.0, |most, error| {
        if error.is_nan() {
            error
        } else {
            most.max(error)
        }
    }))
}

/// The squared range of each codestream component; see [`Plan::range`].
fn ranges<'e>(
    room: &mut Room<'e>,
    inverse: &Rows<'_>,
    depths: &[Part2ComponentDepth],
    count: usize,
) -> Result<Store<'e, f64>> {
    let mut ranges = room.filled(count, 0.0)?;
    for (index, depth) in depths.iter().enumerate() {
        let range = (1_u64 << depth.bits_per_sample) as f64;
        for &(coded, weight) in inverse.row(index) {
            ranges[usize::from(coded)] += weight * weight / (range * range);
        }
    }
    for range in ranges.iter_mut() {
        *range = 1.0 / *range;
    }
    Ok(ranges)
}

type Uses<'e> = Store<'e, (u16, u16)>;

/// See [`Plan::loads`] and [`Plan::drops`].
fn uses<'e>(
    room: &mut Room<'e>,
    forward: &Rows<'_>,
    image_components: usize,
) -> Result<(Uses<'e>, Uses<'e>)> {
    let none = forward.len() as u16;
    let mut found = room.filled(image_components, (none, none))?;
    for (row, number) in (0..forward.len()).zip(0_u16..) {
        for (index, _) in forward.row(row) {
            let (first, last) = &mut found[usize::from(*index)];
            *first = (*first).min(number);
            *last = number;
        }
    }
    let mut loads = room.of(image_components)?;
    loads.extend(found.iter().zip(0_u16..).map(|(own, index)| (own.0, index)));
    loads.sort_unstable();
    let mut drops = room.of(image_components)?;
    drops.extend(found.iter().zip(0_u16..).map(|(own, index)| (own.1, index)));
    drops.sort_unstable();
    Ok((loads, drops))
}

/// Arrays of one kind (Table A.33, PDF page 42), each once.
struct Numbered<'e> {
    /// The place of an array, from one, is its number.
    arrays: Store<'e, GeneralEncodeArray<'e>>,
    /// The number of the array of each collection of all stages, or zero.
    numbers: Store<'e, u8>,
}

impl<'e> Numbered<'e> {
    fn new(
        room: &mut Room<'e>,
        stages: &[GeneralEncodeComponentStage<'e>],
        get: impl Fn(&GeneralEncodeComponentCollection<'e>) -> Option<GeneralEncodeArray<'e>>,
    ) -> Result<Self> {
        let collections = || stages.iter().flat_map(|stage| stage.collections);
        let most = collections().filter(|own| get(own).is_some()).count();
        let mut arrays = room.of(most.min(MAX_NUMBER))?;
        let mut numbers = room.of(collections().count())?;
        for collection in collections() {
            room.execution.check()?;
            let Some(array) = get(collection) else {
                numbers.push(0);
                continue;
            };
            let place = arrays.iter().position(|other| *other == array);
            if place.is_none() {
                check_limit("arrays", arrays.len() as u64 + 1, MAX_NUMBER as u64)?;
                arrays.push(array);
            }
            numbers.push(place.map_or(arrays.len(), |place| place + 1) as u8);
        }
        Ok(Self { arrays, numbers })
    }
}

/// The marker segments that a series of so many bytes takes, and the bytes of
/// each but the last. Those are a multiple of the largest element.
fn series(bytes: usize) -> (usize, usize) {
    const MOST: usize = 65_520;
    (bytes.div_ceil(MOST).max(1), MOST)
}

/// Write an array as MCT marker segments (PDF pages 41 and 42). `index` is
/// Imct less the element type.
fn put_array(output: &mut Vec<u8>, array: &GeneralEncodeArray<'_>, index: u16) {
    let (element_type, element_bytes) = array.element_type();
    let (segments, most) = series(array.len() * element_bytes);
    let most = most / element_bytes;
    for number in 0..segments {
        let places = number * most..((number + 1) * most).min(array.len());
        let bytes = places.len() * element_bytes;
        put_u16(output, MCT);
        put_u16(output, (6 + if number == 0 { 2 } else { 0 } + bytes) as u16);
        put_u16(output, number as u16);
        put_u16(output, element_type << 10 | index);
        if number == 0 {
            put_u16(output, (segments - 1) as u16);
        }
        array.put(places, output);
    }
}

/// Whether the indices of components take a byte each, and Nmcc or Mmcc.
fn index_field(indices: &[u16]) -> (bool, u16) {
    let short = indices.iter().all(|index| *index < 256);
    let count = indices.len() as u16;
    (short, if short { count } else { 1 << 15 | count })
}

fn collection_bytes(stage: &GeneralEncodeComponentStage<'_>) -> usize {
    let list = |indices: &[u16]| {
        let (short, _) = index_field(indices);
        2 + indices.len() * if short { 1 } else { 2 }
    };
    stage
        .collections
        .iter()
        .map(|own| 1 + list(own.inputs) + list(own.outputs) + 3)
        .sum()
}

/// Write a stage as MCC marker segments (PDF pages 43 to 45).
fn put_stage<'n>(
    output: &mut Vec<u8>,
    stage: &GeneralEncodeComponentStage<'_>,
    number: u8,
    names: &mut impl Iterator<Item = (&'n u8, &'n u8)>,
) {
    let bytes = collection_bytes(stage);
    let (segments, most) = series(bytes);
    let mut written = 0;
    // A series has the bytes of its segments joined (J.2.1, PDF page 131), so
    // that a segment may end anywhere in a collection.
    let mut push = |output: &mut Vec<u8>, byte: u8| {
        if written % most == 0 {
            let member = written / most;
            let own = most.min(bytes - written);
            put_u16(output, MCC);
            put_u16(output, (5 + if member == 0 { 4 } else { 0 } + own) as u16);
            put_u16(output, member as u16);
            output.push(number);
            if member == 0 {
                put_u16(output, (segments - 1) as u16);
                put_u16(output, stage.collections.len() as u16);
            }
        }
        output.push(byte);
        written += 1;
    };
    for (collection, (matrix, offsets)) in stage.collections.iter().zip(names) {
        // Xmcc: array-based decorrelation.
        push(output, 1);
        for indices in [collection.inputs, collection.outputs] {
            let (short, count) = index_field(indices);
            for byte in count.to_be_bytes() {
                push(output, byte);
            }
            for index in indices {
                let bytes = index.to_be_bytes();
                for byte in &bytes[usize::from(short)..] {
                    push(output, *byte);
                }
            }
        }
        // Tmcc: irreversible, then the numbers of the offsets and the array, or
        // zero for null ones.
        for byte in [0, *offsets, *matrix] {
            push(output, byte);
        }
    }
}

/// The samples of a tile's codestream components, made one component after
/// another. An image component is loaded for the first that needs it and kept
/// until the last has had it.
pub(super) struct Planes<'p> {
    plan: &'p Plan<'p>,
    execution: &'p Execution<'p>,
    grid: &'p TileGrid,
    tile: Rect,
    loaded: Vec<Vec<i32>>,
    loads: core::slice::Iter<'p, (u16, u16)>,
    drops: core::slice::Iter<'p, (u16, u16)>,
}

impl<'p> Planes<'p> {
    pub(super) fn new(
        plan: &'p Plan<'p>,
        grid: &'p TileGrid,
        tile: Rect,
        execution: &'p Execution<'p>,
    ) -> Result<Self> {
        let mut loaded = Vec::new();
        reserve(&mut loaded, plan.image.components.len())?;
        loaded.resize_with(plan.image.components.len(), Vec::new);
        Ok(Self {
            plan,
            execution,
            grid,
            tile,
            loaded,
            loads: plan.loads.iter(),
            drops: plan.drops.iter(),
        })
    }

    fn load(&self, index: u16) -> Result<Vec<i32>> {
        let component = &self.plan.image.components[usize::from(index)];
        let options = GeneralEncodeOptions::default();
        let source = Source {
            index,
            component,
            coded: self.plan.part2.coded(index, &self.plan.image, &options),
            rect: self.tile.sampled(component.separation()),
            whole: self.grid.image.sampled(component.separation()),
        };
        load_samples(&source, self.execution)
    }

    /// The samples of the next codestream component, which `part` is. Every
    /// component must be asked for in order.
    pub(super) fn next(&mut self, part: &Part<'_>) -> Result<Vec<f64>> {
        while let Some((_, index)) = self
            .loads
            .as_slice()
            .first()
            .filter(|(by, _)| *by == part.index)
        {
            self.loads.next();
            self.execution.check()?;
            self.loaded[usize::from(*index)] = self.load(*index)?;
        }
        let rect = part.geometry.rect;
        let count = to_usize(rect.width() * rect.height())?;
        let row = self.plan.forward.row(part.index.into());
        let mut sums = Vec::new();
        reserve(&mut sums, count)?;
        sums.resize(count, self.plan.constants[usize::from(part.index)]);
        let loaded = &self.loaded;
        for (run, sums) in sums.chunks_mut(RUN).enumerate() {
            self.execution.check()?;
            let places = run * RUN..run * RUN + sums.len();
            let source =
                |(index, weight): (u16, f64)| (&loaded[usize::from(index)][places.clone()], weight);
            let (fours, rest) = row.as_chunks::<4>();
            for four in fours {
                let [one, two, three, four] = four.map(source);
                let values = one.0.iter().zip(two.0).zip(three.0.iter().zip(four.0));
                for (sum, ((a, b), (c, d))) in sums.iter_mut().zip(values) {
                    *sum += f64::from(*a) * one.1
                        + f64::from(*b) * two.1
                        + f64::from(*c) * three.1
                        + f64::from(*d) * four.1;
                }
            }
            for own in rest {
                let (values, weight) = source(*own);
                for (sum, value) in sums.iter_mut().zip(values) {
                    *sum += f64::from(*value) * weight;
                }
            }
        }
        while let Some((_, index)) = self
            .drops
            .as_slice()
            .first()
            .filter(|(by, _)| *by == part.index)
        {
            self.drops.next();
            self.loaded[usize::from(*index)] = Vec::new();
        }
        Ok(sums)
    }

    /// Look at the samples that no component is made of, which must be in their
    /// range too.
    pub(super) fn finish(self) -> Result<()> {
        for (_, index) in self.loads.clone() {
            self.execution.check()?;
            self.load(*index)?;
        }
        Ok(())
    }
}

/// The bytes that [`Planes`] takes besides the samples.
pub(super) fn table_bytes(components: usize) -> usize {
    components * size_of::<Vec<i32>>()
}

#[cfg(test)]
mod tests;
