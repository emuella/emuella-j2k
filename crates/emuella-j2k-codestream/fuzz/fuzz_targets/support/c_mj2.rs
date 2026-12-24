//! Motion JPEG 2000 files through the C interface: reading one by every
//! function, and writing its tracks again.

use crate::c_api::*;

const MOST_TRACKS: usize = 4;
const MOST_ENTRIES: usize = 256;
const MOST_FRAMES: u32 = 2;
const MOST_OUTPUT_SAMPLES: u64 = 1 << 14;

type Movie = Handle<EmuellaJ2kMj2Movie>;

/// A list of a movie, by the function for its range.
macro_rules! entries {
    ($function:ident($movie:expr $(, $of:expr)*), $count:expr, $choices:expr) => {
        list($count, $choices, |first, count, output, error| unsafe {
            $function($movie.get() $(, $of)*, first, count, output, error)
        })
    };
}

fn open(source: &Source) -> Option<(Movie, EmuellaJ2kMj2MovieInfoV0)> {
    let mut options = EmuellaJ2kContainerOptionsV0::stated();
    options.max_file_bytes = 1 << 26;
    let stated = source.stated();
    // SAFETY: Here and below, each input lives until its call returns, and each
    // output has the type and the number of entries that are written.
    let movie = publish(emuella_j2k_mj2_movie_destroy, |output, error| unsafe {
        emuella_j2k_mj2_movie_create_positioned(&stated, &options, output, error)
    })
    .ok()?;
    let mut info: EmuellaJ2kMj2MovieInfoV0 = blank();
    call(|error| unsafe { emuella_j2k_mj2_movie_info(movie.get(), &mut info, error) })
        .expect("a file that was opened");
    Some((movie, info))
}

/// The bytes of samples, or `None` for a format that is not read.
fn sample_bytes(movie: &Movie, track: u32, samples: &[EmuellaJ2kMj2SampleV0]) -> Option<Box<[u8]>> {
    let length = samples.iter().map(|one| one.data_bytes).sum();
    let first = samples.first().map_or(0, |one| one.index);
    let bytes = copied(length, |to, size, error| unsafe {
        let count = samples.len();
        emuella_j2k_mj2_movie_copy_samples(movie.get(), track, first, count, to, size, error)
    });
    match bytes {
        Err(failure) if failure.status == EMUELLA_J2K_STATUS_UNSUPPORTED => None,
        bytes => Some(bytes.expect("the bytes of samples")),
    }
}

/// The first samples of a track that has them.
fn samples(
    movie: &Movie,
    track: &EmuellaJ2kMj2TrackV0,
    choices: &mut Choices<'_>,
) -> Vec<EmuellaJ2kMj2SampleV0> {
    let range = |first, count: usize| {
        let mut samples = vec![blank::<EmuellaJ2kMj2SampleV0>(); count];
        let to = samples.as_mut_ptr();
        call(|error| unsafe {
            emuella_j2k_mj2_movie_sample(movie.get(), track.id, first, count, to, error)
        })
        .map(|()| samples)
    };
    if track.has_samples == 0 {
        let Err(failure) = range(0, 1) else {
            panic!("a sample of a track without any");
        };
        assert_eq!(failure.status, EMUELLA_J2K_STATUS_UNSUPPORTED);
        return Vec::new();
    }
    refused(range(track.sample_count, 1));
    let _ = range(choices.up_to(track.sample_count), choices.below(4).into());
    let count = MOST_ENTRIES.min(track.sample_count as usize);
    range(0, count).expect("samples")
}

/// Reads a file, and what is in it where it is one.
pub fn walk(source: &Source, choices: &mut Choices<'_>) {
    let Some((movie, info)) = open(source) else {
        return;
    };
    copied(info.compatible_brand_count * 4, |to, size, error| unsafe {
        emuella_j2k_mj2_movie_copy_compatible_brands(movie.get(), to, size, error)
    })
    .expect("the brands");
    let tracks = entries!(
        emuella_j2k_mj2_movie_track(movie),
        info.track_count,
        choices
    );
    for track in tracks.iter().take(MOST_TRACKS) {
        let id = track.id;
        entries!(
            emuella_j2k_mj2_movie_edit(movie, id),
            track.edit_count,
            choices
        );
        let descriptions = entries!(
            emuella_j2k_mj2_movie_description(movie, id),
            track.description_count,
            choices
        );
        for (index, one) in descriptions.iter().enumerate().take(MOST_TRACKS) {
            let lengths = [one.jp2_header_bytes, one.prefix_bytes, one.profiles_bytes];
            for (data, length) in (0..).zip(lengths) {
                let bytes = copied(length, |to, size, error| unsafe {
                    let movie = movie.get();
                    emuella_j2k_mj2_movie_copy_description_data(
                        movie, id, index, data, to, size, error,
                    )
                });
                let is_video = one.format == EMUELLA_J2K_MJ2_FORMAT_MOTION_JPEG_2000;
                assert!(bytes.is_ok() || !is_video);
            }
        }
        let samples = samples(&movie, track, choices);
        let total: usize = samples.iter().map(|one| one.data_bytes).sum();
        // The samples of a hostile file may overlap.
        if total <= 1 << 20 {
            let _ = sample_bytes(&movie, id, &samples);
        }
        let mut shown: EmuellaJ2kMj2PresentedV0 = blank();
        for timescale in [info.timescale, track.timescale, choices.byte().into()] {
            let time = choices.up_to(u32::MAX / 2) >> choices.below(32);
            let found = call(|error| unsafe {
                let movie = movie.get();
                emuella_j2k_mj2_movie_sample_at(
                    movie,
                    id,
                    time.into(),
                    timescale,
                    &mut shown,
                    error,
                )
            });
            if found.is_ok() && shown.is_shown != 0 {
                assert!(shown.sample.index < track.sample_count);
            }
            assert!(found.is_err() || timescale != 0);
        }
        for index in 0..track.sample_count.min(MOST_FRAMES) {
            let mut request = EmuellaJ2kContainerDecodeRequestV0::stated();
            request.mode = choices.below(2);
            request.max_output_samples = MOST_OUTPUT_SAMPLES;
            let which = choices.below(6);
            let image = publish(emuella_j2k_image_destroy, |output, error| unsafe {
                let (movie, icc) = (movie.get(), std::ptr::null());
                emuella_j2k_mj2_movie_decode(movie, id, index, which, &request, icc, output, error)
            });
            if let Ok(image) = image {
                assert_eq!(track.media, EMUELLA_J2K_MJ2_MEDIA_VIDEO);
                picture(image, choices);
            }
        }
    }
}

/// The codestreams in a sample, each in a box of its own.
#[allow(dead_code)]
fn codestreams(sample: &[u8]) -> Option<Vec<EmuellaJ2kMj2CodestreamV0>> {
    let (mut rest, mut found) = (sample, Vec::new());
    while !rest.is_empty() {
        let length = u32::from_be_bytes(*rest.first_chunk()?) as usize;
        let (one, after) = rest.split_at_checked(length)?;
        let data = one.get(8..)?;
        found.push(EmuellaJ2kMj2CodestreamV0 {
            data: data.as_ptr(),
            data_bytes: data.len(),
        });
        rest = after;
    }
    Some(found)
}

/// The bytes of each codestream in a sample.
#[allow(dead_code)]
fn contents(sample: &[u8]) -> Option<Vec<&[u8]>> {
    let one = |one: EmuellaJ2kMj2CodestreamV0| {
        // SAFETY: The description is of part of `sample`.
        unsafe { std::slice::from_raw_parts(one.data, one.data_bytes) }
    };
    Some(codestreams(sample)?.into_iter().map(one).collect())
}

/// Writes the tracks of a file again, by a writer that may fail, and with a
/// frame that is encoded here. What was written can be read, and has the
/// samples that were given.
#[allow(dead_code)]
pub fn write_again(
    source: &Source,
    choices: &mut Choices<'_>,
    encode: impl Fn(
        &mut Choices<'_>,
        &dyn Fn(
            &EmuellaJ2kEncodeImageV0,
            &EmuellaJ2kEncodeOptionsV0,
            &EmuellaJ2kEncodeMarkersV0,
        ) -> EmuellaJ2kStatus,
    ),
) {
    let Some((movie, info)) = open(source) else {
        return;
    };
    let mut options = EmuellaJ2kMj2WriteOptionsV0::stated();
    options.creation_time = info.creation_time;
    options.timescale = info.timescale;
    if choices.once_in(2) {
        options.matrix = info.matrix;
        options.has_matrix = 1;
        options.volume = info.volume;
        options.has_volume = choices.below(8) % 3;
    }
    let mut sink = Sink::default();
    if choices.once_in(8) {
        sink.refuse_at = Some(usize::from(choices.byte()) << 3);
    }
    let most = 1 + usize::from(choices.byte());
    // The structure of a writer is for one call. Its sink moves between two.
    macro_rules! write {
        ($function:ident($file:expr $(, $of:expr)*)) => {{
            let writer = sink.writer(most);
            // SAFETY: The writer and all that is named live until the call
            // returns.
            call(|error| unsafe { $function($file.get(), &writer $(, $of)*, error) })
        }};
    }
    let writer = sink.writer(most);
    let file = publish(emuella_j2k_mj2_writer_destroy, |output, error| unsafe {
        emuella_j2k_mj2_writer_create(&writer, &options, output, error)
    });
    let Ok(file) = file else {
        return;
    };

    let tracks = entries!(
        emuella_j2k_mj2_movie_track(movie),
        info.track_count,
        choices
    );
    let mut expected: Vec<(u32, Vec<Box<[u8]>>)> = Vec::new();
    for track in tracks
        .iter()
        .take(MOST_TRACKS)
        .filter(|one| one.description_count > 0)
    {
        let description = entries!(
            emuella_j2k_mj2_movie_description(movie, track.id),
            track.description_count,
            choices
        )[0];
        let samples = samples(&movie, track, choices);
        let mut place = EmuellaJ2kMj2TrackOptionsV0::stated();
        place.alternate_group = track.alternate_group;
        place.language = track.language;
        place.disabled = u8::from(track.enabled == 0);
        place.not_in_movie = u8::from(track.in_movie == 0);
        let mut id = 0;
        if track.media == EMUELLA_J2K_MJ2_MEDIA_AUDIO {
            let mut audio = EmuellaJ2kMj2AudioOptionsV0::stated();
            audio.track = &place;
            audio.sample_rate = track.timescale;
            audio.channels = description.channels;
            audio.bits_per_sample = description.bits_per_sample;
            audio.format = description.format;
            audio.balance = track.balance;
            let added = call(|error| unsafe {
                emuella_j2k_mj2_writer_add_audio_track(file.get(), &audio, &mut id, error)
            });
            if added.is_err() {
                continue;
            }
            let samples = &samples[..samples.len().min(64)];
            let bytes = sample_bytes(&movie, track.id, samples).unwrap_or_default();
            let (at, length) = (bytes.as_ptr(), bytes.len());
            let written = write!(emuella_j2k_mj2_writer_write_audio(file, id, at, length));
            let kept = if written.is_ok() {
                vec![bytes]
            } else {
                Vec::new()
            };
            expected.push((id, kept));
        } else {
            let mut header = EmuellaJ2kFileOptionsV0::stated();
            header.format = if choices.once_in(4) {
                EMUELLA_J2K_FORMAT_JPH
            } else {
                EMUELLA_J2K_FORMAT_JP2
            };
            header.color = choices.below(6);
            let mut video = EmuellaJ2kMj2VideoOptionsV0::stated();
            video.file = &header;
            video.track = &place;
            video.timescale = track.timescale;
            video.fields = description.fields;
            video.original_format = description.original_format;
            video.layer = track.layer;
            video.horizontal_spacing = description.horizontal_spacing;
            video.vertical_spacing = description.vertical_spacing;
            video.has_pixel_aspect_ratio = description.has_pixel_aspect_ratio;
            video.clean_aperture = description.clean_aperture;
            video.has_clean_aperture = description.has_clean_aperture;
            if choices.once_in(4) {
                (video.display_width, video.display_height) = (track.width, track.height);
                video.has_display_size = choices.below(8) % 3;
                video.graphics_mode = track.graphics_mode;
                video.opcolor = track.opcolor;
                video.has_graphics_mode = choices.below(2);
            }
            let added = call(|error| unsafe {
                emuella_j2k_mj2_writer_add_video_track(file.get(), &video, &mut id, error)
            });
            if added.is_err() {
                continue;
            }
            let mut frames = Vec::new();
            for sample in samples.iter().take(8) {
                let bytes = sample_bytes(&movie, track.id, std::slice::from_ref(sample));
                let bytes = bytes.unwrap_or_default();
                let Some(streams) = codestreams(&bytes) else {
                    continue;
                };
                let (at, count) = (streams.as_ptr(), streams.len());
                let duration = sample.duration;
                let written = write!(emuella_j2k_mj2_writer_write_frame(
                    file, id, at, count, duration
                ));
                if written.is_ok() {
                    frames.push(bytes);
                }
            }
            if choices.once_in(4) {
                // What is encoded here is only counted.
                let sink = std::cell::RefCell::new(&mut sink);
                let frames = std::cell::RefCell::new(&mut frames);
                encode(choices, &|image, options, markers| {
                    let writer = sink.borrow_mut().writer(most);
                    let (null, none) = (std::ptr::null, std::ptr::null());
                    // SAFETY: As in `write!`.
                    let outcome = call(|error| unsafe {
                        emuella_j2k_mj2_writer_encode_frame(
                            file.get(),
                            &writer,
                            id,
                            image,
                            options,
                            markers,
                            null(),
                            none,
                            7,
                            error,
                        )
                    });
                    match outcome {
                        Ok(()) => {
                            frames.borrow_mut().push(Box::default());
                            EMUELLA_J2K_STATUS_OK
                        }
                        Err(failure) => failure.status,
                    }
                });
            }
            expected.push((id, frames));
        }
        let edits = entries!(
            emuella_j2k_mj2_movie_edit(movie, track.id),
            track.edit_count,
            choices
        );
        let _ = call(|error| unsafe {
            let (at, count) = (edits.as_ptr(), edits.len());
            emuella_j2k_mj2_writer_set_edits(file.get(), id, at, count, error)
        });
    }
    let finished = write!(emuella_j2k_mj2_writer_finish(file));
    refused(write!(emuella_j2k_mj2_writer_finish(file)));
    drop(file);
    if finished.is_err() {
        return;
    }
    let again = Source::new(&sink.bytes);
    let (movie, info) = open(&again).expect("a file that was written");
    assert_eq!(info.track_count, expected.len());
    let none = &mut Choices(&[]);
    let tracks = entries!(emuella_j2k_mj2_movie_track(movie), info.track_count, none);
    for (track, (id, given)) in tracks.iter().zip(&expected) {
        assert_eq!(track.id, *id);
        let samples = samples(&movie, track, none);
        if track.media == EMUELLA_J2K_MJ2_MEDIA_AUDIO {
            let read = sample_bytes(&movie, *id, &samples).unwrap_or_default();
            assert!(read == given.first().cloned().unwrap_or_default());
            continue;
        }
        assert_eq!(samples.len(), given.len());
        for (sample, given) in samples
            .iter()
            .zip(given)
            .filter(|(_, given)| !given.is_empty())
        {
            let read = sample_bytes(&movie, *id, std::slice::from_ref(sample));
            let read = read.expect("a frame that was written");
            // The header of a box may be written another way.
            assert!(contents(&read) == contents(given));
        }
    }
}
