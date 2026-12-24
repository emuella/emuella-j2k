//! JPX files through the C interface: reading one by every function, and
//! describing it again for the writer.

use crate::c_api::*;
use std::any::Any;
use std::ptr::null;

const MOST_BOXES: u32 = 1 << 10;
const MOST_BYTES: u64 = 1 << 20;
/// How many are asked for of what a hostile file can have any number of.
const MOST: usize = 4;
const MOST_THREADS: usize = 3;
const MOST_FRAMES: usize = 6;
const MOST_OUTPUT_SAMPLES: u64 = 1 << 14;

pub type File = Handle<EmuellaJ2kJpxFile>;

/// Storage that a description names, kept until the description is used.
#[derive(Default)]
pub struct Kept(Vec<Box<dyn Any>>);

impl Kept {
    /// The first of `entries`, whose place does not change here.
    pub fn keep<T: 'static>(&mut self, entries: Vec<T>) -> *const T {
        let entries: Box<[T]> = entries.into();
        let first = entries.as_ptr();
        self.0.push(Box::new(entries));
        first
    }
}

/// Opens a file, and requires that it says the same of itself twice.
pub fn open(source: &Source, choices: &mut Choices<'_>) -> Option<(File, EmuellaJ2kJpxFileInfoV0)> {
    let mut options = EmuellaJ2kJpxFileOptionsV0::stated();
    options.max_file_bytes = 1 << 26;
    options.max_boxes = MOST_BOXES;
    options.max_bytes = MOST_BYTES;
    match choices.below(16) {
        1 => options.max_boxes = choices.byte().into(),
        2 => options.max_bytes = choices.byte().into(),
        3 => options.max_file_bytes = u64::from(choices.byte()) << 4,
        _ => {}
    }
    let (stated, mut info) = (source.stated(), blank::<EmuellaJ2kJpxFileInfoV0>());
    // SAFETY: Here and below, each input lives until its call returns, and each
    // output has the type and the number of entries that are written.
    let file = publish(emuella_j2k_jpx_file_destroy, |output, error| unsafe {
        emuella_j2k_jpx_file_create_positioned(&stated, &options, output, &mut info, error)
    });
    let file = file.ok()?;
    let mut again: EmuellaJ2kJpxFileInfoV0 = blank();
    call(|error| unsafe { emuella_j2k_jpx_file_info(file.get(), &mut again, error) })
        .expect("a file that was opened");
    assert_eq!(again.metadata_count, info.metadata_count);
    assert_eq!(again.codestream_count, info.codestream_count);
    Some((file, info))
}

/// A list of a file, by the function for its range.
macro_rules! entries {
    ($function:ident($file:expr $(, $of:expr)*), $count:expr, $choices:expr) => {
        list($count, $choices, |first, count, output, error| unsafe {
            $function($file.get() $(, $of)*, first, count, output, error)
        })
    };
}

/// Bytes of a file, by the function that copies them.
macro_rules! bytes {
    ($function:ident($file:expr $(, $of:expr)*), $length:expr) => {
        copied($length, |to, size, error| unsafe {
            $function($file.get() $(, $of)*, to, size, error)
        })
        .expect("bytes of the length that was said")
    };
}

/// The first and the last of `count`.
fn ends(count: usize) -> impl Iterator<Item = usize> {
    let half = (MOST / 2).min(count);
    (0..half).chain(count.saturating_sub(MOST / 2).max(half)..count)
}

/// Reads a file, and what is in it where it is one.
pub fn walk(source: &Source, choices: &mut Choices<'_>) {
    let Some((file, info)) = open(source, choices) else {
        return;
    };
    departures(&file, &info, choices);
    let mut kept = Kept::default();
    for index in ends(info.codestream_count) {
        codestream_header(&mut kept, &file, index, choices);
        codestream(&mut kept, &file, index, choices);
    }
    for index in ends(info.layer_count) {
        layer_header(&mut kept, &file, index, choices);
    }
    presentation(&mut kept, &file, &info, choices);
    let one = entries!(
        emuella_j2k_jpx_file_data_reference(file),
        info.data_reference_count,
        choices
    );
    for index in ends(one.len()) {
        bytes!(
            emuella_j2k_jpx_file_copy_data_reference(file, index),
            one[index].data_bytes
        );
    }
    entries!(
        emuella_j2k_jpx_file_requirement(file),
        info.requirement_count,
        choices
    );
    bytes!(
        emuella_j2k_jpx_file_copy_compatible_brands(file),
        info.compatible_brand_count * 4
    );
    pictures(file, &info, choices);
}

fn departures(file: &File, info: &EmuellaJ2kJpxFileInfoV0, choices: &mut Choices<'_>) {
    let all = entries!(
        emuella_j2k_jpx_file_departure(file),
        info.departure_count,
        choices
    );
    for (index, one) in all.iter().enumerate().take(MOST) {
        let message = bytes!(
            emuella_j2k_jpx_file_copy_departure_message(file, index),
            one.message_bytes
        );
        assert!(std::str::from_utf8(&message).is_ok_and(|text| !text.is_empty()));
    }
}

fn options(choices: &mut Choices<'_>) -> (EmuellaJ2kJpxDecodeOptionsV0, EmuellaJ2kIccOptionsV0) {
    let mut options = EmuellaJ2kJpxDecodeOptionsV0::stated();
    options.max_output_samples = MOST_OUTPUT_SAMPLES;
    options.max_threads = choices.below(3).into();
    let mut icc = EmuellaJ2kIccOptionsV0::stated();
    icc.any_profile_intent = EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC;
    icc.black_point_compensation = choices.below(2);
    (options, icc)
}

/// The layers and the pictures of the presentation, without the file at times.
fn pictures(file: File, info: &EmuellaJ2kJpxFileInfoV0, choices: &mut Choices<'_>) {
    let (options, icc) = options(choices);
    let layer = |index| {
        publish(emuella_j2k_image_destroy, |output, error| unsafe {
            emuella_j2k_jpx_file_decode_layer(file.get(), index, &options, &icc, output, error)
        })
    };
    for index in ends(info.layer_count) {
        if let Ok(image) = layer(index) {
            picture(image, choices);
        }
    }
    refused(layer(info.layer_count));

    let mut limits = EmuellaJ2kJpxFrameOptionsV0::stated();
    limits.max_frame_instructions = 1 << 8;
    limits.max_frame_samples = 1 << 18;
    limits.max_held_samples = 1 << 16;
    let thread = |index| {
        publish(emuella_j2k_jpx_frames_destroy, |output, error| unsafe {
            let file = file.get();
            emuella_j2k_jpx_frames_create(file, index, &options, &icc, &limits, output, error)
        })
    };
    // The refusal of a file that breaks a rule comes before that of a thread.
    assert!(thread(info.presentation_thread_count + 1).is_err());
    if info.has_composition == 0 {
        assert!(thread(0).is_err());
        return;
    }
    let threads: Vec<_> = (0..=info.presentation_thread_count.min(MOST_THREADS))
        .filter_map(|index| thread(index).ok())
        .collect();
    drop(file);
    let mut size = None;
    for frames in threads {
        for _ in 0..MOST_FRAMES {
            let (mut image, mut when) = (std::ptr::null_mut(), blank::<EmuellaJ2kJpxFrameInfoV0>());
            let next = call(|error| unsafe {
                emuella_j2k_jpx_frames_next(frames.get(), &mut image, &mut when, error)
            });
            if next.is_err() || image.is_null() {
                assert!(image.is_null());
                let after = call(|error| unsafe {
                    emuella_j2k_jpx_frames_next(frames.get(), &mut image, &mut when, error)
                });
                assert!(after.is_ok() && image.is_null(), "a picture after the last");
                break;
            }
            // SAFETY: The call published this image, and nothing else has it.
            let image = publish(emuella_j2k_image_destroy, |output, error| unsafe {
                *output = image;
                *error = std::ptr::null_mut();
                EMUELLA_J2K_STATUS_OK
            });
            let shown = picture(image.expect("the image"), choices);
            assert_eq!(
                *size.get_or_insert(shown.shapes[0].size),
                shown.shapes[0].size
            );
        }
    }
}

/// A codestream of a file and how it is divided, for the writer.
fn codestream(
    kept: &mut Kept,
    file: &File,
    index: usize,
    choices: &mut Choices<'_>,
) -> Option<EmuellaJ2kJpxCodestreamSourceV0> {
    let mut info: EmuellaJ2kJpxCodestreamV0 = blank();
    call(|error| unsafe {
        emuella_j2k_jpx_file_codestream(file.get(), index, 1, &mut info, error)
    })
    .expect("a codestream");
    let fragments = entries!(
        emuella_j2k_jpx_file_fragment(file, index),
        info.fragment_count,
        choices
    );
    let encoded = publish(emuella_j2k_encoded_destroy, |output, error| unsafe {
        emuella_j2k_jpx_file_read_codestream(file.get(), index, output, error)
    });
    let bytes = encoded_bytes(&encoded.ok()?, choices);
    if info.kind == EMUELLA_J2K_JPX_CODESTREAM_CONTIGUOUS {
        assert_eq!(info.length, bytes.len() as u64);
    }
    let mut source: EmuellaJ2kJpxCodestreamSourceV0 = blank();
    source.data_bytes = bytes.len();
    source.data = kept.keep(bytes.into_vec());
    source.piece_count = fragments.len();
    source.pieces = kept.keep(fragments.iter().map(|one| one.length).collect());
    Some(source)
}

/// What a file says of a codestream, for the writer.
fn codestream_header(
    kept: &mut Kept,
    file: &File,
    index: usize,
    choices: &mut Choices<'_>,
) -> EmuellaJ2kJpxCodestreamHeaderV0 {
    let mut info: EmuellaJ2kJpxCodestreamV0 = blank();
    call(|error| unsafe {
        emuella_j2k_jpx_file_codestream(file.get(), index, 1, &mut info, error)
    })
    .expect("a codestream");
    let mut header = EmuellaJ2kJpxCodestreamHeaderV0::stated();
    if info.has_image_header != 0 && choices.once_in(2) {
        let count = info.component_count.into();
        header.component_formats = kept.keep(entries!(
            emuella_j2k_jpx_file_component_format(file, index),
            count,
            choices
        ));
        header.component_format_count = count;
        header.width = info.width;
        header.height = info.height;
        header.component_count = info.component_count;
        header.sample_format = info.sample_format;
        header.unknown_color_space = info.unknown_color_space;
        header.intellectual_property = info.intellectual_property;
        header.has_image_header = 1;
    }
    let columns = info.palette_column_count.into();
    header.palette_columns = kept.keep(entries!(
        emuella_j2k_jpx_file_palette_column(file, index),
        columns,
        choices
    ));
    header.palette_column_count = columns;
    let palette = bytes!(
        emuella_j2k_jpx_file_copy_palette(file, index),
        info.palette_bytes
    );
    header.palette_values = kept.keep(palette.into_vec());
    header.palette_bytes = info.palette_bytes;
    header.palette_entry_count = info.palette_entry_count;
    header.component_mapping = kept.keep(entries!(
        emuella_j2k_jpx_file_component_mapping(file, index),
        info.component_mapping_count,
        choices
    ));
    header.component_mapping_count = info.component_mapping_count;
    header
}

/// What a file says of a layer, for the writer.
fn layer_header(
    kept: &mut Kept,
    file: &File,
    index: usize,
    choices: &mut Choices<'_>,
) -> EmuellaJ2kJpxLayerHeaderV0 {
    let mut info: EmuellaJ2kJpxLayerV0 = blank();
    call(|error| unsafe { emuella_j2k_jpx_file_layer(file.get(), index, 1, &mut info, error) })
        .expect("a layer");
    let streams = entries!(
        emuella_j2k_jpx_file_layer_codestream(file, index),
        info.codestream_count,
        choices
    );
    assert!(!streams.is_empty());
    let mut header = EmuellaJ2kJpxLayerHeaderV0::stated();
    let colors = entries!(
        emuella_j2k_jpx_file_color(file, index),
        info.color_count,
        choices
    );
    let mut sources = Vec::new();
    for (at, color) in colors.iter().enumerate() {
        let data = bytes!(
            emuella_j2k_jpx_file_copy_color(file, index, at),
            color.data_bytes
        );
        sources.push(EmuellaJ2kJpxColorSourceV0 {
            color: kept.keep(vec![*color]),
            data: kept.keep(data.into_vec()),
        });
    }
    header.color_count = sources.len();
    header.colors = kept.keep(sources);
    header.channel_definitions = kept.keep(entries!(
        emuella_j2k_jpx_file_channel_definition(file, index),
        info.channel_definition_count,
        choices
    ));
    header.channel_definition_count = info.channel_definition_count;
    header.registration = kept.keep(entries!(
        emuella_j2k_jpx_file_registration(file, index),
        info.registration_count,
        choices
    ));
    header.registration_count = info.registration_count;
    header.pixel_formats = kept.keep(entries!(
        emuella_j2k_jpx_file_pixel_format(file, index),
        info.pixel_format_count,
        choices
    ));
    header.pixel_format_count = info.pixel_format_count;
    let key = bytes!(
        emuella_j2k_jpx_file_copy_chroma_key(file, index),
        info.chroma_key_bytes
    );
    header.chroma_key = kept.keep(key.into_vec());
    header.chroma_key_bytes = info.chroma_key_bytes;
    header.chroma_key_channels = info.chroma_key_channels;
    header.capture_resolution = info.capture_resolution;
    header.default_display_resolution = info.default_display_resolution;
    header.has_capture_resolution = info.has_capture_resolution;
    header.has_default_display_resolution = info.has_default_display_resolution;
    (header.grid_x, header.grid_y) = (info.grid_x, info.grid_y);
    header.opacity = info.opacity;
    header
}

/// The composition, extensions, metadata and vendor features of a file, for the
/// writer. What an extension's own headers say is not repeated.
fn presentation(
    kept: &mut Kept,
    file: &File,
    info: &EmuellaJ2kJpxFileInfoV0,
    choices: &mut Choices<'_>,
) -> EmuellaJ2kJpxContentsV0 {
    let mut contents = EmuellaJ2kJpxContentsV0::stated();
    let mut sets = Vec::new();
    let all = entries!(
        emuella_j2k_jpx_file_instruction_set(file),
        info.instruction_set_count,
        choices
    );
    for (index, set) in all.iter().enumerate() {
        let instructions = entries!(
            emuella_j2k_jpx_file_instruction(file, index),
            set.instruction_count,
            choices
        );
        let message = bytes!(
            emuella_j2k_jpx_file_copy_reserved_message(file, index),
            set.reserved_message_bytes
        );
        assert!(std::str::from_utf8(&message).is_ok());
        sets.push(EmuellaJ2kJpxInstructionSetSourceV0 {
            set: kept.keep(vec![*set]),
            instructions: kept.keep(instructions),
        });
    }
    if info.has_composition != 0 {
        let mut composition = EmuellaJ2kJpxCompositionV0::stated();
        let count = info.composition_instruction_set_count;
        composition.instruction_sets = kept.keep(sets[..count].to_vec());
        composition.instruction_set_count = count;
        composition.width = info.composition_width;
        composition.height = info.composition_height;
        composition.repeats = info.composition_repeats;
        composition.repeats_forever = info.composition_repeats_forever;
        contents.composition = kept.keep(vec![composition]);
    }

    let extensions = entries!(
        emuella_j2k_jpx_file_extension(file),
        info.extension_count,
        choices
    );
    let mut sources = Vec::new();
    for (index, one) in extensions.iter().enumerate() {
        let groups = entries!(
            emuella_j2k_jpx_file_group(file, index),
            one.group_count,
            choices
        );
        let parts = groups
            .iter()
            .map(|group| {
                let headers = vec![EmuellaJ2kJpxLayerHeaderV0::stated(); group.layer_header_count];
                let sets = &sets[group.first_instruction_set..][..group.instruction_set_count];
                EmuellaJ2kJpxGroupSourceV0 {
                    layer_headers: kept.keep(headers),
                    layer_header_count: group.layer_header_count,
                    instruction_sets: kept.keep(sets.to_vec()),
                    instruction_set_count: sets.len(),
                }
            })
            .collect();
        let headers = vec![EmuellaJ2kJpxCodestreamHeaderV0::stated(); one.codestream_header_count];
        let mut source = EmuellaJ2kJpxExtensionSourceV0::stated();
        source.codestream_headers = kept.keep(headers);
        source.codestream_header_count = one.codestream_header_count;
        source.groups = kept.keep(parts);
        source.group_count = one.group_count;
        source.repetitions = one.repetitions;
        source.frames = one.frames;
        source.start = one.start;
        source.has_frames = one.has_frames;
        sources.push(source);
    }
    contents.extensions = kept.keep(sources);
    contents.extension_count = info.extension_count;

    let metadata = entries!(
        emuella_j2k_jpx_file_metadata(file),
        info.metadata_count,
        choices
    );
    let mut sources = Vec::new();
    for (index, one) in metadata.iter().enumerate() {
        let data = bytes!(
            emuella_j2k_jpx_file_copy_metadata(file, index, 1),
            one.data_bytes
        );
        let entities = if one.contents == EMUELLA_J2K_JPX_METADATA_NUMBER_LIST {
            entries!(
                emuella_j2k_jpx_file_entities(file, index, 0),
                one.entity_count,
                choices
            )
        } else {
            Vec::new()
        };
        sources.push(EmuellaJ2kJpxMetadataSourceV0 {
            metadata: kept.keep(vec![*one]),
            data: kept.keep(data.into_vec()),
            entities: kept.keep(entities),
        });
    }
    contents.metadata = kept.keep(sources);
    contents.metadata_count = metadata.len();

    let features: Vec<_> = entries!(
        emuella_j2k_jpx_file_requirement(file),
        info.requirement_count,
        choices
    )
    .iter()
    .filter(|one| one.is_vendor != 0)
    .map(|one| EmuellaJ2kJpxVendorFeatureV0 {
        id: one.vendor_id,
        display: 1,
        reserved_bytes: [0; 7],
    })
    .collect();
    contents.vendor_feature_count = features.len();
    contents.vendor_features = kept.keep(features);
    contents
}

/// Describes a file again from what the interface says of it, with values that
/// the choices change, and writes that. What is written can be read, breaks no
/// rule and has the same codestreams.
#[allow(dead_code)]
pub fn write_again(source: &Source, choices: &mut Choices<'_>) {
    let Some((file, info)) = open(source, choices) else {
        return;
    };
    if info.codestream_count > MOST || info.layer_count > 2 * MOST {
        return;
    }
    let mut kept = Kept::default();
    let mut contents = presentation(&mut kept, &file, &info, choices);
    let (mut streams, mut headers) = (Vec::new(), Vec::new());
    for index in 0..info.top_level_codestream_count {
        let Some(stream) = codestream(&mut kept, &file, index, choices) else {
            return;
        };
        streams.push(stream);
        let mut header = codestream_header(&mut kept, &file, index, choices);
        if choices.once_in(16) {
            let byte = choices.byte();
            match choices.below(8) {
                0 => header.width = u32::from(byte),
                1 => header.component_count = byte.into(),
                2 => header.sample_format.bits_per_sample = byte,
                3 => header.has_image_header = byte,
                4 => header.palette_entry_count = byte.into(),
                5 => header.palette_bytes = header.palette_bytes.min(byte.into()),
                6 => header.component_mapping_count = 0,
                _ => header.unknown_color_space = byte,
            }
        }
        headers.push(header);
    }
    let mut layers = Vec::new();
    for index in 0..info.base_layer_count {
        let mut header = layer_header(&mut kept, &file, index, choices);
        if choices.once_in(16) {
            let byte = choices.byte();
            match choices.below(8) {
                0 => header.opacity = byte,
                1 => header.chroma_key_channels = byte,
                2 => header.chroma_key_bytes = header.chroma_key_bytes.min(byte.into()),
                3 => header.registration_count = 0,
                4 => header.grid_x = byte.into(),
                5 => header.color_count = 0,
                6 => header.has_capture_resolution = byte,
                _ => header.channel_definition_count = 0,
            }
        }
        layers.push(header);
    }
    match choices.below(16) {
        0 => contents.baseline = 1,
        1 => contents.baseline = choices.byte(),
        2 => contents.metadata_count /= 2,
        3 => contents.extension_count = 0,
        4 => contents.composition = null(),
        5 => {
            let features = [(); 3].map(|()| u16::from(choices.byte()));
            contents.stated_features = kept.keep(features.to_vec());
            contents.stated_feature_count = features.len();
        }
        6 => {
            let order = [(); 4].map(|()| EmuellaJ2kJpxPieceV0 {
                codestream: choices.below(3).into(),
                piece: choices.below(3).into(),
            });
            contents.piece_order = kept.keep(order.to_vec());
            contents.piece_order_count = usize::from(choices.below(5));
        }
        7 => {
            let items = [(); 3].map(|()| EmuellaJ2kJpxCodestreamItemV0 {
                codestream: if choices.once_in(2) {
                    &streams[0]
                } else {
                    null()
                },
                parent: choices.below(3).into(),
                has_parent: choices.below(8) % 3,
                reserved_bytes: [0; 7],
            });
            contents.codestream_groups = kept.keep(items.to_vec());
            contents.codestream_group_count = usize::from(choices.below(4));
        }
        8 => contents.default_codestream_header = &headers[0],
        9 if !layers.is_empty() => contents.default_layer_header = &layers[0],
        _ => {}
    }
    contents.codestreams = streams.as_ptr();
    contents.codestream_count = streams.len();
    contents.codestream_headers = headers.as_ptr();
    contents.codestream_header_count = headers.len();
    contents.layer_headers = layers.as_ptr();
    contents.layer_header_count = layers.len();
    let write = || {
        publish(emuella_j2k_encoded_destroy, |output, error| unsafe {
            emuella_j2k_jpx_write(&contents, output, error)
        })
    };
    let Ok(written) = write() else {
        return;
    };
    let bytes = encoded_bytes(&written, choices);
    let again = Source::new(&bytes);
    let (read, said) = open(&again, &mut Choices(&[])).expect("a file that was written");
    assert_eq!(said.departure_count, 0);
    assert_eq!(said.metadata_count, contents.metadata_count);
    assert_eq!(said.extension_count, contents.extension_count);
    assert_eq!(
        said.has_composition,
        u8::from(!contents.composition.is_null())
    );
    for (index, stream) in streams.iter().enumerate() {
        let encoded = publish(emuella_j2k_encoded_destroy, |output, error| unsafe {
            emuella_j2k_jpx_file_read_codestream(read.get(), index, output, error)
        });
        let encoded = encoded_bytes(&encoded.expect("a codestream"), &mut Choices(&[]));
        // SAFETY: `kept` has the bytes that the description names.
        let expected = unsafe { std::slice::from_raw_parts(stream.data, stream.data_bytes) };
        assert!(*encoded == *expected);
    }
}
