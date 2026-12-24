//! The extensions of Part 2 in an encode, beside its other markers.
//!
//! The adapter reads the caller's description and lends its numbers to the
//! facade, which refuses what an encode does not admit. The contract is
//! `docs/c-abi-safety-contract.md`, under "Part 2 encoding".

use super::*;
use emuella_j2k::{
    GeneralEncodeArray, GeneralEncodeBypassStart, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeDcOffsets, GeneralEncodeDeadzone,
    GeneralEncodeDecomposition, GeneralEncodeGamma, GeneralEncodeIrreversibleKernel,
    GeneralEncodeKernel, GeneralEncodePart2, GeneralEncodePart2Component, GeneralEncodePointTable,
    GeneralEncodePointTransform, GeneralEncodeReversibleKernel, GeneralEncodeReversibleStep,
    GeneralEncodeSplit, general_encode_component_depths, general_encode_decorrelation,
};

/// Most collections of components in all stages of one encode together; a C
/// request limit, above what the encoder admits.
pub const EMUELLA_J2K_ENCODE_MAX_COLLECTIONS: u32 = 1 << 20;
/// Most sub-bands of a component, under any decomposition.
pub const EMUELLA_J2K_ENCODE_MAX_SUB_BANDS: u32 = 1_537;

/// No numbers.
pub const EMUELLA_J2K_NUMBERS_NONE: u8 = 0;
/// Numbers of type `uint8_t`.
pub const EMUELLA_J2K_NUMBERS_UNSIGNED_8: u8 = 1;
/// Numbers of type `int16_t`.
pub const EMUELLA_J2K_NUMBERS_SIGNED_16: u8 = 2;
/// Numbers of type `int32_t`.
pub const EMUELLA_J2K_NUMBERS_SIGNED_32: u8 = 3;
/// Numbers of type `float`, in the IEEE 754 format of 32 bits.
pub const EMUELLA_J2K_NUMBERS_FLOAT_32: u8 = 4;
/// Numbers of type `double`, in the IEEE 754 format of 64 bits.
pub const EMUELLA_J2K_NUMBERS_FLOAT_64: u8 = 5;

/// The coded values are the samples.
pub const EMUELLA_J2K_POINT_TRANSFORM_NONE: u8 = 0;
/// The decoder applies the curve of `gamma`.
pub const EMUELLA_J2K_POINT_TRANSFORM_GAMMA: u8 = 1;
/// The decoder looks the coded values up in `table`.
pub const EMUELLA_J2K_POINT_TRANSFORM_TABLE: u8 = 2;
/// The decoder takes the coded values for signs and magnitudes.
pub const EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE: u8 = 3;

/// Deadzones as wide as those of Part 1. No adjustments.
pub const EMUELLA_J2K_DEADZONE_STANDARD: u8 = 0;
/// One adjustment for every sub-band.
pub const EMUELLA_J2K_DEADZONE_DERIVED: u8 = 1;
/// An adjustment for each sub-band, in the order of the steps.
pub const EMUELLA_J2K_DEADZONE_EXPOUNDED: u8 = 2;

/// Not split.
pub const EMUELLA_J2K_SPLIT_NONE: u8 = 0;
/// Split in both directions, as every level of Part 1 is.
pub const EMUELLA_J2K_SPLIT_BOTH: u8 = 1;
/// Split along its rows alone.
pub const EMUELLA_J2K_SPLIT_HORIZONTAL: u8 = 2;
/// Split along its columns alone.
pub const EMUELLA_J2K_SPLIT_VERTICAL: u8 = 3;

/// A kernel of whole numbers, for a component without quantisation. Its steps
/// have `integers`.
pub const EMUELLA_J2K_KERNEL_REVERSIBLE: u8 = 0;
/// A kernel of real numbers, for a component with quantisation. Its steps have
/// `reals`.
pub const EMUELLA_J2K_KERNEL_IRREVERSIBLE: u8 = 1;

/// Bit-plane bypass from where Part 1 starts it.
pub const EMUELLA_J2K_BYPASS_START_PART_1: u8 = 0;
/// Bit-plane bypass from the second bit-plane of a code-block.
pub const EMUELLA_J2K_BYPASS_START_SECOND_BIT_PLANE: u8 = 2;
/// Bit-plane bypass from the third bit-plane of a code-block.
pub const EMUELLA_J2K_BYPASS_START_THIRD_BIT_PLANE: u8 = 3;
/// Bit-plane bypass from the fourth bit-plane of a code-block.
pub const EMUELLA_J2K_BYPASS_START_FOURTH_BIT_PLANE: u8 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
/// Numbers of one type, which is also the type that the codestream holds.
pub struct EmuellaJ2kEncodeNumbersV0 {
    /// `count` numbers of the type that `kind` names, aligned for it.
    pub values: *const c_void,
    pub count: u32,
    /// An `EMUELLA_J2K_NUMBERS_*` value. `NONE` has no numbers.
    pub kind: u8,
    pub reserved_bytes: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// The curve that a decoder applies as a point transform, as the codestream
/// states it. `docs/part2-encoding.md` has the scale of each parameter.
pub struct EmuellaJ2kEncodeGammaV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    pub exponent: u32,
    pub toe_slope: u32,
    pub threshold: u32,
    pub continuity_a: u32,
    pub continuity_b: u32,
    /// Bits of the coded values, which are unsigned.
    pub coded_bits: u8,
    pub reserved_bytes: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// The table that a decoder looks coded values up in, as a point transform.
pub struct EmuellaJ2kEncodePointTableV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// 2 to 8192 entries that never fall, at equal distances from `minimum` to
    /// `maximum` of the coded range.
    pub values: *const u32,
    pub value_count: u32,
    /// The coded value of the first entry, in units of 1 / (2^32 - 1) of the
    /// coded range.
    pub minimum: u32,
    /// The coded value of the last entry, above `minimum`. A table over the
    /// whole range goes from 0 to 2^32 - 1.
    pub maximum: u32,
    /// Bits of the entries, 1 to 32.
    pub precision: u8,
    /// Bits of the coded values.
    pub coded_bits: u8,
    /// One for signed coded values, or zero.
    pub coded_signed: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// How the wavelet transform divides a component into sub-bands.
pub struct EmuellaJ2kEncodeDecompositionV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The first split of each decomposition level, the finest level first:
    /// `EMUELLA_J2K_SPLIT_*` values other than `NONE`.
    pub splits: *const u8,
    /// How many times each level splits at most, 1 to 3. The last one holds for
    /// the levels after it, and none at all means 1.
    pub depths: *const u8,
    /// The splits below the first ones, as `EMUELLA_J2K_SPLIT_*` values, or none
    /// to split every part in both directions as deep as its level goes.
    pub structure: *const u8,
    pub split_count: u32,
    pub depth_count: u32,
    pub structure_count: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// One lifting step of a wavelet kernel. The array that the kernel's kind does
/// not have is null.
pub struct EmuellaJ2kEncodeKernelStepV0 {
    /// The coefficients of a reversible kernel, from the nearest samples
    /// outwards, or null.
    pub integers: *const i16,
    /// The coefficients of an irreversible kernel, in the same order, or null.
    pub reals: *const f64,
    pub coefficient_count: u32,
    /// What a reversible kernel adds before it divides, and otherwise zero.
    pub residue: i16,
    /// The power of two that a reversible kernel divides by, and otherwise
    /// zero.
    pub exponent: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// A symmetric wavelet kernel in place of the 5-3 or 9-7 transform.
pub struct EmuellaJ2kEncodeKernelV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The scale of an irreversible kernel, and otherwise zero.
    pub scale: f64,
    /// The lifting steps in the order of the codestream, of which a decoder
    /// applies the last first.
    pub steps: *const EmuellaJ2kEncodeKernelStepV0,
    pub step_count: u32,
    /// An `EMUELLA_J2K_KERNEL_*` value.
    pub kind: u8,
    /// One where a decoder's first step changes the samples at odd positions,
    /// or zero.
    pub starts_odd: u8,
    pub reserved_bytes: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
/// The extensions that one component uses. Those of a null pointer or a zero
/// field are not used.
///
/// The point transform is of a component of the image. Under component stages
/// everything else is of the component of the codestream in the same place.
pub struct EmuellaJ2kEncodePart2ComponentV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// For `EMUELLA_J2K_POINT_TRANSFORM_GAMMA`, and otherwise null.
    pub gamma: *const EmuellaJ2kEncodeGammaV0,
    /// For `EMUELLA_J2K_POINT_TRANSFORM_TABLE`, and otherwise null.
    pub table: *const EmuellaJ2kEncodePointTableV0,
    /// What to take from the reach of a deadzone, one step to either side, in
    /// units of 2^-15 of a step.
    pub deadzone_adjustments: *const i16,
    /// How the component is divided into sub-bands, or null for as Part 1 does.
    pub decomposition: *const EmuellaJ2kEncodeDecompositionV0,
    /// The wavelet kernel, or null for the 5-3 or 9-7 transform.
    pub kernel: *const EmuellaJ2kEncodeKernelV0,
    /// One for `EMUELLA_J2K_DEADZONE_DERIVED` and one for each sub-band for
    /// `EMUELLA_J2K_DEADZONE_EXPOUNDED`.
    pub deadzone_count: u32,
    /// An `EMUELLA_J2K_POINT_TRANSFORM_*` value.
    pub point_transform: u8,
    /// An `EMUELLA_J2K_DEADZONE_*` value.
    pub deadzone: u8,
    /// One for trellis coded quantisation, or zero.
    pub trellis: u8,
    pub reserved_byte: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// Components that a decoder makes others from, in one stage.
pub struct EmuellaJ2kEncodeComponentCollectionV0 {
    /// The components that go in: those of the codestream for the first stage,
    /// and those that the stage before makes for each later one.
    pub inputs: *const u16,
    /// The components that come out.
    pub outputs: *const u16,
    pub input_count: u32,
    pub output_count: u32,
    /// A row for each output of a number for each input, or `NONE` where each
    /// output is the input in its place, or zero where there is none.
    /// `SIGNED_16`, `SIGNED_32`, `FLOAT_32` or `FLOAT_64`.
    pub array: EmuellaJ2kEncodeNumbersV0,
    /// A number for each output, which is added to it, or `NONE`, in the types
    /// of `array`.
    pub offsets: EmuellaJ2kEncodeNumbersV0,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// One stage of the component transform. A decoder applies the stages in order.
pub struct EmuellaJ2kEncodeComponentStageV0 {
    pub collections: *const EmuellaJ2kEncodeComponentCollectionV0,
    pub collection_count: u32,
    pub reserved_word: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
/// The extensions of Part 2 that an encode uses. A structure with every field
/// after `reserved` zero uses none.
///
/// Each parameter is of what a decoder does, because that is what a codestream
/// holds. `docs/part2-encoding.md` says what each means and which an encode
/// refuses. A codestream with an extension is not one of Part 1 or Part 15, and
/// a JP2, JPH or Motion JPEG 2000 file does not take it. A JPX file does.
///
/// `working_bytes` of `EmuellaJ2kEncodeRequirementsV0` leaves out the marker
/// segments that hold component stages, which are held beside it while the
/// encode runs and count towards `max_working_bytes`.
pub struct EmuellaJ2kEncodePart2V0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// What each component uses, in the order of the image's, or null.
    pub components: *const EmuellaJ2kEncodePart2ComponentV0,
    /// The stages of the component transform, or null.
    pub component_stages: *const EmuellaJ2kEncodeComponentStageV0,
    /// The offset that a decoder adds to each component, or `NONE` for those of
    /// Part 1. `UNSIGNED_8`, `SIGNED_16`, `FLOAT_32` or `FLOAT_64`.
    pub dc_offsets: EmuellaJ2kEncodeNumbersV0,
    /// As many as the image has components, or zero.
    pub component_count: u32,
    pub component_stage_count: u32,
    /// An `EMUELLA_J2K_BYPASS_START_*` value, for a component whose code-block
    /// style has the bypass.
    pub bypass_start: u8,
    pub reserved_bytes: [u8; 7],
}

impl ForeignData for i16 {}
impl ForeignData for i32 {}
impl ForeignData for f32 {}
impl ForeignData for f64 {}
impl ForeignData for EmuellaJ2kEncodeKernelStepV0 {}
impl ForeignData for EmuellaJ2kEncodeComponentCollectionV0 {}
impl ForeignData for EmuellaJ2kEncodeComponentStageV0 {}

input_structure!(EmuellaJ2kEncodeGammaV0, "gamma", |value| {
    value.reserved_bytes == [0; 3]
});
input_structure!(EmuellaJ2kEncodePointTableV0, "table", |value| {
    value.reserved_byte == 0
});
input_structure!(
    EmuellaJ2kEncodeDecompositionV0,
    "decomposition",
    |value| value.reserved_word == 0
);
input_structure!(EmuellaJ2kEncodeKernelV0, "kernel", |value| {
    value.reserved_bytes == [0; 2]
});
input_structure!(
    EmuellaJ2kEncodePart2ComponentV0,
    "Part 2 component",
    |value| value.reserved_byte == 0
);
input_structure!(EmuellaJ2kEncodePart2V0, "part2", |value| {
    value.reserved_bytes == [0; 7]
});

/// Most elements of the arrays of one encode, as the encoder counts them.
const MAX_NUMBERS: u32 = 1 << 21;

/// The numbers that a list lends, of the type that it names.
enum Numbers<'call> {
    Unsigned8(&'call [u8]),
    Signed16(&'call [i16]),
    Signed32(&'call [i32]),
    Float32(&'call [f32]),
    Float64(&'call [f64]),
}

/// # Safety
/// The caller supplies the numbers that `raw` counts, of the type that it names.
unsafe fn read_numbers<'call>(
    call: &'call ForeignCall,
    raw: &EmuellaJ2kEncodeNumbersV0,
    name: &'static str,
) -> Result<Option<Numbers<'call>>, AbiFailure> {
    require(raw.reserved_bytes == [0; 3], || {
        format!("{name} reserved fields must be zero")
    })?;
    let (values, count) = (raw.values, raw.count);
    Ok(Some(match raw.kind {
        EMUELLA_J2K_NUMBERS_NONE => {
            require(values.is_null() && count == 0, || {
                format!("{name} without a kind has no numbers")
            })?;
            return Ok(None);
        }
        // SAFETY: The caller supplies `count` initialised numbers of the kind's type.
        EMUELLA_J2K_NUMBERS_UNSIGNED_8 => {
            Numbers::Unsigned8(unsafe { call.bounded(values.cast(), count, MAX_NUMBERS, name) }?)
        }
        // SAFETY: The caller supplies `count` initialised numbers of the kind's type.
        EMUELLA_J2K_NUMBERS_SIGNED_16 => {
            Numbers::Signed16(unsafe { call.bounded(values.cast(), count, MAX_NUMBERS, name) }?)
        }
        // SAFETY: The caller supplies `count` initialised numbers of the kind's type.
        EMUELLA_J2K_NUMBERS_SIGNED_32 => {
            Numbers::Signed32(unsafe { call.bounded(values.cast(), count, MAX_NUMBERS, name) }?)
        }
        // SAFETY: The caller supplies `count` initialised numbers of the kind's type.
        EMUELLA_J2K_NUMBERS_FLOAT_32 => {
            Numbers::Float32(unsafe { call.bounded(values.cast(), count, MAX_NUMBERS, name) }?)
        }
        // SAFETY: The caller supplies `count` initialised numbers of the kind's type.
        EMUELLA_J2K_NUMBERS_FLOAT_64 => {
            Numbers::Float64(unsafe { call.bounded(values.cast(), count, MAX_NUMBERS, name) }?)
        }
        _ => {
            return Err(AbiFailure::invalid(format!(
                "{name} kind is not a known value"
            )));
        }
    }))
}

fn other_kind(name: &'static str) -> AbiFailure {
    AbiFailure::invalid(format!("{name} cannot be of that kind"))
}

fn dc_offsets(numbers: Numbers<'_>) -> Result<GeneralEncodeDcOffsets<'_>, AbiFailure> {
    Ok(match numbers {
        Numbers::Unsigned8(values) => GeneralEncodeDcOffsets::Unsigned8(values),
        Numbers::Signed16(values) => GeneralEncodeDcOffsets::Signed16(values),
        Numbers::Signed32(_) => return Err(other_kind("dc_offsets")),
        Numbers::Float32(values) => GeneralEncodeDcOffsets::Float32(values),
        Numbers::Float64(values) => GeneralEncodeDcOffsets::Float64(values),
    })
}

fn array<'call>(
    numbers: Numbers<'call>,
    name: &'static str,
) -> Result<GeneralEncodeArray<'call>, AbiFailure> {
    Ok(match numbers {
        Numbers::Unsigned8(_) => return Err(other_kind(name)),
        Numbers::Signed16(values) => GeneralEncodeArray::Signed16(values),
        Numbers::Signed32(values) => GeneralEncodeArray::Signed32(values),
        Numbers::Float32(values) => GeneralEncodeArray::Float32(values),
        Numbers::Float64(values) => GeneralEncodeArray::Float64(values),
    })
}

/// A caller's decomposition, with its splits as the facade names them.
struct DecompositionInput<'call> {
    splits: Vec<GeneralEncodeSplit>,
    depths: &'call [u8],
    structure: Vec<GeneralEncodeSplit>,
}

impl DecompositionInput<'_> {
    fn decomposition(&self) -> GeneralEncodeDecomposition<'_> {
        GeneralEncodeDecomposition::new(&self.splits).with_sub_levels(self.depths, &self.structure)
    }
}

fn splits(raw: &[u8], name: &'static str) -> Result<Vec<GeneralEncodeSplit>, AbiFailure> {
    let splits = raw.iter().map(|split| {
        Ok(match *split {
            EMUELLA_J2K_SPLIT_NONE => GeneralEncodeSplit::None,
            EMUELLA_J2K_SPLIT_BOTH => GeneralEncodeSplit::Both,
            EMUELLA_J2K_SPLIT_HORIZONTAL => GeneralEncodeSplit::Horizontal,
            EMUELLA_J2K_SPLIT_VERTICAL => GeneralEncodeSplit::Vertical,
            _ => return Err(unknown(name)),
        })
    });
    listed(splits, name)
}

/// # Safety
/// As [`versioned`], and for the lists that the structure counts.
unsafe fn read_decomposition<'call>(
    call: &'call ForeignCall,
    pointer: *const EmuellaJ2kEncodeDecompositionV0,
) -> Result<DecompositionInput<'call>, AbiFailure> {
    // SAFETY: The caller supplies the decomposition structure.
    let raw = unsafe { versioned(pointer) }?;
    // The encoder admits 32 levels and strings of 255 elements.
    // SAFETY: The caller supplies the splits that the structure counts.
    let levels = unsafe { call.bounded(raw.splits, raw.split_count, 255, "splits") }?;
    // SAFETY: The caller supplies the depths that the structure counts.
    let depths = unsafe { call.bounded(raw.depths, raw.depth_count, 255, "depths") }?;
    // SAFETY: The caller supplies the further splits that the structure counts.
    let structure = unsafe { call.bounded(raw.structure, raw.structure_count, 255, "structure") }?;
    Ok(DecompositionInput {
        splits: splits(levels, "split")?,
        depths,
        structure: splits(structure, "structure")?,
    })
}

/// A caller's kernel, with what the facade borrows from it.
enum KernelInput<'call> {
    Reversible(bool, Vec<GeneralEncodeReversibleStep<'call>>),
    Irreversible(bool, f64, Vec<&'call [f64]>),
}

impl KernelInput<'_> {
    fn kernel(&self) -> GeneralEncodeKernel<'_> {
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

/// # Safety
/// As [`versioned`], and for the steps and coefficients that the structure
/// counts.
unsafe fn read_kernel<'call>(
    call: &'call ForeignCall,
    pointer: *const EmuellaJ2kEncodeKernelV0,
) -> Result<KernelInput<'call>, AbiFailure> {
    // SAFETY: The caller supplies the kernel structure.
    let raw = unsafe { versioned(pointer) }?;
    let starts_odd = flag(raw.starts_odd, "starts_odd")?;
    // The encoder admits 64 steps and coefficients together.
    // SAFETY: The caller supplies the steps that the structure counts.
    let steps = unsafe { call.bounded(raw.steps, raw.step_count, 64, "kernel steps") }?;
    require(steps.iter().all(|step| step.reserved_byte == 0), || {
        "kernel step reserved field must be zero".into()
    })?;
    match raw.kind {
        EMUELLA_J2K_KERNEL_REVERSIBLE => {
            require(raw.scale == 0.0, || {
                "a reversible kernel has no scale".into()
            })?;
            let mut given = list_of(steps.len(), "kernel steps")?;
            for step in steps {
                require(step.reals.is_null(), || {
                    "a step of a reversible kernel has no reals".into()
                })?;
                // SAFETY: The caller supplies the coefficients that the step counts.
                let coefficients =
                    unsafe { call.bounded(step.integers, step.coefficient_count, 64, "integers") }?;
                given.push(GeneralEncodeReversibleStep::new(
                    step.exponent,
                    step.residue,
                    coefficients,
                ));
            }
            Ok(KernelInput::Reversible(starts_odd, given))
        }
        EMUELLA_J2K_KERNEL_IRREVERSIBLE => {
            let mut given = list_of(steps.len(), "kernel steps")?;
            for step in steps {
                let plain = step.integers.is_null() && (step.residue, step.exponent) == (0, 0);
                require(plain, || {
                    "a step of an irreversible kernel has reals alone".into()
                })?;
                // SAFETY: The caller supplies the coefficients that the step counts.
                given.push(unsafe {
                    call.bounded(step.reals, step.coefficient_count, 64, "reals")
                }?);
            }
            Ok(KernelInput::Irreversible(starts_odd, raw.scale, given))
        }
        _ => Err(unknown("kernel kind")),
    }
}

/// # Safety
/// As [`versioned`] for a non-null pointer, and for the values it names.
unsafe fn read_point_transform<'call>(
    call: &'call ForeignCall,
    raw: &EmuellaJ2kEncodePart2ComponentV0,
) -> Result<GeneralEncodePointTransform<'call>, AbiFailure> {
    // SAFETY: The caller supplies the gamma structure of a non-null pointer.
    let gamma = unsafe { optional(raw.gamma) }?;
    // SAFETY: The caller supplies the table structure of a non-null pointer.
    let table = unsafe { optional(raw.table) }?;
    Ok(match (raw.point_transform, gamma, table) {
        (EMUELLA_J2K_POINT_TRANSFORM_NONE, None, None) => GeneralEncodePointTransform::None,
        (EMUELLA_J2K_POINT_TRANSFORM_GAMMA, Some(gamma), None) => {
            GeneralEncodePointTransform::Gamma(GeneralEncodeGamma::new(
                [
                    gamma.exponent,
                    gamma.toe_slope,
                    gamma.threshold,
                    gamma.continuity_a,
                    gamma.continuity_b,
                ],
                gamma.coded_bits,
            ))
        }
        (EMUELLA_J2K_POINT_TRANSFORM_TABLE, None, Some(table)) => {
            // SAFETY: The caller supplies the entries that the table counts.
            let values =
                unsafe { call.bounded(table.values, table.value_count, 8_192, "table values") }?;
            GeneralEncodePointTransform::Table(
                GeneralEncodePointTable::new(table.precision, values, table.coded_bits)
                    .with_range(table.minimum, table.maximum)
                    .with_coded_signed(flag(table.coded_signed, "coded_signed")?),
            )
        }
        (EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE, None, None) => {
            GeneralEncodePointTransform::SignMagnitude
        }
        (kind, ..) if kind > EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE => {
            return Err(unknown("point_transform"));
        }
        _ => {
            return Err(AbiFailure::invalid(
                "gamma and table must be null but for the point_transform that has one",
            ));
        }
    })
}

/// The extensions of one component, with what the facade borrows from them.
struct Part2ComponentInput<'call> {
    point_transform: GeneralEncodePointTransform<'call>,
    deadzone: GeneralEncodeDeadzone<'call>,
    trellis: bool,
    decomposition: Option<DecompositionInput<'call>>,
    kernel: Option<KernelInput<'call>>,
}

impl Part2ComponentInput<'_> {
    fn component(&self) -> GeneralEncodePart2Component<'_> {
        let mut component = GeneralEncodePart2Component::default()
            .with_point_transform(self.point_transform)
            .with_deadzone(self.deadzone)
            .with_trellis(self.trellis);
        if let Some(input) = &self.decomposition {
            component = component.with_decomposition(input.decomposition());
        }
        if let Some(input) = &self.kernel {
            component = component.with_kernel(input.kernel());
        }
        component
    }
}

/// # Safety
/// As [`versioned`] for every structure that `raw` names, and for the values
/// that those count.
unsafe fn read_component<'call>(
    call: &'call ForeignCall,
    raw: &EmuellaJ2kEncodePart2ComponentV0,
) -> Result<Part2ComponentInput<'call>, AbiFailure> {
    // SAFETY: The caller supplies the adjustments that the component counts.
    let adjustments = unsafe {
        call.bounded(
            raw.deadzone_adjustments,
            raw.deadzone_count,
            EMUELLA_J2K_ENCODE_MAX_SUB_BANDS,
            "deadzone_adjustments",
        )
    }?;
    let deadzone = match (raw.deadzone, adjustments) {
        (EMUELLA_J2K_DEADZONE_STANDARD, []) => GeneralEncodeDeadzone::Standard,
        (EMUELLA_J2K_DEADZONE_STANDARD, _) => {
            return Err(AbiFailure::invalid(
                "a standard deadzone has no deadzone_adjustments",
            ));
        }
        (EMUELLA_J2K_DEADZONE_DERIVED, [one]) => GeneralEncodeDeadzone::Derived(*one),
        (EMUELLA_J2K_DEADZONE_DERIVED, _) => {
            return Err(AbiFailure::invalid(
                "a derived deadzone has one of deadzone_adjustments",
            ));
        }
        (EMUELLA_J2K_DEADZONE_EXPOUNDED, all) => GeneralEncodeDeadzone::Expounded(all),
        _ => return Err(unknown("deadzone")),
    };
    Ok(Part2ComponentInput {
        // SAFETY: The caller supplies what the component names.
        point_transform: unsafe { read_point_transform(call, raw) }?,
        deadzone,
        trellis: flag(raw.trellis, "trellis")?,
        decomposition: if raw.decomposition.is_null() {
            None
        } else {
            // SAFETY: The caller supplies the structure of a non-null pointer.
            Some(unsafe { read_decomposition(call, raw.decomposition) }?)
        },
        kernel: if raw.kernel.is_null() {
            None
        } else {
            // SAFETY: The caller supplies the structure of a non-null pointer.
            Some(unsafe { read_kernel(call, raw.kernel) }?)
        },
    })
}

/// # Safety
/// The caller supplies the indices and numbers that `raw` counts.
unsafe fn read_collection<'call>(
    call: &'call ForeignCall,
    raw: &EmuellaJ2kEncodeComponentCollectionV0,
) -> Result<GeneralEncodeComponentCollection<'call>, AbiFailure> {
    let most = EMUELLA_J2K_ENCODE_MAX_COMPONENTS;
    // SAFETY: The caller supplies the components that the collection counts.
    let inputs = unsafe { call.bounded(raw.inputs, raw.input_count, most, "inputs") }?;
    // SAFETY: The caller supplies the components that the collection counts.
    let outputs = unsafe { call.bounded(raw.outputs, raw.output_count, most, "outputs") }?;
    let mut collection = GeneralEncodeComponentCollection::new(inputs, outputs);
    // SAFETY: The caller supplies the numbers that the list counts.
    if let Some(numbers) = unsafe { read_numbers(call, &raw.array, "array") }? {
        collection = collection.with_array(array(numbers, "array")?);
    }
    // SAFETY: The caller supplies the numbers that the list counts.
    if let Some(numbers) = unsafe { read_numbers(call, &raw.offsets, "offsets") }? {
        collection = collection.with_offsets(array(numbers, "offsets")?);
    }
    Ok(collection)
}

/// A caller's use of Part 2.
#[derive(Default)]
pub(crate) struct Part2Input<'call> {
    dc_offsets: Option<GeneralEncodeDcOffsets<'call>>,
    components: Vec<Part2ComponentInput<'call>>,
    stages: Vec<Vec<GeneralEncodeComponentCollection<'call>>>,
    bypass_start: Option<GeneralEncodeBypassStart>,
}

impl Part2Input<'_> {
    /// Call `operation` with the facade's description of the extensions.
    pub(crate) fn with<R>(
        &self,
        operation: impl FnOnce(&GeneralEncodePart2<'_>) -> Result<R, AbiFailure>,
    ) -> Result<R, AbiFailure> {
        let components = self.components.iter().map(|raw| Ok(raw.component()));
        let components = listed(components, "Part 2 components")?;
        let stages = self
            .stages
            .iter()
            .map(|collections| Ok(GeneralEncodeComponentStage::new(collections)));
        let stages = listed(stages, "component_stages")?;
        let mut part2 = GeneralEncodePart2::default()
            .with_components(&components)
            .with_component_stages(&stages);
        if let Some(offsets) = self.dc_offsets {
            part2 = part2.with_dc_offsets(offsets);
        }
        if let Some(start) = self.bypass_start {
            part2 = part2.with_bypass_start(start);
        }
        operation(&part2)
    }
}

/// # Safety
/// As [`versioned`] for a non-null pointer, and for every structure and value
/// that it names, directly or through another.
pub(crate) unsafe fn read_part2<'call>(
    call: &'call ForeignCall,
    pointer: *const EmuellaJ2kEncodePart2V0,
) -> Result<Part2Input<'call>, AbiFailure> {
    // SAFETY: The caller supplies the structure of a non-null pointer.
    let Some(raw) = unsafe { optional(pointer) }? else {
        return Ok(Part2Input::default());
    };
    // SAFETY: The caller supplies `component_count` structures, each as large as the first says.
    let given = unsafe {
        versioned_array(
            raw.components,
            raw.component_count,
            EMUELLA_J2K_ENCODE_MAX_COMPONENTS,
            "Part 2 components",
        )
    }?;
    let mut components = list_of(given.len(), "Part 2 components")?;
    for component in &given {
        // SAFETY: The caller supplies what the component names.
        components.push(unsafe { read_component(call, component) }?);
    }
    // SAFETY: The caller supplies the stages that the structure counts. The encoder admits 255.
    let given = unsafe {
        call.bounded(
            raw.component_stages,
            raw.component_stage_count,
            255,
            "component_stages",
        )
    }?;
    // Stages may name one array, so the caller's memory does not bound the
    // collections. This count does.
    let mut room = EMUELLA_J2K_ENCODE_MAX_COLLECTIONS;
    let mut stages = list_of(given.len(), "component_stages")?;
    for stage in given {
        require(stage.reserved_word == 0, || {
            "component stage reserved field must be zero".into()
        })?;
        // SAFETY: The caller supplies the collections that the stage counts.
        let given = unsafe {
            call.bounded(
                stage.collections,
                stage.collection_count,
                room,
                "collections",
            )
        }?;
        room -= stage.collection_count;
        let mut collections = list_of(given.len(), "collections")?;
        for collection in given {
            // SAFETY: The caller supplies what the collection names.
            collections.push(unsafe { read_collection(call, collection) }?);
        }
        stages.push(collections);
    }
    // SAFETY: The caller supplies the numbers that the list counts.
    let offsets = unsafe { read_numbers(call, &raw.dc_offsets, "dc_offsets") }?;
    Ok(Part2Input {
        dc_offsets: offsets.map(dc_offsets).transpose()?,
        components,
        stages,
        bypass_start: match raw.bypass_start {
            EMUELLA_J2K_BYPASS_START_PART_1 => None,
            EMUELLA_J2K_BYPASS_START_SECOND_BIT_PLANE => {
                Some(GeneralEncodeBypassStart::SecondBitplane)
            }
            EMUELLA_J2K_BYPASS_START_THIRD_BIT_PLANE => {
                Some(GeneralEncodeBypassStart::ThirdBitplane)
            }
            EMUELLA_J2K_BYPASS_START_FOURTH_BIT_PLANE => {
                Some(GeneralEncodeBypassStart::FourthBitplane)
            }
            _ => return Err(unknown("bypass_start")),
        },
    })
}

/// Check that a caller's storage can take `count` values.
fn check_room<T>(output: *mut T, count: usize, name: &'static str) -> Result<(), AbiFailure> {
    require(
        !output.is_null() && (output as usize).is_multiple_of(align_of::<T>()),
        || format!("{name} must be non-null and aligned"),
    )?;
    check_extent(output as usize, count, size_of::<T>(), name)
}

/// # Safety
/// The caller supplies exclusive writable storage for `values.len()` values,
/// disjoint from them, whose extent [`check_room`] has admitted.
unsafe fn write_values<T: Copy>(
    output: *mut T,
    values: &[T],
    name: &'static str,
) -> Result<(), AbiFailure> {
    for (index, value) in values.iter().enumerate() {
        // SAFETY: The caller supplies storage for each value, which this index is within.
        unsafe { checked_write(output.wrapping_add(index), *value, name) }?;
    }
    Ok(())
}

/// Give a list of bytes and its count to a caller who may have asked for the
/// count alone.
///
/// # Safety
/// The caller supplies `capacity` writable bytes and storage for one count,
/// exclusive and disjoint from the list and from each other.
unsafe fn publish(
    list: &[u8],
    output: *mut u8,
    capacity: usize,
    count_output: *mut usize,
    name: &'static str,
) -> Result<(), AbiFailure> {
    require(!output.is_null() || capacity == 0, || {
        format!("{name} must be non-null")
    })?;
    // SAFETY: The caller supplies exclusive, disjoint output storage.
    unsafe { checked_write(count_output, list.len(), "count_output") }?;
    if output.is_null() && capacity == 0 {
        return Ok(());
    }
    require(capacity >= list.len(), || {
        format!("{name} needs room for {} bytes", list.len())
    })?;
    // SAFETY: The caller supplies `capacity` exclusive, disjoint writable bytes.
    unsafe { checked_copy(output, list) }
}

#[unsafe(no_mangle)]
/// Tell the depth, in bits, of each component that the codestream has for an
/// image under `part2`.
///
/// Component stages give the codestream signed components of depths of their
/// own. A quantiser step is relative to the depth, so steps of one size need an
/// exponent higher by one for each bit that a component is deeper. `samples` and
/// `sample_bytes` of each component are not read. A null `part2` uses no
/// extension.
///
/// `count_output` receives how many the codestream has, which is at most as many
/// as the image has, and `depths` one byte for each. A `capacity` below the count
/// is `INVALID_ARGUMENT` and writes no depth. The count is zero after any other
/// failure. Null `depths` with a zero `capacity` ask for the count alone. Stages
/// that an encode refuses are refused here.
///
/// # Safety
/// The obligations of `emuella_j2k_encode` for `image`, for `part2` as its
/// markers name it and for `error_output` apply, but for the samples. `depths`
/// must provide `capacity` writable bytes and `count_output` storage for one
/// count, disjoint from every input and from each other.
pub unsafe extern "C" fn emuella_j2k_encode_component_depths(
    image: *const EmuellaJ2kEncodeImageV0,
    part2: *const EmuellaJ2kEncodePart2V0,
    depths: *mut u8,
    capacity: usize,
    count_output: *mut usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(count_output, 0, "count_output") }?;
        // SAFETY: The export supplies the image and what it names, but for the samples.
        let image = unsafe { read_image(&call, image, false) }?;
        // SAFETY: The export supplies the extensions and what they name.
        let part2 = unsafe { read_part2(&call, part2) }?;
        let found = image.with(|image| {
            part2.with(|part2| {
                general_encode_component_depths(image, part2).map_err(AbiFailure::from)
            })
        })?;
        // SAFETY: The export supplies exclusive, disjoint storage for the bytes and the count.
        unsafe { publish(&found, depths, capacity, count_output, "depths") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Tell the base-2 logarithm of the gain of every sub-band of a decomposition,
/// in the order of the codestream, in which expounded steps and deadzones are.
///
/// The size of a step doubles for each. `count_output` receives how many there
/// are, which is at most `EMUELLA_J2K_ENCODE_MAX_SUB_BANDS`, and `gains` one byte
/// for each. `capacity`, null `gains` and a failure are as
/// `emuella_j2k_encode_component_depths` has them for its depths. A
/// decomposition that an encode refuses is `INVALID_ARGUMENT`.
///
/// # Safety
/// The obligations of `emuella_j2k_encode` for `decomposition`, as its markers
/// name it, and for `error_output` apply. `gains` must provide `capacity`
/// writable bytes and `count_output` storage for one count, disjoint from every
/// input and from each other.
pub unsafe extern "C" fn emuella_j2k_encode_sub_band_gains(
    decomposition: *const EmuellaJ2kEncodeDecompositionV0,
    gains: *mut u8,
    capacity: usize,
    count_output: *mut usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(count_output, 0, "count_output") }?;
        // SAFETY: The export supplies the decomposition and what it names.
        let input = unsafe { read_decomposition(&call, decomposition) }?;
        let found = input.decomposition().sub_band_gains().ok_or_else(|| {
            AbiFailure::invalid("decomposition is one that an encode refuses, with the reason")
        })?;
        // SAFETY: The export supplies exclusive, disjoint storage for the bytes and the count.
        unsafe { publish(&found, gains, capacity, count_output, "gains") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Derive the arrays that decorrelate components of an image, for a collection
/// of a component stage.
///
/// `components` are `component_count` indices, at most 256, of components that
/// share their sampling, each once. The `kept` decorrelated ones of most
/// variance are kept. The samples count as `part2` makes them, after any point
/// transform, and all of them are read. The other extensions of `part2` have no
/// effect, and a null `part2` uses none. The limits of `control` hold as in an
/// encode, and `cancel` stops it as it stops `emuella_j2k_encode_cancellable`.
/// Either may be null.
///
/// `array` takes `array_count` numbers, which is `component_count` times `kept`:
/// a row for each of `components` of a number for each kept one. `offsets` takes
/// a number for each of `components`. Both are of the kind `FLOAT_32`, for a
/// collection whose `inputs` are the kept components of the codestream, in the
/// order of the columns, and whose `outputs` are `components`. `variances` takes
/// the variance of every decorrelated component, the largest first and
/// `component_count` in all. Failure writes none of them.
///
/// # Safety
/// The obligations of `emuella_j2k_encode_cancellable` for `image`, `control`,
/// `cancel` and `error_output`, and for `part2` as its markers name it, apply.
/// `components` must name `component_count` readable, initialised indices. The
/// three outputs must provide writable storage for the numbers above, disjoint
/// from every input and from each other.
#[allow(clippy::too_many_arguments, reason = "the C signature")]
pub unsafe extern "C" fn emuella_j2k_encode_decorrelation(
    image: *const EmuellaJ2kEncodeImageV0,
    part2: *const EmuellaJ2kEncodePart2V0,
    components: *const u16,
    component_count: u32,
    kept: u32,
    control: *const EmuellaJ2kEncodeControlV0,
    cancel: *const EmuellaJ2kCancel,
    array: *mut f32,
    array_count: usize,
    offsets: *mut f32,
    variances: *mut f64,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        let call = ForeignCall;
        // SAFETY: The export supplies the image and what it names.
        let image = unsafe { read_image(&call, image, true) }?;
        // SAFETY: The export supplies the extensions and what they name.
        let part2 = unsafe { read_part2(&call, part2) }?;
        // SAFETY: The export supplies the indices that it counts.
        let components = unsafe {
            call.bounded(
                components,
                component_count,
                EMUELLA_J2K_ENCODE_MAX_COMPONENTS,
                "components",
            )
        }?;
        // SAFETY: The export supplies the control structure.
        let mut control = unsafe { read_control(control) }?;
        // SAFETY: The export keeps a non-null cancellation handle live for this call.
        if let Some(stop) = unsafe { stop_flag(cancel) }? {
            control = control.with_stop(stop);
        }
        let kept = usize::try_from(kept).unwrap_or(usize::MAX);
        // An empty list and a `kept` out of range are the facade's to refuse,
        // and have no storage to check.
        if (1..=components.len()).contains(&kept) {
            require(array_count == components.len() * kept, || {
                format!("array_count must be {}", components.len() * kept)
            })?;
            check_room(array, array_count, "array")?;
            check_room(offsets, components.len(), "offsets")?;
            check_room(variances, components.len(), "variances")?;
        }
        let found = image.with(|image| {
            part2.with(|part2| {
                general_encode_decorrelation(image, part2, components, kept, &control)
                    .map_err(AbiFailure::from)
            })
        })?;
        // SAFETY: The export supplies exclusive, disjoint storage for the array.
        unsafe { write_values(array, &found.array, "array") }?;
        // SAFETY: The export supplies exclusive, disjoint storage for the offsets.
        unsafe { write_values(offsets, &found.offsets, "offsets") }?;
        // SAFETY: The export supplies exclusive, disjoint storage for the variances.
        unsafe { write_values(variances, &found.variances, "variances") }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[cfg(test)]
mod tests;
