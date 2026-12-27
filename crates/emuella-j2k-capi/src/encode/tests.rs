//! What the C ABI describes is what the facade encodes, and what it cannot
//! describe is refused before anything is published.

use super::*;
use emuella_j2k::encode_general_file;
use static_assertions::assert_impl_all;

assert_impl_all!(EncodedState: Send, Sync);

/// A failure as C sees it: the status, the feature and the diagnostic.
pub(crate) type Refusal = (EmuellaJ2kStatus, u8, String);

pub(crate) fn refusal(failure: AbiFailure) -> Refusal {
    (failure.status, failure.feature, failure.message)
}

pub(crate) fn take_error(error: *mut EmuellaJ2kError) -> Refusal {
    assert!(!error.is_null());
    let mut feature = 0xee;
    let mut size = 0;
    // SAFETY: Callers pass the live handle that an export returned, released
    // here, and every output is local storage of the size given.
    unsafe {
        let status = emuella_j2k_error_status(error);
        assert_eq!(
            emuella_j2k_error_unsupported_feature(error, &mut feature),
            0
        );
        assert_eq!(emuella_j2k_error_message_size(error, &mut size), 0);
        let mut message = vec![0; size];
        assert_eq!(
            emuella_j2k_error_message_copy(error, message.as_mut_ptr().cast(), size),
            0
        );
        emuella_j2k_error_destroy(error);
        assert_eq!(message.pop(), Some(0));
        (status, feature, String::from_utf8(message).unwrap())
    }
}

pub(crate) fn pointer<T>(value: Option<&T>) -> *const T {
    value.map_or(ptr::null(), ptr::from_ref)
}

/// Take the bytes of a call that returned `status`, or its failure.
fn take(
    status: EmuellaJ2kStatus,
    encoded: *mut EmuellaJ2kEncoded,
    error: *mut EmuellaJ2kError,
) -> Result<Vec<u8>, Refusal> {
    if status != EMUELLA_J2K_STATUS_OK {
        assert!(encoded.is_null());
        let refusal = take_error(error);
        assert_eq!(refusal.0, status);
        return Err(refusal);
    }
    assert!(error.is_null());
    let mut size = 0;
    // SAFETY: The handle is live and released here, and the outputs are local
    // storage of the size given.
    unsafe {
        assert_eq!(
            emuella_j2k_encoded_size(encoded, &mut size, ptr::null_mut()),
            0
        );
        let mut bytes = vec![0; size];
        assert_eq!(
            emuella_j2k_encoded_copy(encoded, bytes.as_mut_ptr(), size, ptr::null_mut()),
            0
        );
        emuella_j2k_encoded_destroy(encoded);
        Ok(bytes)
    }
}

/// A whole request. Every array that its structures name outlives the call,
/// because each test holds them.
#[derive(Clone, Copy)]
pub(crate) struct Request<'a> {
    pub(crate) image: &'a EmuellaJ2kEncodeImageV0,
    pub(crate) options: Option<&'a EmuellaJ2kEncodeOptionsV0>,
    pub(crate) markers: Option<&'a EmuellaJ2kEncodeMarkersV0>,
    pub(crate) control: Option<&'a EmuellaJ2kEncodeControlV0>,
    pub(crate) file: Option<&'a EmuellaJ2kFileOptionsV0>,
}

impl<'a> Request<'a> {
    pub(crate) fn new(image: &'a EmuellaJ2kEncodeImageV0) -> Self {
        Self {
            image,
            options: None,
            markers: None,
            control: None,
            file: None,
        }
    }

    pub(crate) fn encode(self) -> Result<Vec<u8>, Refusal> {
        let mut encoded = ptr::dangling_mut();
        let mut error = ptr::dangling_mut();
        // SAFETY: The structures are live, the tests hold what they name, and
        // the outputs are local storage.
        let status = unsafe {
            emuella_j2k_encode(
                self.image,
                pointer(self.options),
                pointer(self.markers),
                pointer(self.control),
                pointer(self.file),
                &mut encoded,
                &mut error,
            )
        };
        take(status, encoded, error)
    }

    pub(crate) fn requirements(self) -> Result<EmuellaJ2kEncodeRequirementsV0, Refusal> {
        let mut needs = EmuellaJ2kEncodeRequirementsV0 {
            working_bytes: 77,
            ..Default::default()
        };
        let mut error = ptr::dangling_mut();
        // SAFETY: As in `encode`.
        let status = unsafe {
            emuella_j2k_encode_requirements(
                self.image,
                pointer(self.options),
                pointer(self.markers),
                &mut needs,
                &mut error,
            )
        };
        if status == EMUELLA_J2K_STATUS_OK {
            assert!(error.is_null());
            return Ok(needs);
        }
        assert_eq!((needs.struct_size, needs.working_bytes), (0, 0));
        Err(take_error(error))
    }

    #[track_caller]
    pub(crate) fn is_invalid(self, text: &str) {
        let encoded = self.encode().map(|bytes| bytes.len());
        let (status, _, message) = encoded.expect_err(text);
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT, "{message}");
        assert!(message.contains(text), "{text}: {message}");
    }
}

fn wrap(codestream: &[u8], file: Option<&EmuellaJ2kFileOptionsV0>) -> Result<Vec<u8>, Refusal> {
    let mut encoded = ptr::dangling_mut();
    let mut error = ptr::dangling_mut();
    // SAFETY: The slice and the structure are live, the tests hold what it
    // names, and the outputs are local storage.
    let status = unsafe {
        emuella_j2k_wrap_codestream(
            codestream.as_ptr(),
            codestream.len(),
            pointer(file),
            &mut encoded,
            &mut error,
        )
    };
    take(status, encoded, error)
}

/// Compare the C ABI with the facade, whichever way both go.
#[track_caller]
fn same(actual: Result<Vec<u8>, Refusal>, facade: Result<Vec<u8>, J2kError>) {
    let facade = facade.map_err(|error| refusal(error.into()));
    assert!(actual == facade, "{actual:?} is not {facade:?}");
}

/// As [`same`], where the facade encodes.
#[track_caller]
fn equal(actual: Result<Vec<u8>, Refusal>, facade: Result<Vec<u8>, J2kError>) {
    assert_eq!(actual.unwrap(), facade.unwrap());
}

macro_rules! headered {
    ($type:ident { $($field:ident: $value:expr),* $(,)? }) => {
        $type {
            struct_size: size_of::<$type>(),
            abi_version: EMUELLA_J2K_ABI_VERSION,
            reserved: 0,
            $($field: $value),*
        }
    };
}
pub(crate) use headered;

pub(crate) fn component(
    samples: &[u8],
    stride_bytes: usize,
    bits: u8,
) -> EmuellaJ2kEncodeComponentV0 {
    headered!(EmuellaJ2kEncodeComponentV0 {
        samples: samples.as_ptr(),
        sample_bytes: samples.len(),
        stride_bytes: stride_bytes,
        step_bytes: 0,
        coding: ptr::null(),
        steps: ptr::null(),
        step_count: 0,
        bits_per_sample: bits,
        is_signed: 0,
        big_endian: 0,
        horizontal_separation: 0,
        vertical_separation: 0,
        quantization: 0,
        has_guard_bits: 0,
        guard_bits: 0,
        reserved_word: 0,
        region_mask: ptr::null(),
        region_mask_bytes: 0,
        region_mask_stride_bytes: 0,
        region_x: 0,
        region_y: 0,
        region_width: 0,
        region_height: 0,
        region: EMUELLA_J2K_REGION_NONE,
        region_reserved_bytes: [0; 7],
    })
}

pub(crate) fn image(
    width: u32,
    height: u32,
    components: &[EmuellaJ2kEncodeComponentV0],
) -> EmuellaJ2kEncodeImageV0 {
    headered!(EmuellaJ2kEncodeImageV0 {
        width: width,
        height: height,
        x_origin: 0,
        y_origin: 0,
        components: components.as_ptr(),
        component_count: components.len() as u32,
        reserved_word: 0,
    })
}

pub(crate) fn options() -> EmuellaJ2kEncodeOptionsV0 {
    headered!(EmuellaJ2kEncodeOptionsV0 {
        coding: ptr::null(),
        tile_width: 0,
        tile_height: 0,
        tile_x_origin: 0,
        tile_y_origin: 0,
        progression: 0,
        component_transform: 0,
        tile_parts: 0,
        reserved_bytes: [0; 5],
        frame_rate_frames: 0,
        frame_rate_seconds: 0,
        profile: EMUELLA_J2K_PROFILE_UNRESTRICTED,
        profile_reserved_bytes: [0; 7],
    })
}

/// The coding of a null pointer.
pub(crate) fn coding() -> EmuellaJ2kEncodeCodingV0 {
    headered!(EmuellaJ2kEncodeCodingV0 {
        decomposition_levels: 5,
        code_block_width_exponent: 6,
        code_block_height_exponent: 6,
        code_block_style: 0,
        block_coder: 0,
        ht_passes: 0,
        precinct_count: 0,
        precincts: ptr::null(),
    })
}

pub(crate) fn markers() -> EmuellaJ2kEncodeMarkersV0 {
    headered!(EmuellaJ2kEncodeMarkersV0 {
        progression_volumes: ptr::null(),
        tile_progressions: ptr::null(),
        comments: ptr::null(),
        layer_values: ptr::null(),
        progression_volume_count: 0,
        tile_progression_count: 0,
        comment_count: 0,
        layer_count: 0,
        layers: 0,
        start_of_packet: 0,
        end_of_packet_header: 0,
        tile_part_lengths: 0,
        packet_lengths: 0,
        packet_headers: 0,
        reserved_bytes: [0; 2],
        part2: ptr::null(),
    })
}

pub(crate) fn control() -> EmuellaJ2kEncodeControlV0 {
    headered!(EmuellaJ2kEncodeControlV0 {
        max_working_bytes: 0,
        max_output_bytes: 0,
        max_threads: 0,
        reserved_word: 0,
    })
}

const NO_RESOLUTION: EmuellaJ2kGridResolutionV0 = EmuellaJ2kGridResolutionV0 {
    vertical_numerator: 0,
    vertical_denominator: 0,
    horizontal_numerator: 0,
    horizontal_denominator: 0,
    vertical_exponent: 0,
    horizontal_exponent: 0,
    reserved_bytes: [0; 6],
};

pub(crate) fn file(format: u8, color: u8) -> EmuellaJ2kFileOptionsV0 {
    headered!(EmuellaJ2kFileOptionsV0 {
        format: format,
        color: color,
        has_capture_resolution: 0,
        has_display_resolution: 0,
        channel_count: 0,
        icc_profile: ptr::null(),
        icc_profile_bytes: 0,
        header: ptr::null(),
        palette: ptr::null(),
        channels: ptr::null(),
        metadata: ptr::null(),
        metadata_count: 0,
        reserved_word: 0,
        capture: NO_RESOLUTION,
        display: NO_RESOLUTION,
        primaries: 0,
        transfer: 0,
        matrix: 0,
        full_range: 0,
        color_reserved_byte: 0,
    })
}

const WIDTH: u32 = 21;
const HEIGHT: u32 = 18;

/// Packed planes of 8 bits, with some detail in them.
fn planes<const COUNT: usize>() -> [Vec<u8>; COUNT] {
    std::array::from_fn(|c| {
        (0..HEIGHT)
            .flat_map(|y| {
                (0..WIDTH).map(move |x| (x * 7 + y * 13 + c as u32 * 29 + (x * y) % 17) as u8)
            })
            .collect()
    })
}

fn c_components(planes: &[Vec<u8>]) -> Vec<EmuellaJ2kEncodeComponentV0> {
    planes
        .iter()
        .map(|plane| component(plane, WIDTH as usize, 8))
        .collect()
}

fn components(planes: &[Vec<u8>]) -> Vec<GeneralEncodeComponent<'_>> {
    planes
        .iter()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, WIDTH as usize))
        .collect()
}

/// The facade's codestream of `planes`.
fn facade(
    planes: &[Vec<u8>],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<Vec<u8>, J2kError> {
    encode_general_with(
        &GeneralEncodeImage::new(WIDTH, HEIGHT, &components(planes)),
        options,
        markers,
        &GeneralEncodeControl::default(),
    )
}

#[test]
fn every_option_reaches_the_facade() {
    let planes = planes::<3>();
    let given = c_components(&planes);
    let image = image(WIDTH, HEIGHT, &given);
    let none = GeneralEncodeMarkers::default();
    let defaults = GeneralEncodeOptions::default();
    let request = Request::new(&image);
    let plain = request.encode();
    equal(plain.clone(), facade(&planes, &defaults, &none));

    // Structures that say what null pointers do.
    let whole = coding();
    let options = EmuellaJ2kEncodeOptionsV0 {
        coding: &whole,
        ..options()
    };
    let explicit = Request {
        options: Some(&options),
        markers: Some(&markers()),
        control: Some(&control()),
        ..request
    };
    assert_eq!(explicit.encode(), plain);

    let mut distinct = std::collections::BTreeSet::new();
    let mut compare = |raw: EmuellaJ2kEncodeOptionsV0, expected: GeneralEncodeOptions| {
        let actual = Request {
            options: Some(&raw),
            ..request
        }
        .encode();
        distinct.insert(actual.clone().unwrap());
        equal(actual, facade(&planes, &expected, &none));
    };
    let orders = [
        (EMUELLA_J2K_PROGRESSION_LRCP, ProgressionOrder::Lrcp),
        (EMUELLA_J2K_PROGRESSION_RLCP, ProgressionOrder::Rlcp),
        (EMUELLA_J2K_PROGRESSION_RPCL, ProgressionOrder::Rpcl),
        (EMUELLA_J2K_PROGRESSION_PCRL, ProgressionOrder::Pcrl),
        (EMUELLA_J2K_PROGRESSION_CPRL, ProgressionOrder::Cprl),
    ];
    for (progression, order) in orders {
        for transform in [false, true] {
            compare(
                EmuellaJ2kEncodeOptionsV0 {
                    progression,
                    component_transform: transform.into(),
                    tile_width: 11,
                    tile_height: 9,
                    ..options
                },
                defaults
                    .with_progression(order)
                    .with_component_transform(transform)
                    .with_tile_size(11, 9),
            );
        }
    }
    for (tile_parts, progression, parts, order) in [
        (
            EMUELLA_J2K_TILE_PARTS_BY_RESOLUTION,
            EMUELLA_J2K_PROGRESSION_RPCL,
            GeneralEncodeTileParts::ByResolution,
            ProgressionOrder::Rpcl,
        ),
        (
            EMUELLA_J2K_TILE_PARTS_BY_COMPONENT,
            EMUELLA_J2K_PROGRESSION_CPRL,
            GeneralEncodeTileParts::ByComponent,
            ProgressionOrder::Cprl,
        ),
    ] {
        compare(
            EmuellaJ2kEncodeOptionsV0 {
                tile_parts,
                progression,
                ..options
            },
            defaults.with_tile_parts(parts).with_progression(order),
        );
    }
    assert_eq!(distinct.len(), 12);
}

#[test]
fn every_way_of_coding_reaches_the_facade() {
    use GeneralEncodeCodeBlockStyle as Style;
    let planes = planes::<2>();
    let defaults = GeneralEncodeOptions::default();
    let precincts = [(3, 4), (4, 4), (5, 6)];
    let given = precincts.map(|(width_exponent, height_exponent)| EmuellaJ2kPrecinctV0 {
        width_exponent,
        height_exponent,
    });
    let mut all = [(15, 15); 33];
    all[..3].copy_from_slice(&precincts);
    let refinement = GeneralEncodeHtPasses::Refinement;
    let cleanup = GeneralEncodeHtPasses::Cleanup;
    let mut cases = vec![
        (
            EmuellaJ2kEncodeCodingV0 {
                decomposition_levels: 0,
                ..coding()
            },
            defaults.with_decomposition_levels(0),
        ),
        (
            EmuellaJ2kEncodeCodingV0 {
                decomposition_levels: 3,
                code_block_width_exponent: 3,
                code_block_height_exponent: 4,
                ..coding()
            },
            defaults
                .with_decomposition_levels(3)
                .with_code_block_exponents(3, 4),
        ),
        (
            EmuellaJ2kEncodeCodingV0 {
                precinct_count: 3,
                precincts: given.as_ptr(),
                ..coding()
            },
            defaults.with_precinct_exponents(all),
        ),
    ];
    for (bit, style) in [
        (EMUELLA_J2K_CODE_BLOCK_BYPASS, Style::BYPASS),
        (EMUELLA_J2K_CODE_BLOCK_RESET_CONTEXTS, Style::RESET_CONTEXTS),
        (
            EMUELLA_J2K_CODE_BLOCK_TERMINATE_EACH_PASS,
            Style::TERMINATE_EACH_PASS,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_VERTICALLY_CAUSAL,
            Style::VERTICALLY_CAUSAL,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_PREDICTABLE_TERMINATION,
            Style::PREDICTABLE_TERMINATION,
        ),
        (
            EMUELLA_J2K_CODE_BLOCK_SEGMENTATION_SYMBOLS,
            Style::SEGMENTATION_SYMBOLS,
        ),
        (5, Style::BYPASS.with(Style::TERMINATE_EACH_PASS)),
    ] {
        cases.push((
            EmuellaJ2kEncodeCodingV0 {
                code_block_style: bit,
                ..coding()
            },
            defaults.with_code_block_style(style),
        ));
    }
    for (block_coder, ht_passes, coder) in [
        (1, 0, GeneralEncodeBlockCoder::HighThroughput(cleanup)),
        (1, 1, GeneralEncodeBlockCoder::HighThroughput(refinement)),
        (2, 0, GeneralEncodeBlockCoder::Mixed(cleanup)),
        (2, 1, GeneralEncodeBlockCoder::Mixed(refinement)),
    ] {
        cases.push((
            EmuellaJ2kEncodeCodingV0 {
                block_coder,
                ht_passes,
                ..coding()
            },
            defaults.with_block_coder(coder),
        ));
    }
    let none = GeneralEncodeMarkers::default();
    for (raw, expected) in &cases {
        let mut given = c_components(&planes);
        let options = EmuellaJ2kEncodeOptionsV0 {
            coding: raw,
            ..options()
        };
        let whole = image(WIDTH, HEIGHT, &given);
        let request = Request {
            options: Some(&options),
            ..Request::new(&whole)
        };
        equal(request.encode(), facade(&planes, expected, &none));

        // The same for one component alone.
        given[1].coding = raw;
        let own = expected.coding();
        let mut wanted = components(&planes);
        wanted[1] = wanted[1].with_coding(&own);
        let whole = image(WIDTH, HEIGHT, &given);
        same(
            Request::new(&whole).encode(),
            encode_general_with(
                &GeneralEncodeImage::new(WIDTH, HEIGHT, &wanted),
                &defaults,
                &none,
                &GeneralEncodeControl::default(),
            ),
        );
    }
}

#[test]
fn every_kind_of_component_and_origin_reaches_the_facade() {
    // Every other column and row of an image at (3, 5), each sample 3 bytes
    // after the last.
    let columns = (3 + WIDTH).div_ceil(2) - 2;
    let rows = (5 + HEIGHT).div_ceil(2) - 3;
    let stride = columns as usize * 3 + 4;
    let samples: Vec<u8> = (0..stride * rows as usize)
        .map(|at| [1, 0x23, 0xee][at % stride % 3] ^ (at / stride % 2) as u8)
        .collect();
    let step = |exponent, mantissa| EmuellaJ2kEncodeStepV0 {
        exponent,
        reserved_byte: 0,
        mantissa,
    };
    let given = [step(14, 5), step(14, 6), step(14, 7), step(13, 8)];
    let steps = given.map(|step| GeneralEncodeStep::new(step.exponent, step.mantissa).unwrap());
    let levels = EmuellaJ2kEncodeCodingV0 {
        decomposition_levels: 1,
        ..coding()
    };
    let raw_options = EmuellaJ2kEncodeOptionsV0 {
        coding: &levels,
        tile_width: 16,
        tile_height: 14,
        tile_x_origin: 2,
        tile_y_origin: 1,
        ..options()
    };
    let expected_options = GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_tile_size(16, 14)
        .with_tile_origin(2, 1);
    for signed in [false, true] {
        for big_endian in [false, true] {
            for (quantization, count, wanted) in [
                (
                    EMUELLA_J2K_QUANTIZATION_REVERSIBLE,
                    0,
                    GeneralEncodeQuantization::Reversible,
                ),
                (
                    EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED,
                    1,
                    GeneralEncodeQuantization::ScalarDerived(steps[0]),
                ),
                (
                    EMUELLA_J2K_QUANTIZATION_SCALAR_EXPOUNDED,
                    4,
                    GeneralEncodeQuantization::ScalarExpounded(&steps),
                ),
            ] {
                for guard_bits in [None, Some(4), Some(0)] {
                    let raw = [EmuellaJ2kEncodeComponentV0 {
                        step_bytes: 3,
                        is_signed: signed.into(),
                        big_endian: big_endian.into(),
                        horizontal_separation: 2,
                        vertical_separation: 2,
                        quantization,
                        steps: given.as_ptr(),
                        step_count: count,
                        has_guard_bits: guard_bits.is_some().into(),
                        guard_bits: guard_bits.unwrap_or(0),
                        ..component(&samples, stride, 16)
                    }];
                    let image = EmuellaJ2kEncodeImageV0 {
                        x_origin: 3,
                        y_origin: 5,
                        ..image(WIDTH, HEIGHT, &raw)
                    };
                    let mut component = GeneralEncodeComponent::new(16, signed, &samples, stride)
                        .with_step_bytes(3)
                        .with_big_endian(big_endian)
                        .with_separation(2, 2)
                        .with_quantization(wanted);
                    if let Some(bits) = guard_bits {
                        component = component.with_guard_bits(bits);
                    }
                    let compare = if guard_bits == Some(0) { same } else { equal };
                    compare(
                        Request {
                            options: Some(&raw_options),
                            ..Request::new(&image)
                        }
                        .encode(),
                        encode_general_with(
                            &GeneralEncodeImage::new(WIDTH, HEIGHT, &[component]).with_origin(3, 5),
                            &expected_options,
                            &GeneralEncodeMarkers::default(),
                            &GeneralEncodeControl::default(),
                        ),
                    );
                }
            }
        }
    }
}

#[test]
fn every_marker_and_layer_reaches_the_facade() {
    let planes = planes::<2>();
    let given = c_components(&planes);
    let whole = image(WIDTH, HEIGHT, &given);
    let raw_options = EmuellaJ2kEncodeOptionsV0 {
        tile_width: 11,
        tile_height: 18,
        ..options()
    };
    let options = GeneralEncodeOptions::default().with_tile_size(11, 18);
    let raw_volumes = [
        EmuellaJ2kEncodeVolumeV0 {
            progression: EMUELLA_J2K_PROGRESSION_CPRL,
            end_resolution: 3,
            first_component: 1,
            end_component: 2,
            end_layer: 1,
            ..Default::default()
        },
        EmuellaJ2kEncodeVolumeV0 {
            progression: EMUELLA_J2K_PROGRESSION_RLCP,
            end_resolution: 33,
            end_component: 16_384,
            end_layer: 65_535,
            ..Default::default()
        },
    ];
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Cprl)
            .with_resolutions(0, 3)
            .with_components(1, 2)
            .with_end_layer(1),
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp),
    ];
    // From resolution level 2 on, in a volume after one of all below it.
    let raw_tile = [
        EmuellaJ2kEncodeVolumeV0 {
            end_resolution: 2,
            ..raw_volumes[1]
        },
        EmuellaJ2kEncodeVolumeV0 {
            first_resolution: 2,
            ..raw_volumes[1]
        },
    ];
    let tile = [(0, 2), (2, 33)].map(|(first, end)| {
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp).with_resolutions(first, end)
    });
    let raw_tiles = [EmuellaJ2kEncodeTileProgressionV0 {
        volumes: raw_tile.as_ptr(),
        volume_count: 2,
        tile: 1,
        reserved_short: 0,
    }];
    let tiles = [GeneralEncodeTileProgression::new(1, &tile)];
    let raw_comments = [
        EmuellaJ2kEncodeCommentV0 {
            data: [0_u8, 255].as_ptr(),
            data_bytes: 2,
            kind: EMUELLA_J2K_COMMENT_BINARY,
            reserved_bytes: [0; 7],
        },
        EmuellaJ2kEncodeCommentV0 {
            data: b"text".as_ptr(),
            data_bytes: 4,
            kind: EMUELLA_J2K_COMMENT_LATIN,
            reserved_bytes: [0; 7],
        },
    ];
    let comments = [
        GeneralEncodeComment::Binary(&[0, 255]),
        GeneralEncodeComment::Latin(b"text"),
    ];
    let none = GeneralEncodeMarkers::default;
    let layers = |layers, values: &'static [u64]| EmuellaJ2kEncodeMarkersV0 {
        layers,
        layer_values: values.as_ptr(),
        layer_count: values.len() as u32,
        ..markers()
    };
    let cases = [
        (
            EmuellaJ2kEncodeMarkersV0 {
                progression_volumes: raw_volumes.as_ptr(),
                progression_volume_count: 2,
                ..markers()
            },
            none().with_progression_volumes(&volumes),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                tile_progressions: raw_tiles.as_ptr(),
                tile_progression_count: 1,
                ..markers()
            },
            none().with_tile_progressions(&tiles),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                comments: raw_comments.as_ptr(),
                comment_count: 2,
                ..markers()
            },
            none().with_comments(&comments),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                start_of_packet: 1,
                ..markers()
            },
            none().with_start_of_packet(true),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                end_of_packet_header: 1,
                ..markers()
            },
            none().with_end_of_packet_header(true),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                tile_part_lengths: 1,
                ..markers()
            },
            none().with_tile_part_lengths(true),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                packet_lengths: 1,
                ..markers()
            },
            none().with_packet_lengths(true),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                packet_headers: EMUELLA_J2K_PACKET_HEADERS_MAIN_HEADER,
                ..markers()
            },
            none().with_packet_headers(GeneralEncodePacketHeaders::MainHeader),
        ),
        (
            EmuellaJ2kEncodeMarkersV0 {
                packet_headers: EMUELLA_J2K_PACKET_HEADERS_TILE_PART_HEADERS,
                ..markers()
            },
            none().with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders),
        ),
        (
            layers(EMUELLA_J2K_LAYERS_PASSES, &[3, 255]),
            none().with_quality_layers(GeneralEncodeLayers::Passes(&[3, 255])),
        ),
        (
            layers(EMUELLA_J2K_LAYERS_BYTES, &[500, 650]),
            none().with_quality_layers(GeneralEncodeLayers::Bytes(&[500, 650])),
        ),
        (
            layers(EMUELLA_J2K_LAYERS_MILLIBITS_PER_SAMPLE, &[5000, 6500]),
            none().with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&[5000, 6500])),
        ),
        (
            layers(EMUELLA_J2K_LAYERS_PSNR_MILLIDECIBELS, &[20_000, 30_000]),
            none().with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&[20_000, 30_000])),
        ),
    ];
    let request = Request {
        options: Some(&raw_options),
        ..Request::new(&whole)
    };
    let mut distinct = std::collections::BTreeSet::from([request.encode().unwrap()]);
    for (raw, expected) in &cases {
        let actual = Request {
            markers: Some(raw),
            ..request
        }
        .encode();
        distinct.insert(actual.clone().unwrap());
        equal(actual, facade(&planes, &options, expected));
    }
    assert_eq!(distinct.len(), cases.len() + 1);

    // Targets that no codestream meets are the description's fault: one byte,
    // and more fidelity than steps this coarse leave.
    let raw_step = EmuellaJ2kEncodeStepV0 {
        exponent: 5,
        ..Default::default()
    };
    let coarse = [EmuellaJ2kEncodeComponentV0 {
        quantization: EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED,
        steps: &raw_step,
        step_count: 1,
        ..given[0]
    }];
    let raw_image = image(WIDTH, HEIGHT, &coarse);
    let step = GeneralEncodeStep::new(5, 0).unwrap();
    let coarse = [
        components(&planes)[0].with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
    ];
    for (raw, layers, text) in [
        (
            layers(EMUELLA_J2K_LAYERS_BYTES, &[1]),
            GeneralEncodeLayers::Bytes(&[1]),
            "bytes",
        ),
        (
            layers(EMUELLA_J2K_LAYERS_PSNR_MILLIDECIBELS, &[90_000]),
            GeneralEncodeLayers::PsnrMillidecibels(&[90_000]),
            "decibel",
        ),
    ] {
        let request = Request {
            markers: Some(&raw),
            ..Request::new(&raw_image)
        };
        request.is_invalid(text);
        same(
            request.encode(),
            encode_general_with(
                &GeneralEncodeImage::new(WIDTH, HEIGHT, &coarse),
                &GeneralEncodeOptions::default(),
                &none().with_quality_layers(layers),
                &GeneralEncodeControl::default(),
            ),
        );
    }
}

/// Compare a file around `planes` both ways that there are to write it.
#[track_caller]
fn compare_file(
    planes: &[Vec<u8>],
    raw: &EmuellaJ2kFileOptionsV0,
    expected: &FileWriteOptions<'_>,
) -> Result<Vec<u8>, Refusal> {
    let ht = expected.format == FileFormat::Jph;
    let raw_coding = EmuellaJ2kEncodeCodingV0 {
        block_coder: ht.into(),
        ..coding()
    };
    let raw_options = EmuellaJ2kEncodeOptionsV0 {
        coding: &raw_coding,
        ..options()
    };
    let mut options = GeneralEncodeOptions::default();
    if ht {
        options = options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        ));
    }
    let given = c_components(planes);
    let image = image(WIDTH, HEIGHT, &given);
    let actual = Request {
        options: Some(&raw_options),
        file: Some(raw),
        ..Request::new(&image)
    }
    .encode();
    same(
        actual.clone(),
        encode_general_file(
            &GeneralEncodeImage::new(WIDTH, HEIGHT, &components(planes)),
            &options,
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            expected,
        ),
    );
    let codestream = facade(planes, &options, &GeneralEncodeMarkers::default()).unwrap();
    same(
        wrap(&codestream, Some(raw)),
        wrap_codestream(&codestream, expected),
    );
    actual
}

#[test]
fn every_box_of_a_file_reaches_the_facade() {
    let formats = [
        (EMUELLA_J2K_FORMAT_JP2, FileFormat::Jp2),
        (EMUELLA_J2K_FORMAT_JPH, FileFormat::Jph),
    ];
    // The second is no profile, so that both refuse it, and in the same words.
    let profiles = [crate::tests::described_icc_profile(), vec![7; 200]];
    let (gray, rgb, five) = (planes::<1>(), planes::<3>(), planes::<5>());
    let mut written = 0;
    for ((format, expected_format), profile) in formats
        .iter()
        .flat_map(|format| profiles.iter().map(move |profile| (*format, profile)))
    {
        for (color, planes, expected) in [
            (
                EMUELLA_J2K_FILE_COLOR_GRAYSCALE,
                &gray[..],
                FileColor::Grayscale,
            ),
            (EMUELLA_J2K_FILE_COLOR_SRGB, &rgb, FileColor::Srgb),
            (EMUELLA_J2K_FILE_COLOR_SYCC, &rgb, FileColor::Sycc),
            (
                EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC,
                &rgb,
                FileColor::RestrictedIccProfile(profile),
            ),
            (
                EMUELLA_J2K_FILE_COLOR_ANY_ICC,
                &rgb,
                FileColor::AnyIccProfile(profile),
            ),
            (
                EMUELLA_J2K_FILE_COLOR_UNSPECIFIED,
                &rgb,
                FileColor::Unspecified,
            ),
            (
                EMUELLA_J2K_FILE_COLOR_PARAMETERIZED,
                &rgb,
                FileColor::CodePoints(ColorCodePoints::new(12, 8, 1, true)),
            ),
        ] {
            let mut raw = file(format, color);
            if color == EMUELLA_J2K_FILE_COLOR_RESTRICTED_ICC
                || color == EMUELLA_J2K_FILE_COLOR_ANY_ICC
            {
                raw.icc_profile = profile.as_ptr();
                raw.icc_profile_bytes = profile.len();
            }
            if let FileColor::CodePoints(points) = expected {
                (raw.primaries, raw.transfer) = (points.primaries, points.transfer);
                (raw.matrix, raw.full_range) = (points.matrix, points.full_range.into());
            }
            let expected = FileWriteOptions::new(expected_format, expected);
            if let Ok(file) = compare_file(planes, &raw, &expected) {
                written += 1;
                assert_eq!(
                    file.windows(profile.len()).any(|bytes| bytes == profile),
                    !raw.icc_profile.is_null()
                );
            }
        }
    }
    // JPH takes both kinds of a profile, and JP2 the restricted kind alone.
    assert_eq!(written, 2 * (3 + 4) + 1 + 2 + 2);

    let raw_formats = [EmuellaJ2kSampleFormatV0 {
        bits_per_sample: 8,
        is_signed: 0,
    }; 3];
    let raw_header = headered!(EmuellaJ2kFileImageHeaderV0 {
        width: WIDTH,
        height: HEIGHT,
        components: raw_formats.as_ptr(),
        component_count: 3,
        reserved_word: 0,
    });
    let raw = EmuellaJ2kFileOptionsV0 {
        header: &raw_header,
        ..file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_SRGB)
    };
    let srgb = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);
    let samples = [SampleFormat::U8; 3];
    compare_file(
        &rgb,
        &raw,
        &srgb.with_header(FileImageHeader::new(WIDTH, HEIGHT, &samples)),
    )
    .unwrap();
    compare_file(
        &gray,
        &raw,
        &srgb.with_header(FileImageHeader::new(WIDTH, HEIGHT, &samples)),
    )
    .unwrap_err();

    // The colours in another order, and opacity of each sort.
    let define = |channel, kind, association| EmuellaJ2kFileChannelDefinitionV0 {
        channel,
        kind,
        association,
    };
    for (format, kind, association, wanted, to) in [
        (
            FileFormat::Jp2,
            EMUELLA_J2K_CHANNEL_KIND_OPACITY,
            EMUELLA_J2K_CHANNEL_ASSOCIATION_IMAGE,
            FileChannelKind::Opacity,
            FileChannelAssociation::Image,
        ),
        (
            FileFormat::Jp2,
            EMUELLA_J2K_CHANNEL_KIND_PREMULTIPLIED_OPACITY,
            2,
            FileChannelKind::PremultipliedOpacity,
            FileChannelAssociation::Color(2),
        ),
        (
            FileFormat::Jph,
            EMUELLA_J2K_CHANNEL_KIND_APPLICATION_DEFINED,
            9,
            FileChannelKind::ApplicationDefined,
            FileChannelAssociation::Color(9),
        ),
        (
            FileFormat::Jp2,
            EMUELLA_J2K_CHANNEL_KIND_UNSPECIFIED,
            EMUELLA_J2K_CHANNEL_ASSOCIATION_NONE,
            FileChannelKind::Unspecified,
            FileChannelAssociation::None,
        ),
    ] {
        let raw_channels = [
            define(0, 0, 3),
            define(1, 0, 2),
            define(2, 0, 1),
            define(3, kind, association),
            define(4, 65_535, 65_535),
        ];
        let channels = [
            FileChannelDefinition::color(0, 3),
            FileChannelDefinition::color(1, 2),
            FileChannelDefinition::color(2, 1),
            FileChannelDefinition::new(3, wanted, to),
            FileChannelDefinition::new(
                4,
                FileChannelKind::Unspecified,
                FileChannelAssociation::None,
            ),
        ];
        let raw = EmuellaJ2kFileOptionsV0 {
            channels: raw_channels.as_ptr(),
            channel_count: 5,
            ..file(
                if format == FileFormat::Jph {
                    EMUELLA_J2K_FORMAT_JPH
                } else {
                    EMUELLA_J2K_FORMAT_JP2
                },
                EMUELLA_J2K_FILE_COLOR_SRGB,
            )
        };
        let expected = FileWriteOptions::new(format, FileColor::Srgb).with_channels(&channels);
        compare_file(&five, &raw, &expected).unwrap();
    }

    // A signed column of 9 bits, which no colour uses, beside one of 8.
    let raw_columns = [
        EmuellaJ2kSampleFormatV0 {
            bits_per_sample: 8,
            is_signed: 0,
        },
        EmuellaJ2kSampleFormatV0 {
            bits_per_sample: 9,
            is_signed: 1,
        },
    ];
    let columns = [
        SampleFormat::U8,
        SampleFormat {
            bits_per_sample: 9,
            signed: true,
            byte_order: Some(SampleEndian::Little),
        },
    ];
    let values: Vec<i64> = (0..256).flat_map(|at| [255 - at, at - 256]).collect();
    let source = |component, column, kind| EmuellaJ2kFileChannelSourceV0 {
        component,
        column,
        kind,
        reserved_byte: 0,
    };
    let raw_sources = [source(0, 0, 1), source(0, 1, 1), source(1, 0, 0)];
    let sources = [
        FileChannelSource::Palette {
            component: 0,
            column: 0,
        },
        FileChannelSource::Palette {
            component: 0,
            column: 1,
        },
        FileChannelSource::Component(1),
    ];
    let raw_palette = headered!(EmuellaJ2kFilePaletteV0 {
        columns: raw_columns.as_ptr(),
        values: values.as_ptr(),
        channels: raw_sources.as_ptr(),
        value_count: 512,
        column_count: 2,
        channel_count: 3,
        reserved_word: 0,
    });
    let raw_channels = [
        define(0, 0, 1),
        define(1, 65_535, 65_535),
        define(2, 65_535, 65_535),
    ];
    let nothing = |channel| {
        FileChannelDefinition::new(
            channel,
            FileChannelKind::Unspecified,
            FileChannelAssociation::None,
        )
    };
    let channels = [FileChannelDefinition::color(0, 1), nothing(1), nothing(2)];
    compare_file(
        &planes::<2>(),
        &EmuellaJ2kFileOptionsV0 {
            palette: &raw_palette,
            channels: raw_channels.as_ptr(),
            channel_count: 3,
            ..file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_GRAYSCALE)
        },
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale)
            .with_palette(FilePalette::new(&columns, &values, &sources))
            .with_channels(&channels),
    )
    .unwrap();
}

#[test]
fn resolutions_and_metadata_reach_the_facade() {
    let gray = planes::<1>();
    let base = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_GRAYSCALE);
    let expected = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    let raw_grid = EmuellaJ2kGridResolutionV0 {
        vertical_numerator: 1,
        vertical_denominator: 2,
        vertical_exponent: -3,
        horizontal_numerator: 4,
        horizontal_denominator: 5,
        horizontal_exponent: 6,
        reserved_bytes: [0; 6],
    };
    let grid = GridResolution::new((1, 2, -3), (4, 5, 6));
    let capture = EmuellaJ2kFileOptionsV0 {
        has_capture_resolution: 1,
        capture: raw_grid,
        ..base
    };
    let display = EmuellaJ2kFileOptionsV0 {
        has_display_resolution: 1,
        display: raw_grid,
        ..base
    };
    let resolution =
        |capture, display| expected.with_resolution(ResolutionInfo::new(capture, display));
    let one = compare_file(&gray, &capture, &resolution(Some(grid), None)).unwrap();
    let other = compare_file(&gray, &display, &resolution(None, Some(grid))).unwrap();
    assert_ne!(one, other);
    // Given and all zero is a resolution, though not one that a box can hold.
    compare_file(
        &gray,
        &EmuellaJ2kFileOptionsV0 {
            has_capture_resolution: 1,
            ..base
        },
        &resolution(Some(GridResolution::new((0, 0, 0), (0, 0, 0))), None),
    )
    .unwrap_err();

    let ids = [[1_u8; 16], [2; 16]];
    let raw = |kind, data: &'static [u8], id_count| EmuellaJ2kFileMetadataV0 {
        data: data.as_ptr(),
        data_bytes: data.len(),
        ids: if id_count == 0 {
            ptr::null()
        } else {
            ids.as_ptr().cast()
        },
        id_count,
        kind,
        reserved_bytes: [0; 3],
    };
    for (raw, expected_box, written) in [
        (
            raw(EMUELLA_J2K_METADATA_XML, b"<a/>", 0),
            FileMetadata::Xml(b"<a/>"),
            true,
        ),
        (
            raw(EMUELLA_J2K_METADATA_UUID, b"", 1),
            FileMetadata::Uuid {
                id: ids[0],
                data: b"",
            },
            true,
        ),
        (
            raw(EMUELLA_J2K_METADATA_UUID_INFO, "\u{e9}".as_bytes(), 2),
            FileMetadata::UuidInfo {
                ids: &ids,
                url: "\u{e9}",
            },
            false,
        ),
        (
            raw(
                EMUELLA_J2K_METADATA_UUID_INFO,
                b"https://example.invalid/",
                2,
            ),
            FileMetadata::UuidInfo {
                ids: &ids,
                url: "https://example.invalid/",
            },
            true,
        ),
        (
            raw(EMUELLA_J2K_METADATA_UUID_INFO, b"x\0y", 1),
            FileMetadata::UuidInfo {
                ids: &ids[..1],
                url: "x\0y",
            },
            false,
        ),
        (
            raw(EMUELLA_J2K_METADATA_UUID_INFO, b"no ids", 0),
            FileMetadata::UuidInfo {
                ids: &[],
                url: "no ids",
            },
            true,
        ),
        (
            raw(EMUELLA_J2K_METADATA_INTELLECTUAL_PROPERTY, b"mine", 0),
            FileMetadata::IntellectualProperty(b"mine"),
            true,
        ),
    ] {
        let boxes = [raw, raw];
        let given = EmuellaJ2kFileOptionsV0 {
            metadata: boxes.as_ptr(),
            metadata_count: 2,
            ..base
        };
        let twice = [expected_box, expected_box];
        let expected = expected.with_metadata(&twice);
        let actual = compare_file(&gray, &given, &expected);
        assert_eq!(actual.is_ok(), written, "{expected_box:?}: {actual:?}");
    }
}

/// Descriptions that no facade value stands for, each one thing away from a
/// sound one.
#[test]
fn a_malformed_description_is_refused() {
    let planes = planes::<3>();
    let given = c_components(&planes);
    let sound = image(WIDTH, HEIGHT, &given);
    let request = Request::new(&sound);
    request.encode().unwrap();

    macro_rules! refused {
        ($text:expr, $slot:ident, $base:expr, { $($field:ident: $value:expr),+ }) => {{
            let value = { let mut value = $base; $(value.$field = $value;)+ value };
            #[allow(clippy::redundant_field_names)]
            Request { $slot: Some(&value), ..request }.is_invalid($text);
        }};
    }
    macro_rules! refused_image {
        ($text:expr, { $($field:ident: $value:expr),+ }) => {{
            let image = { let mut value = sound; $(value.$field = $value;)+ value };
            Request::new(&image).is_invalid($text);
            let (status, _, message) = Request::new(&image).requirements().err().unwrap();
            assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
            assert!(message.contains($text), "{message}");
        }};
    }
    macro_rules! refused_component {
        ($text:expr, { $($field:ident: $value:expr),+ }) => {{
            let mut components = given.clone();
            $(components[1].$field = $value;)+
            Request::new(&image(WIDTH, HEIGHT, &components)).is_invalid($text);
        }};
    }
    macro_rules! refused_coding {
        ($text:expr, { $($field:ident: $value:expr),+ }) => {{
            let coding = { let mut value = coding(); $(value.$field = $value;)+ value };
            refused!($text, options, options(), { coding: &coding });
            refused_component!($text, { coding: &coding });
        }};
    }

    // Prefixes and reserved fields of every structure.
    refused_image!("image: structure", { struct_size: 8 });
    refused_image!("image: ", { abi_version: 1 });
    refused_image!("image reserved", { reserved: 1 });
    refused_image!("image reserved", { reserved_word: 1 });
    refused_component!("component: structure", { struct_size: 0 });
    refused_component!("component: ", { abi_version: 9 });
    refused_component!("component reserved", { reserved: 1 });
    refused_component!("component reserved", { reserved_word: 1 });
    refused!("options: structure", options, options(), { struct_size: 47 });
    refused!("options: ", options, options(), { abi_version: 1 });
    refused!("options reserved", options, options(), { reserved: 1 });
    refused!("options reserved", options, options(), { reserved_bytes: [0, 0, 0, 0, 1] });
    refused!("markers: structure", markers, markers(), { struct_size: 47 });
    refused!("markers reserved", markers, markers(), { reserved: 1 });
    refused!("markers reserved", markers, markers(), { reserved_bytes: [0, 1] });
    refused!("control: structure", control, control(), { struct_size: 39 });
    refused!("control reserved", control, control(), { reserved: 1 });
    refused!("control reserved", control, control(), { reserved_word: 1 });
    refused_coding!("coding: structure", { struct_size: 31 });
    refused_coding!("coding reserved", { reserved: 1 });
    let srgb = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_SRGB);
    refused!("file: structure", file, srgb, { struct_size: 47 });
    refused!("file reserved", file, srgb, { reserved: 1 });
    refused!("file reserved", file, srgb, { reserved_word: 1 });

    // Counts and pointers.
    refused_image!("components", { component_count: EMUELLA_J2K_ENCODE_MAX_COMPONENTS + 1 });
    refused_image!("components", { component_count: u32::MAX });
    refused_image!("component must be", { components: ptr::null() });
    refused_image!("component must be", { components: given.as_ptr().wrapping_byte_add(1) });
    refused_image!("component", { component_count: 0 });
    refused_component!("samples must be", { samples: ptr::null() });
    refused_component!("address space", { sample_bytes: usize::MAX });
    refused_component!("address space", { sample_bytes: isize::MAX as usize + 1 });
    refused_component!("address space", {
        samples: ptr::without_provenance(usize::MAX - 9),
        sample_bytes: 11
    });
    refused_component!("samples", { sample_bytes: 9 });
    refused_component!("steps", { step_count: 98 });
    refused_component!("steps must be", { step_count: 1, quantization: 1 });
    refused_coding!("precincts", { precinct_count: 34 });
    refused_coding!("precincts must be", { precinct_count: 1 });
    for (text, count) in [
        ("volumes", 1),
        ("volumes", EMUELLA_J2K_ENCODE_MAX_VOLUMES + 1),
    ] {
        refused!(text, markers, markers(), { progression_volume_count: count });
    }
    for count in [1, 65_536] {
        refused!("tile_progressions", markers, markers(), { tile_progression_count: count });
        refused!("comments", markers, markers(), { comment_count: count });
        refused!("layer_values", markers, markers(), { layer_count: count, layers: 2 });
    }
    refused!("channels", file, srgb, { channel_count: 65_536 });
    refused!("channels must be", file, srgb, { channel_count: 1 });
    refused!("metadata", file, srgb, { metadata_count: 65_537 });
    refused!("metadata must be", file, srgb, { metadata_count: 1 });
    refused!("icc_profile must be", file, srgb, { icc_profile_bytes: 1 });

    // Numbers that name nothing.
    refused_component!("quantization", { quantization: 3 });
    refused_component!("is_signed", { is_signed: 2 });
    refused_component!("big_endian", { big_endian: 2 });
    refused_component!("has_guard_bits", { has_guard_bits: 2 });
    refused_component!("without has_guard_bits", { guard_bits: 1 });
    refused_component!("one step", { quantization: 1 });
    let step = [EmuellaJ2kEncodeStepV0::default(); 2];
    refused_component!("no steps", { steps: step.as_ptr(), step_count: 1 });
    refused_component!("one step", { steps: step.as_ptr(), step_count: 2, quantization: 1 });
    for (text, exponent, mantissa, reserved_byte) in [
        ("exponent", 32, 0, 0),
        ("mantissa", 0, 2048, 0),
        ("reserved", 0, 0, 1),
    ] {
        let step = EmuellaJ2kEncodeStepV0 {
            exponent,
            mantissa,
            reserved_byte,
        };
        refused_component!(text, { steps: &step, step_count: 1, quantization: 1 });
    }
    refused_coding!("code_block_style", { code_block_style: 64 });
    refused_coding!("block_coder", { block_coder: 3 });
    refused_coding!("ht_passes", { ht_passes: 2, block_coder: 1 });
    refused_coding!("classic", { ht_passes: 1 });
    refused!("progression", options, options(), { progression: 5 });
    refused!("component_transform", options, options(), { component_transform: 2 });
    refused!("tile_parts", options, options(), { tile_parts: 3 });
    refused!("layers", markers, markers(), { layers: 5 });
    let values = [u64::from(u32::MAX) + 1];
    refused!("no layer values", markers, markers(), {
        layer_values: values.as_ptr(), layer_count: 1
    });
    for layers in [1, 3, 4] {
        refused!("layer value", markers, markers(), {
            layer_values: values.as_ptr(), layer_count: 1, layers: layers
        });
    }
    refused!("start_of_packet", markers, markers(), { start_of_packet: 2 });
    refused!("end_of_packet_header", markers, markers(), { end_of_packet_header: 2 });
    refused!("tile_part_lengths", markers, markers(), { tile_part_lengths: 2 });
    refused!("packet_lengths", markers, markers(), { packet_lengths: 2 });
    refused!("packet_headers", markers, markers(), { packet_headers: 3 });
    for (text, volume) in [
        (
            "progression",
            EmuellaJ2kEncodeVolumeV0 {
                progression: 5,
                ..Default::default()
            },
        ),
        (
            "reserved",
            EmuellaJ2kEncodeVolumeV0 {
                reserved_byte: 1,
                ..Default::default()
            },
        ),
        (
            "reserved",
            EmuellaJ2kEncodeVolumeV0 {
                reserved_short: 1,
                ..Default::default()
            },
        ),
    ] {
        refused!(text, markers, markers(), {
            progression_volumes: &volume, progression_volume_count: 1
        });
        let tile = EmuellaJ2kEncodeTileProgressionV0 {
            volumes: &volume,
            volume_count: 1,
            tile: 0,
            reserved_short: 0,
        };
        refused!(text, markers, markers(), { tile_progressions: &tile, tile_progression_count: 1 });
        let tile = EmuellaJ2kEncodeTileProgressionV0 {
            reserved_short: 1,
            ..tile
        };
        refused!("tile progression reserved", markers, markers(), {
            tile_progressions: &tile, tile_progression_count: 1
        });
    }
    let comment = EmuellaJ2kEncodeCommentV0 {
        data: b"c".as_ptr(),
        data_bytes: 1,
        kind: 0,
        reserved_bytes: [0; 7],
    };
    for (text, comment) in [
        (
            "comment kind",
            EmuellaJ2kEncodeCommentV0 { kind: 2, ..comment },
        ),
        (
            "comment reserved",
            EmuellaJ2kEncodeCommentV0 {
                reserved_bytes: [1; 7],
                ..comment
            },
        ),
        (
            "comment data",
            EmuellaJ2kEncodeCommentV0 {
                data: ptr::null(),
                ..comment
            },
        ),
    ] {
        refused!(text, markers, markers(), { comments: &comment, comment_count: 1 });
    }

    refused!("format", file, srgb, { format: 9 });
    refused!("color", file, srgb, { color: 6 });
    refused!("icc_profile is only", file, srgb, {
        icc_profile: b"p".as_ptr(), icc_profile_bytes: 1
    });
    refused!("code points are only", file, srgb, { matrix: 1 });
    refused!("code points are only", file, srgb, { full_range: 1 });
    refused!("full_range must be", file, file(EMUELLA_J2K_FORMAT_JPH, EMUELLA_J2K_FILE_COLOR_PARAMETERIZED), {
        full_range: 2
    });
    refused!("file reserved", file, srgb, { color_reserved_byte: 1 });
    refused!("resolution", file, srgb, { has_capture_resolution: 2 });
    refused!("resolution", file, srgb, { has_display_resolution: 2 });
    let grid = |vertical_numerator, reserved| EmuellaJ2kGridResolutionV0 {
        vertical_numerator,
        reserved_bytes: [reserved; 6],
        ..NO_RESOLUTION
    };
    refused!("not written", file, srgb, { capture: grid(1, 0) });
    refused!("not written", file, srgb, { display: grid(1, 0) });
    refused!("resolution reserved", file, srgb, { display: grid(0, 1) });
    let definition = EmuellaJ2kFileChannelDefinitionV0 {
        kind: 4,
        ..Default::default()
    };
    refused!("channel kind", file, srgb, { channels: &definition, channel_count: 1 });

    let format = EmuellaJ2kSampleFormatV0 {
        bits_per_sample: 8,
        is_signed: 2,
    };
    let header = headered!(EmuellaJ2kFileImageHeaderV0 {
        width: WIDTH,
        height: HEIGHT,
        components: &raw const format,
        component_count: 1,
        reserved_word: 0,
    });
    for (text, header) in [
        ("is_signed", header),
        (
            "header: ",
            EmuellaJ2kFileImageHeaderV0 {
                struct_size: 20,
                ..header
            },
        ),
        (
            "header reserved",
            EmuellaJ2kFileImageHeaderV0 {
                reserved_word: 1,
                ..header
            },
        ),
        (
            "header components",
            EmuellaJ2kFileImageHeaderV0 {
                component_count: 16_385,
                ..header
            },
        ),
        (
            "header components",
            EmuellaJ2kFileImageHeaderV0 {
                components: ptr::null(),
                ..header
            },
        ),
    ] {
        refused!(text, file, srgb, { header: &header });
    }

    let value = 0_i64;
    let source = EmuellaJ2kFileChannelSourceV0::default();
    let format = EmuellaJ2kSampleFormatV0::default();
    let palette = headered!(EmuellaJ2kFilePaletteV0 {
        columns: &raw const format,
        values: &raw const value,
        channels: &raw const source,
        value_count: 1,
        column_count: 1,
        channel_count: 1,
        reserved_word: 0,
    });
    let bad = EmuellaJ2kFileChannelSourceV0 { kind: 2, ..source };
    let columned = EmuellaJ2kFileChannelSourceV0 {
        column: 1,
        ..source
    };
    let reserved = EmuellaJ2kFileChannelSourceV0 {
        reserved_byte: 1,
        ..source
    };
    let beyond = EmuellaJ2kFileChannelSourceV0 {
        column: 256,
        kind: 1,
        ..source
    };
    for (text, palette) in [
        (
            "palette: ",
            EmuellaJ2kFilePaletteV0 {
                struct_size: 20,
                ..palette
            },
        ),
        (
            "palette reserved",
            EmuellaJ2kFilePaletteV0 {
                reserved_word: 1,
                ..palette
            },
        ),
        (
            "palette columns",
            EmuellaJ2kFilePaletteV0 {
                column_count: 256,
                ..palette
            },
        ),
        (
            "palette values",
            EmuellaJ2kFilePaletteV0 {
                value_count: 261_121,
                ..palette
            },
        ),
        (
            "palette channels",
            EmuellaJ2kFilePaletteV0 {
                channel_count: 65_537,
                ..palette
            },
        ),
        (
            "palette values",
            EmuellaJ2kFilePaletteV0 {
                values: ptr::null(),
                ..palette
            },
        ),
        (
            "source kind",
            EmuellaJ2kFilePaletteV0 {
                channels: &bad,
                ..palette
            },
        ),
        (
            "no column",
            EmuellaJ2kFilePaletteV0 {
                channels: &columned,
                ..palette
            },
        ),
        (
            "source reserved",
            EmuellaJ2kFilePaletteV0 {
                channels: &reserved,
                ..palette
            },
        ),
        (
            "exceeds 255",
            EmuellaJ2kFilePaletteV0 {
                channels: &beyond,
                ..palette
            },
        ),
    ] {
        refused!(text, file, srgb, { palette: &palette });
    }

    let ids = [0_u8; 32];
    let metadata = EmuellaJ2kFileMetadataV0 {
        data: b"\xff".as_ptr(),
        data_bytes: 1,
        ids: ids.as_ptr(),
        id_count: 0,
        kind: 0,
        reserved_bytes: [0; 3],
    };
    for (text, metadata) in [
        (
            "metadata kind",
            EmuellaJ2kFileMetadataV0 {
                kind: 4,
                ..metadata
            },
        ),
        (
            "reserved",
            EmuellaJ2kFileMetadataV0 {
                reserved_bytes: [0, 0, 1],
                ..metadata
            },
        ),
        (
            "has 0 ids",
            EmuellaJ2kFileMetadataV0 {
                id_count: 1,
                ..metadata
            },
        ),
        (
            "has 1 ids",
            EmuellaJ2kFileMetadataV0 {
                kind: 1,
                ..metadata
            },
        ),
        (
            "has 1 ids",
            EmuellaJ2kFileMetadataV0 {
                kind: 1,
                id_count: 2,
                ..metadata
            },
        ),
        (
            "UTF-8",
            EmuellaJ2kFileMetadataV0 {
                kind: 2,
                ..metadata
            },
        ),
        (
            "metadata data",
            EmuellaJ2kFileMetadataV0 {
                data: ptr::null(),
                ..metadata
            },
        ),
        (
            "metadata ids",
            EmuellaJ2kFileMetadataV0 {
                ids: ptr::null(),
                id_count: 1,
                ..metadata
            },
        ),
    ] {
        refused!(text, file, srgb, { metadata: &metadata, metadata_count: 1 });
    }
    let (status, _, message) = wrap(b"\xff\x4f", None).unwrap_err();
    assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
    assert!(message.contains("file must be"), "{message}");
}

/// Tiles that share one array of volumes cannot make the library store more
/// than the bound of them all.
#[test]
fn shared_volumes_are_counted_each_time() {
    let planes = planes::<1>();
    let given = c_components(&planes);
    let image = image(WIDTH, HEIGHT, &given);
    let volumes = vec![EmuellaJ2kEncodeVolumeV0::default(); 1024];
    let tiles = vec![
        EmuellaJ2kEncodeTileProgressionV0 {
            volumes: volumes.as_ptr(),
            volume_count: 1024,
            tile: 0,
            reserved_short: 0,
        };
        1025
    ];
    let markers = EmuellaJ2kEncodeMarkersV0 {
        tile_progressions: tiles.as_ptr(),
        tile_progression_count: 1025,
        ..markers()
    };
    Request {
        markers: Some(&markers),
        ..Request::new(&image)
    }
    .is_invalid("tile volumes has 1024 values, and at most 0");
}

/// A caller of a later version, whose structures are larger.
#[test]
fn larger_structures_are_read_by_their_size() {
    #[repr(C)]
    struct Later {
        component: EmuellaJ2kEncodeComponentV0,
        added: u64,
    }
    let planes = planes::<3>();
    let given = c_components(&planes);
    let later: Vec<Later> = given
        .iter()
        .map(|&component| Later {
            component: EmuellaJ2kEncodeComponentV0 {
                struct_size: size_of::<Later>(),
                ..component
            },
            added: u64::MAX,
        })
        .collect();
    let plain = image(WIDTH, HEIGHT, &given);
    let large = EmuellaJ2kEncodeImageV0 {
        components: later.as_ptr().cast(),
        ..plain
    };
    assert_eq!(
        Request::new(&large).encode().unwrap(),
        Request::new(&plain).encode().unwrap()
    );

    // One size for all, which keeps them aligned and in the address space.
    let mut mixed = given.clone();
    mixed[1].struct_size += 8;
    Request::new(&image(WIDTH, HEIGHT, &mixed)).is_invalid("one struct_size");
    for (size, text) in [
        (size_of::<Later>() - 4, "component must be"),
        (usize::MAX, "components exceeds"),
        (usize::MAX / 2, "components exceeds"),
    ] {
        let mut first = given.clone();
        first[0].struct_size = size;
        Request::new(&image(WIDTH, HEIGHT, &first)).is_invalid(text);
    }
}

#[test]
fn requirements_need_no_samples() {
    let planes = planes::<3>();
    let mut given = c_components(&planes);
    let raw_options = EmuellaJ2kEncodeOptionsV0 {
        tile_width: 9,
        tile_height: 9,
        ..options()
    };
    let options = GeneralEncodeOptions::default().with_tile_size(9, 9);
    for component in &mut given {
        component.samples = ptr::null();
        component.sample_bytes = usize::MAX;
    }
    let raw = image(WIDTH, HEIGHT, &given);
    let request = Request {
        options: Some(&raw_options),
        ..Request::new(&raw)
    };
    let needs = request.requirements().unwrap();
    let facade = general_encode_requirements(
        &GeneralEncodeImage::new(WIDTH, HEIGHT, &components(&planes)),
        &options,
        &GeneralEncodeMarkers::default(),
    )
    .unwrap();
    assert_eq!(
        (
            needs.struct_size,
            needs.abi_version,
            needs.reserved,
            needs.component_samples,
            needs.code_blocks,
            needs.working_bytes
        ),
        (
            size_of::<EmuellaJ2kEncodeRequirementsV0>(),
            EMUELLA_J2K_ABI_VERSION,
            0,
            facade.component_samples,
            facade.code_blocks,
            facade.working_bytes
        )
    );
    // A description that cannot be encoded is refused here too.
    let raw = EmuellaJ2kEncodeOptionsV0 {
        tile_height: 0,
        ..raw_options
    };
    let refused = Request {
        options: Some(&raw),
        ..request
    };
    assert_eq!(
        refused.requirements().err().unwrap().0,
        EMUELLA_J2K_STATUS_INVALID_ARGUMENT
    );
}

#[test]
fn limits_threads_and_samples_have_their_own_statuses() {
    let mut planes = planes::<3>();
    let given = c_components(&planes);
    let raw = image(WIDTH, HEIGHT, &given);
    let bytes = Request::new(&raw).encode().unwrap();
    let encode = |control: EmuellaJ2kEncodeControlV0| {
        Request {
            control: Some(&control),
            ..Request::new(&raw)
        }
        .encode()
    };
    for max_threads in [1, 3, 64, u32::MAX] {
        assert_eq!(
            encode(EmuellaJ2kEncodeControlV0 {
                max_threads,
                ..control()
            })
            .unwrap(),
            bytes
        );
    }
    let exact = EmuellaJ2kEncodeControlV0 {
        max_output_bytes: bytes.len() as u64,
        ..control()
    };
    assert_eq!(encode(exact).unwrap(), bytes);
    for limited in [
        EmuellaJ2kEncodeControlV0 {
            max_output_bytes: exact.max_output_bytes - 1,
            ..exact
        },
        EmuellaJ2kEncodeControlV0 {
            max_working_bytes: 1,
            ..control()
        },
    ] {
        assert_eq!(
            encode(limited).unwrap_err().0,
            EMUELLA_J2K_STATUS_RESOURCE_LIMIT
        );
    }

    planes[1][5] = 0x80;
    let narrow = [component(&planes[1], WIDTH as usize, 7)];
    let raw = image(WIDTH, HEIGHT, &narrow);
    let (status, _, message) = Request::new(&raw).encode().unwrap_err();
    assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_INPUT, "{message}");
}

/// Every truncation of a codestream is refused, and nothing is published.
#[test]
fn a_damaged_codestream_is_not_wrapped() {
    let planes = planes::<1>();
    let given = c_components(&planes);
    let codestream = Request::new(&image(WIDTH, HEIGHT, &given))
        .encode()
        .unwrap();
    let gray = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_GRAYSCALE);
    let expected = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    for length in 0..codestream.len() {
        let actual = wrap(&codestream[..length], Some(&gray));
        assert!(actual.is_err(), "{length}");
        same(actual, wrap_codestream(&codestream[..length], &expected));
    }
    equal(
        wrap(&codestream, Some(&gray)),
        wrap_codestream(&codestream, &expected),
    );
}

/// An encoded handle that the test destroys.
fn encoded() -> *mut EmuellaJ2kEncoded {
    let planes = planes::<1>();
    let given = c_components(&planes);
    let image = image(WIDTH, HEIGHT, &given);
    let mut encoded = ptr::null_mut();
    // SAFETY: The image and what it names are live, and the output is local.
    let status = unsafe {
        emuella_j2k_encode(
            &image,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            &mut encoded,
            ptr::null_mut(),
        )
    };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    encoded
}

/// What a writer callback was given.
#[derive(Default)]
pub(crate) struct Pieces {
    pub(crate) taken: Vec<(u64, Vec<u8>)>,
    /// How many pieces to take, and the status after them.
    pub(crate) refusal: Option<(usize, EmuellaJ2kStatus)>,
}

pub(crate) unsafe extern "C" fn take_piece(
    context: *mut c_void,
    offset: u64,
    bytes: *const u8,
    length: usize,
) -> EmuellaJ2kStatus {
    // SAFETY: The tests pass a live `Pieces` that nothing else uses during the
    // call, and the library lends `length` bytes.
    let (pieces, bytes) = unsafe {
        (
            &mut *context.cast::<Pieces>(),
            slice::from_raw_parts(bytes, length),
        )
    };
    if let Some((count, status)) = pieces.refusal
        && pieces.taken.len() == count
    {
        return status;
    }
    pieces.taken.push((offset, bytes.to_vec()));
    EMUELLA_J2K_STATUS_OK
}

fn write(
    encoded: *const EmuellaJ2kEncoded,
    pieces: &mut Pieces,
    max_piece_bytes: usize,
) -> Result<(), Refusal> {
    let writer = headered!(EmuellaJ2kWriterV0 {
        context: ptr::from_mut(pieces).cast(),
        write: Some(take_piece),
        max_piece_bytes: max_piece_bytes,
    });
    let mut error = ptr::dangling_mut();
    // SAFETY: The handle, the writer and its context are live for the call.
    let status = unsafe { emuella_j2k_encoded_write(encoded, &writer, &mut error) };
    if status == EMUELLA_J2K_STATUS_OK {
        assert!(error.is_null());
        return Ok(());
    }
    Err(take_error(error))
}

#[test]
fn foreign_arrays_are_borrowed_only_with_a_valid_extent() {
    let call = ForeignCall;
    let data = [7_u32, 19, 41];
    let start = data.as_ptr();
    let misaligned = start.wrapping_byte_add(1);
    // SAFETY: The array stays initialised and immutable throughout. Null,
    // unaligned and overflowing spans are checked before any access.
    unsafe {
        let read = |input, count| call.slice(input, count, "samples").map_err(refusal);
        assert_eq!(read(start, data.len()).unwrap(), data);
        assert!(read(ptr::null(), 0).unwrap().is_empty());
        for (input, count) in [(ptr::null(), 1), (misaligned, 1), (start, usize::MAX)] {
            assert_eq!(
                read(input, count).unwrap_err().0,
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
        }
    }
}

#[test]
fn a_writer_takes_bounded_pieces_in_order() {
    let encoded = encoded();
    let mut size = 0;
    // SAFETY: The handle is live and the output is local.
    let status = unsafe { emuella_j2k_encoded_size(encoded, &mut size, ptr::null_mut()) };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    assert!(size > 100);
    let mut whole = Vec::new();
    for (max, count) in [
        (0, 1),
        (usize::MAX, 1),
        (size, 1),
        (size - 1, 2),
        (7, size.div_ceil(7)),
        (1, size),
    ] {
        let mut pieces = Pieces::default();
        write(encoded, &mut pieces, max).unwrap();
        assert_eq!(pieces.taken.len(), count);
        let mut bytes = Vec::new();
        for (offset, piece) in &pieces.taken {
            assert_eq!(*offset, bytes.len() as u64);
            assert!(!piece.is_empty() && (max == 0 || piece.len() <= max));
            bytes.extend_from_slice(piece);
        }
        assert_eq!(bytes.len(), size);
        assert!(whole.is_empty() || whole == bytes);
        whole = bytes;
    }

    // The first refusal ends it, and it may start again.
    for (count, status) in [(0, 1), (3, 28), (2, u32::MAX)] {
        let mut pieces = Pieces {
            refusal: Some((count, status)),
            ..Pieces::default()
        };
        let (returned, feature, message) = write(encoded, &mut pieces, 10).unwrap_err();
        assert_eq!(
            (returned, feature),
            (EMUELLA_J2K_STATUS_WRITER_IO, EMUELLA_J2K_FEATURE_NONE)
        );
        assert!(message.contains(&format!("status {status} at offset {}", count * 10)));
        assert_eq!(pieces.taken.len(), count);
        pieces = Pieces::default();
        write(encoded, &mut pieces, 0).unwrap();
        assert_eq!(pieces.taken, [(0, whole.clone())]);
    }

    // A writer that is not one is not called.
    let mut pieces = Pieces::default();
    let sound = headered!(EmuellaJ2kWriterV0 {
        context: ptr::from_mut(&mut pieces).cast(),
        write: Some(take_piece),
        max_piece_bytes: 0,
    });
    for (text, writer) in [
        (
            "callback",
            EmuellaJ2kWriterV0 {
                write: None,
                ..sound
            },
        ),
        (
            "structure",
            EmuellaJ2kWriterV0 {
                struct_size: 39,
                ..sound
            },
        ),
        (
            "writer: ",
            EmuellaJ2kWriterV0 {
                abi_version: 1,
                ..sound
            },
        ),
        (
            "reserved",
            EmuellaJ2kWriterV0 {
                reserved: 1,
                ..sound
            },
        ),
    ] {
        let mut error = ptr::null_mut();
        // SAFETY: The handle and the writer are live for the call.
        let status = unsafe { emuella_j2k_encoded_write(encoded, &writer, &mut error) };
        assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
        assert!(take_error(error).2.contains(text), "{text}");
    }
    assert!(pieces.taken.is_empty());
    // SAFETY: The handle is live and no longer used.
    unsafe { emuella_j2k_encoded_destroy(encoded) };
}

#[test]
fn a_copy_is_whole_or_nothing_and_null_is_refused() {
    let encoded = encoded();
    let mut size = 0;
    let null = ptr::null_mut();
    // SAFETY: The handle is live until its one destruction, every output is
    // local storage of the capacity given, and null arguments are refused
    // before access.
    unsafe {
        assert_eq!(emuella_j2k_encoded_size(encoded, &mut size, null), 0);
        let mut bytes = vec![0xa5; size + 2];
        for capacity in [0, size - 1] {
            let mut error = ptr::null_mut();
            assert_eq!(
                emuella_j2k_encoded_copy(encoded, bytes.as_mut_ptr(), capacity, &mut error),
                EMUELLA_J2K_STATUS_INVALID_ARGUMENT
            );
            assert!(take_error(error).2.contains(&size.to_string()));
            assert!(bytes.iter().all(|&byte| byte == 0xa5));
        }
        assert_eq!(
            emuella_j2k_encoded_copy(encoded, bytes.as_mut_ptr(), size + 1, null),
            0
        );
        assert_eq!((bytes[0], bytes[1]), (0xff, 0x4f));
        assert_eq!(bytes[size..], [0xa5; 2]);

        // Several threads may read one handle.
        let address = encoded.expose_provenance();
        let whole = &bytes[..size];
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(move || {
                    let mut copy = vec![0; whole.len()];
                    let encoded = ptr::with_exposed_provenance(address);
                    let status = emuella_j2k_encoded_copy(
                        encoded,
                        copy.as_mut_ptr(),
                        copy.len(),
                        ptr::null_mut(),
                    );
                    assert_eq!(status, 0);
                    assert_eq!(copy, whole);
                });
            }
        });

        let invalid = EMUELLA_J2K_STATUS_INVALID_ARGUMENT;
        assert_eq!(
            emuella_j2k_encoded_copy(encoded, null.cast(), size, null),
            invalid
        );
        assert_eq!(
            emuella_j2k_encoded_copy(ptr::null(), bytes.as_mut_ptr(), size, null),
            invalid
        );
        assert_eq!(
            emuella_j2k_encoded_size(ptr::null(), &mut size, null),
            invalid
        );
        assert_eq!(
            emuella_j2k_encoded_size(encoded, ptr::null_mut(), null),
            invalid
        );
        assert_eq!(
            emuella_j2k_encoded_write(encoded, ptr::null(), null),
            invalid
        );
        emuella_j2k_encoded_destroy(encoded);
        emuella_j2k_encoded_destroy(ptr::null_mut());

        let mut output = ptr::dangling_mut();
        assert_eq!(
            emuella_j2k_encode(
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                &mut output,
                null
            ),
            invalid
        );
        assert!(output.is_null());
        assert_eq!(
            emuella_j2k_encode(
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                null
            ),
            invalid
        );
        assert_eq!(
            emuella_j2k_wrap_codestream(ptr::null(), 4, ptr::null(), &mut output, null),
            invalid
        );
        assert_eq!(
            emuella_j2k_encode_requirements(
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                null
            ),
            invalid
        );
    }
}

#[test]
fn a_panic_does_not_cross_the_boundary() {
    let planes = planes::<1>();
    let given = c_components(&planes);
    let image = image(WIDTH, HEIGHT, &given);
    FORCE_DECODE_PANIC.with(|force| force.set(true));
    let (status, ..) = Request::new(&image).encode().unwrap_err();
    assert_eq!(status, EMUELLA_J2K_STATUS_PANIC);
    Request::new(&image).encode().unwrap();
}

pub(crate) fn cancel() -> *mut EmuellaJ2kCancel {
    let mut cancel = ptr::null_mut();
    // SAFETY: The output is local storage.
    let status = unsafe { emuella_j2k_cancel_create(&mut cancel, ptr::null_mut()) };
    assert_eq!(status, EMUELLA_J2K_STATUS_OK);
    cancel
}

/// Encode with a handle, which may be null.
fn encode_until(request: Request<'_>, cancel: *const EmuellaJ2kCancel) -> Result<Vec<u8>, Refusal> {
    let mut encoded = ptr::dangling_mut();
    let mut error = ptr::dangling_mut();
    // SAFETY: As in `Request::encode`, and the tests keep the handle live.
    let status = unsafe {
        emuella_j2k_encode_cancellable(
            request.image,
            pointer(request.options),
            pointer(request.markers),
            pointer(request.control),
            pointer(request.file),
            cancel,
            &mut encoded,
            &mut error,
        )
    };
    take(status, encoded, error)
}

#[test]
fn an_encode_stops_when_it_is_asked_to() {
    let planes = planes::<3>();
    let given = c_components(&planes);
    let raw = image(WIDTH, HEIGHT, &given);
    let request = Request::new(&raw);
    let plain = request.encode().unwrap();
    assert_eq!(encode_until(request, ptr::null()).unwrap(), plain);
    let cancel = cancel();
    assert_eq!(encode_until(request, cancel).unwrap(), plain);

    // SAFETY: The handle is live, as in each block below.
    assert_eq!(unsafe { emuella_j2k_cancel_request(cancel) }, 0);
    for max_threads in [1, 4] {
        let limited = EmuellaJ2kEncodeControlV0 {
            max_threads,
            ..control()
        };
        let request = Request {
            control: Some(&limited),
            ..request
        };
        let (status, feature, _) = encode_until(request, cancel).unwrap_err();
        assert_eq!((status, feature), (EMUELLA_J2K_STATUS_CANCELLED, 0));
    }
    // A request that is refused says why.
    let wrong = EmuellaJ2kEncodeOptionsV0 {
        progression: 9,
        ..options()
    };
    let refused = Request {
        options: Some(&wrong),
        ..request
    };
    assert_eq!(
        encode_until(refused, cancel).unwrap_err().0,
        EMUELLA_J2K_STATUS_INVALID_ARGUMENT
    );
    // SAFETY: As above.
    assert_eq!(unsafe { emuella_j2k_cancel_reset(cancel) }, 0);
    assert_eq!(encode_until(request, cancel).unwrap(), plain);
    // SAFETY: No call uses the handle any more.
    unsafe { emuella_j2k_cancel_destroy(cancel) };
}

/// An encode that would take many seconds in a test build ends soon after a
/// request from another thread.
#[test]
fn an_encode_stops_while_it_runs() {
    let samples: Vec<u8> = (0_u32..2048 * 2048)
        .map(|at| (at.wrapping_mul(0x9e37_79b9) >> 24) as u8)
        .collect();
    let given = [component(&samples, 2048, 8); 3];
    let raw = image(2048, 2048, &given);
    let cancel = cancel();
    let address = cancel.expose_provenance();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let cancel = ptr::with_exposed_provenance::<EmuellaJ2kCancel>(address);
            // SAFETY: The handle outlives the scope.
            assert_eq!(unsafe { emuella_j2k_cancel_request(cancel) }, 0);
        });
        let (status, ..) = encode_until(Request::new(&raw), cancel).unwrap_err();
        assert_eq!(status, EMUELLA_J2K_STATUS_CANCELLED);
    });
    // SAFETY: No call uses the handle any more.
    unsafe { emuella_j2k_cancel_destroy(cancel) };
}

const CINEMA_WIDTH: usize = 80;
const CINEMA_HEIGHT: usize = 50;

#[test]
fn cinema_profiles_reach_the_facade() {
    let planes: [Vec<u8>; 3] = std::array::from_fn(|c| {
        (0..CINEMA_WIDTH * CINEMA_HEIGHT)
            .flat_map(|at| ((at * 37 + c * 501) as u16 & 0xfff).to_le_bytes())
            .collect()
    });
    let given = planes
        .each_ref()
        .map(|plane| component(plane, 2 * CINEMA_WIDTH, 12));
    let raw = image(CINEMA_WIDTH as u32, CINEMA_HEIGHT as u32, &given);
    let expected = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(12, false, plane, 2 * CINEMA_WIDTH));
    let expected = GeneralEncodeImage::new(CINEMA_WIDTH as u32, CINEMA_HEIGHT as u32, &expected);

    let mut exponents = [(8, 8); 33];
    exponents[0] = (7, 7);
    let precincts = exponents.map(|(width_exponent, height_exponent)| EmuellaJ2kPrecinctV0 {
        width_exponent,
        height_exponent,
    });
    // Precincts of levels that no component has are given, and not used.
    let coding = EmuellaJ2kEncodeCodingV0 {
        decomposition_levels: 2,
        code_block_width_exponent: 5,
        code_block_height_exponent: 5,
        precincts: precincts.as_ptr(),
        precinct_count: 33,
        ..coding()
    };
    let base = EmuellaJ2kEncodeOptionsV0 {
        coding: &coding,
        progression: EMUELLA_J2K_PROGRESSION_CPRL,
        tile_parts: EMUELLA_J2K_TILE_PARTS_BY_COMPONENT,
        ..options()
    };
    let facade_base = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(5, 5)
        .with_precinct_exponents(exponents)
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent);
    let volume = EmuellaJ2kEncodeVolumeV0 {
        progression: EMUELLA_J2K_PROGRESSION_CPRL,
        first_resolution: 0,
        end_resolution: 2,
        reserved_byte: 0,
        first_component: 0,
        end_component: 3,
        end_layer: 1,
        reserved_short: 0,
    };
    let volumes = [
        volume,
        EmuellaJ2kEncodeVolumeV0 {
            first_resolution: 2,
            end_resolution: 3,
            ..volume
        },
    ];
    let facade_volumes = [(0, 2), (2, 3)].map(|(first, end)| {
        GeneralEncodeVolume::new(ProgressionOrder::Cprl)
            .with_resolutions(first, end)
            .with_components(0, 3)
            .with_end_layer(1)
    });
    let rate = GeneralEncodeFrameRate::new;
    for (profile, frames, seconds, facade_profile, encodes) in [
        (0, 0, 0, GeneralEncodeProfile::Unrestricted, true),
        (1, 24, 1, GeneralEncodeProfile::Cinema2k(rate(24, 1)), true),
        (
            1,
            60_000,
            1001,
            GeneralEncodeProfile::Cinema2k(rate(60_000, 1001)),
            true,
        ),
        (1, 61, 1, GeneralEncodeProfile::Cinema2k(rate(61, 1)), false),
        (1, 0, 0, GeneralEncodeProfile::Cinema2k(rate(0, 0)), false),
        (2, 24, 1, GeneralEncodeProfile::Cinema4k(rate(24, 1)), true),
        (2, 31, 1, GeneralEncodeProfile::Cinema4k(rate(31, 1)), false),
    ] {
        let raw_options = EmuellaJ2kEncodeOptionsV0 {
            profile,
            frame_rate_frames: frames,
            frame_rate_seconds: seconds,
            ..base
        };
        let is_4k = profile == EMUELLA_J2K_PROFILE_CINEMA_4K;
        let raw_markers = EmuellaJ2kEncodeMarkersV0 {
            tile_part_lengths: 1,
            progression_volumes: volumes.as_ptr(),
            progression_volume_count: if is_4k { 2 } else { 0 },
            ..markers()
        };
        let mut facade_markers = GeneralEncodeMarkers::default().with_tile_part_lengths(true);
        if is_4k {
            facade_markers = facade_markers.with_progression_volumes(&facade_volumes);
        }
        let request = Request {
            options: Some(&raw_options),
            markers: Some(&raw_markers),
            ..Request::new(&raw)
        };
        let actual = request.encode();
        let context = format!("{facade_profile:?}: {:?}", actual.as_ref().err());
        assert_eq!(actual.is_ok(), encodes, "{context}");
        assert_eq!(request.requirements().is_ok(), encodes, "{context}");
        if let Ok(bytes) = &actual {
            // The capabilities field of SIZ (A.5.1).
            assert_eq!(bytes[6..8], [0, [0, 3, 4][usize::from(profile)]]);
        }
        same(
            actual,
            encode_general_with(
                &expected,
                &facade_base.with_profile(facade_profile),
                &facade_markers,
                &GeneralEncodeControl::default(),
            ),
        );
    }
    for (raw_options, text) in [
        (EmuellaJ2kEncodeOptionsV0 { profile: 3, ..base }, "profile"),
        (
            EmuellaJ2kEncodeOptionsV0 {
                frame_rate_frames: 24,
                ..base
            },
            "without a cinema profile",
        ),
        (
            EmuellaJ2kEncodeOptionsV0 {
                frame_rate_seconds: 1,
                ..base
            },
            "without a cinema profile",
        ),
        (
            EmuellaJ2kEncodeOptionsV0 {
                profile_reserved_bytes: [0, 0, 0, 0, 0, 0, 1],
                ..base
            },
            "options reserved",
        ),
    ] {
        Request {
            options: Some(&raw_options),
            ..Request::new(&raw)
        }
        .is_invalid(text);
    }
}

#[test]
fn regions_of_interest_reach_the_facade() {
    let planes = planes::<2>();
    let plain = c_components(&planes);
    let stride = WIDTH as usize + 3;
    // The last row of a mask needs no bytes after its samples.
    let mask: Vec<u8> = (0..stride * HEIGHT as usize - 3)
        .map(|at| u8::from(at % 7 == 0) * 0x80)
        .collect();
    let rectangle = EmuellaJ2kEncodeComponentV0 {
        region: EMUELLA_J2K_REGION_RECTANGLE,
        region_x: 3,
        region_y: 4,
        region_width: 9,
        region_height: 5,
        ..plain[1]
    };
    let masked = EmuellaJ2kEncodeComponentV0 {
        region: EMUELLA_J2K_REGION_MASK,
        region_mask: mask.as_ptr(),
        region_mask_bytes: mask.len(),
        region_mask_stride_bytes: stride,
        ..plain[1]
    };
    let facade_rectangle = GeneralEncodeRegion::Rectangle {
        x: 3,
        y: 4,
        width: 9,
        height: 5,
    };
    let facade_mask = |samples, stride_bytes| GeneralEncodeRegion::Mask {
        samples,
        stride_bytes,
    };
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(
        Request::new(&image(WIDTH, HEIGHT, &plain))
            .encode()
            .unwrap(),
    );
    for (raw, region, encodes) in [
        (rectangle, facade_rectangle, true),
        (masked, facade_mask(&mask, stride), true),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_width: WIDTH,
                ..rectangle
            },
            GeneralEncodeRegion::Rectangle {
                x: 3,
                y: 4,
                width: WIDTH,
                height: 5,
            },
            false,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask_bytes: mask.len() - 1,
                ..masked
            },
            facade_mask(&mask[1..], stride),
            false,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask_stride_bytes: WIDTH as usize - 1,
                ..masked
            },
            facade_mask(&mask, WIDTH as usize - 1),
            false,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask_stride_bytes: usize::MAX,
                ..masked
            },
            facade_mask(&mask, usize::MAX),
            false,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask: ptr::null(),
                region_mask_bytes: 0,
                ..masked
            },
            facade_mask(&[], stride),
            false,
        ),
    ] {
        let given = [plain[0], raw];
        let actual = Request::new(&image(WIDTH, HEIGHT, &given)).encode();
        let mut expected = components(&planes);
        expected[1] = expected[1].with_region(region);
        assert_eq!(actual.is_ok(), encodes, "{region:?}: {actual:?}");
        if let Ok(bytes) = &actual {
            assert!(seen.insert(bytes.clone()), "{region:?}");
        }
        same(
            actual,
            encode_general_with(
                &GeneralEncodeImage::new(WIDTH, HEIGHT, &expected),
                &GeneralEncodeOptions::default(),
                &GeneralEncodeMarkers::default(),
                &GeneralEncodeControl::default(),
            ),
        );
    }
    // Requirements take the region, and no samples but its own.
    let bare = EmuellaJ2kEncodeComponentV0 {
        samples: ptr::null(),
        sample_bytes: 0,
        ..masked
    };
    let needs = Request::new(&image(WIDTH, HEIGHT, &[bare]))
        .requirements()
        .unwrap();
    let expected = [components(&planes)[1].with_region(facade_mask(&mask, stride))];
    let facade = general_encode_requirements(
        &GeneralEncodeImage::new(WIDTH, HEIGHT, &expected),
        &GeneralEncodeOptions::default(),
        &GeneralEncodeMarkers::default(),
    )
    .unwrap();
    assert_eq!(
        (needs.code_blocks, needs.working_bytes),
        (facade.code_blocks, facade.working_bytes)
    );
    let outside = EmuellaJ2kEncodeComponentV0 {
        region_x: WIDTH,
        ..rectangle
    };
    Request::new(&image(WIDTH, HEIGHT, &[outside]))
        .requirements()
        .err()
        .unwrap();

    let unused = "region fields that its kind does not use";
    for (raw, text) in [
        (
            EmuellaJ2kEncodeComponentV0 {
                region: 3,
                ..plain[1]
            },
            "region",
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_reserved_bytes: [1, 0, 0, 0, 0, 0, 0],
                ..plain[1]
            },
            "component reserved",
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_height: 1,
                ..plain[1]
            },
            unused,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask_stride_bytes: 1,
                ..plain[1]
            },
            unused,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask: mask.as_ptr(),
                ..rectangle
            },
            unused,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_x: 1,
                ..masked
            },
            unused,
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask: ptr::null(),
                ..masked
            },
            "region_mask",
        ),
        (
            EmuellaJ2kEncodeComponentV0 {
                region_mask_bytes: usize::MAX,
                ..masked
            },
            "region_mask",
        ),
    ] {
        Request::new(&image(WIDTH, HEIGHT, &[plain[0], raw])).is_invalid(text);
    }
}

/// A caller of the first version, whose structures end sooner. The storage
/// after each is of another structure, so what is read of it shows.
#[test]
fn structures_of_the_first_version_have_none_of_what_was_added() {
    let planes = planes::<3>();
    let given = c_components(&planes);
    let whole = image(WIDTH, HEIGHT, &given);
    let tiled = EmuellaJ2kEncodeOptionsV0 {
        tile_width: 11,
        tile_height: 9,
        ..options()
    };
    let expected = Request {
        options: Some(&tiled),
        ..Request::new(&whole)
    }
    .encode()
    .unwrap();

    let first_component = size_of::<EncodeComponentFirst>();
    let first_options = size_of::<EncodeOptionsFirst>();
    assert_eq!((first_component, first_options), (80, 48));
    #[repr(C)]
    struct Cut<T> {
        first: T,
        after: [u64; 6],
    }
    let cut = |raw: EmuellaJ2kEncodeComponentV0| {
        let raw = EmuellaJ2kEncodeComponentV0 {
            struct_size: first_component,
            ..raw
        };
        // SAFETY: The value is initialised, and longer than its first version.
        unsafe { ptr::from_ref(&raw).cast::<EncodeComponentFirst>().read() }
    };
    let old = Cut {
        first: [cut(given[0]), cut(given[1]), cut(given[2])],
        after: [u64::MAX; 6],
    };
    let short = EmuellaJ2kEncodeOptionsV0 {
        struct_size: first_options,
        ..tiled
    };
    let short = Cut {
        // SAFETY: The value is initialised, and longer than its first version.
        first: unsafe { ptr::from_ref(&short).cast::<EncodeOptionsFirst>().read() },
        after: [u64::MAX; 6],
    };
    let first_markers = size_of::<EncodeMarkersFirst>();
    assert_eq!(first_markers, 72);
    let named = EmuellaJ2kEncodeMarkersV0 {
        struct_size: first_markers,
        ..markers()
    };
    let named = Cut {
        // SAFETY: The value is initialised, and longer than its first version.
        first: unsafe { ptr::from_ref(&named).cast::<EncodeMarkersFirst>().read() },
        after: [u64::MAX; 6],
    };
    let image_of_old = EmuellaJ2kEncodeImageV0 {
        components: old.first.as_ptr().cast(),
        ..whole
    };
    let mut encoded = ptr::null_mut();
    let mut error = ptr::null_mut();
    // SAFETY: Each structure is as long as its size says, and the arrays that
    // they name are live.
    let status = unsafe {
        emuella_j2k_encode(
            &image_of_old,
            ptr::from_ref(&short).cast(),
            ptr::from_ref(&named).cast(),
            ptr::null(),
            ptr::null(),
            &mut encoded,
            &mut error,
        )
    };
    assert_eq!(take(status, encoded, error).unwrap(), expected);
    for after in [old.after, short.after, named.after] {
        assert_eq!(after, [u64::MAX; 6]);
    }

    // A file description of the first version has no code points.
    let first_file = size_of::<FileOptionsFirst>();
    assert_eq!(first_file, 112);
    let srgb = file(EMUELLA_J2K_FORMAT_JP2, EMUELLA_J2K_FILE_COLOR_SRGB);
    let expected = wrap(&expected, Some(&srgb)).unwrap();
    let old = EmuellaJ2kFileOptionsV0 {
        struct_size: first_file,
        primaries: 1,
        full_range: 9,
        ..srgb
    };
    let encoded = Request {
        options: Some(&tiled),
        file: Some(&old),
        ..Request::new(&whole)
    };
    assert_eq!(encoded.encode().unwrap(), expected);

    // No header declares a size between two versions, or one below the first.
    for struct_size in [first_options - 8, first_options + 8, 64 - 1] {
        let between = EmuellaJ2kEncodeOptionsV0 {
            struct_size,
            ..tiled
        };
        Request {
            options: Some(&between),
            ..Request::new(&whole)
        }
        .is_invalid("options: ");
    }
    for struct_size in [first_markers - 8, first_markers + 4] {
        let between = EmuellaJ2kEncodeMarkersV0 {
            struct_size,
            ..markers()
        };
        Request {
            markers: Some(&between),
            ..Request::new(&whole)
        }
        .is_invalid("markers: ");
    }
    for struct_size in [first_component - 8, first_component + 8, 120] {
        let between = [EmuellaJ2kEncodeComponentV0 {
            struct_size,
            ..given[0]
        }];
        Request::new(&image(WIDTH, HEIGHT, &between)).is_invalid("component: ");
    }
}

fn step_for(size: f64, bits: u8, levels: u8) -> Result<(u8, u16), EmuellaJ2kStatus> {
    let mut step = EmuellaJ2kEncodeStepV0 {
        exponent: 9,
        reserved_byte: 9,
        mantissa: 9,
    };
    // SAFETY: The output is local storage, and no error is asked for.
    let status = unsafe {
        emuella_j2k_encode_step_derived_for_size(size, bits, levels, &mut step, ptr::null_mut())
    };
    assert_eq!(step.reserved_byte, 0);
    if status == EMUELLA_J2K_STATUS_OK {
        return Ok((step.exponent, step.mantissa));
    }
    assert_eq!((step.exponent, step.mantissa), (0, 0));
    Err(status)
}

/// The step of a size is the facade's, and its codestream is.
#[test]
fn a_step_is_given_by_its_size() {
    assert_eq!(step_for(0.5, 8, 5), Ok((13, 0)));
    for size in [
        0.0,
        -1.0,
        1e-9,
        0.01,
        0.1,
        1.0,
        1.3,
        77.0,
        1e9,
        f64::NAN,
        f64::INFINITY,
    ] {
        for bits in [1, 8, 16, 27, u8::MAX] {
            for levels in [0, 1, 5, 32, u8::MAX] {
                let expected = GeneralEncodeStep::derived_for_size(size, bits, levels)
                    .map(|step| (step.exponent(), step.mantissa()))
                    .map_err(|_| EMUELLA_J2K_STATUS_INVALID_ARGUMENT);
                assert_eq!(
                    step_for(size, bits, levels),
                    expected,
                    "{size} {bits} {levels}"
                );
            }
        }
    }
    // SAFETY: A null output is refused before anything is written.
    let status = unsafe {
        emuella_j2k_encode_step_derived_for_size(0.5, 8, 5, ptr::null_mut(), ptr::null_mut())
    };
    assert_eq!(status, EMUELLA_J2K_STATUS_INVALID_ARGUMENT);

    let (exponent, mantissa) = step_for(0.3, 8, 5).unwrap();
    let step = EmuellaJ2kEncodeStepV0 {
        exponent,
        reserved_byte: 0,
        mantissa,
    };
    let planes = planes::<1>();
    let raw = [EmuellaJ2kEncodeComponentV0 {
        quantization: EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED,
        steps: &step,
        step_count: 1,
        ..c_components(&planes)[0]
    }];
    let step = GeneralEncodeStep::derived_for_size(0.3, 8, 5).unwrap();
    let component =
        components(&planes)[0].with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
    equal(
        Request::new(&image(WIDTH, HEIGHT, &raw)).encode(),
        encode_general_with(
            &GeneralEncodeImage::new(WIDTH, HEIGHT, &[component]),
            &GeneralEncodeOptions::default(),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
        ),
    );
}
