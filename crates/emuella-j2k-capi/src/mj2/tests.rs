//! What the ABI says of a Motion JPEG 2000 file is what the facade says, and
//! what it cannot answer it refuses.

use super::*;
use crate::jpx::tests::{Errors, INVALID, LIMITED, Refusal, call, copied, list, refusal, refused};
use crate::jpx_frames::tests::{as_refusal, icc_options_of, image_answer};
use crate::tests::{
    ContainerCase, MJ2_ANSWER_CASES, MJ2_ANSWER_PICTURES, MJ2_ANSWER_TIMES, TestSource,
    container_request_for, expected_refusal, general_source, grey_icc_profile, jpx_hex,
    mj2_answers, mj2_fixtures, source_descriptor,
};
use static_assertions::assert_impl_all;
use std::sync::Barrier;
use std::sync::atomic::{AtomicPtr, Ordering};

assert_impl_all!(Mj2MovieState: Send, Sync);

pub(crate) const UNSUPPORTED_STATUS: u8 = EMUELLA_J2K_STATUS_UNSUPPORTED as u8;

fn fixture(name: &str) -> Vec<u8> {
    let found = mj2_fixtures(&grey_icc_profile());
    let found = found.into_iter().find(|one| one.name == name);
    found.unwrap().bytes
}

/// A handle, which any thread can use.
pub(crate) struct Open(AtomicPtr<EmuellaJ2kMj2Movie>);

impl Open {
    fn handle(&self) -> *const EmuellaJ2kMj2Movie {
        self.0.load(Ordering::Relaxed)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: Every call on the handle has returned.
        unsafe { emuella_j2k_mj2_movie_destroy(*self.0.get_mut()) };
    }
}

fn open_source(
    source: &mut TestSource,
    options: Option<&EmuellaJ2kContainerOptionsV0>,
) -> Result<Open, *mut EmuellaJ2kError> {
    let descriptor = source_descriptor(source);
    let options = options.map_or(ptr::null(), ptr::from_ref);
    let mut handle = ptr::dangling_mut();
    // SAFETY: The source is live for the call; the rest is disjoint local storage.
    let opened = call(|error| unsafe {
        emuella_j2k_mj2_movie_create_positioned(&descriptor, options, &mut handle, error)
    });
    assert_eq!(opened.is_ok(), !handle.is_null());
    opened.map(|()| Open(AtomicPtr::new(handle)))
}

fn open(bytes: &[u8]) -> Open {
    // The source is gone once the file is open.
    let opened = open_source(&mut general_source(bytes), None);
    opened.unwrap_or_else(|error| panic!("{}", refused(error)))
}

/// A structure that a call fills in.
fn given<T: Default>(export: impl FnOnce(*mut T, Errors) -> EmuellaJ2kStatus) -> T {
    let mut output = T::default();
    let called = call(|error| export(&mut output, error));
    called.unwrap_or_else(|error| panic!("{}", refused(error)));
    output
}

macro_rules! check_prefix {
    ($one:expr) => {
        assert_eq!($one.struct_size, size_of_val(&$one));
        assert_eq!(
            ($one.abi_version, $one.reserved),
            (EMUELLA_J2K_ABI_VERSION, 0)
        );
    };
}

fn matrix_answer(one: EmuellaJ2kMj2MatrixV0) -> String {
    format!(
        "{} {} {} {} {} {}",
        one.a, one.b, one.c, one.d, one.tx, one.ty
    )
}

fn track_answer(one: &EmuellaJ2kMj2TrackV0) -> String {
    check_prefix!(*one);
    assert_eq!(one.reserved_bytes, [0; 5]);
    let [red, green, blue] = one.opcolor;
    format!(
        "track {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {red} {green} {blue} {} {} {} \
         {} {} {} {} {} {} {}\n",
        one.edit_count,
        one.description_count,
        one.creation_time,
        one.modification_time,
        one.duration,
        one.media_duration,
        one.sample_duration,
        one.id,
        one.timescale,
        one.sample_count,
        one.width,
        one.height,
        matrix_answer(one.matrix),
        one.layer,
        one.alternate_group,
        one.volume,
        one.balance,
        one.graphics_mode,
        jpx_hex(&one.handler),
        jpx_hex(&one.language),
        one.media,
        one.enabled,
        one.in_movie,
        one.in_preview,
        one.size_is_aspect_ratio,
        one.has_duration,
        one.has_media_duration,
        one.has_samples,
    )
}

fn description_answer(one: &EmuellaJ2kMj2DescriptionV0) -> String {
    check_prefix!(*one);
    let aperture = one.clean_aperture;
    format!(
        "description {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} \
         {} {} {} {} {} {} {} {} {}\n",
        one.jp2_header_bytes,
        one.prefix_bytes,
        one.profiles_bytes,
        one.width,
        one.height,
        one.horizontal_resolution,
        one.vertical_resolution,
        one.horizontal_spacing,
        one.vertical_spacing,
        aperture.width_numerator,
        aperture.width_denominator,
        aperture.height_numerator,
        aperture.height_denominator,
        aperture.horizontal_offset_numerator,
        aperture.horizontal_offset_denominator,
        aperture.vertical_offset_numerator,
        aperture.vertical_offset_denominator,
        one.sample_rate,
        one.sampling_rate,
        one.components,
        one.depth,
        one.channels,
        one.bits_per_sample,
        jpx_hex(&one.other_format),
        one.format,
        one.fields,
        one.original_format,
        one.horizontal_subsampling,
        one.vertical_subsampling,
        one.horizontal_subsampling_offset,
        one.vertical_subsampling_offset,
        one.has_profiles,
        one.has_subsampling,
        one.has_pixel_aspect_ratio,
        one.has_clean_aperture,
        one.has_sampling_rate,
    )
}

fn sample_answer(one: &EmuellaJ2kMj2SampleV0) -> String {
    format!(
        "{} {} {} {} {} {} {}",
        one.offset,
        one.decode_time,
        one.composition_time,
        one.description,
        one.index,
        one.duration,
        one.data_bytes,
    )
}

fn shown_answer(movie: &Open, track: u32, time: u64, timescale: u32) -> String {
    let mut one = EmuellaJ2kMj2PresentedV0::default();
    // SAFETY: The handle is live, and the output is local storage.
    let shown = call(|error| unsafe {
        emuella_j2k_mj2_movie_sample_at(movie.handle(), track, time, timescale, &mut one, error)
    });
    if let Err(error) = shown {
        assert_eq!(one.struct_size, 0);
        return refused(error);
    }
    check_prefix!(one);
    assert_eq!(one.reserved_bytes, [0; 6]);
    format!(
        "shown {} {} {} {} {}\n",
        one.media_time,
        one.edit,
        sample_answer(&one.sample),
        one.is_shown,
        one.has_edit
    )
}

fn samples_answer(movie: &Open, track: &EmuellaJ2kMj2TrackV0) -> String {
    let (id, handle, count) = (track.id, movie.handle(), track.sample_count as usize);
    let mut samples = vec![EmuellaJ2kMj2SampleV0::default(); count];
    let output = samples.as_mut_ptr();
    // SAFETY: The handle is live, and the output has that many structures.
    let listed =
        call(|error| unsafe { emuella_j2k_mj2_movie_sample(handle, id, 0, count, output, error) });
    if let Err(error) = listed {
        assert_eq!(track.has_samples, 0);
        return refused(error);
    }
    assert_eq!(track.has_samples, 1);
    let total = samples.iter().map(|one| one.data_bytes).sum();
    // SAFETY: The handle is live, and the storage is of the size given.
    let data = copied(total, |to, capacity, error| unsafe {
        emuella_j2k_mj2_movie_copy_samples(handle, id, 0, count, to, capacity, error)
    });
    let mut at = 0;
    let mut text = String::new();
    for one in &samples {
        // Each alone is what it is among all of them.
        // SAFETY: As above.
        let alone = copied(one.data_bytes, |to, capacity, error| unsafe {
            emuella_j2k_mj2_movie_copy_samples(handle, id, one.index, 1, to, capacity, error)
        });
        assert_eq!(alone, data[at..at + one.data_bytes]);
        at += one.data_bytes;
        text += &format!("sample {}\n", sample_answer(one));
    }
    text += &format!("bytes {}\n", jpx_hex(&data));
    let (times, step, timescale) = MJ2_ANSWER_TIMES;
    for index in 0..times {
        text += &shown_answer(movie, id, index * step, timescale);
    }
    text
}

fn picture(
    movie: &Open,
    track: u32,
    index: u32,
    picture: u8,
    request: &EmuellaJ2kContainerDecodeRequestV0,
    icc: Option<&EmuellaJ2kIccOptionsV0>,
) -> Result<String, *mut EmuellaJ2kError> {
    let mut image = ptr::dangling_mut();
    let icc = icc.map_or(ptr::null(), ptr::from_ref);
    // SAFETY: The handle is live, and the rest is disjoint local storage.
    let decoded = call(|error| unsafe {
        let (movie, image) = (movie.handle(), &mut image);
        emuella_j2k_mj2_movie_decode(movie, track, index, picture, request, icc, image, error)
    });
    assert_eq!(decoded.is_ok(), !image.is_null());
    decoded.map(|()| image_answer(image))
}

fn frame_answers(movie: &Open, track: u32, index: u32) -> String {
    let mut text = String::new();
    for number in 0..MJ2_ANSWER_PICTURES.len() as u8 {
        for case in &MJ2_ANSWER_CASES {
            let request = container_request_for(case);
            let image = picture(movie, track, index, number, &request, None);
            text += &image.unwrap_or_else(refused);
        }
    }
    text
}

fn descriptions_answer(movie: &Open, track: &EmuellaJ2kMj2TrackV0) -> String {
    let (handle, id) = (movie.handle(), track.id);
    // SAFETY: The handle is live, and the output has that many structures.
    let entries = list(track.description_count, |first, count, to, error| unsafe {
        emuella_j2k_mj2_movie_description(handle, id, first, count, to, error)
    });
    let mut text = String::new();
    for (index, one) in entries.iter().enumerate() {
        text += &description_answer(one);
        if one.format != EMUELLA_J2K_MJ2_FORMAT_MOTION_JPEG_2000 {
            continue;
        }
        let sizes = [one.jp2_header_bytes, one.prefix_bytes, one.profiles_bytes];
        let data = [0, 1, 2].map(|data| {
            // SAFETY: As above, for the storage of the size given.
            let bytes = copied(sizes[usize::from(data)], |to, capacity, error| unsafe {
                emuella_j2k_mj2_movie_copy_description_data(
                    handle, id, index, data, to, capacity, error,
                )
            });
            jpx_hex(&bytes)
        });
        text += &format!("data {}\n", data.join(" "));
    }
    text
}

/// What `mj2_answers` says, from the ABI.
pub(crate) fn answers(bytes: &[u8]) -> String {
    let movie = match open_source(&mut general_source(bytes), None) {
        Ok(movie) => movie,
        Err(error) => return refused(error),
    };
    let handle = movie.handle();
    // SAFETY: The handle is live in every call, and each output is of the size given.
    let (info, brands, tracks) = unsafe {
        let info: EmuellaJ2kMj2MovieInfoV0 =
            given(|to, error| emuella_j2k_mj2_movie_info(handle, to, error));
        let brands = copied(info.compatible_brand_count * 4, |to, capacity, error| {
            emuella_j2k_mj2_movie_copy_compatible_brands(handle, to, capacity, error)
        });
        let tracks = list(info.track_count, |first, count, to, error| {
            emuella_j2k_mj2_movie_track(handle, first, count, to, error)
        });
        (info, brands, tracks)
    };
    check_prefix!(info);
    assert_eq!(info.reserved_bytes, [0; 5]);
    let mut text = format!(
        "movie {} {} {} {} {} {} {} {} {} {} {}\n",
        info.compatible_brand_count,
        info.track_count,
        info.duration,
        info.creation_time,
        info.modification_time,
        info.timescale,
        info.rate,
        matrix_answer(info.matrix),
        info.volume,
        info.has_duration,
        jpx_hex(&brands),
    );
    for track in &tracks {
        text += &track_answer(track);
        // SAFETY: As above.
        let edits = list(track.edit_count, |first, count, to, error| unsafe {
            emuella_j2k_mj2_movie_edit(handle, track.id, first, count, to, error)
        });
        for one in edits {
            assert_eq!(one.reserved_bytes, [0; 7]);
            text += &format!("edit {} {} {}\n", one.duration, one.media_time, one.kind);
        }
        text += &descriptions_answer(&movie, track);
        text += &samples_answer(&movie, track);
        if track.media == EMUELLA_J2K_MJ2_MEDIA_VIDEO {
            for index in 0..track.sample_count {
                text += &frame_answers(&movie, track.id, index);
            }
        }
    }
    text
}

#[test]
fn a_movie_says_what_the_facade_says() {
    let mut text = String::new();
    for file in mj2_fixtures(&grey_icc_profile()) {
        let expected = mj2_answers(&file.bytes);
        assert_eq!(answers(&file.bytes), expected, "{}", file.name);
        text += &expected;
    }
    // The fixtures have each kind of answer.
    for (line, least) in [
        ("track ", 13),
        ("edit ", 6),
        ("description ", 12),
        ("sample ", 44),
        ("shown ", 150),
        ("image ", 90),
        ("refused 1 0 ", 250),
        ("refused 2 0 ", 9),
        ("refused 3 1 ", 7),
        ("refused 3 3 ", 12),
    ] {
        let lines = text.lines().filter(|one| one.starts_with(line)).count();
        assert!(lines >= least, "{lines} of {line}");
    }
    assert!(text.contains("\nshown 0 0 0 0 0 0 0 0 0 0 0\n"));
}

/// Damage gives what the facade gives: a refusal, or a movie that is as wrong as
/// the file.
#[test]
fn damaged_files_are_what_the_facade_says() {
    let mut outcomes = [0; 2];
    for (name, step) in [("described", 43), ("fields", 17), ("prefixed", 7)] {
        let bytes = fixture(name);
        let mut check = |bytes: &[u8]| {
            let expected = mj2_answers(bytes);
            outcomes[usize::from(expected.starts_with("refused"))] += 1;
            assert_eq!(answers(bytes), expected, "{name}");
        };
        for length in (0..bytes.len()).step_by(step * 11) {
            check(&bytes[..length]);
        }
        let mut changed = bytes.clone();
        for at in (0..bytes.len()).step_by(step) {
            changed[at] = [0, 1, 0xff][at % 3];
            check(&changed);
            changed[at] = bytes[at];
        }
    }
    assert!(outcomes.iter().all(|&count| count > 20), "{outcomes:?}");
}

#[test]
fn a_file_is_read_once_and_its_length_is_bounded_first() {
    let bytes = fixture("plain");
    let options = |max_file_bytes| EmuellaJ2kContainerOptionsV0 {
        struct_size: size_of::<EmuellaJ2kContainerOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        max_file_bytes,
    };
    let outcome = |source: &mut TestSource, options: &_| {
        as_refusal(open_source(source, Some(options)).map(|_| ()))
    };
    let mut source = general_source(&bytes);
    let length = bytes.len() as u64;
    assert_eq!(outcome(&mut source, &options(length - 1)), Err(LIMITED));
    assert!(source.reads.lock().unwrap().is_empty());
    assert_eq!(outcome(&mut source, &options(length)), Ok(()));
    assert_eq!(*source.reads.lock().unwrap(), [(0, bytes.len())]);
    for wrong in [
        EmuellaJ2kContainerOptionsV0 {
            struct_size: 8,
            ..options(length)
        },
        EmuellaJ2kContainerOptionsV0 {
            abi_version: 1,
            ..options(length)
        },
        EmuellaJ2kContainerOptionsV0 {
            reserved: 1,
            ..options(length)
        },
    ] {
        assert_eq!(outcome(&mut source, &wrong), Err(INVALID));
    }
    source.fail_reads = true;
    let failed = [EMUELLA_J2K_STATUS_SOURCE_IO as u8, 0];
    assert_eq!(outcome(&mut source, &options(length)), Err(failed));
}

/// Every list and copy is whole or nothing, wherever it starts.
#[test]
fn lists_have_the_entries_asked_for_or_none() {
    let movie = open(&fixture("described"));
    let handle = movie.handle();
    let blank = EmuellaJ2kMj2SampleV0 {
        offset: 77,
        ..Default::default()
    };
    // SAFETY: The handle is live, and the output has room for one more than is asked for.
    let samples = |first: u32, count: usize| {
        let mut to = vec![blank; count.min(20) + 1];
        let output = to.as_mut_ptr();
        let outcome = refusal(|error| unsafe {
            emuella_j2k_mj2_movie_sample(handle, 2, first, count, output, error)
        });
        assert!(outcome.is_ok() || to.iter().all(|one| *one == blank));
        assert_eq!(to.pop(), Some(blank));
        outcome.map(|()| to)
    };
    let all = samples(0, 17).unwrap();
    for first in 0..=17 {
        for count in 0..=17 - first {
            let expected = &all[first..first + count];
            assert_eq!(samples(first as u32, count).unwrap(), expected);
        }
        assert_eq!(samples(first as u32, 18 - first), Err(INVALID));
    }
    for (first, count) in [(18, 0), (u32::MAX, 1), (0, usize::MAX), (17, usize::MAX)] {
        assert_eq!(samples(first, count), Err(INVALID));
        // SAFETY: The handle is live, and nothing is copied.
        let copy = refusal(|error| unsafe {
            let to = ptr::null_mut();
            emuella_j2k_mj2_movie_copy_samples(handle, 2, first, count, to, 0, error)
        });
        assert_eq!(copy, Err(INVALID));
    }
    // Nothing needs no storage, and something does.
    let outcomes = [0, 1].map(|count| {
        let to = ptr::null_mut();
        // SAFETY: The handle is live, and null is refused before it is written.
        unsafe {
            let bytes = usize::MAX * count;
            [
                refusal(|error| emuella_j2k_mj2_movie_track(handle, 0, count, to, error)),
                refusal(|error| {
                    emuella_j2k_mj2_movie_edit(handle, 1, 0, count, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    emuella_j2k_mj2_movie_description(handle, 1, 0, count, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    emuella_j2k_mj2_movie_sample(handle, 1, 0, count, ptr::null_mut(), error)
                }),
                refusal(|error| {
                    let to = ptr::null_mut();
                    emuella_j2k_mj2_movie_copy_samples(handle, 1, 0, count, to, bytes, error)
                }),
            ]
        }
    });
    assert_eq!(outcomes, [[Ok(()); 5], [Err(INVALID); 5]]);
    for (first, count) in [(3, 1), (0, 4), (usize::MAX, 1), (1, usize::MAX)] {
        let (mut track, mut edit) = Default::default();
        let mut entry = EmuellaJ2kMj2DescriptionV0::default();
        // SAFETY: The handle is live, and what is not in a list is refused before a write.
        let outcomes = unsafe {
            [
                refusal(|to| emuella_j2k_mj2_movie_track(handle, first, count, &mut track, to)),
                refusal(|to| emuella_j2k_mj2_movie_edit(handle, 1, first, count, &mut edit, to)),
                refusal(|error| {
                    let to = &mut entry;
                    emuella_j2k_mj2_movie_description(handle, 1, first, count, to, error)
                }),
            ]
        };
        assert_eq!(outcomes, [Err(INVALID); 3]);
        assert_eq!(
            (track.struct_size, edit.duration, entry.struct_size),
            (0, 0, 0)
        );
    }
}

/// The outcome of each function with these arguments.
fn outcomes(movie: *const EmuellaJ2kMj2Movie, track: u32, frame: u32) -> [Result<(), Refusal>; 9] {
    let request = container_request_for(&MJ2_ANSWER_CASES[0]);
    let mut brands = [0; 8];
    let mut header = [0; 200];
    let mut data = vec![0; 1 << 12];
    let mut image = ptr::null_mut();
    let (mut info, mut entry) = Default::default();
    let (mut one, mut edit, mut sample) = Default::default();
    let none = ptr::null();
    // SAFETY: The handle is null or live, and each output is local storage of the size
    // that is passed.
    unsafe {
        [
            refusal(|error| emuella_j2k_mj2_movie_info(movie, &mut info, error)),
            refusal(|error| {
                let to = brands.as_mut_ptr();
                emuella_j2k_mj2_movie_copy_compatible_brands(movie, to, 8, error)
            }),
            refusal(|error| emuella_j2k_mj2_movie_track(movie, 0, 1, &mut one, error)),
            refusal(|error| emuella_j2k_mj2_movie_edit(movie, track, 0, 1, &mut edit, error)),
            refusal(|error| {
                emuella_j2k_mj2_movie_description(movie, track, 0, 1, &mut entry, error)
            }),
            refusal(|error| {
                let to = header.as_mut_ptr();
                emuella_j2k_mj2_movie_copy_description_data(movie, track, 0, 0, to, 200, error)
            }),
            refusal(|error| {
                emuella_j2k_mj2_movie_sample(movie, track, frame, 1, &mut sample, error)
            }),
            refusal(|error| {
                let to = data.as_mut_ptr();
                emuella_j2k_mj2_movie_copy_samples(movie, track, frame, 1, to, data.len(), error)
            }),
            refusal(|error| {
                let to = &mut image;
                let status =
                    emuella_j2k_mj2_movie_decode(movie, track, frame, 0, &request, none, to, error);
                emuella_j2k_image_destroy(image);
                status
            }),
        ]
    }
}

#[test]
fn numbers_and_pointers_are_validated() {
    let movie = open(&fixture("described"));
    let handle = movie.handle();
    assert_eq!(outcomes(handle, 1, 0), [Ok(()); 9]);
    assert_eq!(outcomes(ptr::null(), 1, 0), [Err(INVALID); 9]);
    for track in [0, 4, u32::MAX] {
        let missing = outcomes(handle, track, 0);
        assert_eq!(missing[..3], [Ok(()); 3]);
        assert_eq!(missing[3..], [Err(INVALID); 6]);
    }
    assert_eq!(outcomes(handle, 1, 3)[6..], [Err(INVALID); 3]);
    // Audio has neither edits, here, nor bytes to its sample entry, nor frames.
    let audio = outcomes(handle, 2, 0);
    assert_eq!(audio[3..6], [Err(INVALID), Ok(()), Err(INVALID)]);
    assert_eq!(audio[6..8], [Ok(()); 2]);
    assert_eq!(audio[8].unwrap_err()[0], UNSUPPORTED_STATUS);

    let request = container_request_for(&MJ2_ANSWER_CASES[0]);
    let mut wrong = vec![
        (5, request, None),
        (u8::MAX, request, None),
        (
            0,
            EmuellaJ2kContainerDecodeRequestV0 {
                struct_size: 8,
                ..request
            },
            None,
        ),
        (
            0,
            EmuellaJ2kContainerDecodeRequestV0 {
                abi_version: 1,
                ..request
            },
            None,
        ),
        (
            0,
            EmuellaJ2kContainerDecodeRequestV0 { mode: 9, ..request },
            None,
        ),
    ];
    let icc = icc_options_of()[1].unwrap();
    wrong.push((
        0,
        request,
        Some(EmuellaJ2kIccOptionsV0 {
            any_profile_intent: 9,
            ..icc
        }),
    ));
    for (number, request, icc) in wrong {
        let decoded = picture(&movie, 1, 0, number, &request, icc.as_ref());
        assert_eq!(as_refusal(decoded), Err(INVALID));
    }
    let request = container_request_for(&MJ2_ANSWER_CASES[2]);
    let expected = as_refusal(picture(&movie, 1, 0, 0, &request, None));
    assert_eq!(
        as_refusal(picture(&movie, 1, 0, 0, &request, Some(&icc))),
        expected
    );

    let descriptor = source_descriptor(&mut general_source(&[]));
    let none = ptr::null();
    let mut to = ptr::dangling_mut();
    let mut byte = 0;
    // SAFETY: Null pointers are refused before access; the rest is live or local storage.
    let refusals = unsafe {
        [
            refusal(|error| {
                emuella_j2k_mj2_movie_create_positioned(none, none.cast(), &mut to, error)
            }),
            refusal(|error| {
                let to = ptr::null_mut();
                emuella_j2k_mj2_movie_create_positioned(&descriptor, none.cast(), to, error)
            }),
            refusal(|error| emuella_j2k_mj2_movie_info(handle, ptr::null_mut(), error)),
            refusal(|error| {
                let to = ptr::null_mut();
                emuella_j2k_mj2_movie_copy_compatible_brands(handle, to, 8, error)
            }),
            refusal(|error| {
                emuella_j2k_mj2_movie_sample_at(handle, 1, 0, 1, ptr::null_mut(), error)
            }),
            refusal(|error| {
                let to = ptr::null_mut();
                emuella_j2k_mj2_movie_decode(handle, 1, 0, 0, &request, ptr::null(), to, error)
            }),
            refusal(|error| {
                let to = &raw mut byte;
                emuella_j2k_mj2_movie_copy_description_data(handle, 1, 0, 3, to, 1, error)
            }),
        ]
    };
    assert_eq!(refusals, [Err(INVALID); 7]);
    assert!(to.is_null());
    assert!(shown_answer(&movie, 1, 0, 0).starts_with("refused 1 0 "));
    // SAFETY: Null is no handle, and nothing is done with it.
    unsafe { emuella_j2k_mj2_movie_destroy(ptr::null_mut()) };
}

#[test]
fn limits_on_samples_are_those_of_the_facade() {
    let bytes = fixture("fields");
    let read = Mj2Movie::read(&bytes).unwrap();
    let movie = open(&bytes);
    let mut allowed = 0;
    for maximum in [1, 16, 31, 32, 63, 64, 95, 96, 192, u64::MAX] {
        for case in &MJ2_ANSWER_CASES {
            let mut request = container_request_for(case);
            request.max_output_samples = maximum;
            let options = case.partial_options();
            let limits = options.limits.with_max_output_samples(maximum);
            let options = options.with_limits(limits);
            let planar = DecodeOptions::default()
                .with_target_layout(ComponentLayout::Planar)
                .with_limits(limits);
            let frame = read.tracks[0].frame(1).unwrap().unwrap();
            let expected = match (case.rendered, case.region) {
                (false, _) => frame.decode_partial(Mj2Picture::Frame, &options),
                (true, None) => frame.decode(Mj2Picture::Frame, &planar),
                (true, Some(_)) => frame.decode_rendered_partial(Mj2Picture::Frame, &options),
            };
            let expected = expected.map(|image| crate::tests::jpx_image_answer(&Ok(image)));
            let expected = expected.map_err(|error| expected_refusal(&error));
            let actual = as_refusal(picture(&movie, 1, 1, 0, &request, None));
            allowed += usize::from(actual.is_ok());
            assert_eq!(actual, expected, "{maximum}");
        }
    }
    assert!((4..36).contains(&allowed), "{allowed}");
}

#[test]
fn threads_share_a_movie_and_images_outlive_it() {
    let bytes = fixture("described");
    let expected = answers(&bytes);
    let movie = open(&bytes);
    let frames = [0, 1, 2].map(|index| frame_answers(&movie, 1, index));
    let start = Barrier::new(6);
    std::thread::scope(|scope| {
        for index in 0..6 {
            let (movie, start, frames, expected, bytes) =
                (&movie, &start, &frames, &expected, &bytes);
            scope.spawn(move || {
                start.wait();
                assert_eq!(
                    frame_answers(movie, 1, index % 3),
                    frames[index as usize % 3]
                );
                assert_eq!(&answers(bytes), expected);
            });
        }
    });
    let request = container_request_for(&ContainerCase {
        ..MJ2_ANSWER_CASES[0]
    });
    let mut image = ptr::null_mut();
    // SAFETY: The handle is live, and the output is local storage.
    let status = unsafe {
        let none = ptr::null();
        let error = ptr::null_mut();
        emuella_j2k_mj2_movie_decode(movie.handle(), 1, 0, 0, &request, none, &mut image, error)
    };
    assert_eq!(status, 0);
    drop(movie);
    assert!(frames[0].starts_with(&image_answer(image)));
}

#[test]
fn a_panic_is_contained_and_the_movie_goes_on() {
    let movie = open(&fixture("plain"));
    let request = container_request_for(&MJ2_ANSWER_CASES[0]);
    let expected = as_refusal(picture(&movie, 1, 0, 0, &request, None));
    FORCE_DECODE_PANIC.with(|force| force.set(true));
    assert_eq!(
        as_refusal(picture(&movie, 1, 0, 0, &request, None)),
        Err([EMUELLA_J2K_STATUS_PANIC as u8, 0])
    );
    assert_eq!(
        as_refusal(picture(&movie, 1, 0, 0, &request, None)),
        expected
    );
}
