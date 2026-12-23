//! The structure of a Motion JPEG 2000 file: its tracks, their timing and
//! where the codestreams of each frame are.
//!
//! Clauses that name Part 3 are of ISO/IEC 15444-3:2007 (retrieval revision
//! `f3a61550b0f5964081650e1d1fa109da57631fb2`), and those that name Part 12
//! are of ISO/IEC 14496-12:2026. Pages are PDF pages. Part 3 relies on an
//! older edition of Part 12: `docs/motion-jpeg-2000.md` lists every box read,
//! the readings chosen where the editions may differ, and what is refused.
//!
//! [`Movie::read`] checks the sample tables once against each other and
//! against the length of the file, in time linear in that length. The tables
//! and the media stay where they are in the file, and nothing is decoded.

use crate::{
    BoxRecord, ContainerError, FileTypeBox, FourCc, Result, boxes, checked_slice, invalid,
    parse_box_header, parse_file_type, read_u32, validate_signature,
};
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

mod description;
mod samples;
#[cfg(test)]
mod tests;
mod timeline;

pub use description::{
    AudioDescription, CleanAperture, FieldCoding, FieldOrder, FrameDescription, OriginalFieldOrder,
    OriginalFormat, PcmDescription, PixelAspectRatio, Subsampling, VideoDescription,
};
use samples::SampleTables;
pub use samples::{Codestream, Frame, Frames, Sample, Samples};
pub use timeline::Presented;

/// The brand and the video sample entry of Motion JPEG 2000 (Part 3, 5 and
/// 6.1, pages 10 and 12).
const MJP2: FourCc = FourCc::new(*b"mjp2");
const MOVIE: FourCc = FourCc::new(*b"moov");
const MOVIE_HEADER: FourCc = FourCc::new(*b"mvhd");
const MOVIE_EXTENDS: FourCc = FourCc::new(*b"mvex");
const MOVIE_FRAGMENT: FourCc = FourCc::new(*b"moof");
const COMPRESSED_MOVIE: FourCc = FourCc::new(*b"!mov");
const COMPRESSED_FRAGMENT: FourCc = FourCc::new(*b"!mof");
const TRACK: FourCc = FourCc::new(*b"trak");
const TRACK_HEADER: FourCc = FourCc::new(*b"tkhd");
const EDITS: FourCc = FourCc::new(*b"edts");
const EDIT_LIST: FourCc = FourCc::new(*b"elst");
const MEDIA: FourCc = FourCc::new(*b"mdia");
const MEDIA_HEADER: FourCc = FourCc::new(*b"mdhd");
const HANDLER: FourCc = FourCc::new(*b"hdlr");
const MEDIA_INFORMATION: FourCc = FourCc::new(*b"minf");
const VIDEO_MEDIA_HEADER: FourCc = FourCc::new(*b"vmhd");
const SOUND_MEDIA_HEADER: FourCc = FourCc::new(*b"smhd");
const DATA_INFORMATION: FourCc = FourCc::new(*b"dinf");
const DATA_REFERENCE: FourCc = FourCc::new(*b"dref");
const DATA_ENTRY_URN: FourCc = FourCc::new(*b"urn ");
const SAMPLE_TABLE: FourCc = FourCc::new(*b"stbl");
const SAMPLE_DESCRIPTION: FourCc = FourCc::new(*b"stsd");
const VIDEO_HANDLER: FourCc = FourCc::new(*b"vide");
const SOUND_HANDLER: FourCc = FourCc::new(*b"soun");
const ENCRYPTED_VIDEO: FourCc = FourCc::new(*b"encv");
const ENCRYPTED_AUDIO: FourCc = FourCc::new(*b"enca");

/// What `u`, `v` and `w` of a matrix must be (Part 3, 4.6, page 9).
const MATRIX_LAST_COLUMN: [i32; 3] = [0, 0, 0x4000_0000];

/// The structure of a Motion JPEG 2000 file, borrowed from its bytes.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Movie<'a> {
    /// The File Type box. Its brand is `mjp2`, and its list may name more.
    pub file_type: FileTypeBox,
    /// Units per second of movie time. Never zero.
    pub timescale: u32,
    /// The duration that the Movie Header box states, in units of
    /// `timescale`, or `None` where it says that it is not known.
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
    pub matrix: Matrix,
    /// Every track, in file order, whether or not its samples can be read.
    pub tracks: Vec<Track<'a>>,
}

/// One track of a movie.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Track<'a> {
    /// The number that identifies the track in its movie. Never zero.
    pub id: u32,
    /// Whether the track is enabled. A disabled one is to be treated as if it
    /// were not there, which is left to the caller.
    pub enabled: bool,
    /// Whether the track takes part in the presentation.
    pub in_movie: bool,
    /// Whether the track takes part in a preview of the presentation.
    pub in_preview: bool,
    /// Whether `width` and `height` give a ratio alone and not a size, which
    /// the edition that Part 3 relies on may not define.
    pub size_is_aspect_ratio: bool,
    /// When the track was made, in seconds since the start of 1904 in UTC.
    pub creation_time: u64,
    /// When the track was last changed, on the same clock.
    pub modification_time: u64,
    /// The duration that the Track Header box states, in units of the movie's
    /// timescale, or `None` where it says that it is not known.
    pub duration: Option<u64>,
    /// Depth in the composition. Lower numbers are nearer the viewer.
    pub layer: i16,
    /// Tracks of one non-zero group are alternatives to each other.
    pub alternate_group: i16,
    /// Relative volume of an audio track, an 8.8 fixed-point number.
    pub volume: i16,
    /// The transformation of this track's pictures.
    pub matrix: Matrix,
    /// Width at which to show the pictures, a 16.16 fixed-point number, before
    /// the matrix applies. It need not be the width of the frames.
    pub width: u32,
    /// Height at which to show the pictures, likewise.
    pub height: u32,
    /// The edit list, in order. Empty where the file has none, and then the
    /// media starts with the movie. It is read only for a track whose samples
    /// can be read.
    pub edits: Vec<Edit>,
    /// Units per second of the media. Never zero.
    pub timescale: u32,
    /// The duration that the Media Header box states, in units of
    /// `timescale`, or `None` where it says that it is not known.
    pub media_duration: Option<u64>,
    /// The language of the media, three letters of ISO 639-2.
    pub language: [u8; 3],
    /// The kind of media, such as `vide`, `soun` or `hint`.
    pub handler: FourCc,
    /// What the samples are.
    pub media: Media<'a>,
    movie_timescale: u32,
    tables: Option<SampleTables<'a>>,
}

/// What the samples of a track are.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Media<'a> {
    /// Pictures, with at least one Motion JPEG 2000 description.
    #[non_exhaustive]
    Video {
        /// How the pictures combine with those behind them.
        graphics_mode: GraphicsMode,
        /// Red, green and blue for the modes that use a colour.
        opcolor: [u16; 3],
        /// The descriptions that samples refer to.
        descriptions: Vec<VideoDescription<'a>>,
    },
    /// Sound, with at least one uncompressed description.
    #[non_exhaustive]
    Audio {
        /// Place in the stereo field, an 8.8 fixed-point number from -1 (left)
        /// to 1 (right).
        balance: i16,
        /// The descriptions that samples refer to.
        descriptions: Vec<AudioDescription>,
    },
    /// Anything else. The track does not stop the file from being read, but
    /// its sample tables are not looked at.
    #[non_exhaustive]
    Other {
        /// The format of each sample entry, for a video or audio track.
        formats: Vec<FourCc>,
    },
}

/// How a picture combines with those behind it (Part 3, 4.6, page 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphicsMode {
    /// It covers them.
    Copy,
    /// It covers them except where it has the `opcolor`.
    Transparent,
    /// Its alpha channel says how much of it shows.
    Alpha,
    /// As `Alpha`, for colours already multiplied over black.
    PremultipliedBlackAlpha,
    /// An alpha channel for each colour says how much of it shows.
    ComponentAlpha,
    /// A mode that Part 3 does not define.
    Other(u16),
}

impl GraphicsMode {
    fn new(value: u16) -> Self {
        match value {
            0 => Self::Copy,
            0x24 => Self::Transparent,
            0x100 => Self::Alpha,
            0x102 => Self::PremultipliedBlackAlpha,
            0x110 => Self::ComponentAlpha,
            other => Self::Other(other),
        }
    }

    /// The number that a Video Media Header box has for this mode.
    #[must_use]
    pub const fn code(self) -> u16 {
        match self {
            Self::Copy => 0,
            Self::Transparent => 0x24,
            Self::Alpha => 0x100,
            Self::PremultipliedBlackAlpha => 0x102,
            Self::ComponentAlpha => 0x110,
            Self::Other(code) => code,
        }
    }
}

/// A transformation of the plane (Part 3, 4.6, page 9): `x' = ax + cy + tx`
/// and `y' = bx + dy + ty`. Each field is a 16.16 fixed-point number. A
/// projective matrix is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Matrix {
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub d: i32,
    pub tx: i32,
    pub ty: i32,
}

impl Matrix {
    /// The transformation that changes nothing.
    pub const IDENTITY: Self = Self::new([0x1_0000, 0, 0, 0x1_0000], [0, 0]);

    /// Describe a transformation by `a`, `b`, `c` and `d`, and then `tx` and
    /// `ty`.
    #[must_use]
    pub const fn new([a, b, c, d]: [i32; 4], [tx, ty]: [i32; 2]) -> Self {
        Self { a, b, c, d, tx, ty }
    }
}

/// One entry of an edit list (Part 12, 8.6.6, pages 66 to 68).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Edit {
    /// How long the edit lasts, in units of the movie's timescale.
    pub duration: u64,
    /// What the edit shows.
    pub content: EditContent,
}

impl Edit {
    /// Describe an edit of `duration` units of the movie's timescale.
    #[must_use]
    pub const fn new(duration: u64, content: EditContent) -> Self {
        Self { duration, content }
    }
}

/// What an edit shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditContent {
    /// Nothing.
    Empty,
    /// The media at its usual rate, from this composition time in units of the
    /// media's timescale.
    Media(u64),
    /// The one moment of the media at this composition time.
    Dwell(u64),
}

impl<'a> Movie<'a> {
    /// Reads the structure of a Motion JPEG 2000 file.
    ///
    /// A file is refused as [`ContainerError::Unsupported`], naming the box or
    /// the format, where it is fragmented, has a compressed movie box, keeps
    /// the samples of a track that would be read in another file, or uses a
    /// version of a box that is not read. Other errors say that the file is
    /// cut short or damaged.
    pub fn read(input: &'a [u8]) -> Result<Self> {
        let mut boxes = Boxes::file(input);
        let signature = boxes.expect_next()?;
        if signature.box_type != boxes::SIGNATURE {
            return Err(at(
                &signature,
                "first box must be the JPEG 2000 signature box",
            ));
        }
        validate_signature(input, &signature)?;
        let file_type_record = boxes.expect_next()?;
        if file_type_record.box_type != boxes::FILE_TYPE {
            return Err(at(
                &file_type_record,
                "second box must be the file type box",
            ));
        }
        let file_type = parse_file_type(input, &file_type_record)?;
        if file_type.brand != MJP2 || !file_type.compatible_brands.contains(&MJP2) {
            return Err(at(
                &file_type_record,
                "Motion JPEG 2000 requires `mjp2` as the brand and in the compatibility list",
            ));
        }

        let mut movie = None;
        for record in boxes {
            let record = record?;
            match record.box_type {
                boxes::SIGNATURE | boxes::FILE_TYPE => {
                    return Err(at(&record, "the file must contain this box once"));
                }
                MOVIE_FRAGMENT => return Err(refused(&record, "movie fragments are not read")),
                COMPRESSED_MOVIE | COMPRESSED_FRAGMENT => {
                    return Err(refused(&record, "compressed movie boxes are not read"));
                }
                MOVIE if movie.is_some() => {
                    return Err(at(&record, "the file must contain this box once"));
                }
                MOVIE => movie = Some(record),
                _ => {}
            }
        }
        let movie = movie.ok_or_else(|| invalid(None, Some(MOVIE), "the file has no movie box"))?;
        read_movie(input, file_type, &movie)
    }

    /// The track with this number.
    #[must_use]
    pub fn track(&self, id: u32) -> Option<&Track<'a>> {
        self.tracks.iter().find(|track| track.id == id)
    }
}

impl<'a> Track<'a> {
    /// How many samples the track has, or `None` where they cannot be read.
    /// Each sample of a video track is one frame, whether it has one field or
    /// two.
    #[must_use]
    pub fn sample_count(&self) -> Option<u32> {
        self.tables.map(SampleTables::sample_count)
    }

    /// The sum of the durations of the samples, in units of `timescale`, or
    /// `None` where they cannot be read.
    #[must_use]
    pub fn sample_duration(&self) -> Option<u64> {
        self.tables.map(SampleTables::duration)
    }

    /// The samples in decoding order, with constant work for each.
    ///
    /// A track of [`Media::Other`] is refused by the name of its format.
    pub fn samples(&self) -> Result<Samples<'a>> {
        self.samples_from(0)
    }

    /// The samples in decoding order from the one at `index`, counted from
    /// zero. Finding the first takes time linear in the sample tables.
    pub fn samples_from(&self, index: u32) -> Result<Samples<'a>> {
        self.tables
            .map(|tables| tables.samples_from(index))
            .ok_or_else(|| self.refusal())
    }

    /// The sample at `index`, counted from zero in decoding order, or `None`
    /// past the last. To read many in turn, [`Self::samples`] does less work.
    pub fn sample(&self, index: u32) -> Result<Option<Sample<'a>>> {
        Ok(self.samples_from(index)?.next())
    }

    /// The frames in decoding order, each with its codestreams.
    ///
    /// A track that is not of Motion JPEG 2000 pictures is refused by name.
    pub fn frames(&self) -> Result<Frames<'_, 'a>> {
        self.frames_from(0)
    }

    /// The frames in decoding order from the one at `index`, counted from
    /// zero. Finding the first takes time linear in the sample tables.
    pub fn frames_from(&self, index: u32) -> Result<Frames<'_, 'a>> {
        let samples = self.samples_from(index)?;
        match &self.media {
            Media::Video { descriptions, .. } => Ok(Frames::new(samples, descriptions)),
            _ => Err(refused_type(
                self.handler,
                "the samples of this track are not pictures",
            )),
        }
    }

    /// The frame at `index`, counted from zero in decoding order, or `None`
    /// past the last. To read many in turn, [`Self::frames`] does less work.
    pub fn frame(&self, index: u32) -> Result<Option<Frame<'a>>> {
        self.frames_from(index)?.next().transpose()
    }

    /// Why the samples of this track are not read.
    fn refusal(&self) -> ContainerError {
        let formats: &[FourCc] = match &self.media {
            Media::Other { formats } => formats,
            _ => &[],
        };
        match formats.iter().find(|format| is_encrypted(**format)) {
            Some(format) => encrypted(*format),
            None => match formats.first() {
                Some(format) => {
                    refused_type(*format, "samples of this format are not Motion JPEG 2000")
                }
                None => refused_type(self.handler, "tracks of this kind are not read"),
            },
        }
    }
}

fn read_movie<'a>(input: &'a [u8], file_type: FileTypeBox, movie: &BoxRecord) -> Result<Movie<'a>> {
    let [header, extends] = children(input, movie, [MOVIE_HEADER, MOVIE_EXTENDS])?;
    if let Some(extends) = extends {
        return Err(refused(&extends, "movie fragments are not read"));
    }
    let header = required(header, movie, MOVIE_HEADER)?;
    let (version, _, mut fields) = full_box(input, &header, 1)?;
    let creation_time = fields.time(version)?;
    let modification_time = fields.time(version)?;
    let timescale = timescale(&header, &mut fields)?;
    let duration = fields.duration(version)?;
    let rate = fields.i32()?;
    let volume = fields.i16()?;
    fields.take::<10>()?;
    let matrix = matrix(&header, &mut fields)?;
    // Six words of no meaning, then the next free track number, which only
    // writers need.
    fields.take::<28>()?;

    let mut tracks = Vec::new();
    let mut ids = BTreeSet::new();
    for record in Boxes::within(input, movie)? {
        let record = record?;
        if record.box_type == TRACK {
            let track = read_track(input, &record, timescale)?;
            if !ids.insert(track.id) {
                return Err(at(&record, "two tracks have the same identifier"));
            }
            tracks.push(track);
        }
    }
    let is_motion_jpeg_2000 = |track: &Track<'_>| matches!(track.media, Media::Video { .. });
    if !tracks.iter().any(is_motion_jpeg_2000) {
        let formats = tracks.iter().filter_map(|track| match &track.media {
            Media::Other { formats } => Some(formats),
            _ => None,
        });
        return Err(
            match formats.flatten().find(|format| **format == ENCRYPTED_VIDEO) {
                Some(format) => encrypted(*format),
                None => at(movie, "the movie has no Motion JPEG 2000 video track"),
            },
        );
    }
    Ok(Movie {
        file_type,
        timescale,
        duration,
        creation_time,
        modification_time,
        rate,
        volume,
        matrix,
        tracks,
    })
}

fn read_track<'a>(input: &'a [u8], track: &BoxRecord, movie_timescale: u32) -> Result<Track<'a>> {
    let [header, edits, media] = children(input, track, [TRACK_HEADER, EDITS, MEDIA])?;
    let header = required(header, track, TRACK_HEADER)?;
    let media = required(media, track, MEDIA)?;

    let (version, flags, mut fields) = full_box(input, &header, 1)?;
    let creation_time = fields.time(version)?;
    let modification_time = fields.time(version)?;
    let id = fields.u32()?;
    if id == 0 {
        return Err(at(&header, "a track identifier must not be zero"));
    }
    fields.take::<4>()?;
    let duration = fields.duration(version)?;
    fields.take::<8>()?;
    let layer = fields.i16()?;
    let alternate_group = fields.i16()?;
    let volume = fields.i16()?;
    fields.take::<2>()?;
    let matrix = matrix(&header, &mut fields)?;
    let width = fields.u32()?;
    let height = fields.u32()?;

    let [media_header, handler, information] =
        children(input, &media, [MEDIA_HEADER, HANDLER, MEDIA_INFORMATION])?;
    let media_header = required(media_header, &media, MEDIA_HEADER)?;
    let (version, _, mut fields) = full_box(input, &media_header, 1)?;
    fields.time(version)?;
    fields.time(version)?;
    let timescale = timescale(&media_header, &mut fields)?;
    let media_duration = fields.duration(version)?;
    let packed = fields.u16()?;
    fields.take::<2>()?;
    let letter = |shift: u16| ((packed >> shift) & 0x1f) as u8 + 0x60;
    let language = [letter(10), letter(5), letter(0)];

    let handler = required(handler, &media, HANDLER)?;
    let (_, _, mut fields) = full_box(input, &handler, 0)?;
    fields.take::<4>()?;
    let handler = FourCc(fields.take()?);

    let (media, tables) = match handler {
        VIDEO_HANDLER | SOUND_HANDLER => {
            let information = required(information, &media, MEDIA_INFORMATION)?;
            read_media(input, handler, &information)?
        }
        _ => (
            Media::Other {
                formats: Vec::new(),
            },
            None,
        ),
    };
    let edits = match edits {
        Some(edits) if tables.is_some() => read_edits(input, &edits)?,
        _ => Vec::new(),
    };
    Ok(Track {
        id,
        enabled: flags & 1 != 0,
        in_movie: flags & 2 != 0,
        in_preview: flags & 4 != 0,
        size_is_aspect_ratio: flags & 8 != 0,
        creation_time,
        modification_time,
        duration,
        layer,
        alternate_group,
        volume,
        matrix,
        width,
        height,
        edits,
        timescale,
        media_duration,
        language,
        handler,
        media,
        movie_timescale,
        tables,
    })
}

/// Reads the Media Information box of a video or audio track.
fn read_media<'a>(
    input: &'a [u8],
    handler: FourCc,
    information: &BoxRecord,
) -> Result<(Media<'a>, Option<SampleTables<'a>>)> {
    let header_type = if handler == VIDEO_HANDLER {
        VIDEO_MEDIA_HEADER
    } else {
        SOUND_MEDIA_HEADER
    };
    let [header, data, table] = children(
        input,
        information,
        [header_type, DATA_INFORMATION, SAMPLE_TABLE],
    )?;
    let table = required(table, information, SAMPLE_TABLE)?;
    let [description] = children(input, &table, [SAMPLE_DESCRIPTION])?;
    let description = required(description, &table, SAMPLE_DESCRIPTION)?;
    let entries = description::entries(input, &description)?;
    if !entries.iter().any(|entry| entry.is_read(handler)) {
        let formats = entries.iter().map(|entry| entry.format()).collect();
        return Ok((Media::Other { formats }, None));
    }

    let data = required(data, information, DATA_INFORMATION)?;
    check_data_references(input, &data, &entries)?;
    let header = required(header, information, header_type)?;
    let (_, _, mut fields) = full_box(input, &header, 0)?;
    let count = entries.len();
    let media = if handler == VIDEO_HANDLER {
        Media::Video {
            graphics_mode: GraphicsMode::new(fields.u16()?),
            opcolor: [fields.u16()?, fields.u16()?, fields.u16()?],
            descriptions: entries
                .iter()
                .map(|entry| entry.video(input))
                .collect::<Result<_>>()?,
        }
    } else {
        let balance = fields.i16()?;
        fields.take::<2>()?;
        Media::Audio {
            balance,
            descriptions: entries
                .iter()
                .map(|entry| entry.audio(input))
                .collect::<Result<_>>()?,
        }
    };
    Ok((media, Some(SampleTables::read(input, &table, count)?)))
}

/// Refuses a track with a sample entry whose samples are not in this file
/// (Part 12, 8.7.2, pages 69 to 71).
fn check_data_references(
    input: &[u8],
    data: &BoxRecord,
    entries: &[description::Entry],
) -> Result<()> {
    let [references] = children(input, data, [DATA_REFERENCE])?;
    let references = required(references, data, DATA_REFERENCE)?;
    let (_, _, mut fields) = full_box(input, &references, 0)?;
    let count = fields.u32()?;
    let mut listed = Vec::new();
    let mut boxes = Boxes::after(input, &references, 8)?;
    for _ in 0..count {
        listed.push(boxes.expect_next()?);
    }
    for entry in entries {
        let reference = entry
            .data_reference()
            .checked_sub(1)
            .and_then(|index| listed.get(usize::from(index)))
            .ok_or_else(|| {
                at(
                    entry.record(),
                    "the sample entry names a data reference that does not exist",
                )
            })?;
        let in_this_file = match reference.box_type {
            boxes::DATA_ENTRY_URL | DATA_ENTRY_URN => full_box(input, reference, 0)?.1 & 1 != 0,
            _ => false,
        };
        if !in_this_file {
            return Err(refused(
                reference,
                "samples that are not at offsets in this file are not read",
            ));
        }
    }
    Ok(())
}

fn read_edits(input: &[u8], edits: &BoxRecord) -> Result<Vec<Edit>> {
    let [list] = children(input, edits, [EDIT_LIST])?;
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    let (version, flags, mut fields) = full_box(input, &list, 1)?;
    if flags & 1 != 0 {
        return Err(refused(&list, "a repeated edit list is not read"));
    }
    let count = fields.u32()?;
    if count == 0 {
        return Err(refused(&list, "an edit list without entries is not read"));
    }
    let edits: Vec<_> = if version == 0 {
        fields
            .table::<12>(count)?
            .iter()
            .map(|entry| {
                let [d0, d1, d2, d3, t0, t1, t2, t3, rate @ ..] = *entry;
                let duration = u32::from_be_bytes([d0, d1, d2, d3]);
                let time = i32::from_be_bytes([t0, t1, t2, t3]);
                edit(&list, duration.into(), time.into(), rate)
            })
            .collect::<Result<_>>()?
    } else {
        fields
            .table::<20>(count)?
            .iter()
            .map(|entry| {
                let mut fields = Fields::new(entry, &list);
                edit(&list, fields.u64()?, fields.i64()?, fields.take()?)
            })
            .collect::<Result<_>>()?
    };
    if edits
        .last()
        .is_some_and(|edit| edit.content == EditContent::Empty)
    {
        return Err(at(&list, "the last edit must not be empty"));
    }
    Ok(edits)
}

fn edit(list: &BoxRecord, duration: u64, media_time: i64, rate: [u8; 4]) -> Result<Edit> {
    let dwell = match u32::from_be_bytes(rate) {
        0 => true,
        0x0001_0000 => false,
        _ => {
            return Err(refused(
                list,
                "an edit at a rate other than 0 or 1 is not read",
            ));
        }
    };
    let content = match (u64::try_from(media_time), dwell) {
        (Ok(time), false) => EditContent::Media(time),
        (Ok(time), true) => EditContent::Dwell(time),
        (Err(_), _) if media_time == -1 => EditContent::Empty,
        (Err(_), _) => return Err(at(list, "a media time below zero must be -1")),
    };
    Ok(Edit { duration, content })
}

fn timescale(record: &BoxRecord, fields: &mut Fields<'_>) -> Result<u32> {
    match fields.u32()? {
        0 => Err(at(record, "a timescale must not be zero")),
        timescale => Ok(timescale),
    }
}

fn matrix(record: &BoxRecord, fields: &mut Fields<'_>) -> Result<Matrix> {
    let [a, b, u, c, d, v, tx, ty, w] = [
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
        fields.i32()?,
    ];
    if [u, v, w] != MATRIX_LAST_COLUMN {
        return Err(at(record, "the matrix must not be projective"));
    }
    Ok(Matrix { a, b, c, d, tx, ty })
}

fn is_encrypted(format: FourCc) -> bool {
    matches!(format, ENCRYPTED_VIDEO | ENCRYPTED_AUDIO)
}

fn encrypted(format: FourCc) -> ContainerError {
    refused_type(format, "encrypted samples are not read")
}

/// The boxes in a part of the file, in order, without a list of them. Ends
/// after the first error.
struct Boxes<'a> {
    input: &'a [u8],
    offset: usize,
    end: usize,
    /// Whether the last box may have a length of zero, to reach `end`.
    open_ended: bool,
}

impl<'a> Boxes<'a> {
    fn file(input: &'a [u8]) -> Self {
        Self {
            input,
            offset: 0,
            end: input.len(),
            open_ended: true,
        }
    }

    /// The boxes of the sample at `offset`, whose last one may have a length
    /// of zero (Part 3, 6.1.1, page 10).
    fn sample(input: &'a [u8], offset: usize, len: usize) -> Result<Self> {
        checked_slice(input, offset, len)?;
        let end = offset + len;
        Ok(Self {
            input: &input[..end],
            offset,
            end,
            open_ended: true,
        })
    }

    fn within(input: &'a [u8], record: &BoxRecord) -> Result<Self> {
        Self::after(input, record, 0)
    }

    /// The boxes that follow `fields` bytes of a box's own.
    fn after(input: &'a [u8], record: &BoxRecord, fields: usize) -> Result<Self> {
        if record.data_len < fields {
            return Err(at(record, TOO_SHORT));
        }
        Ok(Self {
            input,
            offset: record.data_offset + fields,
            end: record.end_offset()?,
            open_ended: false,
        })
    }

    fn read(&mut self) -> Result<BoxRecord> {
        let record = parse_box_header(self.input, self.offset, self.end)?;
        if !self.open_ended && read_u32(self.input, self.offset)? == 0 {
            return Err(at(
                &record,
                "only the last box of the file may be open-ended",
            ));
        }
        self.offset += record.total_len;
        Ok(record)
    }

    /// The next box, which must exist.
    fn expect_next(&mut self) -> Result<BoxRecord> {
        self.next().unwrap_or(Err(ContainerError::TruncatedInput {
            offset: self.end,
            needed: 8,
            remaining: 0,
        }))
    }
}

impl Iterator for Boxes<'_> {
    type Item = Result<BoxRecord>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset >= self.end {
            return None;
        }
        let record = self.read();
        if record.is_err() {
            self.offset = self.end;
        }
        Some(record)
    }
}

/// The child of each of these types, of which a box may have one at most.
/// Children of other types are skipped (Part 3, 4, page 7).
fn children<const N: usize>(
    input: &[u8],
    parent: &BoxRecord,
    types: [FourCc; N],
) -> Result<[Option<BoxRecord>; N]> {
    find(Boxes::within(input, parent)?, types)
}

fn find<const N: usize>(boxes: Boxes<'_>, types: [FourCc; N]) -> Result<[Option<BoxRecord>; N]> {
    let mut found = [const { None }; N];
    for record in boxes {
        let record = record?;
        let Some(index) = types.iter().position(|kind| *kind == record.box_type) else {
            continue;
        };
        if found[index].is_some() {
            return Err(at(&record, "the containing box may hold this box once"));
        }
        found[index] = Some(record);
    }
    Ok(found)
}

fn required(record: Option<BoxRecord>, parent: &BoxRecord, kind: FourCc) -> Result<BoxRecord> {
    record.ok_or_else(|| at(parent, format!("a required `{kind}` box is missing")))
}

const TOO_SHORT: &str = "the box is too short for its contents";

/// The version, flags and further fields of a box that begins with them, of a
/// version up to `newest` (Part 12, 4.2.2, page 23).
fn full_box<'a>(input: &'a [u8], record: &BoxRecord, newest: u8) -> Result<(u8, u32, Fields<'a>)> {
    let mut fields = Fields::of(input, record)?;
    let [version, flags @ ..] = fields.take::<4>()?;
    if version > newest {
        return Err(refused(
            record,
            format!("version {version} of this box is not read"),
        ));
    }
    let [high, middle, low] = flags;
    Ok((version, u32::from_be_bytes([0, high, middle, low]), fields))
}

/// The fields of one box, taken in order. Bytes after the last field that is
/// known are left (Part 12, 4.2.2, page 23).
struct Fields<'a> {
    bytes: &'a [u8],
    offset: usize,
    box_type: FourCc,
}

impl<'a> Fields<'a> {
    fn of(input: &'a [u8], record: &BoxRecord) -> Result<Self> {
        Ok(Self::new(
            checked_slice(input, record.data_offset, record.data_len)?,
            record,
        ))
    }

    fn new(bytes: &'a [u8], record: &BoxRecord) -> Self {
        Self {
            bytes,
            offset: record.header_offset,
            box_type: record.box_type,
        }
    }

    fn too_short(&self) -> ContainerError {
        invalid(Some(self.offset), Some(self.box_type), TOO_SHORT)
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (field, rest) = self
            .bytes
            .split_first_chunk()
            .ok_or_else(|| self.too_short())?;
        self.bytes = rest;
        Ok(*field)
    }

    /// `count` entries of `N` bytes, checked against the length of the box
    /// before anything is made of the count.
    fn table<const N: usize>(&mut self, count: u32) -> Result<&'a [[u8; N]]> {
        usize::try_from(count)
            .ok()
            .and_then(|count| self.bytes.as_chunks().0.get(..count))
            .ok_or_else(|| self.too_short())
    }

    fn u8(&mut self) -> Result<u8> {
        self.take().map(u8::from_be_bytes)
    }

    fn u16(&mut self) -> Result<u16> {
        self.take().map(u16::from_be_bytes)
    }

    fn i16(&mut self) -> Result<i16> {
        self.take().map(i16::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        self.take().map(u32::from_be_bytes)
    }

    fn i32(&mut self) -> Result<i32> {
        self.take().map(i32::from_be_bytes)
    }

    fn u64(&mut self) -> Result<u64> {
        self.take().map(u64::from_be_bytes)
    }

    fn i64(&mut self) -> Result<i64> {
        self.take().map(i64::from_be_bytes)
    }

    /// A time or a duration: 32 bits in version 0 of a box, and 64 in
    /// version 1.
    fn time(&mut self, version: u8) -> Result<u64> {
        if version == 0 {
            self.u32().map(u64::from)
        } else {
            self.u64()
        }
    }

    /// A duration, of which all ones means that it is not known.
    fn duration(&mut self, version: u8) -> Result<Option<u64>> {
        let unknown = if version == 0 {
            u64::from(u32::MAX)
        } else {
            u64::MAX
        };
        Ok(Some(self.time(version)?).filter(|duration| *duration != unknown))
    }
}

fn at(record: &BoxRecord, message: impl Into<String>) -> ContainerError {
    invalid(Some(record.header_offset), Some(record.box_type), message)
}

fn refused(record: &BoxRecord, message: impl Into<String>) -> ContainerError {
    ContainerError::Unsupported {
        offset: Some(record.header_offset),
        box_type: Some(record.box_type),
        message: message.into(),
    }
}

fn refused_type(kind: FourCc, message: &str) -> ContainerError {
    ContainerError::Unsupported {
        offset: None,
        box_type: Some(kind),
        message: message.to_string(),
    }
}
