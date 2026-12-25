//! What must hold of any Motion JPEG 2000 file that is read, whatever made it.

use emuella_j2k_core::{
    DecodeLimits, DecodeMode, DecodeOptions, Image, ImageData, J2kError, Mj2EditContent, Mj2Frame,
    Mj2Media, Mj2Movie, Mj2Picture, Mj2Sample, Mj2Track, Mj2VideoDescription, PartialDecodeOptions,
    Region, decode,
};

/// Samples read in turn from one track, and frames decoded. A hostile file may
/// have many that overlap.
const MOST_SAMPLES: u32 = 256;
const MOST_FRAMES: usize = 4;
const MOST_TRACKS: usize = 8;
const MOST_OUTPUT_SAMPLES: u64 = 1 << 14;

/// Reads a file, and what is in it where it is one.
pub fn walk(file: &[u8]) {
    let Ok(movie) = Mj2Movie::read(file) else {
        return;
    };
    assert!(movie.timescale > 0);
    let mut frames = 0;
    for track in movie.tracks.iter().take(MOST_TRACKS) {
        assert!(track.timescale > 0 && track.id > 0);
        let Some(count) = track.sample_count() else {
            assert!(track.samples_from(0).is_err() && track.sample_at(0, 1).is_err());
            continue;
        };
        let samples = samples(file, track, count);
        if count <= MOST_SAMPLES {
            for (time, timescale) in times(movie.timescale, track, &samples) {
                check_time(movie.timescale, track, &samples, time, timescale);
            }
        } else {
            let _ = track.sample_at(1, 1);
        }
        if let Mj2Media::Video { descriptions, .. } = &track.media {
            for frame in track.frames_from(0).expect("a track of frames") {
                frames += 1;
                if frames > MOST_FRAMES {
                    break;
                }
                if let Ok(frame) = frame
                    && let Mj2VideoDescription::MotionJpeg2000(description) =
                        &descriptions[frame.sample.description]
                {
                    pictures(&frame, description.jp2_header);
                }
            }
        }
    }
}

/// The first samples of a track, which must follow each other in time and lie
/// in the file, however they are asked for.
fn samples<'a>(file: &'a [u8], track: &Mj2Track<'a>, count: u32) -> Vec<Mj2Sample<'a>> {
    let samples: Vec<_> = track
        .samples_from(0)
        .expect("a track with a count has samples")
        .take(MOST_SAMPLES as usize)
        .collect();
    assert_eq!(samples.len(), count.min(MOST_SAMPLES) as usize);
    let mut decode_time = 0;
    for (index, sample) in (0..).zip(&samples) {
        assert_eq!(sample.index, index);
        assert_eq!(sample.decode_time, decode_time);
        assert!(sample.composition_time >= decode_time);
        decode_time += u64::from(sample.duration);
        let start = usize::try_from(sample.offset).expect("an offset in the file");
        let stored = &file[start..start + sample.data.len()];
        assert!(core::ptr::eq(stored, sample.data));
    }
    for index in [0, count / 2, count.saturating_sub(1), count] {
        let alone = track.sample(index).expect("a track with samples");
        assert_eq!(alone.is_some(), index < count);
        if let Some(from_start) = samples.get(index as usize) {
            assert_eq!(alone.as_ref(), Some(from_start));
        }
        let last = alone.filter(|_| index + 1 == count);
        if let Some(end) = last.map(|last| last.decode_time + u64::from(last.duration)) {
            assert_eq!(track.sample_duration(), Some(end));
        }
    }
    samples
}

/// Times next to the edges of the first edits and samples, and some far ones.
fn times(movie_timescale: u32, track: &Mj2Track<'_>, samples: &[Mj2Sample<'_>]) -> Vec<(u64, u32)> {
    let mut times = vec![(0, 1), (u64::MAX, 1), (u64::MAX, u32::MAX), (1, u32::MAX)];
    let mut near = |time: u64, timescale| {
        times.extend(
            [time.saturating_sub(1), time, time.saturating_add(1)].map(|time| (time, timescale)),
        );
    };
    let mut start = 0_u64;
    for edit in track.edits.iter().take(8) {
        start = start.saturating_add(edit.duration);
        near(start, movie_timescale);
    }
    for sample in samples.iter().take(8) {
        near(sample.composition_time, track.timescale);
    }
    // A last sample without a duration covers its start alone with certainty.
    if let Some(last) = samples.last()
        && last.duration == 0
        && let Some(time) = last.composition_time.checked_mul(2)
        && let Some(scale) = track.timescale.checked_mul(2)
    {
        near(time, scale);
    }
    times
}

/// Compares [`Mj2Track::sample_at`] with a look at each edit and sample, by the
/// rules that docs/motion-jpeg-2000.md states.
fn check_time(
    movie_timescale: u32,
    track: &Mj2Track<'_>,
    samples: &[Mj2Sample<'_>],
    time: u64,
    timescale: u32,
) {
    let found = track.sample_at(time, timescale);
    match expected(movie_timescale, track, samples, time, timescale) {
        Some(expected) => {
            let found = found.expect("a time that can be read in one way");
            let found = found.map(|shown| {
                assert_eq!(shown.sample, samples[shown.sample.index as usize]);
                (shown.edit, shown.media_time, shown.sample.index)
            });
            assert_eq!(found, expected, "{time} / {timescale}");
        }
        None => assert!(
            matches!(found, Err(J2kError::Unsupported { .. })),
            "{time} / {timescale}: {found:?}"
        ),
    }
}

/// The edit, the media time and the index of the sample that is shown, if there
/// is one, or the outer `None` where the file can be read in two ways.
fn expected(
    movie_timescale: u32,
    track: &Mj2Track<'_>,
    samples: &[Mj2Sample<'_>],
    time: u64,
    timescale: u32,
) -> Option<Option<(Option<usize>, u64, u32)>> {
    let [time, timescale, movie, media] = [
        time,
        timescale.into(),
        movie_timescale.into(),
        track.timescale.into(),
    ]
    .map(u128::from);
    // Both are times `timescale * movie` in a second.
    let now = time * movie;
    let mut shown = None;
    let mut start = 0;
    for (index, edit) in track.edits.iter().enumerate() {
        let end = start + u128::from(edit.duration) * timescale;
        if start <= now && now < end {
            shown = Some((Some(index), now - start, edit.content));
        }
        start = end;
    }
    // Compare in common units without dividing until a sample is found.
    // Even the latest sample end fits when scaled, so a saturated sum is
    // strictly after every sample boundary.
    let unit = timescale * movie;
    let scaled = |value: u64| u128::from(value) * unit;
    let (edit, instant) = match shown {
        Some((_, _, Mj2EditContent::Empty)) => return Some(None),
        Some((index, _, Mj2EditContent::Dwell(at))) => (index, scaled(at)),
        Some((index, passed, Mj2EditContent::Media(first))) => {
            (index, scaled(first).saturating_add(passed * media))
        }
        Some(_) => panic!("an edit is one of three kinds"),
        None if track.edits.is_empty() => (None, now * media),
        None if track.edits.last().is_some_and(|edit| edit.duration == 0) => return None,
        None => return Some(None),
    };
    let end = |sample: &Mj2Sample<'_>| scaled(sample.composition_time + u64::from(sample.duration));
    if samples
        .iter()
        .any(|sample| sample.duration == 0 && instant > scaled(sample.composition_time))
    {
        return None;
    }
    let mut covering = samples.iter().filter(|sample| {
        let start = scaled(sample.composition_time);
        instant == start || (start..end(sample)).contains(&instant)
    });
    match (covering.next(), covering.next()) {
        (Some(sample), None) => Some(Some((edit, (instant / unit) as u64, sample.index))),
        (Some(_), Some(_)) => None,
        (None, _) => {
            let before = samples.iter().any(|sample| end(sample) <= instant);
            let after = samples
                .iter()
                .any(|sample| scaled(sample.composition_time) > instant);
            (!(before && after)).then_some(None)
        }
    }
}

/// Decodes a frame whole, by field and in part. One codestream must decode as
/// a JP2 file of it does, two as their lines in turn, and a rendered part as
/// that part.
fn pictures(frame: &Mj2Frame<'_, '_>, jp2_header: &[u8]) {
    let limits = DecodeLimits::default()
        .with_max_output_samples(MOST_OUTPUT_SAMPLES)
        .with_max_threads(1);
    for mode in [DecodeMode::Components, DecodeMode::Rendered] {
        let options = DecodeOptions::default().with_mode(mode).with_limits(limits);
        for picture in [Mj2Picture::FirstField, Mj2Picture::SecondField] {
            let field = frame.decode(picture, &options);
            assert!(frame.second.is_some() || field.is_err());
        }
        let Ok(whole) = frame.decode(Mj2Picture::Frame, &options) else {
            continue;
        };
        if frame.second.is_some() {
            let field = |picture| frame.decode(picture, &options).expect("a field of a frame");
            let [top, bottom] = [Mj2Picture::TopField, Mj2Picture::BottomField].map(field);
            assert_eq!(whole.info.height, top.info.height + bottom.info.height);
            assert!(planes(&whole) == in_turn(&top, &bottom), "{mode:?}");
        } else {
            let still = decode(&jp2_file(frame, jp2_header), &options);
            assert!(still.as_ref() == Ok(&whole), "{mode:?}");
        }
        if mode == DecodeMode::Rendered {
            rendered_part(frame, &whole, limits);
        }
    }
}

fn jp2_file(frame: &Mj2Frame<'_, '_>, jp2_header: &[u8]) -> Vec<u8> {
    let codestream = [frame.first.prefix, frame.first.body].concat();
    [
        boxed(b"jP  ", b"\r\n\x87\n"),
        boxed(b"ftyp", b"jp2 \0\0\0\0jp2 "),
        boxed(b"jp2h", jp2_header),
        boxed(b"jp2c", &codestream),
    ]
    .concat()
}

fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = contents.len() as u32 + 8;
    [&length.to_be_bytes(), &kind[..], contents].concat()
}

fn rendered_part(frame: &Mj2Frame<'_, '_>, whole: &Image, limits: DecodeLimits) {
    let (width, height) = (whole.info.width, whole.info.height);
    if width == 0 || height == 0 {
        return;
    }
    let (x, y) = (width / 3, height / 3);
    let region = Region {
        x,
        y,
        width: width.div_ceil(2).min(width - x),
        height: height.div_ceil(2).min(height - y),
    };
    let options = PartialDecodeOptions::default()
        .with_region(Some(region))
        .with_limits(limits);
    let part = frame
        .decode_rendered_partial(Mj2Picture::Frame, &options)
        .expect("a part of a picture that decodes");
    let cut: Vec<Vec<u8>> = planes(whole)
        .iter()
        .map(|plane| {
            let line = plane.len() / height as usize;
            let bytes = line / width as usize;
            let columns = region.x as usize * bytes..(region.x + region.width) as usize * bytes;
            let lines = plane.chunks_exact(line).skip(region.y as usize);
            let lines = lines.take(region.height as usize);
            lines
                .flat_map(|line| line[columns.clone()].to_vec())
                .collect()
        })
        .collect();
    assert!(planes(&part) == cut, "{region:?}");
}

pub fn planes(image: &Image) -> &[Vec<u8>] {
    match &image.data {
        ImageData::Planes(planes) => planes,
        _ => panic!("planes are what is asked for"),
    }
}

/// The lines of two fields in turn, for components of any height.
pub fn in_turn(top: &Image, bottom: &Image) -> Vec<Vec<u8>> {
    let lines = |image: &Image, component: usize| -> Vec<Vec<u8>> {
        let plane = &planes(image)[component];
        let height = image.component_info[component].height as usize;
        let line = plane.len().checked_div(height).unwrap_or(0).max(1);
        plane.chunks_exact(line).map(<[u8]>::to_vec).collect()
    };
    (0..planes(top).len())
        .map(|component| {
            let [top, bottom] = [top, bottom].map(|image| lines(image, component));
            assert!(top.len() == bottom.len() || top.len() == bottom.len() + 1);
            let mut plane = Vec::new();
            for (index, line) in top.iter().enumerate() {
                plane.extend_from_slice(line);
                plane.extend_from_slice(bottom.get(index).map_or(&[], Vec::as_slice));
            }
            plane
        })
        .collect()
}
