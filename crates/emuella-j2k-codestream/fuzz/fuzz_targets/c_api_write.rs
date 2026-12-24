#![no_main]

use libfuzzer_sys::fuzz_target;
use std::ptr::null;

#[path = "support/c_api.rs"]
#[allow(dead_code)]
mod c_api;
#[path = "support/c_jpx.rs"]
#[allow(dead_code)]
mod c_jpx;
#[path = "support/c_mj2.rs"]
#[allow(dead_code)]
mod c_mj2;
#[path = "support/c_part2.rs"]
mod c_part2;

use c_api::*;

/// What the first bytes of the input are for; the rest are a file to write
/// again or samples.
const DRAWN: usize = 64;
/// The least first byte of an input that encodes with Part 2.
const PART_2: u8 = 192;

// The encoders and file writers of the C interface, given descriptions that
// are right, nearly right or not at all, over storage of the size that they
// state, a writer that may fail and a cancellation. What is written is read
// again.
fuzz_target!(|data: &[u8]| {
    let Some((drawn, rest)) = data.split_at_checked(DRAWN) else {
        return;
    };
    let mut choices = Choices(drawn);
    let operation = choices.byte();
    let choices = &mut choices;
    if operation >= PART_2 {
        let Some((drawn, rest)) = rest.split_at_checked(c_part2::DRAWN) else {
            return;
        };
        return encode(rest, choices, Some(drawn));
    }
    match operation % 4 {
        0 | 1 => encode(rest, choices, None),
        2 => c_jpx::write_again(&Source::new(rest), choices),
        _ => c_mj2::write_again(&Source::new(rest), choices, |choices, with| {
            described(rest, choices, |image, options, markers, _| {
                with(image, options, markers);
            });
        }),
    }
});

/// The number of samples that a side of `length` from `origin` has at every
/// `step` of the grid.
fn samples(origin: u32, length: u32, step: u8) -> usize {
    let step = u32::from(step.max(1));
    ((origin + length).div_ceil(step) - origin.div_ceil(step)) as usize
}

type Used<'a> = dyn Fn(
        &EmuellaJ2kEncodeImageV0,
        &EmuellaJ2kEncodeOptionsV0,
        &EmuellaJ2kEncodeMarkersV0,
        &Described<'_>,
    ) + 'a;

/// What decides whether a picture comes back as it was.
struct Described<'a> {
    planes: &'a [Vec<u8>],
    lossless: bool,
}

/// Describes a picture and how to encode it, and gives that to `used`.
fn described(
    noise: &[u8],
    choices: &mut Choices<'_>,
    used: impl Fn(
        &EmuellaJ2kEncodeImageV0,
        &EmuellaJ2kEncodeOptionsV0,
        &EmuellaJ2kEncodeMarkersV0,
        &Described<'_>,
    ),
) {
    let used: &Used<'_> = &used;
    let mut image = EmuellaJ2kEncodeImageV0::stated();
    image.width = 1 + u32::from(choices.below(48));
    image.height = 1 + u32::from(choices.below(48));
    if choices.once_in(4) {
        image.x_origin = choices.below(9).into();
        image.y_origin = choices.below(9).into();
    }
    let count = 1 + usize::from(choices.below(4));
    let same = !choices.once_in(4);
    let (bits, is_signed) = (1 + choices.byte() % 27, u8::from(choices.once_in(4)));

    let precincts = [(); 3].map(|()| EmuellaJ2kPrecinctV0 {
        width_exponent: 3 + choices.below(13),
        height_exponent: 3 + choices.below(13),
    });
    let mut coding = EmuellaJ2kEncodeCodingV0::stated();
    coding.decomposition_levels = choices.below(6);
    coding.code_block_width_exponent = 2 + choices.below(5);
    coding.code_block_height_exponent = 2 + choices.below(5);
    coding.block_coder = choices.below(6) % 4;
    if coding.block_coder == EMUELLA_J2K_BLOCK_CODER_CLASSIC {
        coding.code_block_style = choices.byte() % 65;
    } else {
        coding.ht_passes = choices.below(16) % 3;
    }
    if choices.once_in(4) {
        coding.precincts = precincts.as_ptr();
        coding.precinct_count = choices.below(4).into();
    }
    let mut own = coding;
    own.decomposition_levels = choices.below(4);

    let step = EmuellaJ2kEncodeStepV0 {
        exponent: 8 + choices.below(12),
        reserved_byte: 0,
        mantissa: u16::from(choices.byte()) << 3,
    };
    let steps = [step; 3 * 5 + 1];
    let mut planes: Vec<Vec<u8>> = Vec::new();
    let mut masks: Vec<Vec<u8>> = Vec::new();
    let mut components = Vec::new();
    let mut noise = noise.iter().copied().chain([1]).cycle();
    let mut lossless = true;
    let single = choices.once_in(3);
    for index in 0..count {
        let mut one = EmuellaJ2kEncodeComponentV0::stated();
        one.bits_per_sample = if same || index == 0 {
            bits
        } else {
            1 + choices.byte() % 28
        };
        one.is_signed = is_signed;
        one.big_endian = u8::from(choices.once_in(4));
        if !same && index > 0 {
            one.horizontal_separation = choices.below(4);
            one.vertical_separation = choices.below(4);
        }
        let size = usize::from(one.bits_per_sample).div_ceil(8);
        let columns = samples(image.x_origin, image.width, one.horizontal_separation);
        let rows = samples(image.y_origin, image.height, one.vertical_separation);
        let step = if single {
            0
        } else {
            size + usize::from(choices.below(3))
        };
        let row = columns.saturating_sub(1) * step.max(size) + size;
        one.step_bytes = step;
        one.stride_bytes = row + usize::from(choices.below(4));
        let length = rows.saturating_sub(1) * one.stride_bytes + row;
        let mut plane = vec![0; length];
        // The bits above the precision repeat the sign or are zeros.
        let unused = 32 - u32::from(one.bits_per_sample.min(27));
        for y in 0..rows {
            for x in 0..columns {
                let drawn = [(); 4].map(|()| noise.next().unwrap_or(0));
                let mut sample = u32::from_be_bytes(drawn) << unused;
                sample = if is_signed == 1 {
                    ((sample as i32) >> unused) as u32
                } else {
                    sample >> unused
                };
                if choices.once_in(255) {
                    sample = !sample;
                }
                let mut bytes = sample.to_le_bytes();
                if one.big_endian == 1 {
                    bytes[..size].reverse();
                }
                let at = y * one.stride_bytes + x * step.max(size);
                plane[at..at + size].copy_from_slice(&bytes[..size]);
            }
        }
        one.sample_bytes = plane.len();
        planes.push(plane);
        one.quantization = if single { choices.below(6) % 4 } else { 0 };
        if one.quantization > 0 {
            one.steps = steps.as_ptr();
            one.step_count = match one.quantization {
                EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED => 1,
                _ => 3 * u32::from(coding.decomposition_levels) + 1,
            };
            lossless = false;
        }
        one.has_guard_bits = u8::from(choices.once_in(4));
        one.guard_bits = if one.has_guard_bits == 1 {
            1 + choices.below(8)
        } else {
            0
        };
        match choices.below(8) {
            6 => {
                one.region = EMUELLA_J2K_REGION_RECTANGLE;
                one.region_x = choices.below(columns.max(1) as u8).into();
                one.region_y = choices.below(rows.max(1) as u8).into();
                one.region_width = choices.below(columns as u8 + 1).into();
                one.region_height = choices.below(rows as u8 + 1).into();
            }
            7 => {
                let stride = columns + usize::from(choices.below(2));
                masks.push(
                    (0..(stride * rows).max(1))
                        .map(|at| (at % 5 == 0).into())
                        .collect(),
                );
                let mask = masks.last().expect("the mask");
                one.region = EMUELLA_J2K_REGION_MASK;
                one.region_mask = mask.as_ptr();
                one.region_mask_bytes = mask.len();
                one.region_mask_stride_bytes = stride;
            }
            _ => {}
        }
        if !same && choices.once_in(2) {
            // It lives as long as the coding of the options.
            one.coding = &own;
        }
        components.push(one);
    }
    for (one, plane) in components.iter_mut().zip(&planes) {
        one.samples = plane.as_ptr();
    }
    if choices.once_in(16) {
        // Less storage than the picture needs, and the size that it has.
        let one = &mut components[0];
        match choices.below(4) {
            0 => one.sample_bytes = one.sample_bytes.saturating_sub(1),
            1 => one.stride_bytes = choices.byte().into(),
            2 => one.step_bytes = choices.byte().into(),
            _ => one.struct_size -= 8,
        }
        lossless = false;
    }
    image.components = components.as_ptr();
    image.component_count = count as u32;

    let mut options = EmuellaJ2kEncodeOptionsV0::stated();
    options.coding = &coding;
    if choices.once_in(3) {
        options.tile_width = 16 + u32::from(choices.byte());
        options.tile_height = 16 + u32::from(choices.byte());
        options.tile_x_origin = choices.below(3).into();
        options.tile_y_origin = choices.below(3).into();
    }
    options.progression = choices.byte() % 6 % 5;
    options.component_transform = u8::from(choices.once_in(3));
    options.tile_parts = choices.below(8) % 4;
    if choices.once_in(32) {
        options.profile = choices.below(4);
        options.frame_rate_frames = 24;
        options.frame_rate_seconds = choices.below(2).into();
    }

    let mut markers = EmuellaJ2kEncodeMarkersV0::stated();
    let values = [(); 3].map(|()| u64::from(choices.byte()) << choices.below(10));
    markers.layers = choices.below(10) % 6;
    if markers.layers != EMUELLA_J2K_LAYERS_ONE {
        markers.layer_values = values.as_ptr();
        markers.layer_count = choices.below(4).into();
        lossless = false;
    }
    let flags = choices.byte();
    markers.start_of_packet = flags & 1;
    markers.end_of_packet_header = flags >> 1 & 1;
    markers.tile_part_lengths = flags >> 2 & 1;
    markers.packet_lengths = flags >> 3 & 1;
    markers.packet_headers = choices.below(8) % 4;
    let comment = EmuellaJ2kEncodeCommentV0 {
        data: planes[0].as_ptr(),
        data_bytes: planes[0].len().min(choices.byte().into()),
        kind: choices.below(8) % 3,
        reserved_bytes: [0; 7],
    };
    markers.comments = &comment;
    markers.comment_count = u32::from(choices.once_in(4));
    let volumes = [(); 2].map(|()| EmuellaJ2kEncodeVolumeV0 {
        progression: choices.byte() % 5,
        first_resolution: choices.below(3) % 2,
        end_resolution: choices.below(8),
        reserved_byte: 0,
        first_component: 0,
        end_component: choices.below(6).into(),
        end_layer: choices.below(4).into(),
        reserved_short: 0,
    });
    let tile = EmuellaJ2kEncodeTileProgressionV0 {
        volumes: volumes.as_ptr(),
        volume_count: 2,
        tile: choices.below(3).into(),
        reserved_short: 0,
    };
    if choices.once_in(8) {
        markers.progression_volumes = volumes.as_ptr();
        markers.progression_volume_count = choices.below(3).into();
        markers.tile_progressions = &tile;
        markers.tile_progression_count = choices.below(2).into();
    }
    let planes = &planes;
    used(&image, &options, &markers, &Described { planes, lossless });
}

/// Encodes a picture to a codestream or a file, and decodes it. The bytes of
/// `extensions` choose what it uses of Part 2.
fn encode(noise: &[u8], choices: &mut Choices<'_>, extensions: Option<&[u8]>) {
    let mut control = EmuellaJ2kEncodeControlV0::stated();
    control.max_threads = choices.below(4).into();
    if choices.once_in(8) {
        control.max_output_bytes = u64::from(choices.byte()) << 4;
    }
    let mut file = EmuellaJ2kFileOptionsV0::stated();
    let kind = choices.below(4);
    file.format = choices.below(8) % 4;
    file.color = choices.below(12) % 7;
    if kind == 3 {
        file.icc_profile = noise.as_ptr();
        file.icc_profile_bytes = noise.len();
    }
    let point = |at: usize| noise.get(at).copied().unwrap_or(1);
    if file.color == EMUELLA_J2K_FILE_COLOR_PARAMETERIZED {
        file.primaries = (point(0) % 24).into();
        file.transfer = (point(1) % 20).into();
        file.matrix = (point(2) % 16).into();
        file.full_range = point(3) % 2;
    } else if point(0) == u8::MAX {
        file.primaries = 1;
    }
    file.has_display_resolution = choices.below(8) % 3;
    file.display.vertical_numerator = choices.byte().into();
    file.display.vertical_denominator = 1;
    file.display.horizontal_numerator = 1;
    file.display.horizontal_denominator = choices.byte().into();
    file.display.horizontal_exponent = choices.byte() as i8;
    let channels = [0, 1, 2, 3].map(|channel| EmuellaJ2kFileChannelDefinitionV0 {
        channel,
        kind: if channel == 3 { 1 } else { 0 },
        association: if channel == 3 { 0 } else { channel + 1 },
    });
    if choices.once_in(4) {
        file.channels = channels.as_ptr();
        file.channel_count = choices.below(5).into();
    }
    let metadata = EmuellaJ2kFileMetadataV0 {
        data: noise.as_ptr(),
        data_bytes: noise.len().min(64),
        ids: noise.as_ptr(),
        id_count: (noise.len() / 16).min(2) as u32,
        kind: choices.below(8) % 5,
        reserved_bytes: [0; 3],
    };
    file.metadata = &metadata;
    file.metadata_count = u32::from(choices.once_in(3));
    let columns = [EmuellaJ2kSampleFormatV0 {
        bits_per_sample: 1 + choices.below(12),
        is_signed: 0,
    }; 3];
    let values: Vec<i64> = noise
        .iter()
        .take(48)
        .map(|byte| i64::from(byte >> 4))
        .collect();
    let sources = [0, 1, 2].map(|column| EmuellaJ2kFileChannelSourceV0 {
        component: 0,
        column,
        kind: EMUELLA_J2K_CHANNEL_SOURCE_PALETTE,
        reserved_byte: 0,
    });
    let mut palette = EmuellaJ2kFilePaletteV0::stated();
    palette.columns = columns.as_ptr();
    palette.column_count = 3;
    palette.values = values.as_ptr();
    palette.value_count = (values.len() / 3 * 3) as u32;
    palette.channels = sources.as_ptr();
    palette.channel_count = 3;
    if choices.once_in(8) {
        file.palette = &palette;
    }

    let cancel = cancellation();
    let stopped = choices.once_in(16);
    let mode = choices.byte();
    let compare = |image: &EmuellaJ2kEncodeImageV0,
                   options: &EmuellaJ2kEncodeOptionsV0,
                   markers: &EmuellaJ2kEncodeMarkersV0,
                   picture: &Described<'_>| {
        let run =
            |file: *const EmuellaJ2kFileOptionsV0, threads, cancel: *const EmuellaJ2kCancel| {
                let mut control = control;
                control.max_threads = threads;
                // SAFETY: Here and below, every structure and what it names live
                // until the call returns.
                publish(emuella_j2k_encoded_destroy, |output, error| unsafe {
                    if cancel.is_null() {
                        emuella_j2k_encode(image, options, markers, &control, file, output, error)
                    } else {
                        emuella_j2k_encode_cancellable(
                            image, options, markers, &control, file, cancel, output, error,
                        )
                    }
                })
            };
        let choices = &mut Choices(&[]);
        let raw = run(null(), control.max_threads, null()).map(|one| encoded_bytes(&one, choices));
        let again = run(null(), 1 + control.max_threads % 3, cancel.get());
        let again = again.map(|one| encoded_bytes(&one, choices));
        assert!(raw == again, "threads or a handle changed the result");
        if stopped {
            // SAFETY: The handle is live.
            assert_eq!(unsafe { emuella_j2k_cancel_request(cancel.get()) }, 0);
            let status = run(null(), 1, cancel.get())
                .err()
                .map(|failure| failure.status);
            let expected = raw.as_ref().err().map(|failure| failure.status);
            assert!(status == Some(EMUELLA_J2K_STATUS_CANCELLED) || status == expected);
            assert!(status.is_some());
            // SAFETY: As above.
            assert_eq!(unsafe { emuella_j2k_cancel_reset(cancel.get()) }, 0);
        }
        let mut required: EmuellaJ2kEncodeRequirementsV0 = blank();
        let accepted = call(|error| unsafe {
            emuella_j2k_encode_requirements(image, options, markers, &mut required, error)
        });
        assert!(accepted.is_ok() || raw.is_err());
        let Ok(raw) = raw else {
            return;
        };
        decoded(&raw, image, picture);

        // A file with the codestream in it, by both ways to make one.
        let whole = run(&file, 1, null()).map(|one| encoded_bytes(&one, choices));
        let wrapped = publish(emuella_j2k_encoded_destroy, |output, error| unsafe {
            emuella_j2k_wrap_codestream(raw.as_ptr(), raw.len(), &file, output, error)
        })
        .map(|one| encoded_bytes(&one, choices));
        match (&whole, &wrapped) {
            (Ok(whole), Ok(wrapped)) => assert!(whole == wrapped),
            // The file alone may be beyond the limit on the output.
            (Err(failure), Ok(_)) => assert_eq!(failure.status, EMUELLA_J2K_STATUS_RESOURCE_LIMIT),
            (Ok(_), Err(failure)) => panic!("{failure:?}"),
            _ => {}
        }
        let Ok(wrapped) = wrapped else {
            return;
        };
        let source = Source::new(&wrapped);
        let decoder = publish(
            emuella_j2k_container_decoder_destroy,
            |output, error| unsafe {
                emuella_j2k_container_decoder_create(&source.stated(), null(), output, error)
            },
        );
        decoder.expect("a file that was written");
        if mode < 32 && raw.len() > 2 {
            let short = usize::from(mode) * (raw.len() - 1) / 32;
            // An exact copy, so that a read beyond it is seen.
            let short: Box<[u8]> = raw[..short].into();
            let outcome = publish(emuella_j2k_encoded_destroy, |output, error| unsafe {
                emuella_j2k_wrap_codestream(short.as_ptr(), short.len(), &file, output, error)
            });
            assert!(outcome.is_err(), "a codestream cut to {}", short.len());
        }
    };
    described(noise, choices, |image, options, markers, picture| {
        let Some(drawn) = extensions else {
            return compare(image, options, markers, picture);
        };
        c_part2::extended(
            image,
            options,
            &mut Choices(drawn),
            |image, part2, exact| {
                let mut markers = *markers;
                markers.part2 = part2;
                let picture = Described {
                    planes: picture.planes,
                    lossless: picture.lossless && exact,
                };
                compare(image, options, &markers, &picture);
            },
        );
    });
}

/// Every codestream decodes to the picture's shape, and to its samples where
/// nothing was left out.
fn decoded(codestream: &[u8], image: &EmuellaJ2kEncodeImageV0, described: &Described<'_>) {
    let source = Source::new(codestream);
    let decoder = publish(
        emuella_j2k_general_decoder_destroy,
        |output, error| unsafe {
            emuella_j2k_general_decoder_create(&source.stated(), null(), output, error)
        },
    )
    .expect("a codestream that was written");
    let request = EmuellaJ2kGeneralDecodeRequestV0::stated();
    let decoded = publish(emuella_j2k_image_destroy, |output, error| unsafe {
        emuella_j2k_general_decode(decoder.get(), &request, output, error)
    });
    let decoded = picture(decoded.expect("a picture"), &mut Choices(&[]));
    assert_eq!(decoded.shapes.len(), image.component_count as usize);
    // SAFETY: The description names as many components as it counts.
    let components =
        unsafe { std::slice::from_raw_parts(image.components, image.component_count as usize) };
    let each = components.iter().zip(described.planes);
    for ((component, plane), (shape, samples)) in
        each.zip(decoded.shapes.iter().zip(&decoded.samples))
    {
        let columns = samples_of(image.x_origin, image.width, component.horizontal_separation);
        let rows = samples_of(image.y_origin, image.height, component.vertical_separation);
        assert_eq!(
            (shape.size.0 as usize, shape.size.1 as usize),
            (columns, rows)
        );
        assert_eq!(
            (shape.bits, shape.signed),
            (component.bits_per_sample, component.is_signed)
        );
        if !described.lossless {
            continue;
        }
        let size = usize::from(shape.bits).div_ceil(8);
        for (index, sample) in samples.chunks(size).enumerate() {
            let (x, y) = (index % columns, index / columns);
            let at = y * component.stride_bytes + x * component.step_bytes.max(size);
            let mut given = plane[at..at + size].to_vec();
            if component.big_endian == 1 {
                given.reverse();
            }
            assert_eq!(given, sample, "sample {x}, {y}");
        }
    }
}

use samples as samples_of;
