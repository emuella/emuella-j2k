//! What the ABI says of a JPX file is what the facade says, and what it cannot
//! answer it refuses.

use super::*;
use crate::tests::{
    TestSource, described_file, described_icc_profile, expected_refusal, general_source,
    grey_icc_profile, jpx_answers, jpx_color_fixtures, jpx_fixtures, jpx_hex,
    jpx_last_layer_answer, jpx_many_layers, source_descriptor, take_refusal,
};
use static_assertions::assert_impl_all;
use std::ffi::CString;
use std::sync::atomic::{AtomicPtr, Ordering};

assert_impl_all!(JpxFileState: Send, Sync);

pub(crate) type Refusal = [u8; 2];
pub(crate) type Errors = *mut *mut EmuellaJ2kError;

pub(crate) const INVALID: Refusal = [EMUELLA_J2K_STATUS_INVALID_ARGUMENT as u8, 0];
pub(crate) const LIMITED: Refusal = [EMUELLA_J2K_STATUS_RESOURCE_LIMIT as u8, 0];

/// Every fixture, by name.
pub(crate) fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let shared = jpx_fixtures(&grey_icc_profile());
    let colors = jpx_color_fixtures(&described_icc_profile());
    let all = shared.into_iter().chain(colors);
    all.map(|one| (one.name, one.bytes)).collect()
}

pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let found = fixtures().into_iter().find(|one| one.0 == name);
    found.unwrap().1
}

/// Call an export with its error slot.
pub(crate) fn call(
    export: impl FnOnce(Errors) -> EmuellaJ2kStatus,
) -> Result<(), *mut EmuellaJ2kError> {
    let mut error = ptr::null_mut();
    let status = export(&mut error);
    assert_eq!(status == EMUELLA_J2K_STATUS_OK, error.is_null());
    if error.is_null() { Ok(()) } else { Err(error) }
}

/// The status and feature of a call.
pub(crate) fn refusal(export: impl FnOnce(Errors) -> EmuellaJ2kStatus) -> Result<(), Refusal> {
    // SAFETY: A failed call publishes one live error handle.
    call(export).map_err(|error| unsafe { take_refusal(error) })
}

/// A failure as `jpx_answers` writes one.
pub(crate) fn refused(error: *mut EmuellaJ2kError) -> String {
    let mut size = 0;
    // SAFETY: The error is live, and the storage is of the size that it states.
    let message = unsafe {
        assert_eq!(emuella_j2k_error_message_size(error, &mut size), 0);
        let mut message = vec![0; size];
        assert_eq!(
            emuella_j2k_error_message_copy(error, message.as_mut_ptr(), size),
            0
        );
        message
    };
    let message = CString::from_vec_with_nul(message).unwrap();
    // SAFETY: As above, and it is not used again.
    let [status, feature] = unsafe { take_refusal(error) };
    format!("refused {status} {feature} {}\n", message.to_str().unwrap())
}

/// A handle, which any thread can use, and the description that opening it gave.
pub(crate) struct Open {
    handle: AtomicPtr<EmuellaJ2kJpxFile>,
    pub(crate) info: EmuellaJ2kJpxFileInfoV0,
}

impl Open {
    pub(crate) fn handle(&self) -> *const EmuellaJ2kJpxFile {
        self.handle.load(Ordering::Relaxed)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: Every call on the handle has returned.
        unsafe { emuella_j2k_jpx_file_destroy(*self.handle.get_mut()) };
    }
}

pub(crate) fn open_source(
    source: &mut TestSource,
    options: Option<&EmuellaJ2kJpxFileOptionsV0>,
) -> Result<Open, *mut EmuellaJ2kError> {
    let descriptor = source_descriptor(source);
    let mut handle = ptr::dangling_mut();
    let mut info = EmuellaJ2kJpxFileInfoV0 {
        metadata_count: 77,
        ..Default::default()
    };
    // SAFETY: The source is live for the call; the rest is disjoint local storage.
    let opened = call(|error| unsafe {
        emuella_j2k_jpx_file_create_positioned(
            &descriptor,
            options.map_or(ptr::null(), ptr::from_ref),
            &mut handle,
            &mut info,
            error,
        )
    });
    assert_eq!(opened.is_ok(), !handle.is_null());
    if opened.is_err() {
        assert_eq!((info.struct_size, info.metadata_count), (0, 0));
    }
    let handle = AtomicPtr::new(handle);
    opened.map(|()| Open { handle, info })
}

pub(crate) fn open_with(
    bytes: &[u8],
    options: Option<&EmuellaJ2kJpxFileOptionsV0>,
) -> Result<Open, *mut EmuellaJ2kError> {
    // The source is gone once the file is open.
    open_source(&mut general_source(bytes), options)
}

pub(crate) fn open(bytes: &[u8]) -> Open {
    let opened = open_with(bytes, None);
    opened.unwrap_or_else(|error| panic!("{}", refused(error)))
}

/// All `count` structures of a list, asked for at once.
pub(crate) fn list<T: Default + Clone>(
    count: usize,
    export: impl FnOnce(usize, usize, *mut T, Errors) -> EmuellaJ2kStatus,
) -> Vec<T> {
    let mut items = vec![T::default(); count];
    let called = call(|error| export(0, count, items.as_mut_ptr(), error));
    called.unwrap_or_else(|error| panic!("{}", refused(error)));
    items
}

/// All of the bytes that a function copies, after which one more is untouched.
pub(crate) fn copied(
    count: usize,
    export: impl Fn(*mut u8, usize, Errors) -> EmuellaJ2kStatus,
) -> Vec<u8> {
    if count != 0 {
        let mut short = vec![0xee; count];
        let refused = refusal(|error| export(short.as_mut_ptr(), count - 1, error));
        assert_eq!(refused, Err(INVALID));
        assert!(short.iter().all(|&byte| byte == 0xee));
    }
    let mut bytes = vec![0xee; count + 1];
    let called = call(|error| export(bytes.as_mut_ptr(), count + 1, error));
    called.unwrap_or_else(|error| panic!("{}", refused(error)));
    assert_eq!(bytes.pop(), Some(0xee));
    bytes
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

/// Every structure states its own size, and has nothing in what is reserved.
macro_rules! check_prefix {
    ($($one:expr),+) => {
        $(
            assert_eq!($one.struct_size, size_of_val(&$one));
            assert_eq!(($one.abi_version, $one.reserved), (EMUELLA_J2K_ABI_VERSION, 0));
        )+
    };
}

fn file_answer(file: &Open) -> String {
    let (handle, info) = (file.handle(), &file.info);
    check_prefix!(*info);
    assert_eq!(info.reserved_bytes, [0; 5]);
    // SAFETY: The handle is live, and the storage is of the stated length.
    let brands = copied(
        4 * info.compatible_brand_count,
        |to, capacity, error| unsafe {
            emuella_j2k_jpx_file_copy_compatible_brands(handle, to, capacity, error)
        },
    );
    let mut answer = format!(
        "file {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
        info.fully_understand,
        info.display,
        info.departure_count,
        info.compatible_brand_count,
        info.requirement_count,
        info.codestream_count,
        info.top_level_codestream_count,
        info.layer_count,
        info.base_layer_count,
        info.presentation_thread_count,
        info.extension_count,
        info.instruction_set_count,
        info.composition_instruction_set_count,
        info.data_reference_count,
        info.metadata_count,
        info.minor_version,
        info.composition_width,
        info.composition_height,
        jpx_hex(&info.brand),
        info.has_composition,
        info.composition_repeats,
        info.composition_repeats_forever,
        jpx_hex(&brands),
    );
    // SAFETY: As above, for each list.
    let departures = list(info.departure_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_departure(handle, first, count, to, error)
    });
    for (index, one) in departures.iter().enumerate() {
        check_prefix!(*one);
        // SAFETY: As above.
        let message = copied(one.message_bytes, |to, capacity, error| unsafe {
            emuella_j2k_jpx_file_copy_departure_message(handle, index, to, capacity, error)
        });
        answer += &format!(
            "departure {} {} {} {} {}\n",
            one.offset,
            one.doubt,
            one.rule,
            one.has_doubt,
            text(message)
        );
    }
    // SAFETY: As above.
    let requirements = list(info.requirement_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_requirement(handle, first, count, to, error)
    });
    for one in &requirements {
        check_prefix!(*one);
        let id = jpx_hex(&one.vendor_id);
        answer += &format!(
            "requirement {} {id} {} {}\n",
            one.mask, one.feature, one.is_vendor
        );
    }
    // SAFETY: As above.
    let references = list(
        info.data_reference_count,
        |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_data_reference(handle, first, count, to, error)
        },
    );
    for (index, one) in references.iter().enumerate() {
        check_prefix!(*one);
        // SAFETY: As above.
        let location = copied(one.data_bytes, |to, capacity, error| unsafe {
            emuella_j2k_jpx_file_copy_data_reference(handle, index, to, capacity, error)
        });
        answer += &format!("reference {}\n", text(location));
    }
    // SAFETY: As above.
    let extensions = list(info.extension_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_extension(handle, first, count, to, error)
    });
    for (index, one) in extensions.iter().enumerate() {
        check_prefix!(*one);
        answer += &format!(
            "extension {} {} {} {} {} {} {} {} {} {} {}\n",
            one.first_codestream,
            one.first_layer,
            one.codestream_header_count,
            one.layer_header_count,
            one.group_count,
            one.thread_count,
            one.repetitions,
            one.frames,
            one.start,
            one.has_frames,
            one.has_start,
        );
        // SAFETY: As above.
        let groups = list(one.group_count, |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_group(handle, index, first, count, to, error)
        });
        for one in &groups {
            check_prefix!(*one);
            answer += &format!(
                "group {} {} {} {}\n",
                one.first_layer_header,
                one.layer_header_count,
                one.first_instruction_set,
                one.instruction_set_count,
            );
        }
    }
    // SAFETY: As above.
    let sets = list(
        info.instruction_set_count,
        |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_instruction_set(handle, first, count, to, error)
        },
    );
    for (index, one) in sets.iter().enumerate() {
        check_prefix!(*one);
        // SAFETY: As above.
        let message = copied(one.reserved_message_bytes, |to, capacity, error| unsafe {
            emuella_j2k_jpx_file_copy_reserved_message(handle, index, to, capacity, error)
        });
        answer += &format!(
            "set {} {} {} {} {}\n",
            one.instruction_count,
            one.tick,
            one.repeats,
            one.repeats_forever,
            text(message)
        );
        // SAFETY: As above.
        let instructions = list(one.instruction_count, |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_instruction(handle, index, first, count, to, error)
        });
        for one in &instructions {
            check_prefix!(*one);
            answer += &format!(
                "instruction {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
                one.x,
                one.y,
                one.width,
                one.height,
                one.crop_x,
                one.crop_y,
                one.crop_width,
                one.crop_height,
                one.life,
                one.next_use,
                one.has_size,
                one.has_crop,
                one.persists,
                one.waits,
                one.quarter_turns,
                one.flipped,
                one.is_reserved,
            );
        }
    }
    answer
}

fn codestream_answer(file: &Open, index: usize, one: &EmuellaJ2kJpxCodestreamV0) -> String {
    let handle = file.handle();
    check_prefix!(*one);
    let mut answer = format!(
        "codestream {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
        one.offset,
        one.length,
        one.fragment_count,
        one.palette_bytes,
        one.component_mapping_count,
        one.width,
        one.height,
        one.component_count,
        one.palette_entry_count,
        one.palette_column_count,
        one.kind,
        one.has_image_header,
        one.sample_format.bits_per_sample,
        one.sample_format.is_signed,
        one.compression_type,
        one.unknown_color_space,
        one.intellectual_property,
        one.has_palette,
        one.has_component_mapping,
    );
    // SAFETY: The handle is live, and the storage is of the stated length; so below.
    let fragments = list(one.fragment_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_fragment(handle, index, first, count, to, error)
    });
    for one in fragments {
        let (offset, length) = (one.offset, one.length);
        answer += &format!("fragment {offset} {length} {}\n", one.data_reference);
    }
    // SAFETY: As above.
    let formats = list(
        one.component_count.into(),
        |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_component_format(handle, index, first, count, to, error)
        },
    );
    for one in formats {
        answer += &format!("component {} {}\n", one.bits_per_sample, one.is_signed);
    }
    // SAFETY: As above.
    let columns = list(
        one.palette_column_count.into(),
        |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_palette_column(handle, index, first, count, to, error)
        },
    );
    for one in columns {
        answer += &format!("column {} {}\n", one.bits_per_sample, one.is_signed);
    }
    // SAFETY: As above.
    let palette = copied(one.palette_bytes, |to, capacity, error| unsafe {
        emuella_j2k_jpx_file_copy_palette(handle, index, to, capacity, error)
    });
    if one.has_palette == 1 {
        answer += &format!("palette {}\n", jpx_hex(&palette));
    }
    // SAFETY: As above.
    let mapping = list(
        one.component_mapping_count,
        |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_component_mapping(handle, index, first, count, to, error)
        },
    );
    for one in mapping {
        answer += &format!("mapping {} {} {}\n", one.component, one.column, one.kind);
    }
    answer + &crate::jpx_frames::tests::codestream_bytes(file, index)
}

fn grid(one: &EmuellaJ2kGridResolutionV0) -> String {
    format!(
        "{} {} {} {} {} {}",
        one.vertical_numerator,
        one.vertical_denominator,
        one.horizontal_numerator,
        one.horizontal_denominator,
        one.vertical_exponent,
        one.horizontal_exponent,
    )
}

fn layer_answer(file: &Open, index: usize, one: &EmuellaJ2kJpxLayerV0) -> String {
    let handle = file.handle();
    check_prefix!(*one);
    let mut answer = format!(
        "layer {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
        one.codestream_count,
        one.color_count,
        one.channel_definition_count,
        one.registration_count,
        one.pixel_format_count,
        one.chroma_key_bytes,
        grid(&one.capture_resolution),
        grid(&one.default_display_resolution),
        one.grid_x,
        one.grid_y,
        one.opacity,
        one.chroma_key_channels,
        one.has_channel_definitions,
        one.has_registration,
        one.has_pixel_formats,
        one.has_capture_resolution,
        one.has_default_display_resolution,
    );
    // SAFETY: The handle is live, and the storage is of the stated length; so below.
    let codestreams = list(one.codestream_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_layer_codestream(handle, index, first, count, to, error)
    });
    for one in codestreams {
        answer += &format!("of {one}\n");
    }
    // SAFETY: As above.
    let colors = list(one.color_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_color(handle, index, first, count, to, error)
    });
    for (color, one) in colors.iter().enumerate() {
        check_prefix!(*one);
        // SAFETY: As above.
        let data = copied(one.data_bytes, |to, capacity, error| unsafe {
            emuella_j2k_jpx_file_copy_color(handle, index, color, to, capacity, error)
        });
        answer += &format!(
            "color {} {} {} {} {} {} {} {} {} {} {}\n",
            one.data_bytes,
            jpx_hex(&one.vendor_id),
            one.space,
            one.primaries,
            one.transfer,
            one.matrix,
            one.method,
            one.precedence,
            one.approximation,
            one.full_range,
            jpx_hex(&data),
        );
    }
    // SAFETY: As above.
    let channels = list(
        one.channel_definition_count,
        |first, count, to, error| unsafe {
            emuella_j2k_jpx_file_channel_definition(handle, index, first, count, to, error)
        },
    );
    for one in channels {
        answer += &format!("channel {} {} {}\n", one.channel, one.kind, one.association);
    }
    // SAFETY: As above.
    let key = copied(one.chroma_key_bytes, |to, capacity, error| unsafe {
        emuella_j2k_jpx_file_copy_chroma_key(handle, index, to, capacity, error)
    });
    answer += &format!("key {}\n", jpx_hex(&key));
    // SAFETY: As above.
    let registered = list(one.registration_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_registration(handle, index, first, count, to, error)
    });
    for one in registered {
        answer += &format!(
            "registered {} {} {} {} {}\n",
            one.codestream, one.resolution_x, one.resolution_y, one.offset_x, one.offset_y,
        );
    }
    // SAFETY: As above.
    let formats = list(one.pixel_format_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_pixel_format(handle, index, first, count, to, error)
    });
    for one in formats {
        answer += &format!("pixel {} {} {}\n", one.channel, one.bits, one.format);
    }
    answer + &crate::jpx_frames::tests::layer_images(file, index)
}

/// A list makes only the entries that are asked for: the ones before them could
/// hold a thread for minutes.
#[test]
fn the_last_of_billions_of_layers_is_described_alone() {
    let bytes = jpx_many_layers(&grey_icc_profile());
    let file = open(&bytes);
    let count = file.info.layer_count;
    assert!(bytes.len() < 4096 && count > u32::MAX as usize);
    let mut last = [EmuellaJ2kJpxLayerV0::default(); 2];
    // SAFETY: The handle is live, and the storage is of the stated length; so below.
    let mut ask = |first| {
        refusal(|error| unsafe {
            emuella_j2k_jpx_file_layer(file.handle(), first, 2, last.as_mut_ptr(), error)
        })
    };
    assert_eq!(ask(count - 1), Err(INVALID));
    assert_eq!(ask(count - 2), Ok(()));
    let answer = layer_answer(&file, count - 1, &last[1]);
    assert_eq!(answer, jpx_last_layer_answer(&bytes));
}

fn metadata_answer(file: &Open, index: usize, one: &EmuellaJ2kJpxMetadataV0) -> String {
    let handle = file.handle();
    check_prefix!(*one);
    // SAFETY: The handle is live, and the storage is of the stated length; so below.
    let data = copied(one.data_bytes, |to, capacity, error| unsafe {
        emuella_j2k_jpx_file_copy_metadata(handle, index, 1, to, capacity, error)
    });
    let mut answer = format!(
        "metadata {} {} {} {} {} {} {} {} {} {} {}\n",
        one.data_bytes,
        one.entity_count,
        one.parent,
        one.place_index,
        one.place_header,
        jpx_hex(&one.id),
        jpx_hex(&one.box_type),
        one.contents,
        one.place,
        one.has_parent,
        jpx_hex(&data),
    );
    for repetition in 0..3 {
        let mut entities = vec![EmuellaJ2kJpxEntityV0::default(); one.entity_count];
        // SAFETY: As above.
        let called = refusal(|error| unsafe {
            emuella_j2k_jpx_file_entities(
                handle,
                index,
                repetition,
                0,
                entities.len(),
                entities.as_mut_ptr(),
                error,
            )
        });
        if called.is_err() {
            assert_eq!(called, Err(INVALID));
            answer += "entities none\n";
            continue;
        }
        for one in entities {
            answer += &format!("entity {} {}\n", one.number, one.kind);
        }
    }
    answer
}

/// The lines of `jpx_answers`, from what the ABI gives.
fn abi_answers(bytes: &[u8]) -> String {
    let file = match open_with(bytes, None) {
        Ok(file) => file,
        Err(error) => return refused(error),
    };
    let (handle, info) = (file.handle(), &file.info);
    let mut answer = file_answer(&file);
    // SAFETY: The handle is live, and the storage is of the stated length; so below.
    let codestreams = list(info.codestream_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_codestream(handle, first, count, to, error)
    });
    for (index, one) in codestreams.iter().enumerate() {
        answer += &codestream_answer(&file, index, one);
    }
    // SAFETY: As above.
    let layers = list(info.layer_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_layer(handle, first, count, to, error)
    });
    for (index, one) in layers.iter().enumerate() {
        answer += &layer_answer(&file, index, one);
    }
    // SAFETY: As above.
    let metadata = list(info.metadata_count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_metadata(handle, first, count, to, error)
    });
    for (index, one) in metadata.iter().enumerate() {
        answer += &metadata_answer(&file, index, one);
    }
    answer + &crate::jpx_frames::tests::threads(&file)
}

#[track_caller]
fn assert_agrees(bytes: &[u8], name: &str) {
    let (expected, actual) = (jpx_answers(bytes), abi_answers(bytes));
    let mut lines = expected.lines().zip(actual.lines());
    if let Some((expected, actual)) = lines.find(|(expected, actual)| expected != actual) {
        panic!("{name}:\n{expected}\n{actual}");
    }
    assert_eq!(expected.len(), actual.len(), "{name}");
}

#[test]
fn every_fixture_is_what_the_facade_says() {
    let mut departures = 0;
    for (name, bytes) in fixtures() {
        assert_agrees(&bytes, name);
        departures += open(&bytes).info.departure_count;
    }
    // Each of the seven rules is broken by a file, and one of them by two.
    assert_eq!(departures, 8);
}

/// Damage gives what the facade gives: a refusal, or a description that is as
/// wrong as the file.
#[test]
fn damaged_files_are_what_the_facade_says() {
    for name in ["described", "presented", "elsewhere", "any_icc"] {
        let bytes = fixture(name);
        for length in (0..bytes.len()).step_by(29) {
            assert_agrees(&bytes[..length], name);
        }
        let mut changed = bytes.clone();
        for at in (0..bytes.len()).step_by(7) {
            changed[at] = [0, 1, 0xff][at % 3];
            assert_agrees(&changed, name);
            changed[at] = bytes[at];
        }
    }
}

#[test]
fn a_file_is_read_once_and_its_length_is_bounded_first() {
    let bytes = fixture("described");
    let mut source = general_source(&bytes);
    let file = open_source(&mut source, None).ok().unwrap();
    assert_eq!(*source.reads.lock().unwrap(), [(0, bytes.len())]);
    drop(source);
    assert_eq!(file.info.layer_count, 6);

    let options = |max_file_bytes| EmuellaJ2kJpxFileOptionsV0 {
        max_file_bytes,
        ..file_options_of(0, 0)
    };
    let mut source = general_source(&bytes);
    let short = options(bytes.len() as u64 - 1);
    assert_eq!(open_refusal(&mut source, &short), Err(LIMITED));
    assert!(source.reads.lock().unwrap().is_empty());
    let exact = options(bytes.len() as u64);
    assert_eq!(open_refusal(&mut source, &exact), Ok(()));
    source.fail_reads = true;
    let failed = [EMUELLA_J2K_STATUS_SOURCE_IO as u8, 0];
    assert_eq!(open_refusal(&mut source, &exact), Err(failed));
}

fn file_options_of(max_bytes: u64, max_boxes: u32) -> EmuellaJ2kJpxFileOptionsV0 {
    EmuellaJ2kJpxFileOptionsV0 {
        struct_size: size_of::<EmuellaJ2kJpxFileOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        max_bytes,
        max_boxes,
        ..Default::default()
    }
}

fn open_refusal(
    source: &mut TestSource,
    options: &EmuellaJ2kJpxFileOptionsV0,
) -> Result<(), Refusal> {
    match open_source(source, Some(options)) {
        Ok(_) => Ok(()),
        // SAFETY: A failed call publishes one live error handle.
        Err(error) => Err(unsafe { take_refusal(error) }),
    }
}

#[test]
fn the_limits_are_those_of_the_facade() {
    let bytes = fixture("described");
    let mut source = general_source(&bytes);
    let mut least = [None; 2];
    for limit in 1..400 {
        let facade = |limits: JpxLimits| {
            let read = read_jpx(&bytes, &limits).map(|_| ());
            read.map_err(|error| expected_refusal(&error))
        };
        let boxes = facade(JpxLimits::default().with_max_boxes(limit as usize));
        assert_eq!(open_refusal(&mut source, &file_options_of(0, limit)), boxes);
        let joined = facade(JpxLimits::default().with_max_bytes(limit.into()));
        assert_eq!(
            open_refusal(&mut source, &file_options_of(limit.into(), 0)),
            joined
        );
        for (least, read) in least.iter_mut().zip([boxes, joined]) {
            if read.is_ok() {
                least.get_or_insert(limit);
            } else {
                assert_eq!((read, *least), (Err(LIMITED), None));
            }
        }
    }
    assert!(
        least
            .iter()
            .all(|least| least.is_some_and(|limit| limit > 1)),
        "{least:?}"
    );
}

#[test]
fn options_and_sources_are_validated() {
    let bytes = fixture("still");
    let mut source = general_source(&bytes);
    let valid = file_options_of(0, 0);
    assert_eq!(open_refusal(&mut source, &valid), Ok(()));
    for wrong in [
        EmuellaJ2kJpxFileOptionsV0 {
            struct_size: valid.struct_size - 1,
            ..valid
        },
        EmuellaJ2kJpxFileOptionsV0 {
            abi_version: 1,
            ..valid
        },
        EmuellaJ2kJpxFileOptionsV0 {
            reserved: 1,
            ..valid
        },
        EmuellaJ2kJpxFileOptionsV0 {
            reserved_word: 1,
            ..valid
        },
    ] {
        assert_eq!(open_refusal(&mut source, &wrong), Err(INVALID));
    }
    assert_eq!(open_refusal(&mut source, &valid), Ok(()));

    let descriptor = source_descriptor(&mut source);
    let (mut handle, mut info) = (ptr::null_mut(), EmuellaJ2kJpxFileInfoV0::default());
    let handle_output: *mut _ = &mut handle;
    let info_output: *mut _ = &mut info;
    for (source, handle, info) in [
        (ptr::null(), handle_output, info_output),
        (&raw const descriptor, ptr::null_mut(), info_output),
        (&raw const descriptor, handle_output, ptr::null_mut()),
        (
            &raw const descriptor,
            handle_output,
            info_output.wrapping_byte_add(1),
        ),
    ] {
        // SAFETY: Null and misaligned pointers are refused before access; the rest is live
        // and disjoint local storage.
        let refused = refusal(|error| unsafe {
            emuella_j2k_jpx_file_create_positioned(source, ptr::null(), handle, info, error)
        });
        assert_eq!(refused, Err(INVALID));
    }
    assert!(handle.is_null());
}

/// The JP2 and JPH decoders know nothing of departures, and this reader knows
/// nothing of files that are not JPX.
#[test]
fn other_files_are_refused() {
    let raw = general_source(&crate::tests::general_fixtures()[0].bytes);
    for (bytes, expected) in [
        (raw.bytes, [3, EMUELLA_J2K_FEATURE_INPUT_FORMAT]),
        (described_file(), [3, EMUELLA_J2K_FEATURE_INPUT_FORMAT]),
        (vec![], [2, 0]),
    ] {
        let facade = read_jpx(&bytes, &JpxLimits::default()).unwrap_err();
        assert_eq!(expected_refusal(&facade), expected);
        let refused = open_refusal(&mut general_source(&bytes), &file_options_of(0, 0));
        assert_eq!(refused, Err(expected));
    }
}

/// Call `$export` of a list with every range that the list, of `$length`, does
/// not have, and with parts that it has.
macro_rules! check_list {
    ($length:expr, $type:ty, |$first:ident, $count:ident, $to:ident, $error:ident| $call:expr) => {{
        let length: usize = $length;
        let whole = list::<$type>(length, |$first, $count, $to, $error| $call);
        let bytes = |items: &[$type]| {
            let lines = items.iter().map(|one| describe(one));
            lines.collect::<Vec<_>>()
        };
        let untouched = vec![<$type>::default(); length + 2];
        for (first, count) in [
            (0, length + 1),
            (length, 1),
            (length + 1, 0),
            (1, length),
            (usize::MAX, 1),
            (1, usize::MAX),
            (usize::MAX, usize::MAX),
        ] {
            let mut items = untouched.clone();
            let ($first, $count, $to) = (first, count, items.as_mut_ptr());
            assert_eq!(refusal(|$error| $call), Err(INVALID), "{first} {count}");
            assert_eq!(bytes(&items), bytes(&untouched));
        }
        for first in 0..=length {
            for count in 0..=length - first {
                let mut items = untouched.clone();
                let ($first, $count, $to) = (first, count, items.as_mut_ptr());
                assert_eq!(refusal(|$error| $call), Ok(()));
                assert_eq!(bytes(&items[..count]), bytes(&whole[first..first + count]));
                assert_eq!(bytes(&items[count..]), bytes(&untouched[count..]));
            }
        }
        // Nothing is written of nothing, and anything else needs a place.
        let ($first, $count, $to) = (length, 0, ptr::null_mut());
        assert_eq!(refusal(|$error| $call), Ok(()));
        if length != 0 {
            let ($first, $count, $to) = (0, 1, ptr::null_mut());
            assert_eq!(refusal(|$error| $call), Err(INVALID));
            if align_of::<$type>() > 1 {
                let mut items = untouched.clone();
                let $to = items.as_mut_ptr().wrapping_byte_add(1);
                assert_eq!(refusal(|$error| $call), Err(INVALID));
            }
        }
        length
    }};
}

/// The initialised bytes of a structure without padding.
fn describe<T: Copy>(one: &T) -> Vec<u8> {
    let at = ptr::from_ref(one).cast::<u8>();
    // SAFETY: The structures of this ABI have no padding, so that every byte is initialised.
    let byte = |index| unsafe { at.add(index).read() };
    (0..size_of::<T>()).map(byte).collect()
}

#[test]
#[allow(unused_unsafe)]
fn a_list_gives_the_entries_that_are_asked_for_or_none() {
    let described = open(&fixture("described"));
    let presented = open(&fixture("presented"));
    let elsewhere = open(&fixture("elsewhere"));
    let in_doubt = open(&fixture("in_doubt"));
    let mut entries = 0;
    for file in [&described, &presented, &elsewhere, &in_doubt] {
        let (one, info) = (file.handle(), &file.info);
        // SAFETY: In every call the handle is live, and the storage is as long as the
        // entries that the list has, or refused before it is used.
        unsafe {
            entries += check_list!(
                info.departure_count,
                EmuellaJ2kJpxDepartureV0,
                |first, count, to, error| emuella_j2k_jpx_file_departure(
                    one, first, count, to, error
                )
            );
            entries += check_list!(
                info.requirement_count,
                EmuellaJ2kJpxRequirementV0,
                |first, count, to, error| emuella_j2k_jpx_file_requirement(
                    one, first, count, to, error
                )
            );
            entries += check_list!(
                info.data_reference_count,
                EmuellaJ2kJpxDataReferenceV0,
                |first, count, to, error| emuella_j2k_jpx_file_data_reference(
                    one, first, count, to, error
                )
            );
            entries += check_list!(
                info.extension_count,
                EmuellaJ2kJpxExtensionV0,
                |first, count, to, error| emuella_j2k_jpx_file_extension(
                    one, first, count, to, error
                )
            );
            entries += check_list!(
                info.instruction_set_count,
                EmuellaJ2kJpxInstructionSetV0,
                |first, count, to, error| emuella_j2k_jpx_file_instruction_set(
                    one, first, count, to, error
                )
            );
            entries += check_list!(
                info.codestream_count,
                EmuellaJ2kJpxCodestreamV0,
                |first, count, to, error| emuella_j2k_jpx_file_codestream(
                    one, first, count, to, error
                )
            );
            entries += check_list!(
                info.layer_count,
                EmuellaJ2kJpxLayerV0,
                |first, count, to, error| emuella_j2k_jpx_file_layer(one, first, count, to, error)
            );
            entries += check_list!(
                info.metadata_count,
                EmuellaJ2kJpxMetadataV0,
                |first, count, to, error| emuella_j2k_jpx_file_metadata(
                    one, first, count, to, error
                )
            );
        }
    }
    assert!(entries > 60);

    let (one, shown, away) = (described.handle(), presented.handle(), elsewhere.handle());
    // SAFETY: As above.
    let lengths = unsafe {
        [
            check_list!(2, EmuellaJ2kJpxGroupV0, |first, count, to, error| {
                emuella_j2k_jpx_file_group(shown, 0, first, count, to, error)
            }),
            check_list!(2, EmuellaJ2kJpxInstructionV0, |first, count, to, error| {
                emuella_j2k_jpx_file_instruction(shown, 3, first, count, to, error)
            }),
            check_list!(3, EmuellaJ2kJpxEntityV0, |first, count, to, error| {
                emuella_j2k_jpx_file_entities(shown, 10, 0, first, count, to, error)
            }),
            check_list!(2, EmuellaJ2kJpxFragmentV0, |first, count, to, error| {
                emuella_j2k_jpx_file_fragment(away, 0, first, count, to, error)
            }),
            check_list!(0, EmuellaJ2kJpxFragmentV0, |first, count, to, error| {
                emuella_j2k_jpx_file_fragment(one, 0, first, count, to, error)
            }),
            check_list!(2, EmuellaJ2kSampleFormatV0, |first, count, to, error| {
                emuella_j2k_jpx_file_component_format(one, 0, first, count, to, error)
            }),
            check_list!(2, EmuellaJ2kSampleFormatV0, |first, count, to, error| {
                emuella_j2k_jpx_file_palette_column(one, 0, first, count, to, error)
            }),
            check_list!(
                3,
                EmuellaJ2kFileChannelSourceV0,
                |first, count, to, error| emuella_j2k_jpx_file_component_mapping(
                    one, 0, first, count, to, error
                )
            ),
            check_list!(2, usize, |first, count, to, error| {
                emuella_j2k_jpx_file_layer_codestream(one, 0, first, count, to, error)
            }),
            check_list!(2, EmuellaJ2kJpxColorV0, |first, count, to, error| {
                emuella_j2k_jpx_file_color(one, 2, first, count, to, error)
            }),
            check_list!(
                4,
                EmuellaJ2kFileChannelDefinitionV0,
                |first, count, to, error| emuella_j2k_jpx_file_channel_definition(
                    one, 0, first, count, to, error
                )
            ),
            check_list!(2, EmuellaJ2kJpxRegistrationV0, |first, count, to, error| {
                emuella_j2k_jpx_file_registration(one, 0, first, count, to, error)
            }),
            check_list!(2, EmuellaJ2kJpxPixelFormatV0, |first, count, to, error| {
                emuella_j2k_jpx_file_pixel_format(one, 1, first, count, to, error)
            }),
        ]
    };
    assert_eq!(lengths.iter().sum::<usize>(), 28);
}

#[test]
fn numbers_that_a_file_does_not_have_are_refused() {
    let file = open(&fixture("presented"));
    let (one, info) = (file.handle(), &file.info);
    let mut byte = 0_u8;
    let to: *mut u8 = &mut byte;
    let away = usize::MAX;
    for codestream in [info.codestream_count, away] {
        // SAFETY: The handle is live, and nothing is written of a list that there is not.
        let refusals = unsafe {
            [
                refusal(|error| {
                    emuella_j2k_jpx_file_fragment(one, codestream, 0, 0, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_component_format(
                        one,
                        codestream,
                        0,
                        0,
                        ptr::null_mut(),
                        error,
                    )
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_palette_column(
                        one,
                        codestream,
                        0,
                        0,
                        ptr::null_mut(),
                        error,
                    )
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_component_mapping(
                        one,
                        codestream,
                        0,
                        0,
                        ptr::null_mut(),
                        error,
                    )
                }),
                refusal(|error| emuella_j2k_jpx_file_copy_palette(one, codestream, to, 1, error)),
            ]
        };
        assert_eq!(refusals, [Err(INVALID); 5]);
    }
    for layer in [info.layer_count, away] {
        // SAFETY: As above.
        let refusals = unsafe {
            [
                refusal(|error| {
                    emuella_j2k_jpx_file_layer_codestream(one, layer, 0, 0, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_color(one, layer, 0, 0, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_channel_definition(
                        one,
                        layer,
                        0,
                        0,
                        ptr::null_mut(),
                        error,
                    )
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_registration(one, layer, 0, 0, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    emuella_j2k_jpx_file_pixel_format(one, layer, 0, 0, ptr::null_mut(), error)
                }),
                refusal(|error| emuella_j2k_jpx_file_copy_chroma_key(one, layer, to, 1, error)),
                refusal(|error| emuella_j2k_jpx_file_copy_color(one, layer, 0, to, 1, error)),
            ]
        };
        assert_eq!(refusals, [Err(INVALID); 7]);
    }
    // SAFETY: As above.
    let refusals = unsafe {
        [
            refusal(|error| {
                emuella_j2k_jpx_file_group(one, info.extension_count, 0, 0, ptr::null_mut(), error)
            }),
            refusal(|error| {
                let set = info.instruction_set_count;
                emuella_j2k_jpx_file_instruction(one, set, 0, 0, ptr::null_mut(), error)
            }),
            refusal(|error| {
                let set = info.instruction_set_count;
                emuella_j2k_jpx_file_copy_reserved_message(one, set, to, 1, error)
            }),
            refusal(|error| emuella_j2k_jpx_file_copy_color(one, 0, 1, to, 1, error)),
            refusal(|error| emuella_j2k_jpx_file_copy_departure_message(one, 0, to, 1, error)),
            refusal(|error| emuella_j2k_jpx_file_copy_data_reference(one, 0, to, 1, error)),
            // An Association box, a repetition of a box outside an extension, and no box.
            refusal(|error| emuella_j2k_jpx_file_entities(one, 9, 0, 0, 0, ptr::null_mut(), error)),
            refusal(|error| {
                emuella_j2k_jpx_file_entities(one, 10, 1, 0, 0, ptr::null_mut(), error)
            }),
            refusal(|error| {
                let boxes = info.metadata_count;
                emuella_j2k_jpx_file_entities(one, boxes, 0, 0, 0, ptr::null_mut(), error)
            }),
        ]
    };
    assert_eq!(refusals, [Err(INVALID); 9]);
    assert_eq!(byte, 0);
}

#[test]
fn the_data_of_many_boxes_are_copied_together() {
    let file = open(&fixture("presented"));
    let (one, count) = (file.handle(), file.info.metadata_count);
    // SAFETY: The handle is live, and the storage is of the stated length; so below.
    let boxes = list(count, |first, count, to, error| unsafe {
        emuella_j2k_jpx_file_metadata(one, first, count, to, error)
    });
    let single = |index: usize| {
        // SAFETY: As above.
        copied(boxes[index].data_bytes, |to, capacity, error| unsafe {
            emuella_j2k_jpx_file_copy_metadata(one, index, 1, to, capacity, error)
        })
    };
    for first in 0..=count {
        for end in first..=count {
            let expected = (first..end).flat_map(single).collect::<Vec<_>>();
            // SAFETY: As above.
            let together = copied(expected.len(), |to, capacity, error| unsafe {
                emuella_j2k_jpx_file_copy_metadata(one, first, end - first, to, capacity, error)
            });
            assert_eq!(together, expected);
        }
    }
    let mut byte = 0;
    for (first, count) in [(count, 1), (count + 1, 0), (0, count + 1), (1, usize::MAX)] {
        // SAFETY: As above.
        let refused = refusal(|error| unsafe {
            emuella_j2k_jpx_file_copy_metadata(one, first, count, &mut byte, 1, error)
        });
        assert_eq!(refused, Err(INVALID));
    }
    // SAFETY: As above; a null destination is refused.
    let refused = refusal(|error| unsafe {
        emuella_j2k_jpx_file_copy_metadata(one, 0, count, ptr::null_mut(), usize::MAX, error)
    });
    assert_eq!(refused, Err(INVALID));
}

#[test]
fn a_description_can_be_asked_for_again() {
    let file = open(&fixture("described"));
    let mut again = EmuellaJ2kJpxFileInfoV0::default();
    // SAFETY: The handle is live, and the output is local storage.
    let read =
        refusal(|error| unsafe { emuella_j2k_jpx_file_info(file.handle(), &mut again, error) });
    assert_eq!(read, Ok(()));
    assert_eq!(describe(&again), describe(&file.info));
    for (one, to) in [
        (ptr::null(), &raw mut again),
        (file.handle(), ptr::null_mut()),
        (file.handle().wrapping_byte_add(1), &raw mut again),
    ] {
        // SAFETY: Null and misaligned pointers are refused before access.
        let read = refusal(|error| unsafe { emuella_j2k_jpx_file_info(one, to, error) });
        assert_eq!(read, Err(INVALID));
    }
    // SAFETY: Null is no handle, and nothing is done with it.
    unsafe { emuella_j2k_jpx_file_destroy(ptr::null_mut()) };
}
