//! The boxes at the start of the file and the movie box at its end. Each
//! function names the clause and page that it follows.

use super::*;

/// More than the boxes of a track take besides its tables and the header of its
/// frames, and more than those of a movie take besides its tracks.
const FIXED_BYTES: usize = 1024;

// The bits of a track header's flags (Part 12, 8.3.2.3, page 43).
const ENABLED: u32 = 1;
const IN_MOVIE: u32 = 2;
const IN_PREVIEW: u32 = 4;

/// The signature and file type boxes (Part 3, 4.7 and clause 5, page 10; Part
/// 12, 5.2, page 26).
pub(super) fn signature_and_file_type() -> Result<Vec<u8>> {
    let mut start = Vec::new();
    container::write_signature_box(&mut start).map_err(map_container_error)?;
    boxed(&mut start, b"ftyp", |start| {
        start.extend_from_slice(b"mjp2");
        words(start, &[0]);
        start.extend_from_slice(b"mjp2");
        Ok(())
    })?;
    Ok(start)
}

/// Start a box whose length [`close_box`] will fill in, and say where it is.
pub(super) fn open(output: &mut Vec<u8>, kind: &[u8; 4]) -> Result<usize> {
    reserve(output, BOX_HEADER)?;
    let start = output.len();
    words(output, &[0]);
    output.extend_from_slice(kind);
    Ok(start)
}

fn boxed(
    output: &mut Vec<u8>,
    kind: &[u8; 4],
    contents: impl FnOnce(&mut Vec<u8>) -> Result<()>,
) -> Result<()> {
    let start = open(output, kind)?;
    contents(output)?;
    close_box(output, start, u32::MAX)
}

/// A box that starts with a version and flags (Part 12, 4.2.2, page 23).
fn full_box(
    output: &mut Vec<u8>,
    kind: &[u8; 4],
    version: u8,
    flags: u32,
    contents: impl FnOnce(&mut Vec<u8>) -> Result<()>,
) -> Result<()> {
    boxed(output, kind, |output| {
        words(output, &[u32::from(version) << 24 | flags]);
        contents(output)
    })
}

fn halves(output: &mut Vec<u8>, values: &[u16]) {
    for value in values {
        output.extend_from_slice(&value.to_be_bytes());
    }
}

fn words(output: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        output.extend_from_slice(&value.to_be_bytes());
    }
}

/// Times or durations: 32 bits each in version 0 of a box, and 64 in version
/// 1. The version was chosen to hold them.
fn times(output: &mut Vec<u8>, version: u8, values: &[u64]) {
    for value in values {
        if version == 0 {
            words(output, &[*value as u32]);
        } else {
            output.extend_from_slice(&value.to_be_bytes());
        }
    }
}

/// The version of a header box with these times. All ones would say that a
/// duration is not known.
fn version_for(creation_time: u64, duration: u64) -> u8 {
    let longest = u64::from(u32::MAX);
    u8::from(creation_time > longest || duration >= longest)
}

/// Part 12, 8.2.2 (page 40): `a`, `b`, `u`, `c`, `d`, `v`, `x`, `y` and `w`.
fn matrix(output: &mut Vec<u8>, matrix: &Mj2Matrix) {
    for value in [
        matrix.a,
        matrix.b,
        0,
        matrix.c,
        matrix.d,
        0,
        matrix.tx,
        matrix.ty,
        0x4000_0000,
    ] {
        output.extend_from_slice(&value.to_be_bytes());
    }
}

/// The movie box (Part 12, 8.2.1, page 39), with its parts in the order that
/// 7.3.4 (page 35) recommends.
pub(super) fn write_movie(
    output: &mut Vec<u8>,
    movie: &Mj2WriteOptions,
    tracks: &[Track<'_>],
) -> Result<()> {
    if !tracks
        .iter()
        .any(|track| matches!(track.media, Media::Video { .. }))
    {
        return refuse(
            "track",
            "a Motion JPEG 2000 file must have a track of frames",
        );
    }
    let durations = tracks
        .iter()
        .map(|track| track_duration(track, movie.timescale))
        .collect::<Result<Vec<_>>>()?;
    reserve(output, room(tracks))?;
    // Part 12, 8.2.2 (page 40): the duration of the longest track.
    let duration = durations.iter().copied().max().unwrap_or(0);
    boxed(output, b"moov", |output| {
        movie_header(output, movie, duration, tracks.len() as u32 + 1)?;
        for ((id, track), duration) in (1..).zip(tracks).zip(durations) {
            write_track(output, movie, id, track, duration)?;
        }
        Ok(())
    })
}

/// The bytes that the movie box takes, or a few more.
fn room(tracks: &[Track<'_>]) -> usize {
    tracks.iter().fold(FIXED_BYTES, |bytes, track| {
        let samples = &track.samples;
        [
            samples.sizes.len().saturating_mul(4),
            samples.durations.len().saturating_mul(8),
            samples.chunks.len().saturating_mul(8),
            samples.chunk_samples.len().saturating_mul(12),
            track.edits.len().saturating_mul(20),
            FIXED_BYTES,
        ]
        .iter()
        .fold(bytes, |bytes, part| bytes.saturating_add(*part))
    })
}

/// How long a track lasts in units of the movie's timescale (Part 12, 8.3.2,
/// page 44): the sum of its edits or, without any, its media. A media that
/// ends inside a unit has all of it, so that its end is not cut off.
fn track_duration(track: &Track<'_>, timescale: u32) -> Result<u64> {
    if track.samples.count == 0 {
        return refuse("track", "every track must have a sample");
    }
    // Media time up to the end, in units of the movie, for a start inside it.
    // The product is of 64 and 32 bits.
    let remaining = |start: u64| {
        let media = u128::from(track.samples.duration - start) * u128::from(timescale);
        media.div_ceil(u128::from(track.timescale()))
    };
    let unknown = u128::from(u64::MAX);
    let too_long = J2kError::InvalidParameter {
        parameter: "edits",
        message: "a track must last less than 18446744073709551615 units of the movie's timescale",
    };
    if track.edits.is_empty() {
        let duration = remaining(0);
        return if duration < unknown {
            Ok(duration as u64)
        } else {
            Err(too_long)
        };
    }
    let mut sum = 0u64;
    for edit in &track.edits {
        if edit.duration == 0 {
            return refuse("edits", "an edit must last for some time");
        }
        match edit.content {
            Mj2EditContent::Empty => {}
            Mj2EditContent::Media(start) | Mj2EditContent::Dwell(start)
                if start >= track.samples.duration || i64::try_from(start).is_err() =>
            {
                return refuse("edits", "an edit starts after the end of the track's media");
            }
            Mj2EditContent::Media(start) => {
                if u128::from(edit.duration) > remaining(start) {
                    return refuse(
                        "edits",
                        "an edit lasts longer than the track's media from where it starts",
                    );
                }
            }
            Mj2EditContent::Dwell(_) => {}
            _ => return refuse("edits", "an edit of this kind is not written"),
        }
        sum = sum
            .checked_add(edit.duration)
            .filter(|sum| u128::from(*sum) < unknown)
            .ok_or_else(|| too_long.clone())?;
    }
    // Part 12, 8.6.6 (page 67).
    if track.edits.last().map(|edit| edit.content) == Some(Mj2EditContent::Empty) {
        return refuse("edits", "the last edit must not be empty");
    }
    Ok(sum)
}

/// Part 12, 8.2.2 (pages 39 and 40).
fn movie_header(
    output: &mut Vec<u8>,
    movie: &Mj2WriteOptions,
    duration: u64,
    next_track: u32,
) -> Result<()> {
    let version = version_for(movie.creation_time, duration);
    full_box(output, b"mvhd", version, 0, |output| {
        times(output, version, &[movie.creation_time; 2]);
        words(output, &[movie.timescale]);
        times(output, version, &[duration]);
        // The normal rate, the volume and ten reserved bytes.
        words(output, &[0x1_0000]);
        output.extend_from_slice(&movie.volume.to_be_bytes());
        output.extend_from_slice(&[0; 10]);
        matrix(output, &movie.matrix);
        output.extend_from_slice(&[0; 24]);
        words(output, &[next_track]);
        Ok(())
    })
}

/// Part 12, 8.3.1 (page 41) and 8.4.1 (page 49).
fn write_track(
    output: &mut Vec<u8>,
    movie: &Mj2WriteOptions,
    id: u32,
    track: &Track<'_>,
    duration: u64,
) -> Result<()> {
    boxed(output, b"trak", |output| {
        track_header(output, movie, id, track, duration)?;
        if !track.edits.is_empty() {
            boxed(output, b"edts", |output| edit_list(output, &track.edits))?;
        }
        boxed(output, b"mdia", |output| {
            media_header(output, movie, track)?;
            let handler = match track.media {
                Media::Video { .. } => b"vide",
                Media::Audio(_) => b"soun",
            };
            // Part 12, 8.4.3 (pages 50 and 51), with an empty name.
            full_box(output, b"hdlr", 0, 0, |output| {
                words(output, &[0]);
                output.extend_from_slice(handler);
                output.extend_from_slice(&[0; 13]);
                Ok(())
            })?;
            boxed(output, b"minf", |output| media_information(output, track))
        })
    })
}

/// Part 12, 8.3.2 (pages 41 to 44), and Part 3, 4.6 (pages 9 and 10).
fn track_header(
    output: &mut Vec<u8>,
    movie: &Mj2WriteOptions,
    id: u32,
    track: &Track<'_>,
    duration: u64,
) -> Result<()> {
    let options = track.options();
    let mut flags = 0;
    if options.enabled {
        flags |= ENABLED;
    }
    if options.in_movie {
        flags |= IN_MOVIE | IN_PREVIEW;
    }
    // Audio has no size, and frames have no volume.
    let (layer, volume, transformation, size) = match &track.media {
        Media::Video { options, frames } => {
            let options = options.get();
            let frame = &described(frames)?.image;
            let size = options
                .display_size
                .unwrap_or([frame.width << 16, frame.height << 16]);
            (options.layer, 0, options.matrix, size)
        }
        Media::Audio(options) => (0, options.volume, Mj2Matrix::IDENTITY, [0; 2]),
    };
    let version = version_for(movie.creation_time, duration);
    full_box(output, b"tkhd", version, flags, |output| {
        times(output, version, &[movie.creation_time; 2]);
        words(output, &[id, 0]);
        times(output, version, &[duration]);
        words(output, &[0; 2]);
        for value in [layer, options.alternate_group, volume, 0] {
            output.extend_from_slice(&value.to_be_bytes());
        }
        matrix(output, &transformation);
        words(output, &size);
        Ok(())
    })
}

/// Part 12, 8.6.6 (pages 66 to 68): version 0 has 32 bits for a duration and
/// for a time with a sign.
fn edit_list(output: &mut Vec<u8>, edits: &[Mj2Edit]) -> Result<()> {
    let time = |edit: &Mj2Edit| match edit.content {
        Mj2EditContent::Media(time) | Mj2EditContent::Dwell(time) => time,
        _ => 0,
    };
    let long = edits
        .iter()
        .any(|edit| edit.duration > u64::from(u32::MAX) || time(edit) > i32::MAX as u64);
    let version = u8::from(long);
    let count = u32::try_from(edits.len()).map_err(|_| sample_size_overflow())?;
    full_box(output, b"elst", version, 0, |output| {
        words(output, &[count]);
        for edit in edits {
            let time = match edit.content {
                // -1 in either width.
                Mj2EditContent::Empty => u64::MAX,
                _ => time(edit),
            };
            times(output, version, &[edit.duration, time]);
            let rate = u16::from(!matches!(edit.content, Mj2EditContent::Dwell(_)));
            halves(output, &[rate, 0]);
        }
        Ok(())
    })
}

/// Part 12, 8.4.2 (pages 49 and 50).
fn media_header(output: &mut Vec<u8>, movie: &Mj2WriteOptions, track: &Track<'_>) -> Result<()> {
    let duration = track.samples.duration;
    let version = version_for(movie.creation_time, duration);
    full_box(output, b"mdhd", version, 0, |output| {
        times(output, version, &[movie.creation_time; 2]);
        words(output, &[track.timescale()]);
        times(output, version, &[duration]);
        // Each letter in five bits, counted from 0x60.
        let language = track.options().language;
        let packed = language
            .iter()
            .fold(0, |packed, letter| packed << 5 | u16::from(letter - 0x60));
        halves(output, &[packed, 0]);
        Ok(())
    })
}

/// Part 12, 8.4.4 (page 51), 12.1.2 (page 189), 12.2.2 (page 195), 8.7.1 and
/// 8.7.2 (pages 68 to 71).
fn media_information(output: &mut Vec<u8>, track: &Track<'_>) -> Result<()> {
    match &track.media {
        Media::Video { options, .. } => full_box(output, b"vmhd", 0, 1, |output| {
            let options = options.get();
            halves(output, &[options.mode().code()]);
            halves(output, &options.opcolor);
            Ok(())
        }),
        Media::Audio(options) => full_box(output, b"smhd", 0, 0, |output| {
            output.extend_from_slice(&options.balance.to_be_bytes());
            halves(output, &[0]);
            Ok(())
        }),
    }?;
    boxed(output, b"dinf", |output| {
        full_box(output, b"dref", 0, 0, |output| {
            words(output, &[1]);
            // The flag says that the media is in this file, and no name follows.
            full_box(output, b"url ", 0, 1, |_| Ok(()))
        })
    })?;
    boxed(output, b"stbl", |output| {
        full_box(output, b"stsd", 0, 0, |output| {
            words(output, &[1]);
            match &track.media {
                Media::Video { options, frames } => {
                    video_entry(output, &options.get(), described(frames)?)
                }
                Media::Audio(options) => audio_entry(output, options),
            }
        })?;
        sample_tables(output, track)
    })
}

/// The description of a track whose first frame has been written.
fn described(frames: &Option<FrameDescription>) -> Result<&FrameDescription> {
    frames.as_ref().ok_or(J2kError::InternalInvariant {
        message: "a track of frames has samples and no description".into(),
    })
}

/// Part 3, 6.1 (pages 10 to 12), and Part 12, 12.1.3 and 12.1.4 (pages 190 and
/// 191).
fn video_entry(
    output: &mut Vec<u8>,
    options: &Mj2VideoOptions<'_>,
    frames: &FrameDescription,
) -> Result<()> {
    /// The name that Part 3 recommends, after its length.
    const COMPRESSOR: &[u8; 32] = b"\x10Motion JPEG 2000\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
    let image = &frames.image;
    let header = image
        .header_contents(&options.header())
        .map_err(map_container_error)?;
    let depth = options.depth()?;
    reserve(output, header.len())?;
    boxed(output, b"mjp2", |output| {
        // Six reserved bytes, and the first data reference.
        halves(output, &[0, 0, 0, 1]);
        output.extend_from_slice(&[0; 16]);
        // At most 65535 each.
        halves(output, &[image.width as u16, image.height as u16]);
        words(output, &frames.resolutions);
        words(output, &[0]);
        // One frame in a sample.
        halves(output, &[1]);
        output.extend_from_slice(COMPRESSOR);
        halves(output, &[depth, 0xffff]);
        container::write_jp2_header_box(output, &header).map_err(map_container_error)?;
        if let Mj2FieldCoding::TwoFields(order) = options.fields {
            let order = match order {
                Mj2FieldOrder::TopFirst => 1,
                Mj2FieldOrder::BottomFirst => 6,
                _ => 0,
            };
            boxed(output, b"fiel", |output| {
                output.extend_from_slice(&[2, order]);
                Ok(())
            })?;
        }
        if let Some(format) = options.original_format {
            let fields = match format {
                Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier) => [2, 11],
                Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater) => [2, 16],
                Mj2OriginalFormat::TwoFields(_) => [2, 0],
                _ => [1, 0],
            };
            boxed(output, b"orfo", |output| {
                output.extend_from_slice(&fields);
                Ok(())
            })?;
        }
        if let Some(ratio) = options.pixel_aspect_ratio {
            boxed(output, b"pasp", |output| {
                words(output, &[ratio.horizontal_spacing, ratio.vertical_spacing]);
                Ok(())
            })?;
        }
        if let Some(aperture) = options.clean_aperture {
            boxed(output, b"clap", |output| {
                words(output, &aperture.width);
                words(output, &aperture.height);
                for (over, under) in [aperture.horizontal_offset, aperture.vertical_offset] {
                    output.extend_from_slice(&over.to_be_bytes());
                    words(output, &[under]);
                }
                Ok(())
            })?;
        }
        Ok(())
    })
}

/// Part 3, 6.1 (pages 10 to 12), and Part 12, 12.2.3 (page 196).
fn audio_entry(output: &mut Vec<u8>, options: &Mj2AudioOptions) -> Result<()> {
    let kind = match options.encoding {
        Mj2AudioEncoding::OffsetBinary => b"raw ",
        Mj2AudioEncoding::TwosComplement => b"twos",
    };
    boxed(output, kind, |output| {
        halves(output, &[0, 0, 0, 1]);
        words(output, &[0; 2]);
        halves(output, &[options.channels, options.bits_per_sample, 0, 0]);
        // At most 65535.
        words(output, &[options.sample_rate << 16]);
        Ok(())
    })
}

/// Part 12, 8.6.1.2 (page 57), 8.7.4 (page 72), 8.7.3 (page 71) and 8.7.5
/// (page 73).
fn sample_tables(output: &mut Vec<u8>, track: &Track<'_>) -> Result<()> {
    let samples = &track.samples;
    // None has more entries than there are samples.
    full_box(output, b"stts", 0, 0, |output| {
        words(output, &[samples.durations.len() as u32]);
        for (count, duration) in &samples.durations {
            words(output, &[*count, *duration]);
        }
        Ok(())
    })?;
    full_box(output, b"stsc", 0, 0, |output| {
        words(output, &[samples.chunk_samples.len() as u32]);
        for (first, count) in &samples.chunk_samples {
            words(output, &[*first, *count, 1]);
        }
        Ok(())
    })?;
    // One size for all samples, or zero and a size for each.
    let one_size = match &track.media {
        Media::Audio(options) => Some(options.sample_bytes()),
        Media::Video { .. } => samples
            .sizes
            .first()
            .copied()
            .filter(|first| samples.sizes.iter().all(|size| size == first)),
    };
    full_box(output, b"stsz", 0, 0, |output| {
        words(output, &[one_size.unwrap_or(0), samples.count]);
        if one_size.is_none() {
            words(output, &samples.sizes);
        }
        Ok(())
    })?;
    let count = samples.chunks.len() as u32;
    if samples
        .chunks
        .last()
        .is_some_and(|last| *last > u64::from(u32::MAX))
    {
        full_box(output, b"co64", 0, 0, |output| {
            words(output, &[count]);
            times(output, 1, &samples.chunks);
            Ok(())
        })
    } else {
        full_box(output, b"stco", 0, 0, |output| {
            words(output, &[count]);
            times(output, 0, &samples.chunks);
            Ok(())
        })
    }
}
