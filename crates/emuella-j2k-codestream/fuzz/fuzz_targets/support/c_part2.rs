//! The extensions of Part 2 that a picture is encoded with, and the functions
//! that help a C program to describe them.

use crate::c_api::*;
use std::ptr::null;

/// How many bytes of the input choose the extensions.
pub const DRAWN: usize = 96;

/// The numbers of a list, in storage of exactly their size.
struct Listed {
    small: Box<[u8]>,
    short: Box<[i16]>,
    long: Box<[i32]>,
    float: Box<[f32]>,
    double: Box<[f64]>,
}

impl Listed {
    fn drawn(count: usize, choices: &mut Choices<'_>) -> Self {
        let small: Box<[u8]> = (0..count).map(|_| choices.byte()).collect();
        let signed = |byte: &u8| byte.cast_signed();
        Self {
            short: small.iter().map(|byte| signed(byte).into()).collect(),
            long: small.iter().map(|byte| signed(byte).into()).collect(),
            float: small.iter().map(|b| f32::from(signed(b)) / 8.0).collect(),
            double: small.iter().map(|b| f64::from(signed(b)) / 8.0).collect(),
            small,
        }
    }

    /// The numbers as `kind`, or of no kind that there is.
    fn of(&self, kind: u8, count: u32) -> EmuellaJ2kEncodeNumbersV0 {
        EmuellaJ2kEncodeNumbersV0 {
            values: match kind {
                EMUELLA_J2K_NUMBERS_NONE => null(),
                EMUELLA_J2K_NUMBERS_UNSIGNED_8 => self.small.as_ptr().cast(),
                EMUELLA_J2K_NUMBERS_SIGNED_16 => self.short.as_ptr().cast(),
                EMUELLA_J2K_NUMBERS_SIGNED_32 => self.long.as_ptr().cast(),
                EMUELLA_J2K_NUMBERS_FLOAT_32 => self.float.as_ptr().cast(),
                _ => self.double.as_ptr().cast(),
            },
            count: if kind == EMUELLA_J2K_NUMBERS_NONE {
                0
            } else {
                count
            },
            kind,
            reserved_bytes: [0; 3],
        }
    }
}

/// Calls a function that publishes a list of bytes, with room for it, with one
/// byte too few and with none.
fn listed(
    most: usize,
    fill: impl Fn(*mut u8, usize, *mut usize, *mut *mut EmuellaJ2kError) -> EmuellaJ2kStatus,
) -> Outcome<Box<[u8]>> {
    let mut count = usize::MAX;
    let asked = call(|error| fill(std::ptr::null_mut(), 0, &mut count, error));
    assert!(asked.is_ok() || count == 0);
    asked?;
    assert!((1..=most).contains(&count), "{count} of at most {most}");
    let mut list = vec![UNWRITTEN; count].into_boxed_slice();
    let mut found = 0;
    let short = &mut list[..count - 1];
    refused(call(|error| {
        // A null list with no room asks for the count alone.
        fill(short.as_mut_ptr(), short.len(), &mut found, error)
    }));
    assert_eq!(found, count);
    assert!(list.iter().all(|byte| *byte == UNWRITTEN));
    call(|error| fill(list.as_mut_ptr(), count, &mut found, error)).expect("the same list");
    assert_eq!(found, count);
    Ok(list)
}

/// Draws extensions for `image`, and gives them to `used` with the image that
/// they suit and whether samples are to come back as they were.
pub fn extended(
    image: &EmuellaJ2kEncodeImageV0,
    options: &EmuellaJ2kEncodeOptionsV0,
    choices: &mut Choices<'_>,
    used: impl Fn(&EmuellaJ2kEncodeImageV0, &EmuellaJ2kEncodePart2V0, bool),
) {
    let count = image.component_count as usize;
    // SAFETY: Here and below, a description lives as long as this call, and
    // names as many elements as it counts.
    let mut components = unsafe { std::slice::from_raw_parts(image.components, count) }.to_vec();
    let mut exact = true;

    let mut gamma = EmuellaJ2kEncodeGammaV0::stated();
    gamma.exponent = (1 + u32::from(choices.byte())) << 10;
    gamma.toe_slope = 65_535;
    gamma.threshold = u32::from(choices.below(3)) << 4;
    gamma.continuity_a = 65_535;
    gamma.coded_bits = 1 + choices.below(28);
    let mut entries: Vec<u32> = (0..2 + choices.below(5))
        .map(|_| choices.byte().into())
        .collect();
    if !choices.once_in(16) {
        entries.sort_unstable();
    }
    let mut table = EmuellaJ2kEncodePointTableV0::stated();
    table.values = entries.as_ptr();
    table.value_count = entries.len() as u32;
    table.maximum = u32::MAX;
    if choices.once_in(4) {
        table.minimum = u32::from(choices.byte()) << 23;
        table.maximum = u32::from(choices.byte()) << 24;
    }
    table.precision = 8;
    table.coded_bits = 1 + choices.below(27);
    table.coded_signed = choices.below(8) % 2;

    let coding = |one: &EmuellaJ2kEncodeComponentV0| {
        let own = if one.coding.is_null() {
            options.coding
        } else {
            one.coding
        };
        // SAFETY: As above.
        unsafe { (*own).decomposition_levels }
    };
    let split = |choices: &mut Choices<'_>| match choices.byte() {
        255 => 4,
        byte => 1 + byte % 3,
    };
    // Those of one component serve as those of all with as many levels.
    let levels = coding(&components[0]);
    let splits: Vec<u8> = (0..levels).map(|_| split(choices)).collect();
    let depths: Vec<u8> = (0..choices.below(4).min(levels))
        .map(|_| 1 + choices.below(32) % 3)
        .collect();
    let structure: Vec<u8> = (0..choices.below(18).saturating_sub(9))
        .map(|_| split(choices) * (choices.below(3) % 2))
        .collect();
    let mut decomposition = EmuellaJ2kEncodeDecompositionV0::stated();
    decomposition.splits = splits.as_ptr();
    decomposition.split_count = splits.len() as u32;
    decomposition.depths = depths.as_ptr();
    decomposition.depth_count = depths.len() as u32;
    decomposition.structure = structure.as_ptr();
    decomposition.structure_count = structure.len() as u32;
    // SAFETY: Here and below, every structure and what it names live until the
    // call returns, and each destination has the size given.
    let gains = listed(
        EMUELLA_J2K_ENCODE_MAX_SUB_BANDS as usize,
        |to, room, count, error| unsafe {
            emuella_j2k_encode_sub_band_gains(&decomposition, to, room, count, error)
        },
    );

    // Two steps, of which the first leaves nothing of a constant and the second
    // or the scale keeps its level, so that an encode seldom refuses them.
    let exponent = 1 + choices.below(12);
    let [first, second, third, near, far] = [(); 5].map(|()| choices.byte().cast_signed());
    let own = i16::from(first);
    let whole = [
        [own, -(1 << (exponent - 1)) - own],
        [second, third].map(i16::from),
    ];
    let real = [near, far].map(|one| f64::from(one) / 128.0);
    let exponents = [exponent, choices.below(16)];
    let steps = [false, true].map(|irreversible| {
        [0, 1].map(|index: usize| {
            let mut step: EmuellaJ2kEncodeKernelStepV0 = blank();
            if irreversible {
                step.reals = &real[index];
                step.coefficient_count = 1;
            } else {
                step.integers = whole[index].as_ptr();
                step.coefficient_count = 2;
                step.residue = i16::from(choices.byte().cast_signed());
                step.exponent = exponents[index];
            }
            step
        })
    });
    let starts_odd = u8::from(choices.once_in(8));
    let scale = 1.0 + 2.0 * real[1] * (1.0 + 2.0 * real[0]);
    let kernels = [0, 1].map(|index: usize| {
        let mut kernel = EmuellaJ2kEncodeKernelV0::stated();
        kernel.scale = [0.0, scale][index];
        kernel.steps = steps[index].as_ptr();
        kernel.step_count = 2;
        kernel.kind = [
            EMUELLA_J2K_KERNEL_REVERSIBLE,
            EMUELLA_J2K_KERNEL_IRREVERSIBLE,
        ][index];
        kernel.starts_odd = starts_odd;
        kernel
    });

    let mut adjustments = Vec::new();
    let mut quantisers = Vec::new();
    let mut own = Vec::new();
    for one in &mut components {
        let mut extension = EmuellaJ2kEncodePart2ComponentV0::stated();
        let quantised = one.quantization != EMUELLA_J2K_QUANTIZATION_REVERSIBLE;
        extension.point_transform = match choices.below(8) {
            0 if one.is_signed == 0 => EMUELLA_J2K_POINT_TRANSFORM_GAMMA,
            1 => EMUELLA_J2K_POINT_TRANSFORM_TABLE,
            2 if one.is_signed == 1 => EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE,
            _ => EMUELLA_J2K_POINT_TRANSFORM_NONE,
        };
        exact &= extension.point_transform == EMUELLA_J2K_POINT_TRANSFORM_NONE;
        match extension.point_transform {
            EMUELLA_J2K_POINT_TRANSFORM_GAMMA => extension.gamma = &gamma,
            EMUELLA_J2K_POINT_TRANSFORM_TABLE => extension.table = &table,
            _ => {}
        }
        if choices.once_in(3) {
            extension.kernel = &kernels[usize::from(quantised ^ choices.once_in(32))];
        }
        let mut bands = 3 * usize::from(coding(one)) + 1;
        if choices.once_in(3) {
            extension.decomposition = &decomposition;
            bands = gains.as_ref().map_or(bands, |gains| gains.len());
        }
        if quantised {
            if one.quantization == EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED && !one.steps.is_null()
            {
                // SAFETY: As above.
                let step = unsafe { *one.steps };
                quantisers.push(vec![step; bands].into_boxed_slice());
                let steps = quantisers.last().expect("the steps");
                (one.steps, one.step_count) = (steps.as_ptr(), bands as u32);
            }
            extension.trellis = u8::from(choices.once_in(4));
            extension.deadzone = choices.below(8) % 3;
            let wanted = match extension.deadzone {
                EMUELLA_J2K_DEADZONE_STANDARD => 0,
                EMUELLA_J2K_DEADZONE_DERIVED => 1,
                _ => bands,
            };
            let adjustment = i16::from(choices.byte().cast_signed()) << 8;
            adjustments.push(vec![adjustment; wanted].into_boxed_slice());
            let given = adjustments.last().expect("the adjustments");
            extension.deadzone_adjustments = given.as_ptr();
            extension.deadzone_count = given.len() as u32;
        }
        own.push(extension);
    }
    let mut image = *image;
    image.components = components.as_ptr();

    let inputs = 1 + usize::from(choices.below(count as u8));
    // The components that a stage names, as chance seldom has them.
    let indices: Vec<u16> = (0..count as u16).collect();
    let numbers = Listed::drawn(inputs * count, choices);
    let added = Listed::drawn(count, choices);
    let kind = 2 + choices.below(32) % 4;
    let collection = EmuellaJ2kEncodeComponentCollectionV0 {
        inputs: indices.as_ptr(),
        outputs: indices.as_ptr(),
        input_count: inputs as u32,
        output_count: count as u32,
        array: numbers.of(kind, (inputs * count) as u32),
        offsets: added.of(
            if choices.once_in(3) { kind } else { 0 },
            count as u32 + u32::from(choices.once_in(32)),
        ),
    };
    let stages = [EmuellaJ2kEncodeComponentStageV0 {
        collections: &collection,
        collection_count: 1,
        reserved_word: 0,
    }; 2];
    let mut part2 = EmuellaJ2kEncodePart2V0::stated();
    if !choices.once_in(8) {
        part2.components = own.as_ptr();
        part2.component_count = count as u32;
    } else {
        exact = false;
    }
    if choices.once_in(4) {
        part2.component_stages = stages.as_ptr();
        part2.component_stage_count = 1 + u32::from(choices.once_in(4));
        exact = false;
    } else if choices.once_in(3) {
        let kind = [1, 2, 4, 5, 3][usize::from(choices.below(16) % 5)];
        part2.dc_offsets = added.of(kind, count as u32);
        exact &= kind <= EMUELLA_J2K_NUMBERS_SIGNED_16;
    }
    // SAFETY: The coding of the options lives as long as this call.
    let bypass = unsafe { (*options.coding).code_block_style } & 1 == 1;
    if bypass ^ choices.once_in(32) {
        part2.bypass_start = [2, 3, 4, 0, 1][usize::from(choices.below(16) % 5)];
    }
    if choices.once_in(32) {
        part2.reserved_bytes[6] = 1;
    }

    let depths = listed(count, |to, room, found, error| unsafe {
        emuella_j2k_encode_component_depths(&image, &part2, to, room, found, error)
    });
    if let Ok(depths) = &depths {
        assert!(depths.iter().all(|bits| (1..=38).contains(bits)));
    }
    decorrelate(&image, &part2, &indices, inputs as u32, choices);
    used(&image, &part2, exact);
}

/// Asks for the arrays that decorrelate components, and checks that a failure
/// writes nothing.
fn decorrelate(
    image: &EmuellaJ2kEncodeImageV0,
    part2: &EmuellaJ2kEncodePart2V0,
    indices: &[u16],
    kept: u32,
    choices: &mut Choices<'_>,
) {
    let count = indices.len();
    let wrong = choices.once_in(8);
    let part2: *const _ = if choices.once_in(2) { null() } else { part2 };
    let run = |room: usize| {
        let mut array = vec![f32::NAN; room].into_boxed_slice();
        let mut offsets = vec![f32::NAN; count].into_boxed_slice();
        let mut variances = vec![f64::NAN; count].into_boxed_slice();
        // SAFETY: As above.
        let outcome = call(|error| unsafe {
            emuella_j2k_encode_decorrelation(
                image,
                part2,
                indices.as_ptr(),
                count as u32,
                kept,
                null(),
                null(),
                array.as_mut_ptr(),
                room,
                offsets.as_mut_ptr(),
                variances.as_mut_ptr(),
                error,
            )
        });
        let written = array.iter().chain(&offsets).map(|one| f64::from(*one));
        let written = written.chain(variances.iter().copied());
        if outcome.is_ok() {
            assert!(written.into_iter().all(f64::is_finite));
            assert!(variances.is_sorted_by(|one, next| one >= next));
        } else {
            assert!(written.into_iter().all(f64::is_nan));
        }
        outcome
    };
    let room = count * kept as usize;
    let outcome = run(room);
    assert_eq!(outcome, run(room), "the same picture twice");
    if wrong {
        assert!(run(room - 1).is_err());
    }
}
