//! Writing Motion JPEG 2000 files a frame at a time. See
//! docs/motion-jpeg-2000.md for the contract.
//!
//! Clauses that name Part 3 are of ISO/IEC 15444-3:2007 (retrieval revision
//! `f3a61550b0f5964081650e1d1fa109da57631fb2`), and those that name Part 12
//! are of ISO/IEC 14496-12:2026. Pages are PDF pages.
//!
//! This module checks what goes in a file and keeps where each sample went.
//! `frame` says what a frame is and whether a track may have it, `options`
//! what a caller chooses, and `boxes` writes the movie box.

use super::*;
use crate::file_writer::{Description, check_no_extension, close_box, reserve};

mod boxes;
mod frame;
mod options;
mod owned;
#[cfg(test)]
mod tests;

use frame::{Coded, Frame, FrameDescription};
pub use options::{
    Mj2AudioEncoding, Mj2AudioOptions, Mj2TrackOptions, Mj2VideoOptions, Mj2WriteOptions,
};
use owned::KeptOptions;

/// Bytes of a box header with a 32-bit length.
const BOX_HEADER: usize = 8;

/// Writes a Motion JPEG 2000 file whose frames and audio come one after
/// another.
///
/// Each function that writes appends to a `Vec<u8>`, and the file is all that
/// they append, in the order of the calls. Between calls the caller may write
/// those bytes out and clear the vector, or give another, so the frames of a
/// long file need never be in memory together. Nothing that has been appended
/// changes later. The writer keeps where each sample went, in a few tens of
/// bytes a frame at most, and [`finish`](Self::finish) appends that as the movie box at the
/// end of the file.
///
/// Tracks may be added at any time before that, and their samples given in any
/// order. Those of tracks that play together are best given in turn, a second
/// or less at a time, so that a player finds them close together.
///
/// A call that fails appends nothing and changes nothing, so the caller may go
/// on without it or put it right. The
/// [guide](https://github.com/emuella/emuella-j2k/blob/main/docs/motion-jpeg-2000.md#writing)
/// lists the boxes and what is refused.
///
/// ```
/// use emuella_j2k_core::{
///     FileColor, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeImage,
///     GeneralEncodeMarkers, GeneralEncodeOptions, Mj2AudioEncoding, Mj2AudioOptions, Mj2Movie,
///     Mj2VideoOptions, Mj2WriteOptions, Mj2Writer,
/// };
///
/// let mut file = Vec::new(); // Or a file, written to from a buffer.
/// let mut bytes = Vec::new();
/// let mut writer = Mj2Writer::new(&mut bytes, &Mj2WriteOptions::new(1000))?;
/// // 25 frames a second, each of 1000 units of a 25000th of a second.
/// let video = writer.add_video_track(&Mj2VideoOptions::new(25_000, FileColor::Grayscale))?;
/// let audio = writer.add_audio_track(&Mj2AudioOptions::new(
///     Mj2AudioEncoding::TwosComplement,
///     1,
///     16,
///     8_000,
/// ))?;
/// for brightness in 0..3 {
///     let samples = [brightness; 6 * 4];
///     let components = [GeneralEncodeComponent::new(8, false, &samples, 6)];
///     writer.encode_frame(
///         &mut bytes,
///         video,
///         &GeneralEncodeImage::new(6, 4, &components),
///         &GeneralEncodeOptions::default(),
///         &GeneralEncodeMarkers::default(),
///         &GeneralEncodeControl::default(),
///         1000,
///     )?;
///     // 8000 samples a second are 320 a frame, of two bytes.
///     writer.write_audio(&mut bytes, audio, &[0; 2 * 320])?;
///     file.append(&mut bytes);
/// }
/// writer.finish(&mut bytes)?;
/// file.append(&mut bytes);
///
/// let movie = Mj2Movie::read(&file)?;
/// assert_eq!(movie.tracks[0].sample_count(), Some(3));
/// assert_eq!(movie.tracks[1].sample_count(), Some(960));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
#[derive(Debug)]
pub struct Mj2Writer<'a> {
    movie: Mj2WriteOptions,
    tracks: Vec<Track<'a>>,
    /// Bytes of the file that have been appended.
    written: u64,
    finished: bool,
}

/// A track and where its samples went.
#[derive(Debug)]
struct Track<'a> {
    media: Media<'a>,
    edits: Vec<Mj2Edit>,
    samples: Samples,
}

#[derive(Debug)]
enum Media<'a> {
    Video {
        options: Box<KeptOptions<'a>>,
        /// What the first frame was, which every other must be.
        frames: Option<FrameDescription>,
    },
    Audio(Mj2AudioOptions),
}

impl Track<'_> {
    fn timescale(&self) -> u32 {
        match &self.media {
            Media::Video { options, .. } => options.get().timescale,
            Media::Audio(options) => options.sample_rate,
        }
    }

    fn options(&self) -> Mj2TrackOptions {
        match &self.media {
            Media::Video { options, .. } => options.get().track,
            Media::Audio(options) => options.track,
        }
    }
}

/// What the sample tables of a track say. Runs that are alike are kept as one.
#[derive(Debug, Default)]
struct Samples {
    count: u32,
    /// The sum of the durations.
    duration: u64,
    /// Durations, each with the number of samples in a row that have it.
    durations: Vec<(u32, u32)>,
    /// The size of each frame. Empty for audio, whose samples have one size.
    sizes: Vec<u32>,
    /// Where each chunk starts in the file.
    chunks: Vec<u64>,
    /// The samples in a chunk, with the first chunk, from 1, that has as many.
    chunk_samples: Vec<(u32, u32)>,
}

impl Samples {
    /// Add a chunk of `count` samples of one duration, and the size of the one
    /// frame that it is where it is a frame.
    fn push(&mut self, offset: u64, count: u32, duration: u32, size: Option<u32>) -> Result<()> {
        let total = self
            .count
            .checked_add(count)
            .ok_or(J2kError::LimitExceeded {
                limit: "mj2_samples",
                requested: u64::from(self.count) + u64::from(count),
                maximum: u32::MAX.into(),
            })?;
        make_room(&mut self.durations)?;
        make_room(&mut self.sizes)?;
        make_room(&mut self.chunks)?;
        make_room(&mut self.chunk_samples)?;
        // There are no more chunks than samples.
        let chunk = self.chunks.len() as u32 + 1;
        self.count = total;
        // At most u32::MAX times u32::MAX.
        self.duration += u64::from(count) * u64::from(duration);
        match self.durations.last_mut() {
            Some((run, last)) if *last == duration => *run += count,
            _ => self.durations.push((count, duration)),
        }
        self.sizes.extend(size);
        self.chunks.push(offset);
        if self.chunk_samples.last().map(|run| run.1) != Some(count) {
            self.chunk_samples.push((chunk, count));
        }
        Ok(())
    }
}

/// Make room for one more, at a cost that is constant over many calls.
fn make_room<T>(values: &mut Vec<T>) -> Result<()> {
    values.try_reserve(1).map_err(|_| J2kError::InvalidInput {
        offset: None,
        message: "could not allocate the sample tables of a movie".into(),
    })
}

fn refuse<T>(parameter: &'static str, message: &'static str) -> Result<T> {
    Err(J2kError::InvalidParameter { parameter, message })
}

impl<'a> Mj2Writer<'a> {
    /// Start a file, appending its signature and file type boxes to `output`.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] for a timescale of zero.
    pub fn new(output: &mut Vec<u8>, options: &Mj2WriteOptions) -> Result<Self> {
        if options.timescale == 0 {
            return refuse("timescale", "a timescale must not be zero");
        }
        let start = boxes::signature_and_file_type()?;
        reserve(output, start.len())?;
        output.extend_from_slice(&start);
        Ok(Self {
            movie: *options,
            tracks: Vec::new(),
            written: start.len() as u64,
            finished: false,
        })
    }

    /// Add a track of frames, and return the number that identifies it here
    /// and in the file. Tracks count from 1, in the order in which they are
    /// added.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] naming the option that is out of its
    /// range or contradicts another, and [`J2kError::Unsupported`] for a
    /// graphics mode that Part 3 does not define. What the options say of the
    /// frames is checked with the first frame.
    pub fn add_video_track(&mut self, options: &Mj2VideoOptions<'a>) -> Result<u32> {
        options.check()?;
        self.add_frames(KeptOptions::lent(options))
    }

    /// Add a track of frames as [`add_video_track`](Self::add_video_track)
    /// does, with a copy of the ICC profile, palette and channel definitions
    /// that `options` borrows. The writer may then outlive them: a program that
    /// keeps it, and has nothing for it to borrow from, uses an
    /// `Mj2Writer<'static>`. The file is the same either way.
    ///
    /// # Errors
    /// Those of [`add_video_track`](Self::add_video_track).
    pub fn add_video_track_owned(&mut self, options: &Mj2VideoOptions<'_>) -> Result<u32> {
        options.check()?;
        self.add_frames(KeptOptions::copied(options)?)
    }

    fn add_frames(&mut self, options: KeptOptions<'a>) -> Result<u32> {
        self.add_track(Media::Video {
            options: Box::new(options),
            frames: None,
        })
    }

    /// Add a track of uncompressed audio, and return the number that
    /// identifies it here and in the file, as
    /// [`add_video_track`](Self::add_video_track) does. Its timescale is its
    /// sample rate.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] naming the option that is out of its
    /// range, and [`J2kError::Unsupported`] for a sample size other than 8 or
    /// 16 bits, or a rate above 65535 samples a second.
    pub fn add_audio_track(&mut self, options: &Mj2AudioOptions) -> Result<u32> {
        options.check()?;
        self.add_track(Media::Audio(*options))
    }

    fn add_track(&mut self, media: Media<'a>) -> Result<u32> {
        self.check_open()?;
        // One number more must be left for the next track (Part 12, 8.2.2,
        // page 40).
        let id = u32::try_from(self.tracks.len() + 1)
            .ok()
            .filter(|id| *id < u32::MAX)
            .ok_or_else(sample_size_overflow)?;
        make_room(&mut self.tracks)?;
        self.tracks.push(Track {
            media,
            edits: Vec::new(),
            samples: Samples::default(),
        });
        Ok(id)
    }

    /// Append a frame that is already encoded, to be shown after the last one
    /// of its track for `duration` units of the track's timescale.
    ///
    /// `codestreams` has one Part 1 or HTJ2K codestream of the whole frame, or
    /// two of its fields in the order that [`Mj2VideoOptions::fields`] states.
    /// Each is copied byte for byte, and its packets are not decoded.
    ///
    /// # Errors
    /// Those of [`wrap_codestream`] for a codestream that is damaged, that has
    /// bytes after it, or that the track's colour, palette, channels or
    /// resolution do not suit. [`J2kError::InvalidParameter`] also for a track
    /// that is not one of frames, a duration of zero, and, as `frame`, for the
    /// wrong number of codestreams, for fields that do not make a frame, for a
    /// side above 65535, and for a frame that differs from the track's first in
    /// size, components or their sampling. [`J2kError::LimitExceeded`] for a
    /// frame of 4 GiB or more.
    pub fn write_frame(
        &mut self,
        output: &mut Vec<u8>,
        track: u32,
        codestreams: &[&[u8]],
        duration: u32,
    ) -> Result<()> {
        let frame = self.check_frame(track, duration)?;
        let coded = codestreams
            .iter()
            .map(|codestream| Coded::of_codestream(codestream))
            .collect::<Result<Vec<_>>>()?;
        let first = frame.check(&coded)?;
        let bytes = codestreams
            .iter()
            .try_fold(0usize, |sum, codestream| {
                sum.checked_add(codestream.len())?.checked_add(BOX_HEADER)
            })
            .ok_or_else(sample_size_overflow)?;
        frame_size(bytes)?;
        let room = bytes
            .checked_add(BOX_HEADER)
            .ok_or_else(sample_size_overflow)?;
        reserve(output, room)?;
        self.append_frame(output, track, duration, first, |output| {
            for codestream in codestreams {
                container::write_contiguous_codestream_box(output, codestream)
                    .map_err(map_container_error)?;
            }
            Ok(())
        })
    }

    /// Encode a frame as [`encode_general_with`] does and append it, to be
    /// shown after the last one of its track for `duration` units of the
    /// track's timescale.
    ///
    /// `image` is the whole frame. Where [`Mj2VideoOptions::fields`] states two
    /// fields, every other line of each component goes in each field, from the
    /// first line in the top one, and the fields are encoded one after the
    /// other. `options`, `markers` and `control` then apply to each field.
    ///
    /// # Errors
    /// Those of [`encode_general_with`] and of
    /// [`write_frame`](Self::write_frame), and [`J2kError::InvalidParameter`]
    /// for an image that has no two fields: one that does not start at line
    /// zero, or that has a component whose lines cannot be shared between two
    /// codestreams of the right heights. Extensions of
    /// [`GeneralEncodeMarkers::part2`] are refused in the same way.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_frame(
        &mut self,
        output: &mut Vec<u8>,
        track: u32,
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
        markers: &GeneralEncodeMarkers<'_>,
        control: &GeneralEncodeControl<'_>,
        duration: u32,
    ) -> Result<()> {
        let frame = self.check_frame(track, duration)?;
        check_no_extension(markers)?;
        let fields = frame.split(image)?;
        let images = fields.images(image);
        let coded = images
            .iter()
            .map(|image| Coded::of_image(image, options))
            .collect::<Result<Vec<_>>>()?;
        let first = frame.check(&coded)?;
        self.append_frame(output, track, duration, first, |output| {
            for (image, coded) in images.iter().zip(&coded) {
                let start = boxes::open(output, b"jp2c")?;
                let codestream = output.len();
                encode_general_into(image, output, options, markers, control)?;
                coded.description.check_encoded(&output[codestream..])?;
                close_box(output, start, u32::MAX)?;
            }
            Ok(())
        })
    }

    /// Append samples of audio, copied byte for byte, to be heard after the
    /// last ones of their track.
    ///
    /// A sample has one value for each channel in turn, each of one byte or, for
    /// 16 bits, two with the most significant first. A long track is best given
    /// in parts, since the file has a box and an entry in a table for each
    /// call.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] for a track that is not one of audio, or
    /// bytes that are not one or more whole samples, and
    /// [`J2kError::LimitExceeded`] for a track of more than `u32::MAX` samples.
    pub fn write_audio(&mut self, output: &mut Vec<u8>, track: u32, samples: &[u8]) -> Result<()> {
        let index = self.index(track)?;
        let Media::Audio(options) = &self.tracks[index].media else {
            return refuse("track", "the track has frames and not audio");
        };
        let size = options.sample_bytes() as usize;
        if samples.is_empty() || !samples.len().is_multiple_of(size) {
            return refuse(
                "samples",
                "audio is given as one or more whole samples of every channel",
            );
        }
        let count = u32::try_from(samples.len() / size).map_err(|_| J2kError::LimitExceeded {
            limit: "mj2_samples",
            requested: (samples.len() / size) as u64,
            maximum: u32::MAX.into(),
        })?;
        let bytes = samples
            .len()
            .checked_add(2 * BOX_HEADER)
            .ok_or_else(sample_size_overflow)?;
        reserve(output, bytes)?;
        self.append_chunk(output, index, count, 1, |output| {
            output.extend_from_slice(samples);
            Ok(None)
        })
    }

    /// Set the edit list of a track, which says when its media is shown, in
    /// place of any that it had. Without one, or with an empty one, the whole
    /// media starts with the movie.
    ///
    /// Durations are in units of the movie's timescale, and times of the media
    /// in those of the track's. An edit may be given before the media that it
    /// shows, so [`finish`](Self::finish) checks them.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] for a track that does not exist.
    pub fn set_edits(&mut self, track: u32, edits: &[Mj2Edit]) -> Result<()> {
        let index = self.index(track)?;
        let mut kept = Vec::new();
        kept.try_reserve_exact(edits.len())
            .map_err(|_| sample_size_overflow())?;
        kept.extend_from_slice(edits);
        self.tracks[index].edits = kept;
        Ok(())
    }

    /// Append the movie box, which ends the file. Nothing can be added after
    /// that.
    ///
    /// # Errors
    /// [`J2kError::InvalidParameter`] as `track` where there is no track of
    /// frames or a track has no samples, and as `edits` where an edit lasts no
    /// time, shows media that its track does not have, or is an empty one at
    /// the end. The caller may put that right and call this again.
    pub fn finish(&mut self, output: &mut Vec<u8>) -> Result<()> {
        self.check_open()?;
        let held = output.len();
        boxes::write_movie(output, &self.movie, &self.tracks)
            .inspect_err(|_| output.truncate(held))?;
        self.finished = true;
        Ok(())
    }

    fn check_open(&self) -> Result<()> {
        if self.finished {
            return refuse("writer", "the file is finished, and nothing can follow it");
        }
        Ok(())
    }

    fn index(&self, track: u32) -> Result<usize> {
        self.check_open()?;
        (track as usize)
            .checked_sub(1)
            .filter(|index| *index < self.tracks.len())
            .ok_or(J2kError::InvalidParameter {
                parameter: "track",
                message: "the file has no track of this number",
            })
    }

    fn check_frame(&self, track: u32, duration: u32) -> Result<Frame<'_>> {
        let index = self.index(track)?;
        let Media::Video { options, frames } = &self.tracks[index].media else {
            return refuse("track", "the track has audio and not frames");
        };
        // Part 12, 8.6.1.1 (page 56), allows zero for the last sample alone.
        if duration == 0 {
            return refuse("duration", "a frame must last for some time");
        }
        Ok(Frame {
            options: options.get(),
            first: frames.as_ref(),
        })
    }

    /// Append a chunk that is one frame, whose boxes `write` appends. The
    /// frame is described by `description` where it is the first of its track,
    /// or the first to need a check that the others did not.
    fn append_frame(
        &mut self,
        output: &mut Vec<u8>,
        track: u32,
        duration: u32,
        description: Option<FrameDescription>,
        write: impl FnOnce(&mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        let index = self.index(track)?;
        self.append_chunk(output, index, 1, duration, |output| {
            let start = output.len();
            write(output)?;
            frame_size(output.len() - start).map(Some)
        })?;
        if let (Some(description), Media::Video { frames, .. }) =
            (description, &mut self.tracks[index].media)
        {
            *frames = Some(description);
        }
        Ok(())
    }

    /// Append a media data box with one chunk, which `write` appends, giving
    /// the size of its sample where that is a frame.
    ///
    /// The movie box comes after every chunk, so nothing here waits for it, and
    /// the offset of a chunk is known when it is written. A box for each chunk
    /// has a length that is known then too. One box for all of them would need
    /// the caller to go back and fill in its length (Part 12, 8.1.1, page 37,
    /// allows any number of these boxes).
    fn append_chunk(
        &mut self,
        output: &mut Vec<u8>,
        index: usize,
        count: u32,
        duration: u32,
        write: impl FnOnce(&mut Vec<u8>) -> Result<Option<u32>>,
    ) -> Result<()> {
        let held = output.len();
        let samples = &mut self.tracks[index].samples;
        let written = &mut self.written;
        let append = || {
            let start = boxes::open(output, b"mdat")?;
            let size = write(output)?;
            let bytes = output.len() - start - BOX_HEADER;
            close_box(output, start, u32::MAX)?;
            let whole = output.len() - start;
            let end = written
                .checked_add(whole as u64)
                .ok_or_else(sample_size_overflow)?;
            samples.push(end - bytes as u64, count, duration, size)?;
            *written = end;
            Ok(())
        };
        append().inspect_err(|_: &J2kError| output.truncate(held))
    }
}

/// The size of a frame as its table states it.
fn frame_size(bytes: usize) -> Result<u32> {
    u32::try_from(bytes).map_err(|_| J2kError::LimitExceeded {
        limit: "mj2_frame_bytes",
        requested: bytes as u64,
        maximum: u32::MAX.into(),
    })
}
