//! The codestreams, layers and pictures of a JPX file are the facade's, in any
//! order of calls and on any threads.

use super::*;
use crate::jpx::tests::{INVALID, Open, Refusal, call, fixture, open, refusal, refused};
use crate::tests::{JPX_ANSWER_PICTURES, expected_refusal, jpx_hex, jpx_image_answer};
use emuella_j2k::{JpxLimits, compose_jpx, read_jpx};
use static_assertions::assert_impl_all;
use std::sync::{
    Barrier,
    atomic::{AtomicPtr, AtomicUsize, Ordering},
};

assert_impl_all!(FramesState: Send, Sync);

/// Pictures, which any thread can ask for.
struct Frames(AtomicPtr<EmuellaJ2kJpxFrames>);

impl Frames {
    fn handle(&self) -> *const EmuellaJ2kJpxFrames {
        self.0.load(Ordering::Relaxed)
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        // SAFETY: Every call on the handle has returned.
        unsafe { emuella_j2k_jpx_frames_destroy(*self.0.get_mut()) };
    }
}

fn options_of(max_output_samples: u64) -> EmuellaJ2kJpxDecodeOptionsV0 {
    EmuellaJ2kJpxDecodeOptionsV0 {
        struct_size: size_of::<EmuellaJ2kJpxDecodeOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        max_output_samples,
        ..Default::default()
    }
}

fn frame_options_of([instructions, samples, held]: [u64; 3]) -> EmuellaJ2kJpxFrameOptionsV0 {
    EmuellaJ2kJpxFrameOptionsV0 {
        struct_size: size_of::<EmuellaJ2kJpxFrameOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        reserved: 0,
        max_frame_instructions: instructions,
        max_frame_samples: samples,
        max_held_samples: held,
    }
}

/// The options that `jpx_answer_options` has.
pub(crate) fn icc_options_of() -> [Option<EmuellaJ2kIccOptionsV0>; 2] {
    let any = EmuellaJ2kIccOptionsV0 {
        struct_size: size_of::<EmuellaJ2kIccOptionsV0>(),
        abi_version: EMUELLA_J2K_ABI_VERSION,
        any_profile_intent: EMUELLA_J2K_ICC_INTENT_MEDIA_RELATIVE_COLORIMETRIC,
        black_point_compensation: 1,
        ..Default::default()
    };
    [None, Some(any)]
}

fn pointer<T>(value: Option<&T>) -> *const T {
    value.map_or(ptr::null(), ptr::from_ref)
}

/// What an image has, as `jpx_image_answer` writes it. The image is destroyed.
pub(crate) fn image_answer(image: *mut EmuellaJ2kImage) -> String {
    let mut info = EmuellaJ2kImageInfoV0::default();
    let mut model = 0;
    // SAFETY: The image is live, and released once; the rest is local storage.
    let answer = unsafe {
        assert_eq!(emuella_j2k_image_info(image, &mut info, ptr::null_mut()), 0);
        assert_eq!(
            emuella_j2k_image_color_model(image, &mut model, ptr::null_mut()),
            0
        );
        let state = handle_ref::<EmuellaJ2kImage, ImageState>(image, "image");
        jpx_image_answer(&Ok(state.ok().unwrap().image.clone()))
    };
    // SAFETY: As above.
    unsafe { emuella_j2k_image_destroy(image) };
    let first = format!(
        "image {model} {} {} {}\n",
        info.width, info.height, info.component_count
    );
    assert!(answer.starts_with(&first), "{first}{answer}");
    answer
}

pub(crate) fn codestream_bytes(file: &Open, index: usize) -> String {
    let mut encoded = ptr::dangling_mut();
    // SAFETY: The file is live, and the outputs are local storage.
    let read = call(|error| unsafe {
        emuella_j2k_jpx_file_read_codestream(file.handle(), index, &mut encoded, error)
    });
    if let Err(error) = read {
        assert!(encoded.is_null());
        return refused(error);
    }
    let mut size = 0;
    // SAFETY: The handle is live, and released once.
    unsafe {
        assert_eq!(
            emuella_j2k_encoded_size(encoded, &mut size, ptr::null_mut()),
            0
        );
        let mut bytes = vec![0; size];
        let to = bytes.as_mut_ptr();
        assert_eq!(
            emuella_j2k_encoded_copy(encoded, to, size, ptr::null_mut()),
            0
        );
        emuella_j2k_encoded_destroy(encoded);
        format!("bytes {}\n", jpx_hex(&bytes))
    }
}

fn layer_image(
    file: &Open,
    index: usize,
    options: Option<&EmuellaJ2kJpxDecodeOptionsV0>,
    icc: Option<&EmuellaJ2kIccOptionsV0>,
) -> Result<String, *mut EmuellaJ2kError> {
    let mut image = ptr::dangling_mut();
    let (options, icc) = (pointer(options), pointer(icc));
    // SAFETY: The file is live, and the rest is disjoint local storage.
    let decoded = call(|error| unsafe {
        emuella_j2k_jpx_file_decode_layer(file.handle(), index, options, icc, &mut image, error)
    });
    assert_eq!(decoded.is_ok(), !image.is_null());
    decoded.map(|()| image_answer(image))
}

pub(crate) fn layer_images(file: &Open, index: usize) -> String {
    let images = icc_options_of().map(|icc| {
        let image = layer_image(file, index, None, icc.as_ref());
        image.unwrap_or_else(refused)
    });
    images.concat()
}

fn frames_create(
    file: &Open,
    thread: usize,
    options: Option<&EmuellaJ2kJpxDecodeOptionsV0>,
    icc: Option<&EmuellaJ2kIccOptionsV0>,
    limits: Option<&EmuellaJ2kJpxFrameOptionsV0>,
) -> Result<Frames, *mut EmuellaJ2kError> {
    let mut frames = ptr::dangling_mut();
    let (options, icc, limits) = (pointer(options), pointer(icc), pointer(limits));
    // SAFETY: The file is live, and the rest is disjoint local storage.
    let created = call(|error| unsafe {
        let file = file.handle();
        emuella_j2k_jpx_frames_create(file, thread, options, icc, limits, &mut frames, error)
    });
    assert_eq!(created.is_ok(), !frames.is_null());
    created.map(|()| Frames(AtomicPtr::new(frames)))
}

/// The next picture as `jpx_answers` writes it, or an empty text after the last.
fn next(frames: &Frames) -> Result<String, *mut EmuellaJ2kError> {
    let mut image = ptr::dangling_mut();
    let mut info = EmuellaJ2kJpxFrameInfoV0 {
        duration: 77,
        ..Default::default()
    };
    // SAFETY: The handle is live, and the outputs are disjoint local storage.
    call(|error| unsafe {
        emuella_j2k_jpx_frames_next(frames.handle(), &mut image, &mut info, error)
    })?;
    if image.is_null() {
        assert_eq!((info.struct_size, info.duration), (0, 0));
        return Ok(String::new());
    }
    assert_eq!(info.struct_size, size_of::<EmuellaJ2kJpxFrameInfoV0>());
    assert_eq!(
        (info.abi_version, info.reserved),
        (EMUELLA_J2K_ABI_VERSION, 0)
    );
    assert_eq!(info.reserved_bytes, [0; 6]);
    let (duration, start) = (info.duration, info.start);
    let (timed, started) = (info.has_duration, info.has_start);
    let image = image_answer(image);
    Ok(format!(
        "picture {duration} {start} {timed} {started}\n{image}"
    ))
}

pub(crate) fn threads(file: &Open) -> String {
    let mut answer = String::new();
    for thread in 0..=file.info.presentation_thread_count + 1 {
        for icc in icc_options_of() {
            answer += &format!("thread {thread}\n");
            let frames = match frames_create(file, thread, None, icc.as_ref(), None) {
                Ok(frames) => frames,
                Err(error) => {
                    answer += &refused(error);
                    continue;
                }
            };
            let mut last = "more\n";
            for _ in 0..JPX_ANSWER_PICTURES {
                let picture = next(&frames).unwrap_or_else(refused);
                if picture.is_empty() {
                    last = "end\n";
                    break;
                }
                answer += &picture;
            }
            answer += last;
        }
    }
    answer
}

pub(crate) fn as_refusal<T>(answer: Result<T, *mut EmuellaJ2kError>) -> Result<T, Refusal> {
    // SAFETY: A failed call publishes one live error handle.
    answer.map_err(|error| unsafe { crate::tests::take_refusal(error) })
}

#[test]
fn pictures_outlive_the_file_and_images_outlive_both() {
    let expected = fixture("presented");
    let expected = threads(&open(&expected));
    let file = open(&fixture("presented"));
    let frames = frames_create(&file, 1, None, None, None).ok().unwrap();
    let first = next(&frames).ok().unwrap();
    let mut image = ptr::null_mut();
    let mut encoded = ptr::null_mut();
    // SAFETY: The file is live, and the outputs are disjoint local storage.
    unsafe {
        let (file, none) = (file.handle(), ptr::null_mut());
        let decoded =
            emuella_j2k_jpx_file_decode_layer(file, 0, ptr::null(), ptr::null(), &mut image, none);
        let read = emuella_j2k_jpx_file_read_codestream(file, 0, &mut encoded, none);
        assert_eq!((decoded, read), (0, 0));
    }
    drop(file);
    let second = next(&frames).ok().unwrap();
    drop(frames);
    assert!(expected.contains(&(first + &second)));
    assert!(image_answer(image).starts_with("image 1 3 2 1\n"));
    // SAFETY: The handle is live, and released once.
    unsafe { emuella_j2k_encoded_destroy(encoded) };
}

/// Pictures of several threads, taken by turns, are those that each gives by
/// itself, and a refused call takes none.
#[test]
fn presentations_do_not_disturb_one_another() {
    let file = open(&fixture("presented"));
    let all = |thread| {
        let frames = frames_create(&file, thread, None, None, None).ok().unwrap();
        let pictures = (0..JPX_ANSWER_PICTURES).map(|_| as_refusal(next(&frames)));
        pictures.collect::<Vec<_>>()
    };
    let expected = [all(0), all(1), all(2)];
    let frames = [0, 1, 2].map(|thread| {
        let frames = frames_create(&file, thread, None, None, None);
        frames.ok().unwrap()
    });
    for index in 0..JPX_ANSWER_PICTURES {
        for (frames, expected) in frames.iter().zip(&expected) {
            for wrong in 0..3 {
                let mut image = ptr::null_mut();
                let mut info = EmuellaJ2kJpxFrameInfoV0::default();
                let handle: *const _ = if wrong == 0 {
                    ptr::null()
                } else {
                    frames.handle()
                };
                let to = if wrong == 1 {
                    ptr::null_mut()
                } else {
                    &raw mut image
                };
                let when = if wrong == 2 {
                    ptr::null_mut()
                } else {
                    &raw mut info
                };
                // SAFETY: Null pointers are refused, and the rest is live or local storage.
                let called = refusal(|error| unsafe {
                    emuella_j2k_jpx_frames_next(handle, to, when, error)
                });
                assert_eq!(called, Err(INVALID));
            }
            assert_eq!(as_refusal(next(frames)), expected[index]);
        }
    }
    // The second ends in a refusal, and has none after it.
    assert!(expected[2].contains(&Err([2, 0])));
    assert_eq!(expected[2].last(), Some(&Ok(String::new())));
}

/// Each picture goes to one of the threads that ask, in order, while others
/// decode layers of the same file.
#[test]
fn any_thread_can_ask() {
    let file = open(&fixture("presented"));
    let all = frames_create(&file, 0, None, None, None).ok().unwrap();
    let mut expected = Vec::new();
    loop {
        let picture = next(&all).ok().unwrap();
        if picture.is_empty() {
            break;
        }
        expected.push(picture);
    }
    let frames = frames_create(&file, 0, None, None, None).ok().unwrap();
    let layers = layer_images(&file, 1);
    let (start, taken) = (Barrier::new(4), AtomicUsize::new(0));
    let mut given = std::thread::scope(|scope| {
        let threads = [(); 4].map(|()| {
            scope.spawn(|| {
                start.wait();
                let mut given = Vec::new();
                loop {
                    let picture = next(&frames).ok().unwrap();
                    if picture.is_empty() {
                        return given;
                    }
                    taken.fetch_add(1, Ordering::Relaxed);
                    given.push(picture);
                    assert_eq!(layer_images(&file, 1), layers);
                }
            })
        });
        let given = threads.map(|thread| thread.join().unwrap());
        given.concat()
    });
    assert_eq!(taken.into_inner(), expected.len());
    given.sort();
    expected.sort();
    assert_eq!(given, expected);
}

#[test]
fn the_limits_on_samples_are_those_of_the_facade() {
    let bytes = fixture("described");
    let read = read_jpx(&bytes, &JpxLimits::default()).unwrap();
    let file = open(&bytes);
    let mut allowed = 0;
    for maximum in [1, 31, 32, 48, 1 << 20, u64::MAX] {
        for layer in 0..6 {
            let limits = DecodeLimits::default().with_max_output_samples(maximum);
            let options = DecodeOptions::default().with_limits(limits);
            let expected = decode_jpx_layer(&read, layer, &options);
            let expected = expected.map(|image| jpx_image_answer(&Ok(image)));
            let expected = expected.map_err(|error| expected_refusal(&error));
            let options = EmuellaJ2kJpxDecodeOptionsV0 {
                max_threads: 1,
                ..options_of(maximum)
            };
            let actual = as_refusal(layer_image(&file, layer, Some(&options), None));
            allowed += usize::from(actual.is_ok());
            assert_eq!(actual, expected, "{maximum} {layer}");
        }
    }
    assert!((1..30).contains(&allowed));
}

#[test]
fn the_limits_on_pictures_are_those_of_the_facade() {
    let bytes = fixture("presented");
    let read = read_jpx(&bytes, &JpxLimits::default()).unwrap();
    let file = open(&bytes);
    let mut outcomes = [0; 3];
    for given in [
        [0, 0, 0],
        [1, 0, 0],
        [2, 0, 0],
        [0, 1, 0],
        [0, 60, 0],
        [0, 1000, 0],
        [0, 0, 1],
        [0, 0, 24],
        [3, 1000, 24],
        [u64::MAX; 3],
    ] {
        let mut limits = JpxFrameLimits::default();
        let or = |value: u64, default| if value == 0 { default } else { value };
        limits.max_frame_instructions = or(given[0], limits.max_frame_instructions);
        limits.max_frame_samples = or(given[1], limits.max_frame_samples);
        limits.max_held_samples = or(given[2], limits.max_held_samples);
        let expected = compose_jpx(&read, &DecodeOptions::default(), &limits).unwrap();
        let frames = frames_create(&file, 0, None, None, Some(&frame_options_of(given)));
        let frames = frames.ok().unwrap();
        for expected in expected {
            match (expected, next(&frames)) {
                (Ok(expected), Ok(actual)) => {
                    outcomes[0] += 1;
                    assert!(actual.ends_with(&jpx_image_answer(&Ok(expected.image))));
                }
                (Err(expected), Err(actual)) => {
                    outcomes[1] += 1;
                    let actual = refused(actual);
                    assert_eq!(expected_refusal(&expected), [5, 0]);
                    assert_eq!(actual, format!("refused 5 0 {expected}\n"));
                }
                (expected, actual) => panic!("{given:?} {expected:?} {}", actual.is_ok()),
            }
        }
        for _ in 0..2 {
            outcomes[2] += 1;
            assert_eq!(as_refusal(next(&frames)), Ok(String::new()));
        }
    }
    assert!(outcomes.iter().all(|&count| count > 3), "{outcomes:?}");
}

#[test]
fn options_are_validated() {
    let file = open(&fixture("presented"));
    let (decode, limits) = (options_of(0), frame_options_of([0; 3]));
    let [_, Some(icc)] = icc_options_of() else {
        unreachable!()
    };
    for wrong in [
        EmuellaJ2kJpxDecodeOptionsV0 {
            struct_size: decode.struct_size - 1,
            ..decode
        },
        EmuellaJ2kJpxDecodeOptionsV0 {
            abi_version: 1,
            ..decode
        },
        EmuellaJ2kJpxDecodeOptionsV0 {
            reserved: 1,
            ..decode
        },
        EmuellaJ2kJpxDecodeOptionsV0 {
            reserved_word: 1,
            ..decode
        },
    ] {
        assert_eq!(
            as_refusal(layer_image(&file, 0, Some(&wrong), None)),
            Err(INVALID)
        );
        let frames = frames_create(&file, 0, Some(&wrong), None, None);
        assert_eq!(as_refusal(frames.map(|_| ())), Err(INVALID));
    }
    let wrong = EmuellaJ2kIccOptionsV0 {
        any_profile_intent: 9,
        ..icc
    };
    assert_eq!(
        as_refusal(layer_image(&file, 0, None, Some(&wrong))),
        Err(INVALID)
    );
    let frames = frames_create(&file, 0, None, Some(&wrong), None);
    assert_eq!(as_refusal(frames.map(|_| ())), Err(INVALID));
    for wrong in [
        EmuellaJ2kJpxFrameOptionsV0 {
            struct_size: limits.struct_size - 1,
            ..limits
        },
        EmuellaJ2kJpxFrameOptionsV0 {
            abi_version: 1,
            ..limits
        },
        EmuellaJ2kJpxFrameOptionsV0 {
            reserved: 1,
            ..limits
        },
    ] {
        let frames = frames_create(&file, 0, None, None, Some(&wrong));
        assert_eq!(as_refusal(frames.map(|_| ())), Err(INVALID));
    }
    let frames = frames_create(&file, 0, Some(&decode), Some(&icc), Some(&limits));
    assert!(!next(&frames.ok().unwrap()).ok().unwrap().is_empty());
}

#[test]
fn numbers_and_pointers_are_validated() {
    let file = open(&fixture("described"));
    let away = [file.info.codestream_count, usize::MAX];
    for number in away {
        assert!(codestream_bytes(&file, number).starts_with("refused 1 0 "));
        assert_eq!(
            as_refusal(layer_image(&file, number, None, None)),
            Err(INVALID)
        );
        let frames = frames_create(&file, number, None, None, None);
        assert_eq!(as_refusal(frames.map(|_| ())), Err(INVALID));
    }
    let (no_file, one) = (ptr::null(), file.handle());
    let none = ptr::null();
    let (mut encoded, mut image, mut frames) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: Null pointers are refused before access; the rest is live or local storage.
    let refusals = unsafe {
        [
            refusal(|error| emuella_j2k_jpx_file_read_codestream(no_file, 0, &mut encoded, error)),
            refusal(|error| emuella_j2k_jpx_file_read_codestream(one, 0, ptr::null_mut(), error)),
            refusal(|error| {
                emuella_j2k_jpx_file_decode_layer(no_file, 0, none, ptr::null(), &mut image, error)
            }),
            refusal(|error| {
                let to = ptr::null_mut();
                emuella_j2k_jpx_file_decode_layer(one, 0, none, ptr::null(), to, error)
            }),
            refusal(|error| {
                let to = &mut frames;
                emuella_j2k_jpx_frames_create(no_file, 0, none, ptr::null(), ptr::null(), to, error)
            }),
            refusal(|error| {
                let to = ptr::null_mut();
                emuella_j2k_jpx_frames_create(one, 0, none, ptr::null(), ptr::null(), to, error)
            }),
        ]
    };
    assert_eq!(refusals, [Err(INVALID); 6]);
    assert!(encoded.is_null() && image.is_null() && frames.is_null());
    // SAFETY: Null is no handle, and nothing is done with it.
    unsafe { emuella_j2k_jpx_frames_destroy(ptr::null_mut()) };
}

#[test]
fn a_panic_is_contained_and_ends_the_pictures() {
    let contained: Refusal = [EMUELLA_J2K_STATUS_PANIC as u8, 0];
    let file = open(&fixture("presented"));
    let expected = layer_images(&file, 0);
    let frames = frames_create(&file, 0, None, None, None).ok().unwrap();
    assert!(!next(&frames).ok().unwrap().is_empty());
    let panics = || FORCE_DECODE_PANIC.with(|force| force.set(true));
    panics();
    assert_eq!(
        as_refusal(layer_image(&file, 0, None, None)),
        Err(contained)
    );
    panics();
    assert_eq!(as_refusal(next(&frames)), Err(contained));
    assert_eq!(as_refusal(next(&frames)), Ok(String::new()));
    assert_eq!(layer_images(&file, 0), expected);
}
