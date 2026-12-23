//! Reading and writing Motion JPEG 2000 files: their tracks, their timing, and
//! the pictures of their frames. See docs/motion-jpeg-2000.md for the contract,
//! and for the clauses of ISO/IEC 15444-3:2007 and ISO/IEC 14496-12:2026.
//!
//! `emuella_j2k_container::mj2` finds everything in the file. This module
//! gives it with the errors of this crate, `picture` decodes frames, and
//! `write` writes files.

mod picture;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod two_field_tests;
mod weave;
mod write;

pub use picture::{Mj2Frame, Mj2Picture};
pub use write::{
    Mj2AudioEncoding, Mj2AudioOptions, Mj2TrackOptions, Mj2VideoOptions, Mj2WriteOptions, Mj2Writer,
};

pub use crate::container::mj2::{
    CleanAperture as Mj2CleanAperture, Codestream as Mj2Codestream, Edit as Mj2Edit,
    EditContent as Mj2EditContent, FieldCoding as Mj2FieldCoding, FieldOrder as Mj2FieldOrder,
    GraphicsMode as Mj2GraphicsMode, Matrix as Mj2Matrix,
    OriginalFieldOrder as Mj2OriginalFieldOrder, OriginalFormat as Mj2OriginalFormat,
    PcmDescription as Mj2PcmDescription, PixelAspectRatio as Mj2PixelAspectRatio,
    Presented as Mj2Presented, Sample as Mj2Sample, Samples as Mj2Samples,
    Subsampling as Mj2Subsampling,
};

use crate::container::mj2;
use crate::*;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::num::NonZeroU32;

/// The structure of a Motion JPEG 2000 file, borrowed from its bytes.
///
/// ```no_run
/// use emuella_j2k_core::{DecodeOptions, Mj2Media, Mj2Movie, Mj2Picture};
///
/// let file = std::fs::read("film.mj2")?;
/// let movie = Mj2Movie::read(&file)?;
/// for track in movie.tracks.iter().filter(|track| track.enabled) {
///     if !matches!(track.media, Mj2Media::Video { .. }) {
///         continue;
///     }
///     // The picture that is shown one and a half seconds after the start.
///     if let Some(shown) = track.sample_at(3, 2)?
///         && let Some(frame) = track.frame(shown.sample.index)?
///     {
///         let image = frame.decode(Mj2Picture::Frame, &DecodeOptions::default())?;
///         println!("{} by {}", image.info.width, image.info.height);
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Mj2Movie<'a> {
    /// The brands of the File Type box, one of which is `mjp2`.
    pub compatible_brands: Vec<[u8; 4]>,
    /// Units per second of movie time. Never zero.
    pub timescale: u32,
    /// The duration that the file states, in units of `timescale`, or `None`
    /// where it says that it is not known.
    pub duration: Option<u64>,
    /// When the movie was made, in seconds since the start of 1904 in UTC.
    pub creation_time: u64,
    /// When the movie was last changed, on the same clock.
    pub modification_time: u64,
    /// The preferred rate of playback, a 16.16 fixed-point number.
    pub rate: i32,
    /// The preferred volume, an 8.8 fixed-point number.
    pub volume: i16,
    /// The transformation of the whole presentation.
    pub matrix: Mj2Matrix,
    /// Every track, in file order, whether or not its samples can be read.
    pub tracks: Vec<Mj2Track<'a>>,
}

/// One track of a Motion JPEG 2000 file.
///
/// Its layer, matrices and display size, with the graphics mode of
/// [`Mj2Media::Video`], say how a player composes the tracks. They are
/// reported, and no decoded picture is changed by them.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Mj2Track<'a> {
    /// The number that identifies the track in its movie. Never zero.
    pub id: u32,
    /// Whether the track is enabled. A player treats a disabled one as if it
    /// were not there. It can be read all the same.
    pub enabled: bool,
    /// Whether the track takes part in the presentation.
    pub in_movie: bool,
    /// Whether the track takes part in a preview of the presentation.
    pub in_preview: bool,
    /// Whether `width` and `height` give a ratio alone and not a size.
    pub size_is_aspect_ratio: bool,
    /// When the track was made, in seconds since the start of 1904 in UTC.
    pub creation_time: u64,
    /// When the track was last changed, on the same clock.
    pub modification_time: u64,
    /// The duration that the file states, in units of the movie's timescale,
    /// or `None` where it says that it is not known.
    pub duration: Option<u64>,
    /// Depth in the composition. Lower numbers are nearer the viewer.
    pub layer: i16,
    /// Tracks of one non-zero group are alternatives to each other.
    pub alternate_group: i16,
    /// Relative volume of an audio track, an 8.8 fixed-point number.
    pub volume: i16,
    /// The transformation of this track's pictures.
    pub matrix: Mj2Matrix,
    /// Width at which to show the pictures, a 16.16 fixed-point number, before
    /// the matrix applies. It need not be the width of the frames.
    pub width: u32,
    /// Height at which to show the pictures, likewise.
    pub height: u32,
    /// The edit list, in order, which [`Self::sample_at`] applies. Empty where
    /// the file has none, and then the media starts with the movie.
    pub edits: Vec<Mj2Edit>,
    /// Units per second of the media. Never zero.
    pub timescale: u32,
    /// The duration of the media that the file states, in units of
    /// `timescale`, or `None` where it says that it is not known.
    pub media_duration: Option<u64>,
    /// The language of the media, three letters of ISO 639-2.
    pub language: [u8; 3],
    /// The kind of media, such as `vide`, `soun` or `hint`.
    pub handler: [u8; 4],
    /// What the samples are.
    pub media: Mj2Media<'a>,
    inner: mj2::Track<'a>,
}

/// What the samples of a track are.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mj2Media<'a> {
    /// Pictures, with at least one Motion JPEG 2000 description.
    #[non_exhaustive]
    Video {
        /// How the pictures combine with those behind them.
        graphics_mode: Mj2GraphicsMode,
        /// Red, green and blue for the modes that use a colour.
        opcolor: [u16; 3],
        /// The descriptions that [`Mj2Sample::description`] counts.
        descriptions: Vec<Mj2VideoDescription<'a>>,
    },
    /// Sound, with at least one uncompressed description. Its samples are
    /// given as they are and are not decoded.
    #[non_exhaustive]
    Audio {
        /// Place in the stereo field, an 8.8 fixed-point number from -1 (left)
        /// to 1 (right).
        balance: i16,
        /// The descriptions that [`Mj2Sample::description`] counts.
        descriptions: Vec<Mj2AudioDescription>,
    },
    /// Anything else, whose samples are not read.
    #[non_exhaustive]
    Other {
        /// The format of each sample entry, for a video or audio track.
        formats: Vec<[u8; 4]>,
    },
}

/// A sample entry of a video track.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mj2VideoDescription<'a> {
    /// Motion JPEG 2000 frames (`mjp2`).
    MotionJpeg2000(Box<Mj2FrameDescription<'a>>),
    /// Another format, whose samples are not read as frames.
    Other([u8; 4]),
}

/// What an `mjp2` sample entry says of its frames.
///
/// The depth and the resolutions are as given. Decoding a picture compares them
/// with the JP2 Header box; see [`Mj2Frame::decode`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mj2FrameDescription<'a> {
    /// Width of the frame.
    pub width: u32,
    /// Height of the frame, with both of its fields where it has two.
    pub height: u32,
    /// Components in each codestream.
    pub components: u16,
    /// Pixels per inch across, a 16.16 fixed-point number, of the component
    /// with the highest resolution.
    pub horizontal_resolution: u32,
    /// Pixels per inch down, likewise.
    pub vertical_resolution: u32,
    /// What the pictures hold: 0x18 is colour without alpha, 0x28 greyscale
    /// without alpha, and 0x20 either with alpha.
    pub depth: u16,
    /// The contents of the JP2 Header box: the boxes that give the colour,
    /// palette, channels and opacity of every frame, as they would those of the
    /// image in a JP2 file.
    pub jp2_header: &'a [u8],
    /// How many codestreams a frame has.
    pub fields: Mj2FieldCoding,
    /// How the material was scanned before it was coded.
    pub original_format: Option<Mj2OriginalFormat>,
    /// The JPEG 2000 profiles that the codestreams conform to, as brands.
    pub profiles: Option<&'a [[u8; 4]]>,
    /// The start of each codestream, which the samples leave out. Empty where
    /// codestreams are whole.
    pub prefix: &'a [u8],
    /// Where chroma samples lie. Decoded pictures are not changed by it.
    pub subsampling: Option<Mj2Subsampling>,
    /// The shape of a pixel. Decoded pictures are not changed by it.
    pub pixel_aspect_ratio: Option<Mj2PixelAspectRatio>,
    /// The part of the picture to show. Decoded pictures are not cropped to it.
    pub clean_aperture: Option<Mj2CleanAperture>,
}

/// A sample entry of an audio track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mj2AudioDescription {
    /// Uncompressed audio in offset binary (`raw `).
    OffsetBinary(Mj2PcmDescription),
    /// Uncompressed audio in two's complement, most significant byte first
    /// (`twos`).
    TwosComplement(Mj2PcmDescription),
    /// Another format.
    Other([u8; 4]),
}

impl<'a> Mj2Movie<'a> {
    /// Reads the structure of a Motion JPEG 2000 file, and no codestream.
    ///
    /// # Errors
    ///
    /// [`J2kError::Unsupported`], naming the box or the format, where the file
    /// is fragmented, has a compressed movie box, keeps the samples of a track
    /// that would be read in another file, or uses a version of a box that is
    /// not read. [`J2kError::InvalidInput`] or [`J2kError::TruncatedInput`]
    /// where it is damaged or cut short.
    pub fn read(input: &'a [u8]) -> Result<Self> {
        let movie = mj2::Movie::read(input).map_err(map_container_error)?;
        Ok(Self {
            compatible_brands: movie
                .file_type
                .compatible_brands
                .iter()
                .map(|brand| brand.0)
                .collect(),
            timescale: movie.timescale,
            duration: movie.duration,
            creation_time: movie.creation_time,
            modification_time: movie.modification_time,
            rate: movie.rate,
            volume: movie.volume,
            matrix: movie.matrix,
            tracks: movie.tracks.into_iter().map(Mj2Track::new).collect(),
        })
    }

    /// The track with this number.
    #[must_use]
    pub fn track(&self, id: u32) -> Option<&Mj2Track<'a>> {
        self.tracks.iter().find(|track| track.id == id)
    }
}

impl<'a> Mj2Track<'a> {
    fn new(track: mj2::Track<'a>) -> Self {
        Self {
            id: track.id,
            enabled: track.enabled,
            in_movie: track.in_movie,
            in_preview: track.in_preview,
            size_is_aspect_ratio: track.size_is_aspect_ratio,
            creation_time: track.creation_time,
            modification_time: track.modification_time,
            duration: track.duration,
            layer: track.layer,
            alternate_group: track.alternate_group,
            volume: track.volume,
            matrix: track.matrix,
            width: track.width,
            height: track.height,
            edits: track.edits.clone(),
            timescale: track.timescale,
            media_duration: track.media_duration,
            language: track.language,
            handler: track.handler.0,
            media: Mj2Media::new(&track.media),
            inner: track,
        }
    }

    /// How many samples the track has, or `None` where they cannot be read.
    /// Each sample of a video track is one frame, whether it has one field or
    /// two.
    #[must_use]
    pub fn sample_count(&self) -> Option<u32> {
        self.inner.sample_count()
    }

    /// The sum of the durations of the samples, in units of `timescale`, or
    /// `None` where they cannot be read.
    #[must_use]
    pub fn sample_duration(&self) -> Option<u64> {
        self.inner.sample_duration()
    }

    /// The samples in decoding order from the one at `index`, counted from
    /// zero: the bytes of frames or of audio, with their times.
    ///
    /// Finding the first takes time linear in the sample tables, and each after
    /// it constant time.
    ///
    /// # Errors
    ///
    /// [`J2kError::Unsupported`], naming the format, for a track of
    /// [`Mj2Media::Other`].
    pub fn samples_from(&self, index: u32) -> Result<Mj2Samples<'a>> {
        self.inner.samples_from(index).map_err(map_container_error)
    }

    /// The sample at `index`, counted from zero in decoding order, or `None`
    /// past the last. To read many in turn, [`Self::samples_from`] does less
    /// work.
    ///
    /// # Errors
    ///
    /// Those of [`Self::samples_from`].
    pub fn sample(&self, index: u32) -> Result<Option<Mj2Sample<'a>>> {
        self.inner.sample(index).map_err(map_container_error)
    }

    /// The sample that the track shows `time / timescale` seconds after the
    /// movie starts, through the edit list where there is one.
    ///
    /// `None` is for a time before the media starts, in an empty edit, or after
    /// the last edit or sample. What a player shows where an edit reaches a time
    /// that no sample covers is not defined, and that is `None` too. A time can
    /// be given in units of the movie, of the media or of anything else, and is
    /// not rounded. The work is linear in the edits and the sample tables.
    ///
    /// # Errors
    ///
    /// [`J2kError::InvalidParameter`] for a `timescale` of zero.
    /// [`J2kError::Unsupported`] where the file can be read in two ways: for a
    /// time after a last edit or a last sample that has no duration, and for one
    /// at which two samples overlap or between samples that leave a gap. Also
    /// for a track of [`Mj2Media::Other`].
    pub fn sample_at(&self, time: u64, timescale: u32) -> Result<Option<Mj2Presented<'a>>> {
        let timescale = NonZeroU32::new(timescale).ok_or(J2kError::InvalidParameter {
            parameter: "timescale",
            message: "a timescale must not be zero",
        })?;
        self.inner
            .sample_at(time, timescale)
            .map_err(map_container_error)
    }

    /// The frames in decoding order from the one at `index`, counted from
    /// zero. A damaged sample is an error for its frame alone.
    ///
    /// # Errors
    ///
    /// [`J2kError::Unsupported`] for a track that is not of Motion JPEG 2000
    /// pictures.
    pub fn frames_from(&self, index: u32) -> Result<Mj2Frames<'_, 'a>> {
        Ok(Mj2Frames {
            frames: self.inner.frames_from(index).map_err(map_container_error)?,
            track: &self.inner,
        })
    }

    /// The frame at `index`, counted from zero in decoding order, or `None`
    /// past the last. To read many in turn, [`Self::frames_from`] does less
    /// work.
    ///
    /// # Errors
    ///
    /// Those of [`Self::frames_from`], and [`J2kError::InvalidInput`] or
    /// [`J2kError::TruncatedInput`] for a sample whose boxes are damaged or that
    /// has not the codestreams that its sample entry states.
    pub fn frame(&self, index: u32) -> Result<Option<Mj2Frame<'_, 'a>>> {
        self.frames_from(index)?.next().transpose()
    }
}

/// The frames of a track in decoding order.
#[derive(Debug, Clone)]
pub struct Mj2Frames<'t, 'a> {
    frames: mj2::Frames<'t, 'a>,
    track: &'t mj2::Track<'a>,
}

impl<'t, 'a> Iterator for Mj2Frames<'t, 'a> {
    type Item = Result<Mj2Frame<'t, 'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        let frame = self.frames.next()?.map_err(map_container_error);
        Some(frame.and_then(|frame| Mj2Frame::new(self.track, frame)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.frames.size_hint()
    }
}

impl<'a> Mj2Media<'a> {
    fn new(media: &mj2::Media<'a>) -> Self {
        match media {
            mj2::Media::Video {
                graphics_mode,
                opcolor,
                descriptions,
                ..
            } => Self::Video {
                graphics_mode: *graphics_mode,
                opcolor: *opcolor,
                descriptions: descriptions.iter().map(Mj2VideoDescription::new).collect(),
            },
            mj2::Media::Audio {
                balance,
                descriptions,
                ..
            } => Self::Audio {
                balance: *balance,
                descriptions: descriptions.iter().map(Mj2AudioDescription::new).collect(),
            },
            mj2::Media::Other { formats, .. } => Self::Other {
                formats: formats.iter().map(|format| format.0).collect(),
            },
            _ => Self::Other {
                formats: Vec::new(),
            },
        }
    }
}

impl<'a> Mj2VideoDescription<'a> {
    fn new(description: &mj2::VideoDescription<'a>) -> Self {
        let description = match description {
            mj2::VideoDescription::MotionJpeg2000(description) => description,
            mj2::VideoDescription::Other(format) => return Self::Other(format.0),
            _ => return Self::Other([0; 4]),
        };
        Self::MotionJpeg2000(Box::new(Mj2FrameDescription {
            width: description.image_header.width,
            height: description.image_header.height,
            components: description.image_header.components,
            horizontal_resolution: description.horizontal_resolution,
            vertical_resolution: description.vertical_resolution,
            depth: description.depth,
            jp2_header: description.jp2_header,
            fields: description.fields,
            original_format: description.original_format,
            profiles: description.profiles,
            prefix: description.prefix,
            subsampling: description.subsampling,
            pixel_aspect_ratio: description.pixel_aspect_ratio,
            clean_aperture: description.clean_aperture,
        }))
    }
}

impl Mj2AudioDescription {
    fn new(description: &mj2::AudioDescription) -> Self {
        match *description {
            mj2::AudioDescription::OffsetBinary(pcm) => Self::OffsetBinary(pcm),
            mj2::AudioDescription::TwosComplement(pcm) => Self::TwosComplement(pcm),
            mj2::AudioDescription::Other(format) => Self::Other(format.0),
            _ => Self::Other([0; 4]),
        }
    }
}
