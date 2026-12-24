//! What a C caller describes under Part 2 is what the facade encodes, and what
//! it refuses is refused with the same words. What C alone can say wrongly is
//! refused before the facade sees it.

use super::*;
use crate::encode::tests::*;

include!("../../tests/native/part2_fixtures.rs");

/// Null for an empty list.
fn listed<T>(list: &[T]) -> *const T {
    list.first().map_or(ptr::null(), |_| list.as_ptr())
}

/// The numbers of a list, or none.
fn numbers(numbers: Option<&Part2Numbers>) -> EmuellaJ2kEncodeNumbersV0 {
    let list = |values: *const core::ffi::c_void, count: usize, kind| EmuellaJ2kEncodeNumbersV0 {
        values,
        count: count as u32,
        kind,
        reserved_bytes: [0; 3],
    };
    match numbers {
        None => list(ptr::null(), 0, EMUELLA_J2K_NUMBERS_NONE),
        Some(Part2Numbers::Unsigned8(values)) => list(
            values.as_ptr().cast(),
            values.len(),
            EMUELLA_J2K_NUMBERS_UNSIGNED_8,
        ),
        Some(Part2Numbers::Signed16(values)) => list(
            values.as_ptr().cast(),
            values.len(),
            EMUELLA_J2K_NUMBERS_SIGNED_16,
        ),
        Some(Part2Numbers::Signed32(values)) => list(
            values.as_ptr().cast(),
            values.len(),
            EMUELLA_J2K_NUMBERS_SIGNED_32,
        ),
        Some(Part2Numbers::Float32(values)) => list(
            values.as_ptr().cast(),
            values.len(),
            EMUELLA_J2K_NUMBERS_FLOAT_32,
        ),
        Some(Part2Numbers::Float64(values)) => list(
            values.as_ptr().cast(),
            values.len(),
            EMUELLA_J2K_NUMBERS_FLOAT_64,
        ),
    }
}

fn split_values(splits: &[Part2Split]) -> Vec<u8> {
    splits
        .iter()
        .map(|split| match split {
            Part2Split::None => EMUELLA_J2K_SPLIT_NONE,
            Part2Split::Both => EMUELLA_J2K_SPLIT_BOTH,
            Part2Split::Horizontal => EMUELLA_J2K_SPLIT_HORIZONTAL,
            Part2Split::Vertical => EMUELLA_J2K_SPLIT_VERTICAL,
            _ => unreachable!("no fixture has another split"),
        })
        .collect()
}

fn decomposition(
    splits: &[u8],
    depths: &[u8],
    structure: &[u8],
) -> EmuellaJ2kEncodeDecompositionV0 {
    headered!(EmuellaJ2kEncodeDecompositionV0 {
        splits: splits.as_ptr(),
        depths: depths.as_ptr(),
        structure: structure.as_ptr(),
        split_count: splits.len() as u32,
        depth_count: depths.len() as u32,
        structure_count: structure.len() as u32,
        reserved_word: 0,
    })
}

fn kernel(
    kind: u8,
    starts_odd: bool,
    scale: f64,
    steps: &[EmuellaJ2kEncodeKernelStepV0],
) -> EmuellaJ2kEncodeKernelV0 {
    headered!(EmuellaJ2kEncodeKernelV0 {
        scale: scale,
        steps: steps.as_ptr(),
        step_count: steps.len() as u32,
        kind: kind,
        starts_odd: starts_odd.into(),
        reserved_bytes: [0; 2],
    })
}

/// A component without any extension.
fn own() -> EmuellaJ2kEncodePart2ComponentV0 {
    headered!(EmuellaJ2kEncodePart2ComponentV0 {
        gamma: ptr::null(),
        table: ptr::null(),
        deadzone_adjustments: ptr::null(),
        decomposition: ptr::null(),
        kernel: ptr::null(),
        deadzone_count: 0,
        point_transform: EMUELLA_J2K_POINT_TRANSFORM_NONE,
        deadzone: EMUELLA_J2K_DEADZONE_STANDARD,
        trellis: 0,
        reserved_byte: 0,
    })
}

fn part2(
    components: &[EmuellaJ2kEncodePart2ComponentV0],
    stages: &[EmuellaJ2kEncodeComponentStageV0],
) -> EmuellaJ2kEncodePart2V0 {
    headered!(EmuellaJ2kEncodePart2V0 {
        components: listed(components),
        component_stages: listed(stages),
        dc_offsets: numbers(None),
        component_count: components.len() as u32,
        component_stage_count: stages.len() as u32,
        bypass_start: EMUELLA_J2K_BYPASS_START_PART_1,
        reserved_bytes: [0; 7],
    })
}

fn stage(
    collections: &[EmuellaJ2kEncodeComponentCollectionV0],
) -> EmuellaJ2kEncodeComponentStageV0 {
    EmuellaJ2kEncodeComponentStageV0 {
        collections: collections.as_ptr(),
        collection_count: collections.len() as u32,
        reserved_word: 0,
    }
}

/// Call `operation` with the C description of a fixture's extensions.
fn with_part2<R>(
    given: &Part2Parameters,
    operation: impl FnOnce(&EmuellaJ2kEncodePart2V0) -> R,
) -> R {
    let steps: Vec<Vec<_>> = (given.components.iter())
        .map(|own| match &own.kernel {
            None => Vec::new(),
            Some(Part2Kernel::Reversible(_, steps)) => (steps.iter())
                .map(
                    |(exponent, residue, coefficients)| EmuellaJ2kEncodeKernelStepV0 {
                        integers: coefficients.as_ptr(),
                        reals: ptr::null(),
                        coefficient_count: coefficients.len() as u32,
                        residue: *residue,
                        exponent: *exponent,
                        reserved_byte: 0,
                    },
                )
                .collect(),
            Some(Part2Kernel::Irreversible(_, _, steps)) => (steps.iter())
                .map(|coefficients| EmuellaJ2kEncodeKernelStepV0 {
                    integers: ptr::null(),
                    reals: coefficients.as_ptr(),
                    coefficient_count: coefficients.len() as u32,
                    residue: 0,
                    exponent: 0,
                    reserved_byte: 0,
                })
                .collect(),
        })
        .collect();
    let kernels: Vec<_> = (given.components.iter().zip(&steps))
        .map(|(own, steps)| match own.kernel {
            None => None,
            Some(Part2Kernel::Reversible(odd, _)) => {
                Some(kernel(EMUELLA_J2K_KERNEL_REVERSIBLE, odd, 0.0, steps))
            }
            Some(Part2Kernel::Irreversible(odd, scale, _)) => {
                Some(kernel(EMUELLA_J2K_KERNEL_IRREVERSIBLE, odd, scale, steps))
            }
        })
        .collect();
    let split: Vec<_> = (given.components.iter())
        .map(|own| {
            own.decomposition.as_ref().map(|own| {
                let (splits, structure) = (split_values(&own.splits), split_values(&own.structure));
                (splits, own.depths.clone(), structure)
            })
        })
        .collect();
    let decompositions: Vec<_> = (split.iter())
        .map(|split| {
            (split.as_ref()).map(|(splits, depths, more)| decomposition(splits, depths, more))
        })
        .collect();
    let gammas: Vec<_> = (given.components.iter())
        .map(|own| match own.point {
            Part2Point::Gamma(
                [exponent, toe_slope, threshold, continuity_a, continuity_b],
                coded_bits,
            ) => Some(headered!(EmuellaJ2kEncodeGammaV0 {
                exponent: exponent,
                toe_slope: toe_slope,
                threshold: threshold,
                continuity_a: continuity_a,
                continuity_b: continuity_b,
                coded_bits: coded_bits,
                reserved_bytes: [0; 3],
            })),
            _ => None,
        })
        .collect();
    let tables: Vec<_> = (given.components.iter())
        .map(|own| match &own.point {
            Part2Point::Table {
                range,
                precision,
                values,
                coded_bits,
                coded_signed,
            } => Some(headered!(EmuellaJ2kEncodePointTableV0 {
                values: values.as_ptr(),
                value_count: values.len() as u32,
                minimum: range.0,
                maximum: range.1,
                precision: *precision,
                coded_bits: *coded_bits,
                coded_signed: (*coded_signed).into(),
                reserved_byte: 0,
            })),
            _ => None,
        })
        .collect();
    let components: Vec<_> = (given.components.iter().enumerate())
        .map(|(index, given)| {
            let (deadzone, adjustments) = match &given.deadzone {
                Part2Deadzone::Standard => (EMUELLA_J2K_DEADZONE_STANDARD, &[][..]),
                Part2Deadzone::Derived(one) => {
                    (EMUELLA_J2K_DEADZONE_DERIVED, core::slice::from_ref(one))
                }
                Part2Deadzone::Expounded(all) => (EMUELLA_J2K_DEADZONE_EXPOUNDED, &all[..]),
            };
            EmuellaJ2kEncodePart2ComponentV0 {
                gamma: pointer(gammas[index].as_ref()),
                table: pointer(tables[index].as_ref()),
                deadzone_adjustments: adjustments.as_ptr(),
                decomposition: pointer(decompositions[index].as_ref()),
                kernel: pointer(kernels[index].as_ref()),
                deadzone_count: adjustments.len() as u32,
                point_transform: match given.point {
                    Part2Point::None => EMUELLA_J2K_POINT_TRANSFORM_NONE,
                    Part2Point::Gamma(..) => EMUELLA_J2K_POINT_TRANSFORM_GAMMA,
                    Part2Point::Table { .. } => EMUELLA_J2K_POINT_TRANSFORM_TABLE,
                    Part2Point::SignMagnitude => EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE,
                },
                deadzone,
                trellis: given.trellis.into(),
                ..own()
            }
        })
        .collect();
    let collections: Vec<Vec<_>> = (given.stages.iter())
        .map(|stage| {
            (stage.iter())
                .map(|own| EmuellaJ2kEncodeComponentCollectionV0 {
                    inputs: own.inputs.as_ptr(),
                    outputs: own.outputs.as_ptr(),
                    input_count: own.inputs.len() as u32,
                    output_count: own.outputs.len() as u32,
                    array: numbers(own.array.as_ref()),
                    offsets: numbers(own.offsets.as_ref()),
                })
                .collect()
        })
        .collect();
    let stages: Vec<_> = collections.iter().map(|given| stage(given)).collect();
    operation(&EmuellaJ2kEncodePart2V0 {
        dc_offsets: numbers(given.dc_offsets.as_ref()),
        bypass_start: given.bypass_start,
        ..part2(&components, &stages)
    })
}

/// Call `operation` with the C description of a fixture.
fn with_case<R>(case: &Part2Case, operation: impl FnOnce(Request<'_>) -> R) -> R {
    let steps: Vec<Vec<_>> = (case.planes.iter())
        .map(|plane| {
            let step = |&(exponent, mantissa): &(u8, u16)| EmuellaJ2kEncodeStepV0 {
                mantissa,
                exponent,
                reserved_byte: 0,
            };
            match &plane.steps {
                Part2Steps::Reversible => Vec::new(),
                Part2Steps::Derived(exponent, mantissa) => vec![step(&(*exponent, *mantissa))],
                Part2Steps::Expounded(steps) => steps.iter().map(step).collect(),
            }
        })
        .collect();
    let components: Vec<_> = (case.planes.iter().zip(&steps))
        .map(|(plane, steps)| EmuellaJ2kEncodeComponentV0 {
            is_signed: plane.signed.into(),
            quantization: match plane.steps {
                Part2Steps::Reversible => EMUELLA_J2K_QUANTIZATION_REVERSIBLE,
                Part2Steps::Derived(..) => EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED,
                Part2Steps::Expounded(_) => EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED,
            },
            steps: steps.as_ptr(),
            step_count: steps.len() as u32,
            ..component(&plane.samples, case.row_bytes(plane), plane.bits)
        })
        .collect();
    let coding = EmuellaJ2kEncodeCodingV0 {
        decomposition_levels: case.levels,
        code_block_style: if case.bypass {
            EMUELLA_J2K_CODE_BLOCK_BYPASS
        } else {
            0
        },
        block_coder: case.high_throughput.into(),
        ..coding()
    };
    let (tile_width, tile_height) = case.tile.unwrap_or_default();
    let options = EmuellaJ2kEncodeOptionsV0 {
        coding: &coding,
        component_transform: case.component_transform.into(),
        tile_width,
        tile_height,
        ..options()
    };
    let passes: Vec<_> = (case.passes.iter().flatten())
        .map(|passes| u64::from(*passes))
        .collect();
    with_part2(&case.part2, |part2| {
        let markers = EmuellaJ2kEncodeMarkersV0 {
            layer_values: passes.as_ptr(),
            layer_count: passes.len() as u32,
            layers: if case.passes.is_some() {
                EMUELLA_J2K_LAYERS_PASSES
            } else {
                EMUELLA_J2K_LAYERS_ONE
            },
            part2,
            ..markers()
        };
        operation(Request {
            options: Some(&options),
            markers: Some(&markers),
            ..Request::new(&image(case.width, case.height, &components))
        })
    })
}

fn all_cases() -> Vec<Part2Case> {
    part2_alone().into_iter().chain(part2_together()).collect()
}

#[test]
fn every_extension_is_what_the_facade_encodes() {
    let mut encoded = Vec::new();
    for case in all_cases() {
        let facade = case.encode();
        let expected = facade.unwrap_or_else(|error| panic!("{}: {error}", case.name));
        with_case(&case, |request| {
            assert!(request.encode().as_ref() == Ok(&expected), "{}", case.name);
            let needs = request.requirements().unwrap();
            let expected = case.with(|image, options, markers| {
                emuella_j2k::general_encode_requirements(image, options, markers).unwrap()
            });
            assert_eq!(needs.component_samples, expected.component_samples);
            assert_eq!(needs.code_blocks, expected.code_blocks);
            assert_eq!(needs.working_bytes, expected.working_bytes);
        });
        // Without the extensions the bytes are others.
        let plain = Part2Case {
            part2: Part2Parameters::default(),
            ..case.clone()
        };
        assert!(
            plain.encode().ok().as_ref() != Some(&expected),
            "{}",
            case.name
        );
        encoded.push(expected);
    }
    let count = encoded.len();
    encoded.sort();
    encoded.dedup();
    assert_eq!(encoded.len(), count);
}

/// A decode of the whole codestream through C, as its packed planes.
fn decoded(codestream: &[u8]) -> Vec<Vec<u8>> {
    let mut source = crate::tests::general_source(codestream);
    let request = EmuellaJ2kGeneralDecodeRequestV0 {
        struct_size: size_of::<EmuellaJ2kGeneralDecodeRequestV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        ..Default::default()
    };
    let mut image = ptr::null_mut();
    let mut info = EmuellaJ2kImageInfoV0::default();
    // SAFETY: The source stays in place until the decoder is destroyed, the
    // outputs are local storage, and each handle is released once.
    unsafe {
        let (status, decoder) = crate::tests::general_create(&mut source, None);
        assert_eq!(status, 0);
        let none = ptr::null_mut();
        assert_eq!(
            emuella_j2k_general_decode(decoder, &request, &mut image, none),
            0
        );
        emuella_j2k_general_decoder_destroy(decoder);
        assert_eq!(emuella_j2k_image_info(image, &mut info, none), 0);
        let planes = (0..info.component_count)
            .map(|index| {
                let mut own = EmuellaJ2kComponentInfoV0::default();
                assert_eq!(
                    emuella_j2k_image_component_info_at(image, index, &mut own, none),
                    0
                );
                let row = own.width as usize * usize::from(own.bits_per_sample.div_ceil(8));
                let mut plane = vec![0; row * own.height as usize];
                let (output, size) = (plane.as_mut_ptr(), plane.len());
                assert_eq!(
                    emuella_j2k_image_copy_component(image, index, output, size, row, none),
                    0
                );
                plane
            })
            .collect();
        emuella_j2k_image_destroy(image);
        planes
    }
}

#[test]
fn every_codestream_is_read_back() {
    let mut whole = 0;
    for case in all_cases() {
        let codestream = with_case(&case, |request| request.encode().unwrap());
        let planes = decoded(&codestream);
        let image = emuella_j2k::decode_partial(&codestream, &Default::default()).unwrap();
        let ImageData::Planes(expected) = image.data else {
            panic!("the facade has planes");
        };
        assert!(planes == expected, "{}", case.name);
        // A table or gamma has levels that no sample comes back from.
        let is_kept = |(plane, index): (&Part2Plane, usize)| {
            let own = case.part2.components.get(index);
            matches!(plane.steps, Part2Steps::Reversible)
                && own.is_none_or(|own| {
                    matches!(own.point, Part2Point::None | Part2Point::SignMagnitude)
                })
        };
        if case.passes.is_none() && case.planes.iter().zip(0..).all(is_kept) {
            let given: Vec<_> = case
                .planes
                .iter()
                .map(|plane| plane.samples.clone())
                .collect();
            assert!(planes == given, "{}", case.name);
            whole += 1;
        }
    }
    assert!(whole >= 9, "{whole}");
}

#[test]
fn every_refusal_of_the_facade_is_the_same_here() {
    for (case, words) in part2_refused() {
        let error = case.encode().err();
        let error = error.unwrap_or_else(|| panic!("{} is encoded", case.name));
        assert!(error.to_string().contains(words), "{}: {error}", case.name);
        let expected = refusal(error.into());
        with_case(&case, |request| {
            // C has words of its own for a list that is longer than it reads.
            if ["table-long", "structure-long"].contains(&case.name) {
                request.is_invalid("are admitted");
                return;
            }
            assert_eq!(request.encode().unwrap_err(), expected, "{}", case.name);
        });
    }
}

#[test]
fn codestreams_go_into_a_jpx_file() {
    for case in all_cases() {
        let mut contents = part2_jpx(&case);
        let codestream = with_case(&case, |request| request.encode().unwrap());
        contents.codestreams[0] = emuella_j2k::JpxCodestreamSource::new(codestream);
        let expected = emuella_j2k::write_jpx(&contents);
        let expected = expected.unwrap_or_else(|error| panic!("{}: {error}", case.name));
        let written = crate::jpx_write::tests::written(&contents);
        assert!(written.as_ref() == Ok(&expected), "{}", case.name);
        let file = crate::jpx::tests::open(&expected);
        assert_eq!(
            (file.info.departure_count, file.info.codestream_count),
            (0, 1),
            "{}",
            case.name
        );
    }
}

/// Encode a grey image with quantisation under `part2`.
#[track_caller]
fn refused(part2: &EmuellaJ2kEncodePart2V0, text: &str) {
    let samples = [7_u8; 64];
    let step = EmuellaJ2kEncodeStepV0 {
        exponent: 8,
        mantissa: 0,
        reserved_byte: 0,
    };
    let components = [EmuellaJ2kEncodeComponentV0 {
        quantization: EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED,
        steps: &step,
        step_count: 1,
        ..component(&samples, 8, 8)
    }];
    let markers = EmuellaJ2kEncodeMarkersV0 { part2, ..markers() };
    Request {
        markers: Some(&markers),
        ..Request::new(&image(8, 8, &components))
    }
    .is_invalid(text);
}

macro_rules! with {
    ($base:expr, { $($field:ident: $value:expr),+ $(,)? }) => {{
        let mut value = $base;
        $(value.$field = $value;)+
        value
    }};
}

/// What C can say and mean nothing by.
#[test]
#[allow(clippy::too_many_lines, reason = "a list of refusals")]
fn malformed_extensions_are_refused() {
    let whole = |change: fn(&mut EmuellaJ2kEncodePart2V0), text: &str| {
        let mut value = part2(&[], &[]);
        change(&mut value);
        refused(&value, text);
    };
    whole(|value| value.struct_size -= 1, "part2: structure");
    whole(|value| value.abi_version = 1, "part2: ");
    whole(|value| value.reserved = 1, "part2 reserved");
    whole(|value| value.reserved_bytes[6] = 1, "part2 reserved");
    whole(|value| value.bypass_start = 1, "bypass_start");
    whole(|value| value.bypass_start = 5, "bypass_start");
    whole(
        |value| value.component_count = 1,
        "Part 2 component must be",
    );
    whole(
        |value| value.component_count = 16_385,
        "Part 2 components has 16385 values",
    );
    whole(|value| value.component_stage_count = 1, "component_stages");
    whole(
        |value| value.component_stage_count = 256,
        "component_stages has 256 values, and at most 255",
    );
    whole(
        |value| value.dc_offsets.reserved_bytes[2] = 1,
        "dc_offsets reserved",
    );
    whole(
        |value| value.dc_offsets.count = 1,
        "dc_offsets without a kind",
    );
    whole(|value| value.dc_offsets.kind = 6, "dc_offsets kind");

    let aligned = [0_u64; 2];
    let odd = aligned.as_ptr().cast::<u8>().wrapping_add(1);
    let list = |kind, values: *const u8, count| EmuellaJ2kEncodeNumbersV0 {
        values: values.cast(),
        count,
        kind,
        reserved_bytes: [0; 3],
    };
    let sound = aligned.as_ptr().cast();
    for (numbers, text) in [
        (
            list(EMUELLA_J2K_NUMBERS_SIGNED_32, sound, 1),
            "dc_offsets cannot be of that kind",
        ),
        (
            list(EMUELLA_J2K_NUMBERS_FLOAT_32, ptr::null(), 1),
            "dc_offsets",
        ),
        (list(EMUELLA_J2K_NUMBERS_FLOAT_64, odd, 1), "dc_offsets"),
        (list(EMUELLA_J2K_NUMBERS_SIGNED_16, odd, 1), "dc_offsets"),
        (
            list(EMUELLA_J2K_NUMBERS_UNSIGNED_8, sound, u32::MAX),
            "dc_offsets has 4294967295 values",
        ),
    ] {
        refused(&with!(part2(&[], &[]), { dc_offsets: numbers }), text);
    }

    let component = |own: EmuellaJ2kEncodePart2ComponentV0, text: &str| {
        refused(&part2(&[own], &[]), text);
    };
    component(
        with!(own(), { struct_size: 8 }),
        "Part 2 component: structure",
    );
    component(
        with!(own(), { reserved_byte: 1 }),
        "Part 2 component reserved",
    );
    component(with!(own(), { trellis: 2 }), "trellis");
    component(with!(own(), { point_transform: 4 }), "point_transform");
    component(
        with!(own(), { point_transform: EMUELLA_J2K_POINT_TRANSFORM_GAMMA }),
        "gamma and table must be null",
    );
    component(with!(own(), { deadzone: 3 }), "deadzone");
    component(
        with!(own(), { deadzone: EMUELLA_J2K_DEADZONE_DERIVED }),
        "a derived deadzone has one",
    );
    component(with!(own(), { deadzone_count: 1 }), "deadzone_adjustments");
    let two = [1_i16, 2];
    let adjusted = with!(own(), { deadzone_adjustments: two.as_ptr(), deadzone_count: 2 });
    component(adjusted, "a standard deadzone has no");
    component(
        with!(adjusted, { deadzone: EMUELLA_J2K_DEADZONE_DERIVED }),
        "a derived deadzone has one",
    );
    component(
        with!(adjusted, { deadzone_count: 1_538 }),
        "deadzone_adjustments has 1538 values, and at most 1537",
    );

    let gamma = headered!(EmuellaJ2kEncodeGammaV0 {
        exponent: 65_536,
        toe_slope: 65_536,
        threshold: 0,
        continuity_a: 65_536,
        continuity_b: 0,
        coded_bits: 8,
        reserved_bytes: [0; 3],
    });
    let curve = |gamma: &EmuellaJ2kEncodeGammaV0, text: &str| {
        let point_transform = EMUELLA_J2K_POINT_TRANSFORM_GAMMA;
        component(
            with!(own(), { gamma: gamma, point_transform: point_transform }),
            text,
        );
    };
    curve(&with!(gamma, { reserved_bytes: [0, 1, 0] }), "gamma");
    component(
        with!(own(), { gamma: &gamma }),
        "gamma and table must be null",
    );
    let entries = [0_u32, 255];
    let table = headered!(EmuellaJ2kEncodePointTableV0 {
        values: entries.as_ptr(),
        value_count: 2,
        minimum: 0,
        maximum: u32::MAX,
        precision: 8,
        coded_bits: 8,
        coded_signed: 0,
        reserved_byte: 0,
    });
    for (table, text) in [
        (with!(table, { reserved_byte: 1 }), "table reserved"),
        (with!(table, { coded_signed: 2 }), "coded_signed"),
        (
            with!(table, { value_count: 8_193 }),
            "table values has 8193 values",
        ),
        (with!(table, { values: ptr::null() }), "table values"),
    ] {
        let point_transform = EMUELLA_J2K_POINT_TRANSFORM_TABLE;
        component(
            with!(own(), { table: &table, point_transform: point_transform }),
            text,
        );
    }

    let (both, none) = ([EMUELLA_J2K_SPLIT_BOTH; 5], [4_u8]);
    let five = decomposition(&both, &[], &[]);
    for (splits, text) in [
        (with!(five, { reserved_word: 1 }), "decomposition reserved"),
        (
            with!(five, { splits: none.as_ptr(), split_count: 1 }),
            "split",
        ),
        (
            with!(five, { structure: none.as_ptr(), structure_count: 1 }),
            "structure",
        ),
        (with!(five, { split_count: 256 }), "splits has 256 values"),
        (with!(five, { depth_count: 256 }), "depths has 256 values"),
        (
            with!(five, { structure_count: 256 }),
            "structure has 256 values",
        ),
        (
            with!(five, { depths: ptr::null(), depth_count: 1 }),
            "depths",
        ),
    ] {
        component(with!(own(), { decomposition: &splits }), text);
    }

    let (whole, real) = ([1_i16], [-0.4375_f64]);
    let step = EmuellaJ2kEncodeKernelStepV0 {
        integers: ptr::null(),
        reals: real.as_ptr(),
        coefficient_count: 1,
        residue: 0,
        exponent: 0,
        reserved_byte: 0,
    };
    let of_reals = |step: EmuellaJ2kEncodeKernelStepV0, text: &str| {
        let steps = [step];
        let kernel = kernel(EMUELLA_J2K_KERNEL_IRREVERSIBLE, false, 1.0, &steps);
        component(with!(own(), { kernel: &kernel }), text);
    };
    of_reals(with!(step, { reserved_byte: 1 }), "kernel step reserved");
    of_reals(with!(step, { integers: whole.as_ptr() }), "has reals alone");
    of_reals(with!(step, { residue: 1 }), "has reals alone");
    of_reals(with!(step, { exponent: 1 }), "has reals alone");
    of_reals(with!(step, { reals: ptr::null() }), "reals");
    of_reals(
        with!(step, { coefficient_count: 65 }),
        "reals has 65 values",
    );
    let steps = [step];
    let sound = kernel(EMUELLA_J2K_KERNEL_REVERSIBLE, false, 0.0, &steps);
    for (kernel, text) in [
        (sound, "has no reals"),
        (
            with!(sound, { scale: 1.0 }),
            "a reversible kernel has no scale",
        ),
        (
            with!(sound, { scale: f64::NAN }),
            "a reversible kernel has no scale",
        ),
        (with!(sound, { kind: 2 }), "kernel kind"),
        (with!(sound, { starts_odd: 2 }), "starts_odd"),
        (with!(sound, { reserved_bytes: [1, 0] }), "kernel reserved"),
        (
            with!(sound, { step_count: 65 }),
            "kernel steps has 65 values",
        ),
        (with!(sound, { steps: ptr::null() }), "kernel steps"),
    ] {
        component(with!(own(), { kernel: &kernel }), text);
    }

    let index = [0_u16];
    let collection = EmuellaJ2kEncodeComponentCollectionV0 {
        inputs: index.as_ptr(),
        outputs: index.as_ptr(),
        input_count: 1,
        output_count: 1,
        array: numbers(None),
        offsets: numbers(None),
    };
    let bytes = [1_u8];
    let of_bytes = list(EMUELLA_J2K_NUMBERS_UNSIGNED_8, bytes.as_ptr(), 1);
    for (collection, text) in [
        (with!(collection, { inputs: ptr::null() }), "inputs"),
        (with!(collection, { outputs: ptr::null() }), "outputs"),
        (
            with!(collection, { input_count: 16_385 }),
            "inputs has 16385 values",
        ),
        (
            with!(collection, { output_count: 16_385 }),
            "outputs has 16385 values",
        ),
        (
            with!(collection, { array: of_bytes }),
            "array cannot be of that kind",
        ),
        (
            with!(collection, { offsets: of_bytes }),
            "offsets cannot be of that kind",
        ),
        (
            with!(collection, { array: list(9, bytes.as_ptr(), 1) }),
            "array kind",
        ),
    ] {
        refused(&part2(&[], &[stage(&[collection])]), text);
    }
    let collections = [collection];
    let reserved = with!(stage(&collections), { reserved_word: 1 });
    refused(&part2(&[], &[reserved]), "component stage reserved");
    let absent = with!(stage(&collections), { collections: ptr::null() });
    refused(&part2(&[], &[absent]), "collections");
}

/// Stages may name one array, which says nothing of what they are together.
#[test]
fn shared_collections_are_counted_each_time() {
    let index = [0_u16];
    let collection = EmuellaJ2kEncodeComponentCollectionV0 {
        inputs: index.as_ptr(),
        outputs: index.as_ptr(),
        input_count: 1,
        output_count: 1,
        array: numbers(None),
        offsets: numbers(None),
    };
    let collections = vec![collection; 1 << 14];
    let stages = vec![stage(&collections); 65];
    refused(
        &part2(&[], &stages),
        "collections has 16384 values, and at most 0",
    );
}

/// Every component is as large as the first says, and a later version's end is
/// not read.
#[test]
fn larger_components_are_read_at_their_own_distance() {
    #[repr(C)]
    struct Later {
        component: EmuellaJ2kEncodePart2ComponentV0,
        added: u64,
    }
    let later = |own: EmuellaJ2kEncodePart2ComponentV0| Later {
        component: with!(own, { struct_size: size_of::<Later>() }),
        added: u64::MAX,
    };
    let case = Part2Case::new(
        "later",
        vec![part2_plane(0, 8, false), part2_plane(1, 8, true)],
        Part2Parameters {
            components: vec![
                Part2Own::default(),
                Part2Own {
                    point: Part2Point::SignMagnitude,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    );
    let signed = with!(own(), { point_transform: EMUELLA_J2K_POINT_TRANSFORM_SIGN_MAGNITUDE });
    let mut components = [later(own()), later(signed)];
    let encode = |components: &[Later; 2]| {
        let given = with!(part2(&[], &[]), {
            components: components.as_ptr().cast(),
            component_count: 2,
        });
        with_case(&case, |request| {
            let markers = with!(markers(), { part2: &given });
            Request {
                markers: Some(&markers),
                ..request
            }
            .encode()
        })
    };
    assert_eq!(encode(&components).unwrap(), case.encode().unwrap());
    components[1].component.struct_size -= 8;
    let (status, _, message) = encode(&components).unwrap_err();
    assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
    assert_eq!(message, "Part 2 components must have one struct_size");
}

/// The depths of the codestream's components through C.
fn depths(
    image: &EmuellaJ2kEncodeImageV0,
    part2: *const EmuellaJ2kEncodePart2V0,
    room: Option<usize>,
) -> (usize, Result<Vec<u8>, Refusal>) {
    let mut values = vec![0xa5; room.unwrap_or(0) + 1];
    let (output, capacity) = match room {
        Some(room) => (values.as_mut_ptr(), room),
        None => (ptr::null_mut(), 0),
    };
    let (mut count, mut error) = (99, ptr::dangling_mut());
    // SAFETY: The structures and what they name are live, and the outputs are
    // local storage of the sizes given.
    let status = unsafe {
        emuella_j2k_encode_component_depths(image, part2, output, capacity, &mut count, &mut error)
    };
    assert_eq!(values.pop(), Some(0xa5));
    if status != 0 {
        assert!(values.iter().all(|value| *value == 0xa5));
        return (count, Err(take_error(error)));
    }
    assert!(error.is_null());
    (count, Ok(values))
}

#[test]
fn depths_are_those_of_the_facade() {
    for case in all_cases() {
        let expected = case.with(|image, _, markers| {
            emuella_j2k::general_encode_component_depths(image, &markers.part2).unwrap()
        });
        let count = expected.len();
        with_case(&case, |request| {
            let part2 = request.markers.unwrap().part2;
            // The samples are not read.
            // SAFETY: The case names its components for as long as this runs.
            let given =
                unsafe { std::slice::from_raw_parts(request.image.components, case.planes.len()) };
            let bare: Vec<_> = (given.iter())
                .map(|one| with!(*one, { samples: ptr::null(), sample_bytes: 0 }))
                .collect();
            let image = image(case.width, case.height, &bare);
            assert_eq!(
                depths(&image, part2, Some(count)),
                (count, Ok(expected.clone()))
            );
            assert_eq!(depths(&image, part2, None), (count, Ok(vec![])));
            let (told, short) = depths(&image, part2, Some(count - 1));
            assert_eq!(told, count);
            let (status, _, message) = short.unwrap_err();
            assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
            assert_eq!(message, format!("depths needs room for {count} bytes"));
        });
    }
    let refused = part2_refused();
    let (case, words) = (refused.iter())
        .find(|(case, _)| case.name == "array-count")
        .unwrap();
    with_case(case, |request| {
        let (count, given) = depths(request.image, request.markers.unwrap().part2, Some(3));
        assert_eq!(count, 0);
        assert!(given.unwrap_err().2.contains(words));
    });
    // Room without storage is refused before the count is given.
    let (own, mut told) = (component(&[0; 4], 2, 5), 99);
    let own = image(2, 2, std::slice::from_ref(&own));
    let (none, mut error) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: The structures are live, and the outputs are local storage or null.
    let status = unsafe {
        emuella_j2k_encode_component_depths(&own, ptr::null(), none, 1, &mut told, &mut error)
    };
    assert_eq!((status, told), (EMUELLA_J2K_STATUS_INVALID_ARGUMENT, 0));
    assert!(take_error(error).2.contains("must be non-null"));
    // Without extensions they are the image's.
    let samples = [0; 4];
    let given = [component(&samples, 2, 5), component(&samples, 2, 8)];
    assert_eq!(
        depths(&image(2, 2, &given), ptr::null(), Some(2)),
        (2, Ok(vec![5, 8]))
    );
}

fn gains(
    decomposition: &EmuellaJ2kEncodeDecompositionV0,
    room: Option<usize>,
) -> (usize, Result<Vec<u8>, Refusal>) {
    let mut values = vec![0xa5; room.unwrap_or(0) + 1];
    let (output, capacity) = match room {
        Some(room) => (values.as_mut_ptr(), room),
        None => (ptr::null_mut(), 0),
    };
    let (mut count, mut error) = (99, ptr::dangling_mut());
    // SAFETY: As for the depths.
    let status = unsafe {
        emuella_j2k_encode_sub_band_gains(decomposition, output, capacity, &mut count, &mut error)
    };
    assert_eq!(values.pop(), Some(0xa5));
    if status != 0 {
        assert!(values.iter().all(|value| *value == 0xa5));
        return (count, Err(take_error(error)));
    }
    assert!(error.is_null());
    (count, Ok(values))
}

#[test]
fn gains_are_those_of_the_facade() {
    let own = part2_splits();
    let expected = own.decomposition().sub_band_gains().unwrap();
    let (splits, structure) = (split_values(&own.splits), split_values(&own.structure));
    let given = decomposition(&splits, &own.depths, &structure);
    let count = expected.len();
    assert_eq!(gains(&given, Some(count)), (count, Ok(expected)));
    assert_eq!(gains(&given, None), (count, Ok(vec![])));
    let (told, short) = gains(&given, Some(count - 1));
    assert_eq!(told, count);
    assert_eq!(
        short.unwrap_err().2,
        format!("gains needs room for {count} bytes")
    );

    // The most sub-bands that there can be, for which a component has room.
    let both = [EMUELLA_J2K_SPLIT_BOTH; 32];
    let most = EMUELLA_J2K_ENCODE_MAX_SUB_BANDS as usize;
    assert_eq!(
        gains(&decomposition(&both, &[3], &[]), None),
        (most, Ok(vec![]))
    );

    for refused in [
        decomposition(&both, &[4], &[]),
        decomposition(&[EMUELLA_J2K_SPLIT_NONE], &[], &[]),
        with!(given, { reserved_word: 1 }),
    ] {
        let (count, given) = gains(&refused, Some(9));
        assert_eq!(
            (count, given.unwrap_err().0),
            (0, EMUELLA_J2K_STATUS_INVALID_ARGUMENT)
        );
    }
}

/// Where a decorrelation goes, filled with what no answer has.
struct Decorrelated {
    array: Vec<f32>,
    offsets: Vec<f32>,
    variances: Vec<f64>,
}

impl Decorrelated {
    fn new(components: usize, kept: usize) -> Self {
        Self {
            array: vec![9e9; components * kept],
            offsets: vec![9e9; components],
            variances: vec![9e9; components],
        }
    }

    fn is_untouched(&self) -> bool {
        self.array
            .iter()
            .chain(&self.offsets)
            .all(|value| *value == 9e9)
            && self.variances.iter().all(|value| *value == 9e9)
    }

    fn fill(
        &mut self,
        request: Request<'_>,
        components: &[u16],
        kept: u32,
        cancel: *const EmuellaJ2kCancel,
    ) -> Result<(), Refusal> {
        let mut error = ptr::dangling_mut();
        // SAFETY: The structures and what they name are live, and the outputs
        // have the sizes that the count of components says.
        let status = unsafe {
            emuella_j2k_encode_decorrelation(
                request.image,
                request.markers.map_or(ptr::null(), |markers| markers.part2),
                components.as_ptr(),
                components.len() as u32,
                kept,
                pointer(request.control),
                cancel,
                self.array.as_mut_ptr(),
                self.array.len(),
                self.offsets.as_mut_ptr(),
                self.variances.as_mut_ptr(),
                &mut error,
            )
        };
        if status != 0 {
            return Err(take_error(error));
        }
        assert!(error.is_null());
        Ok(())
    }
}

#[test]
fn a_decorrelation_is_that_of_the_facade() {
    let cases = all_cases();
    // The second case has point transforms before the arrays.
    for name in ["stage-signed-16", "together-reversible"] {
        let mut case = cases.iter().find(|case| case.name == name).unwrap().clone();
        case.part2.stages.clear();
        for (components, kept) in [(&[0_u16, 1, 2][..], 3), (&[2, 0], 1), (&[1], 1)] {
            let expected = case.with(|image, _, markers| {
                let control = emuella_j2k::GeneralEncodeControl::default();
                let part2 = &markers.part2;
                emuella_j2k::general_encode_decorrelation(image, part2, components, kept, &control)
                    .unwrap()
            });
            let mut found = Decorrelated::new(components.len(), kept);
            with_case(&case, |request| {
                found
                    .fill(request, components, kept as u32, ptr::null())
                    .unwrap();
            });
            assert_eq!(found.array, expected.array);
            assert_eq!(found.offsets, expected.offsets);
            assert_eq!(found.variances, expected.variances);
        }
    }

    let case = cases
        .iter()
        .find(|case| case.name == "stage-signed-16")
        .unwrap();
    let bare = Part2Case {
        part2: Part2Parameters::default(),
        ..case.clone()
    };
    with_case(&bare, |request| {
        let refused = |components: &[u16], kept: u32, size: usize| {
            let mut found = Decorrelated::new(components.len(), kept as usize);
            found.array.truncate(size);
            let refusal = found
                .fill(request, components, kept, ptr::null())
                .unwrap_err();
            assert!(found.is_untouched());
            assert_eq!(
                refusal.0, EMUELLA_J2K_STATUS_INVALID_ARGUMENT,
                "{}",
                refusal.2
            );
            refusal.2
        };
        assert_eq!(refused(&[0, 1, 2], 3, 8), "array_count must be 9");
        let facade = |components: &[u16], kept: usize| {
            bare.with(|image, _, markers| {
                let control = emuella_j2k::GeneralEncodeControl::default();
                let part2 = &markers.part2;
                emuella_j2k::general_encode_decorrelation(image, part2, components, kept, &control)
                    .unwrap_err()
                    .to_string()
            })
        };
        for (components, kept) in [
            (&[][..], 1),
            (&[0, 1], 0),
            (&[0, 1], 3),
            (&[0, 0], 1),
            (&[0, 3], 1),
        ] {
            assert_eq!(
                refused(components, kept, 99),
                facade(components, kept as usize)
            );
        }

        // Each output is checked before the work.
        let mut found = Decorrelated::new(3, 3);
        let limited = EmuellaJ2kEncodeControlV0 {
            max_working_bytes: 1,
            ..control()
        };
        let tight = Request {
            control: Some(&limited),
            ..request
        };
        let all = [0, 1, 2];
        let (status, ..) = found.fill(tight, &all, 3, ptr::null()).unwrap_err();
        assert_eq!(status, EMUELLA_J2K_STATUS_RESOURCE_LIMIT);
        let stop = cancel();
        // SAFETY: The handle is live until it is destroyed below.
        assert_eq!(unsafe { emuella_j2k_cancel_request(stop) }, 0);
        let (status, ..) = found.fill(request, &all, 3, stop).unwrap_err();
        assert_eq!(status, EMUELLA_J2K_STATUS_CANCELLED);
        // SAFETY: The handle is released once, after its last use.
        unsafe { emuella_j2k_cancel_destroy(stop) };
        assert!(found.is_untouched());

        for missing in 0..3 {
            let place = |index, pointer: *mut u8| {
                if index == missing {
                    ptr::null_mut()
                } else {
                    pointer
                }
            };
            let mut error = ptr::null_mut();
            // SAFETY: As in `fill`, but that one output is null, which is refused.
            let status = unsafe {
                emuella_j2k_encode_decorrelation(
                    request.image,
                    ptr::null(),
                    all.as_ptr(),
                    3,
                    3,
                    ptr::null(),
                    ptr::null(),
                    place(0, found.array.as_mut_ptr().cast()).cast(),
                    9,
                    place(1, found.offsets.as_mut_ptr().cast()).cast(),
                    place(2, found.variances.as_mut_ptr().cast()).cast(),
                    &mut error,
                )
            };
            assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
            assert!(take_error(error).2.contains("must be non-null and aligned"));
            assert!(found.is_untouched());
        }
    });
}

/// The other writers refuse the extensions, as the facade does.
#[test]
fn a_jp2_file_has_no_extensions() {
    let cases = all_cases();
    let case = &cases[0];
    let srgb = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_SRGB);
    with_case(case, |request| {
        let refused = Request {
            file: Some(&srgb),
            ..request
        };
        let (status, _, message) = refused.encode().unwrap_err();
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(message.contains("Part 2"), "{message}");
    });
}
