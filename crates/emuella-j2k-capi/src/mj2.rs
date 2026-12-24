//! Motion JPEG 2000 files: one that is open, the description of its tracks and
//! samples, and the pictures of its frames. The contract is
//! `docs/c-abi-safety-contract.md`, under "Motion JPEG 2000 files".

use super::*;
use emuella_j2k::{
    Mj2AudioDescription, Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder,
    Mj2FrameDescription, Mj2Matrix, Mj2Media, Mj2Movie, Mj2OriginalFieldOrder, Mj2OriginalFormat,
    Mj2PcmDescription, Mj2Picture, Mj2Presented, Mj2Sample, Mj2Track, Mj2VideoDescription,
};

/// Whatever a later release adds to a list of values for Motion JPEG 2000
/// files, where this ABI has no value for it yet.
pub const EMUELLA_J2K_MJ2_OTHER: u8 = 255;

/// The samples of a track are pictures, at least some of them Motion JPEG 2000
/// frames.
pub const EMUELLA_J2K_MJ2_MEDIA_VIDEO: u8 = 0;
/// The samples of a track are sound, at least some of it uncompressed.
pub const EMUELLA_J2K_MJ2_MEDIA_AUDIO: u8 = 1;
/// The samples of a track are anything else, and are not read.
pub const EMUELLA_J2K_MJ2_MEDIA_OTHER: u8 = 2;

/// Motion JPEG 2000 frames (`mjp2`).
pub const EMUELLA_J2K_MJ2_FORMAT_MOTION_JPEG_2000: u8 = 0;
/// Uncompressed audio in offset binary (`raw `).
pub const EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY: u8 = 1;
/// Uncompressed audio in two's complement, most significant byte first
/// (`twos`).
pub const EMUELLA_J2K_MJ2_FORMAT_TWOS_COMPLEMENT: u8 = 2;
/// Another format, whose samples are not read as frames or audio.
pub const EMUELLA_J2K_MJ2_FORMAT_OTHER: u8 = 3;

/// A frame is one codestream.
pub const EMUELLA_J2K_MJ2_FIELDS_WHOLE: u8 = 0;
/// A frame is two codestreams, of fields whose order is not known.
pub const EMUELLA_J2K_MJ2_FIELDS_UNKNOWN_ORDER: u8 = 1;
/// A frame is two codestreams, of the field with the first line and then of the
/// other.
pub const EMUELLA_J2K_MJ2_FIELDS_TOP_FIRST: u8 = 2;
/// A frame is two codestreams, of the field with the second line and then of the
/// other.
pub const EMUELLA_J2K_MJ2_FIELDS_BOTTOM_FIRST: u8 = 3;

/// How the material was scanned is not stated.
pub const EMUELLA_J2K_MJ2_ORIGINAL_NOT_STATED: u8 = 0;
/// The material was scanned as whole frames.
pub const EMUELLA_J2K_MJ2_ORIGINAL_WHOLE: u8 = 1;
/// The material was scanned as two fields, in an order that is not known.
pub const EMUELLA_J2K_MJ2_ORIGINAL_UNKNOWN_ORDER: u8 = 2;
/// The material was scanned as two fields, the one with the first line earlier.
pub const EMUELLA_J2K_MJ2_ORIGINAL_TOP_EARLIER: u8 = 3;
/// The material was scanned as two fields, the one with the first line later.
pub const EMUELLA_J2K_MJ2_ORIGINAL_TOP_LATER: u8 = 4;

/// An edit that shows nothing.
pub const EMUELLA_J2K_MJ2_EDIT_EMPTY: u8 = 0;
/// An edit that plays the media from a time on.
pub const EMUELLA_J2K_MJ2_EDIT_MEDIA: u8 = 1;
/// An edit that holds the media at one time.
pub const EMUELLA_J2K_MJ2_EDIT_DWELL: u8 = 2;

/// The contents of the JP2 Header box of the frames.
pub const EMUELLA_J2K_MJ2_DATA_JP2_HEADER: u8 = 0;
/// The start of each codestream, which the samples leave out.
pub const EMUELLA_J2K_MJ2_DATA_PREFIX: u8 = 1;
/// The profiles that the codestreams conform to, 4 bytes each.
pub const EMUELLA_J2K_MJ2_DATA_PROFILES: u8 = 2;

/// The whole frame. The lines of two fields are put together.
pub const EMUELLA_J2K_MJ2_PICTURE_FRAME: u8 = 0;
/// The field of the first codestream of a sample.
pub const EMUELLA_J2K_MJ2_PICTURE_FIRST_FIELD: u8 = 1;
/// The field of the second codestream of a sample.
pub const EMUELLA_J2K_MJ2_PICTURE_SECOND_FIELD: u8 = 2;
/// The field that has the first line of the frame.
pub const EMUELLA_J2K_MJ2_PICTURE_TOP_FIELD: u8 = 3;
/// The field that has the second line of the frame.
pub const EMUELLA_J2K_MJ2_PICTURE_BOTTOM_FIELD: u8 = 4;

/// A Motion JPEG 2000 file that was opened, immutable and owned by the library.
pub enum EmuellaJ2kMj2Movie {}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
/// A transformation of pictures: `x' = a x + c y + tx` and `y' = b x + d y + ty`.
/// All six are 16.16 fixed-point numbers.
pub struct EmuellaJ2kMj2MatrixV0 {
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub d: i32,
    pub tx: i32,
    pub ty: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What a Motion JPEG 2000 file says of the whole movie.
pub struct EmuellaJ2kMj2MovieInfoV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Brands of 4 bytes for `emuella_j2k_mj2_movie_copy_compatible_brands`.
    pub compatible_brand_count: usize,
    /// Tracks, whether or not their samples can be read.
    pub track_count: usize,
    /// The duration that the file states, in units of `timescale`, when
    /// `has_duration` is one. Zero where the file says that it is not known.
    pub duration: u64,
    /// When the movie was made, in seconds since the start of 1904 in UTC.
    pub creation_time: u64,
    /// When the movie was last changed, on the same clock.
    pub modification_time: u64,
    /// Units per second of movie time. Never zero.
    pub timescale: u32,
    /// The preferred rate of playback, a 16.16 fixed-point number.
    pub rate: i32,
    /// The transformation of the whole presentation.
    pub matrix: EmuellaJ2kMj2MatrixV0,
    /// The preferred volume, an 8.8 fixed-point number.
    pub volume: i16,
    pub has_duration: u8,
    pub reserved_bytes: [u8; 5],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A track of a Motion JPEG 2000 file.
///
/// The layer, matrices, display size and graphics mode say how a player composes
/// the tracks. No decoded picture is changed by them.
pub struct EmuellaJ2kMj2TrackV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Edits for `emuella_j2k_mj2_movie_edit`. Without any, the media starts
    /// with the movie.
    pub edit_count: usize,
    /// Sample entries for `emuella_j2k_mj2_movie_description`.
    pub description_count: usize,
    /// When the track was made, in seconds since the start of 1904 in UTC.
    pub creation_time: u64,
    /// When the track was last changed, on the same clock.
    pub modification_time: u64,
    /// The duration that the file states, in units of the movie's timescale,
    /// when `has_duration` is one. Zero where it says that it is not known.
    pub duration: u64,
    /// The duration of the media that the file states, in units of `timescale`,
    /// when `has_media_duration` is one, likewise.
    pub media_duration: u64,
    /// The durations of all samples together, in units of `timescale`, when
    /// `has_samples` is one.
    pub sample_duration: u64,
    /// The number that identifies the track in every other function. Never zero.
    pub id: u32,
    /// Units per second of the media. Never zero.
    pub timescale: u32,
    /// Samples, when `has_samples` is one. A sample of video is one frame,
    /// whether it has one field or two.
    pub sample_count: u32,
    /// Width at which to show the pictures, a 16.16 fixed-point number, before
    /// the matrix applies. It need not be the width of the frames.
    pub width: u32,
    /// Height at which to show the pictures, likewise.
    pub height: u32,
    /// The transformation of this track's pictures.
    pub matrix: EmuellaJ2kMj2MatrixV0,
    /// Depth in the composition. Lower numbers are nearer the viewer.
    pub layer: i16,
    /// Tracks of one non-zero group are alternatives to each other.
    pub alternate_group: i16,
    /// Relative volume of an audio track, an 8.8 fixed-point number.
    pub volume: i16,
    /// Place of audio in the stereo field, an 8.8 fixed-point number from -1
    /// (left) to 1 (right). Zero for other media.
    pub balance: i16,
    /// How pictures combine with those behind them, by its number in ISO/IEC
    /// 15444-3, 4.6. Zero for other media.
    pub graphics_mode: u16,
    /// Red, green and blue for the modes that use a colour.
    pub opcolor: [u16; 3],
    /// The kind of media as the file names it, such as `vide`, `soun` or
    /// `hint`.
    pub handler: [u8; 4],
    /// The language of the media, three letters of ISO 639-2.
    pub language: [u8; 3],
    /// An `EMUELLA_J2K_MJ2_MEDIA_*` value.
    pub media: u8,
    /// Zero where a player is to treat the track as if it were not there. It can
    /// be read all the same.
    pub enabled: u8,
    /// One for a track that takes part in the presentation.
    pub in_movie: u8,
    /// One for a track that takes part in a preview of the presentation.
    pub in_preview: u8,
    /// One where `width` and `height` give a ratio alone and not a size.
    pub size_is_aspect_ratio: u8,
    pub has_duration: u8,
    pub has_media_duration: u8,
    /// Zero for a track whose samples cannot be read.
    pub has_samples: u8,
    pub reserved_bytes: [u8; 5],
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
/// An entry of an edit list, which says when a track's media is shown.
pub struct EmuellaJ2kMj2EditV0 {
    /// How long the edit lasts, in units of the movie's timescale.
    pub duration: u64,
    /// The time in the media, in units of the track's timescale. Zero for an
    /// empty edit.
    pub media_time: u64,
    /// An `EMUELLA_J2K_MJ2_EDIT_*` value.
    pub kind: u8,
    pub reserved_bytes: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
/// The part of a picture to show: its size, and the offset of its centre from
/// that of the picture. Each is a fraction.
pub struct EmuellaJ2kMj2CleanApertureV0 {
    pub width_numerator: u32,
    pub width_denominator: u32,
    pub height_numerator: u32,
    pub height_denominator: u32,
    pub horizontal_offset_numerator: i32,
    pub horizontal_offset_denominator: u32,
    pub vertical_offset_numerator: i32,
    pub vertical_offset_denominator: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// A sample entry: what the samples that name it are. The fields that do not
/// apply to its `format` are zero.
pub struct EmuellaJ2kMj2DescriptionV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// Bytes of `EMUELLA_J2K_MJ2_DATA_JP2_HEADER`: the boxes that give the
    /// colour, palette, channels and opacity of every frame, as they would those
    /// of the image in a JP2 file.
    pub jp2_header_bytes: usize,
    /// Bytes of `EMUELLA_J2K_MJ2_DATA_PREFIX`. Zero where codestreams are whole.
    pub prefix_bytes: usize,
    /// Bytes of `EMUELLA_J2K_MJ2_DATA_PROFILES`, when `has_profiles` is one.
    pub profiles_bytes: usize,
    /// Size of a frame, with both of its fields where it has two.
    pub width: u32,
    pub height: u32,
    /// Pixels per inch across and down, 16.16 fixed-point numbers, of the
    /// component with the highest resolution.
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    /// The shape of a pixel, when `has_pixel_aspect_ratio` is one. Decoded
    /// pictures are not changed by it.
    pub horizontal_spacing: u32,
    pub vertical_spacing: u32,
    /// The part of the picture to show, when `has_clean_aperture` is one.
    /// Decoded pictures are not cropped to it.
    pub clean_aperture: EmuellaJ2kMj2CleanApertureV0,
    /// The rate of audio in the sample entry, a 16.16 fixed-point number.
    pub sample_rate: u32,
    /// The rate of audio that a Sampling Rate box gives in its place, when
    /// `has_sampling_rate` is one.
    pub sampling_rate: u32,
    /// Components in each codestream.
    pub components: u16,
    /// What the pictures hold: 0x18 is colour without alpha, 0x28 greyscale
    /// without alpha, and 0x20 either with alpha.
    pub depth: u16,
    /// Channels of audio.
    pub channels: u16,
    /// Bits of each value of audio.
    pub bits_per_sample: u16,
    /// The format of a sample entry of `EMUELLA_J2K_MJ2_FORMAT_OTHER`.
    pub other_format: [u8; 4],
    /// An `EMUELLA_J2K_MJ2_FORMAT_*` value.
    pub format: u8,
    /// An `EMUELLA_J2K_MJ2_FIELDS_*` value: how many codestreams a frame has.
    pub fields: u8,
    /// An `EMUELLA_J2K_MJ2_ORIGINAL_*` value: how the material was scanned.
    pub original_format: u8,
    /// Where chroma samples lie, when `has_subsampling` is one. Decoded pictures
    /// are not changed by it.
    pub horizontal_subsampling: u8,
    pub vertical_subsampling: u8,
    pub horizontal_subsampling_offset: u8,
    pub vertical_subsampling_offset: u8,
    pub has_profiles: u8,
    pub has_subsampling: u8,
    pub has_pixel_aspect_ratio: u8,
    pub has_clean_aperture: u8,
    pub has_sampling_rate: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
/// A sample: one frame, or one value of each channel of audio.
pub struct EmuellaJ2kMj2SampleV0 {
    /// Where the bytes of the sample are in the file.
    pub offset: u64,
    /// When the sample is decoded, in units of the track's timescale.
    pub decode_time: u64,
    /// When the sample is shown, on the same clock.
    pub composition_time: u64,
    /// The number of its sample entry, from zero.
    pub description: usize,
    /// Its number in decoding order, from zero.
    pub index: u32,
    /// How long it lasts, in units of the track's timescale.
    pub duration: u32,
    pub data_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
/// What a track shows at a time.
pub struct EmuellaJ2kMj2PresentedV0 {
    pub struct_size: usize,
    pub abi_version: u32,
    pub reserved: u32,
    /// The time in the media that is reached, in units of the track's timescale
    /// and rounded down. It is within the sample.
    pub media_time: u64,
    /// The number of the edit that shows the sample, when `has_edit` is one.
    pub edit: usize,
    pub sample: EmuellaJ2kMj2SampleV0,
    /// Zero where the track shows nothing at the time, and then every other
    /// field is zero.
    pub is_shown: u8,
    /// Zero for a track without an edit list.
    pub has_edit: u8,
    pub reserved_bytes: [u8; 6],
}

/// The bytes of a file. The facade's description borrows them, which a handle
/// that owns them cannot hold, so each request reads the boxes again.
struct Mj2MovieState {
    bytes: Vec<u8>,
}

pub(crate) fn matrix(one: Mj2Matrix) -> EmuellaJ2kMj2MatrixV0 {
    EmuellaJ2kMj2MatrixV0 {
        a: one.a,
        b: one.b,
        c: one.c,
        d: one.d,
        tx: one.tx,
        ty: one.ty,
    }
}

fn movie_info(movie: &Mj2Movie<'_>) -> EmuellaJ2kMj2MovieInfoV0 {
    output_structure!(EmuellaJ2kMj2MovieInfoV0 {
        compatible_brand_count: movie.compatible_brands.len(),
        track_count: movie.tracks.len(),
        duration: movie.duration.unwrap_or(0),
        creation_time: movie.creation_time,
        modification_time: movie.modification_time,
        timescale: movie.timescale,
        rate: movie.rate,
        matrix: matrix(movie.matrix),
        volume: movie.volume,
        has_duration: movie.duration.is_some().into(),
    })
}

fn track_info(track: &Mj2Track<'_>) -> EmuellaJ2kMj2TrackV0 {
    let mut info = output_structure!(EmuellaJ2kMj2TrackV0 {
        edit_count: track.edits.len(),
        description_count: description_count(track),
        creation_time: track.creation_time,
        modification_time: track.modification_time,
        duration: track.duration.unwrap_or(0),
        media_duration: track.media_duration.unwrap_or(0),
        sample_duration: track.sample_duration().unwrap_or(0),
        id: track.id,
        timescale: track.timescale,
        sample_count: track.sample_count().unwrap_or(0),
        width: track.width,
        height: track.height,
        matrix: matrix(track.matrix),
        layer: track.layer,
        alternate_group: track.alternate_group,
        volume: track.volume,
        handler: track.handler,
        language: track.language,
        media: EMUELLA_J2K_MJ2_MEDIA_OTHER,
        enabled: track.enabled.into(),
        in_movie: track.in_movie.into(),
        in_preview: track.in_preview.into(),
        size_is_aspect_ratio: track.size_is_aspect_ratio.into(),
        has_duration: track.duration.is_some().into(),
        has_media_duration: track.media_duration.is_some().into(),
        has_samples: track.sample_count().is_some().into(),
    });
    match &track.media {
        Mj2Media::Video {
            graphics_mode,
            opcolor,
            ..
        } => {
            info.media = EMUELLA_J2K_MJ2_MEDIA_VIDEO;
            info.graphics_mode = graphics_mode.code();
            info.opcolor = *opcolor;
        }
        Mj2Media::Audio { balance, .. } => {
            info.media = EMUELLA_J2K_MJ2_MEDIA_AUDIO;
            info.balance = *balance;
        }
        _ => {}
    }
    info
}

fn description_count(track: &Mj2Track<'_>) -> usize {
    match &track.media {
        Mj2Media::Video { descriptions, .. } => descriptions.len(),
        Mj2Media::Audio { descriptions, .. } => descriptions.len(),
        Mj2Media::Other { formats, .. } => formats.len(),
        _ => 0,
    }
}

fn edit(one: &Mj2Edit) -> EmuellaJ2kMj2EditV0 {
    let (kind, media_time) = match one.content {
        Mj2EditContent::Empty => (EMUELLA_J2K_MJ2_EDIT_EMPTY, 0),
        Mj2EditContent::Media(time) => (EMUELLA_J2K_MJ2_EDIT_MEDIA, time),
        Mj2EditContent::Dwell(time) => (EMUELLA_J2K_MJ2_EDIT_DWELL, time),
        _ => (EMUELLA_J2K_MJ2_OTHER, 0),
    };
    EmuellaJ2kMj2EditV0 {
        duration: one.duration,
        media_time,
        kind,
        reserved_bytes: [0; 7],
    }
}

const fn fields(one: Mj2FieldCoding) -> u8 {
    match one {
        Mj2FieldCoding::Whole => EMUELLA_J2K_MJ2_FIELDS_WHOLE,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown) => EMUELLA_J2K_MJ2_FIELDS_UNKNOWN_ORDER,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => EMUELLA_J2K_MJ2_FIELDS_TOP_FIRST,
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => {
            EMUELLA_J2K_MJ2_FIELDS_BOTTOM_FIRST
        }
        _ => EMUELLA_J2K_MJ2_OTHER,
    }
}

const fn original_format(one: Option<Mj2OriginalFormat>) -> u8 {
    match one {
        None => EMUELLA_J2K_MJ2_ORIGINAL_NOT_STATED,
        Some(Mj2OriginalFormat::Whole) => EMUELLA_J2K_MJ2_ORIGINAL_WHOLE,
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown)) => {
            EMUELLA_J2K_MJ2_ORIGINAL_UNKNOWN_ORDER
        }
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier)) => {
            EMUELLA_J2K_MJ2_ORIGINAL_TOP_EARLIER
        }
        Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater)) => {
            EMUELLA_J2K_MJ2_ORIGINAL_TOP_LATER
        }
        Some(_) => EMUELLA_J2K_MJ2_OTHER,
    }
}

fn clean_aperture(one: Mj2CleanAperture) -> EmuellaJ2kMj2CleanApertureV0 {
    EmuellaJ2kMj2CleanApertureV0 {
        width_numerator: one.width[0],
        width_denominator: one.width[1],
        height_numerator: one.height[0],
        height_denominator: one.height[1],
        horizontal_offset_numerator: one.horizontal_offset.0,
        horizontal_offset_denominator: one.horizontal_offset.1,
        vertical_offset_numerator: one.vertical_offset.0,
        vertical_offset_denominator: one.vertical_offset.1,
    }
}

fn frame_description(one: &Mj2FrameDescription<'_>) -> EmuellaJ2kMj2DescriptionV0 {
    let subsampling = one.subsampling;
    let ratio = one.pixel_aspect_ratio;
    output_structure!(EmuellaJ2kMj2DescriptionV0 {
        jp2_header_bytes: one.jp2_header.len(),
        prefix_bytes: one.prefix.len(),
        profiles_bytes: one.profiles.map_or(0, <[_]>::len) * 4,
        width: one.width,
        height: one.height,
        horizontal_resolution: one.horizontal_resolution,
        vertical_resolution: one.vertical_resolution,
        horizontal_spacing: ratio.map_or(0, |one| one.horizontal_spacing),
        vertical_spacing: ratio.map_or(0, |one| one.vertical_spacing),
        clean_aperture: one.clean_aperture.map(clean_aperture).unwrap_or_default(),
        components: one.components,
        depth: one.depth,
        format: EMUELLA_J2K_MJ2_FORMAT_MOTION_JPEG_2000,
        fields: fields(one.fields),
        original_format: original_format(one.original_format),
        horizontal_subsampling: subsampling.map_or(0, |one| one.horizontal),
        vertical_subsampling: subsampling.map_or(0, |one| one.vertical),
        horizontal_subsampling_offset: subsampling.map_or(0, |one| one.horizontal_offset),
        vertical_subsampling_offset: subsampling.map_or(0, |one| one.vertical_offset),
        has_profiles: one.profiles.is_some().into(),
        has_subsampling: subsampling.is_some().into(),
        has_pixel_aspect_ratio: ratio.is_some().into(),
        has_clean_aperture: one.clean_aperture.is_some().into(),
    })
}

fn pcm_description(format: u8, one: &Mj2PcmDescription) -> EmuellaJ2kMj2DescriptionV0 {
    output_structure!(EmuellaJ2kMj2DescriptionV0 {
        sample_rate: one.sample_rate,
        sampling_rate: one.sampling_rate.unwrap_or(0),
        channels: one.channels,
        bits_per_sample: one.bits_per_sample,
        format,
        has_sampling_rate: one.sampling_rate.is_some().into(),
    })
}

fn other_description(other_format: [u8; 4]) -> EmuellaJ2kMj2DescriptionV0 {
    output_structure!(EmuellaJ2kMj2DescriptionV0 {
        other_format,
        format: EMUELLA_J2K_MJ2_FORMAT_OTHER,
    })
}

/// Sample entry `index`, below the count of them.
fn description(track: &Mj2Track<'_>, index: usize) -> EmuellaJ2kMj2DescriptionV0 {
    match &track.media {
        Mj2Media::Video { descriptions, .. } => match &descriptions[index] {
            Mj2VideoDescription::MotionJpeg2000(one) => frame_description(one),
            Mj2VideoDescription::Other(format) => other_description(*format),
            _ => other_description([0; 4]),
        },
        Mj2Media::Audio { descriptions, .. } => match &descriptions[index] {
            Mj2AudioDescription::OffsetBinary(one) => {
                pcm_description(EMUELLA_J2K_MJ2_FORMAT_OFFSET_BINARY, one)
            }
            Mj2AudioDescription::TwosComplement(one) => {
                pcm_description(EMUELLA_J2K_MJ2_FORMAT_TWOS_COMPLEMENT, one)
            }
            Mj2AudioDescription::Other(format) => other_description(*format),
            _ => other_description([0; 4]),
        },
        Mj2Media::Other { formats, .. } => other_description(formats[index]),
        _ => other_description([0; 4]),
    }
}

fn sample(one: &Mj2Sample<'_>) -> EmuellaJ2kMj2SampleV0 {
    EmuellaJ2kMj2SampleV0 {
        offset: one.offset,
        decode_time: one.decode_time,
        composition_time: one.composition_time,
        description: one.description,
        index: one.index,
        duration: one.duration,
        data_bytes: one.data.len(),
    }
}

fn presented(one: Option<&Mj2Presented<'_>>) -> EmuellaJ2kMj2PresentedV0 {
    one.map_or_else(
        || output_structure!(EmuellaJ2kMj2PresentedV0 {}),
        |one| {
            output_structure!(EmuellaJ2kMj2PresentedV0 {
                media_time: one.media_time,
                edit: one.edit.unwrap_or(0),
                sample: sample(&one.sample),
                is_shown: 1,
                has_edit: one.edit.is_some().into(),
            })
        },
    )
}

/// `count` samples from number `first`, all of them or none.
fn samples<'a>(
    track: &Mj2Track<'a>,
    first: u32,
    count: usize,
) -> Result<impl Iterator<Item = Mj2Sample<'a>>, AbiFailure> {
    // A track whose samples are not read is refused here.
    let samples = track.samples_from(first)?;
    let length = track.sample_count().unwrap_or(0);
    let left = length
        .checked_sub(first)
        .and_then(|left| usize::try_from(left).ok());
    if left.is_none_or(|left| count > left) {
        return Err(AbiFailure::invalid(format!(
            "{count} samples from {first} are not in a track of {length}"
        )));
    }
    Ok(samples.take(count))
}

/// Call `read` with the description of a file that is open.
///
/// # Safety
/// The caller supplies null or an exact live movie handle; `read` upholds its
/// own pointer obligations.
unsafe fn with_movie(
    movie: *const EmuellaJ2kMj2Movie,
    read: impl FnOnce(&Mj2Movie<'_>) -> Result<(), AbiFailure>,
) -> Result<(), AbiFailure> {
    // SAFETY: The caller keeps the matching handle live; null and alignment are checked.
    let state = unsafe { handle_ref::<EmuellaJ2kMj2Movie, Mj2MovieState>(movie, "mj2_movie") }?;
    read(&Mj2Movie::read(&state.bytes)?)
}

/// Call `read` with a track of a file, as [`with_movie`] does with the file.
///
/// # Safety
/// As [`with_movie`].
unsafe fn with_track(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    read: impl FnOnce(&Mj2Track<'_>) -> Result<(), AbiFailure>,
) -> Result<(), AbiFailure> {
    let read = |movie: &Mj2Movie<'_>| {
        let track = movie.track(track);
        read(track.ok_or_else(|| AbiFailure::invalid("the movie has no track of this number"))?)
    };
    // SAFETY: The caller keeps the handle live.
    unsafe { with_movie(movie, read) }
}

/// [`with_movie`] as the whole of an export.
///
/// # Safety
/// As [`with_movie`], with a valid optional error slot.
unsafe fn read_movie(
    movie: *const EmuellaJ2kMj2Movie,
    error_output: *mut *mut EmuellaJ2kError,
    read: impl FnOnce(&Mj2Movie<'_>) -> Result<(), AbiFailure>,
) -> EmuellaJ2kStatus {
    // SAFETY: The caller keeps the handle live.
    let operation = || unsafe { with_movie(movie, read) };
    // SAFETY: The caller reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

/// [`with_track`] as the whole of an export.
///
/// # Safety
/// As [`with_track`], with a valid optional error slot.
unsafe fn read_track(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    error_output: *mut *mut EmuellaJ2kError,
    read: impl FnOnce(&Mj2Track<'_>) -> Result<(), AbiFailure>,
) -> EmuellaJ2kStatus {
    // SAFETY: The caller keeps the handle live.
    let operation = || unsafe { with_track(movie, track, read) };
    // SAFETY: The caller reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Open a Motion JPEG 2000 file, any file whose File Type box lists `mjp2`.
///
/// The library reads the whole file with one call of the source callback, once
/// its length is known to be within `max_file_bytes` of `options`, and keeps the
/// bytes. It reads the boxes that describe the movie, and no frame. Every
/// operation on the handle reads those boxes again, so ask for the entries of a
/// long list together. `options` may be null for
/// `EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES`.
///
/// Another kind of file, one that is encrypted or has its media elsewhere and
/// one in movie fragments are `UNSUPPORTED`, damage is `INVALID_INPUT`, and a
/// file that is too long `RESOURCE_LIMIT`. A track of a format that is not read
/// is no reason to refuse the file.
///
/// # Safety
/// The obligations of `emuella_j2k_decoder_create` for `source`, `output` and
/// `error_output` apply for the duration of this call only: the handle retains
/// no source, context or callback. A non-null `options` must provide a readable,
/// initialised size/version prefix and, when it advertises the full size, the
/// complete initialised structure, for this call and disjoint from writable
/// outputs. The handle belongs to the caller and must be released exactly once
/// with `emuella_j2k_mj2_movie_destroy`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_create_positioned(
    source: *const EmuellaJ2kSourceV0,
    options: *const EmuellaJ2kContainerOptionsV0,
    output: *mut *mut EmuellaJ2kMj2Movie,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "mj2_movie_output") }?;
        let max_file_bytes = if options.is_null() {
            EMUELLA_J2K_CONTAINER_DEFAULT_MAX_FILE_BYTES
        } else {
            // SAFETY: The export supplies the options of a non-null pointer.
            unsafe { container_max_file_bytes(options) }?
        };
        // SAFETY: The export supplies the complete source descriptor and callback lifetime.
        let source = unsafe { callback_source(source) }?;
        let bytes = materialise(&source, max_file_bytes)?;
        Mj2Movie::read(&bytes)?;
        let movie = Box::into_raw(Box::new(Mj2MovieState { bytes }));
        // SAFETY: The export supplies exclusive, disjoint output storage for the new handle.
        unsafe {
            checked_write(
                output,
                movie.cast::<EmuellaJ2kMj2Movie>(),
                "mj2_movie_output",
            )
        }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Describe a movie.
///
/// # Safety
/// `movie` must be null or an exact live handle from this library, kept alive for
/// the call. `output` must provide writable storage for one structure and a
/// non-null `error_output` for one error pointer, disjoint from each other.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_info(
    movie: *const EmuellaJ2kMj2Movie,
    output: *mut EmuellaJ2kMj2MovieInfoV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    // SAFETY: The export supplies exclusive, disjoint output storage.
    let read = |movie: &Mj2Movie<'_>| unsafe {
        checked_write(output, movie_info(movie), "mj2_movie_info_output")
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_movie(movie, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the brands that a file is compatible with, 4 bytes for each of its
/// `compatible_brand_count`.
///
/// A `capacity` below what is needed fails with `INVALID_ARGUMENT` before a byte
/// is written, here and in every function that copies the bytes of a movie.
///
/// # Safety
/// `movie` must be null or an exact live handle from this library, kept alive for
/// the call. `destination` must provide `capacity` writable bytes, exclusively
/// accessible during the call and disjoint from the handle. A non-null
/// `error_output` must provide writable, disjoint storage for one error pointer.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_copy_compatible_brands(
    movie: *const EmuellaJ2kMj2Movie,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |movie: &Mj2Movie<'_>| {
        let brands = movie.compatible_brands.as_flattened();
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, brands) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_movie(movie, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe `count` of the tracks of a movie, from number `first`, which counts
/// from zero in the order of the file.
///
/// Every other function takes the `id` of a track, which this one gives. A track
/// that there is not is `INVALID_ARGUMENT` in all of them.
///
/// Every function that describes a list of a movie takes `first` and `count` so,
/// and writes `count` structures at `output`, or none: entries that the list does
/// not have are `INVALID_ARGUMENT`. With a `count` of 0 it writes nothing, and
/// `output` may be null.
///
/// # Safety
/// `movie` must be null or an exact live handle from this library, kept alive for
/// the call. `output` must provide aligned, writable storage for `count`
/// structures and a non-null `error_output` for one error pointer, disjoint from
/// each other and from the handle.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_track(
    movie: *const EmuellaJ2kMj2Movie,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kMj2TrackV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |movie: &Mj2Movie<'_>| {
        let items = movie.tracks.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, track_info) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_movie(movie, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe edits of a track, in the order of its list.
///
/// # Safety
/// As `emuella_j2k_mj2_movie_track`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_edit(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kMj2EditV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        let items = track.edits.iter();
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, edit) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_track(movie, track, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe sample entries of a track, which the `description` of a sample
/// counts.
///
/// # Safety
/// As `emuella_j2k_mj2_movie_track`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_description(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    first: usize,
    count: usize,
    output: *mut EmuellaJ2kMj2DescriptionV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        let items = 0..description_count(track);
        let entry = |index| description(track, index);
        // SAFETY: The export supplies exclusive storage of `count` structures.
        unsafe { write_list(output, first, count, items, entry) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_track(movie, track, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy bytes of sample entry `index` of a track, those that `data`, an
/// `EMUELLA_J2K_MJ2_DATA_*` value, names. An entry that is not one of frames has
/// none, and is `INVALID_ARGUMENT`.
///
/// # Safety
/// As `emuella_j2k_mj2_movie_copy_compatible_brands`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_copy_description_data(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    index: usize,
    data: u8,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        let entry = match &track.media {
            Mj2Media::Video { descriptions, .. } => descriptions.get(index),
            _ => None,
        };
        let Some(Mj2VideoDescription::MotionJpeg2000(frames)) = entry else {
            return Err(AbiFailure::invalid(
                "the track has no sample entry of Motion JPEG 2000 frames of this number",
            ));
        };
        let bytes = match data {
            EMUELLA_J2K_MJ2_DATA_JP2_HEADER => frames.jp2_header,
            EMUELLA_J2K_MJ2_DATA_PREFIX => frames.prefix,
            EMUELLA_J2K_MJ2_DATA_PROFILES => frames.profiles.unwrap_or_default().as_flattened(),
            _ => return Err(unknown("data")),
        };
        // SAFETY: The export supplies exclusive writable storage of the capacity.
        unsafe { copy_whole(destination, capacity, bytes) }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_track(movie, track, error_output, read) }
}

#[unsafe(no_mangle)]
/// Describe samples of a track in decoding order: where each is in the file,
/// how many bytes it has, and when it is decoded and shown.
///
/// A track without `has_samples` is `UNSUPPORTED`.
///
/// # Safety
/// As `emuella_j2k_mj2_movie_track`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_sample(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    first: u32,
    count: usize,
    output: *mut EmuellaJ2kMj2SampleV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        for (index, one) in samples(track, first, count)?.enumerate() {
            let output = output.wrapping_add(index);
            // SAFETY: The export supplies exclusive storage of `count` structures, and
            // `index` is below that.
            unsafe { checked_write(output, sample(&one), "list_output") }?;
        }
        Ok(())
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_track(movie, track, error_output, read) }
}

#[unsafe(no_mangle)]
/// Copy the bytes of `count` samples of a track from number `first`, one after
/// another, as they are in the file. Each has its `data_bytes`.
///
/// The bytes of audio are its values, for each sample one of every channel in
/// turn. Those of a frame are the boxes that hold its codestreams, without what
/// `EMUELLA_J2K_MJ2_DATA_PREFIX` has.
///
/// # Safety
/// As `emuella_j2k_mj2_movie_copy_compatible_brands`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_copy_samples(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    first: u32,
    count: usize,
    destination: *mut u8,
    capacity: usize,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        // Samples can name the same bytes, so that all of them together can be more than
        // the file has.
        let needed = samples(track, first, count)?
            .try_fold(0_usize, |sum, one| sum.checked_add(one.data.len()))
            .ok_or_else(|| AbiFailure::invalid("the samples exceed the address space"))?;
        require(capacity >= needed, || {
            format!("destination has {capacity} bytes, and {needed} are needed")
        })?;
        let mut copied = 0;
        for one in samples(track, first, count)? {
            // SAFETY: The export supplies exclusive writable storage of the capacity, which
            // has this and all other samples.
            unsafe { checked_copy(destination.wrapping_add(copied), one.data) }?;
            copied += one.data.len();
        }
        Ok(())
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_track(movie, track, error_output, read) }
}

#[unsafe(no_mangle)]
/// Find the sample that a track shows `time / timescale` seconds after the movie
/// starts, through its edit list where there is one.
///
/// The time may be in units of the movie, of the track or of anything else, and
/// is not rounded. A `timescale` of 0 is `INVALID_ARGUMENT`. Before the media
/// starts, in an empty edit and after the end, `is_shown` is 0. A time at which
/// the file can be read in two ways is `UNSUPPORTED`, and so is a track without
/// `has_samples`.
///
/// # Safety
/// As `emuella_j2k_mj2_movie_info`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_sample_at(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    time: u64,
    timescale: u32,
    output: *mut EmuellaJ2kMj2PresentedV0,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        let shown = track.sample_at(time, timescale)?;
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, presented(shown.as_ref()), "mj2_presented_output") }
    };
    // SAFETY: The export keeps the handle live and reserves the error slot.
    unsafe { read_track(movie, track, error_output, read) }
}

#[unsafe(no_mangle)]
/// Decode a picture of frame `index` of a track, which counts from zero in
/// decoding order: the frame, or one of its fields.
///
/// `picture` is an `EMUELLA_J2K_MJ2_PICTURE_*` value. `request` and `icc` mean
/// what they mean in `emuella_j2k_container_decode_with`, for a JP2 file with
/// the codestream and header of the picture, and `icc` may be null. The matrices,
/// layers, graphics mode and clean aperture of the tracks are not applied, and
/// the decode cannot be cancelled.
///
/// A track that is not one of frames is `UNSUPPORTED`, and a frame that there is
/// not `INVALID_ARGUMENT`. Damage to a frame is a failure for that frame alone.
///
/// # Safety
/// `movie` must be null or an exact live handle from this library, kept alive for
/// the call. `request`, and `icc` unless it is null, must each provide a readable,
/// initialised size/version prefix and, when it advertises the full size, the
/// complete initialised structure, for this call and disjoint from writable
/// outputs. `output` must provide writable storage for one handle and a non-null
/// `error_output` for one error pointer, disjoint from each other and from the
/// handle. The image belongs to the caller, does not need the movie, and must be
/// released exactly once with `emuella_j2k_image_destroy`.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_decode(
    movie: *const EmuellaJ2kMj2Movie,
    track: u32,
    index: u32,
    picture: u8,
    request: *const EmuellaJ2kContainerDecodeRequestV0,
    icc: *const EmuellaJ2kIccOptionsV0,
    output: *mut *mut EmuellaJ2kImage,
    error_output: *mut *mut EmuellaJ2kError,
) -> EmuellaJ2kStatus {
    let read = |track: &Mj2Track<'_>| {
        let picture = match picture {
            EMUELLA_J2K_MJ2_PICTURE_FRAME => Mj2Picture::Frame,
            EMUELLA_J2K_MJ2_PICTURE_FIRST_FIELD => Mj2Picture::FirstField,
            EMUELLA_J2K_MJ2_PICTURE_SECOND_FIELD => Mj2Picture::SecondField,
            EMUELLA_J2K_MJ2_PICTURE_TOP_FIELD => Mj2Picture::TopField,
            EMUELLA_J2K_MJ2_PICTURE_BOTTOM_FIELD => Mj2Picture::BottomField,
            _ => return Err(unknown("picture")),
        };
        // SAFETY: The export supplies the complete request.
        let request = unsafe { container_request(request) }?;
        // SAFETY: The export supplies the ICC options of a non-null pointer.
        let request = with_icc(request, unsafe { icc_options(icc) }?)?;
        #[cfg(test)]
        if FORCE_DECODE_PANIC.with(|force| force.replace(false)) {
            panic!("C ABI Motion JPEG 2000 panic containment test");
        }
        let frame = track
            .frame(index)?
            .ok_or_else(|| AbiFailure::invalid("the track has no frame of this number"))?;
        let image = match &request {
            ContainerRequest::Components(options) => frame.decode_partial(picture, options),
            ContainerRequest::Rendered(options) => frame.decode(picture, options),
            ContainerRequest::RenderedPartial(options) => {
                frame.decode_rendered_partial(picture, options)
            }
        };
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { publish_image(image, output) }
    };
    let operation = || {
        // SAFETY: The export supplies exclusive, disjoint output storage.
        unsafe { checked_write(output, ptr::null_mut(), "image_output") }?;
        // SAFETY: The export keeps the handle live.
        unsafe { with_track(movie, track, read) }
    };
    // SAFETY: The export reserves the error slot; the closure upholds pointer obligations.
    unsafe { boundary(error_output, ptr::null(), operation) }
}

#[unsafe(no_mangle)]
/// Destroy a movie handle. The images that came from it stay as they are.
///
/// # Safety
/// `movie` must be null or the exact live handle returned by this library. A
/// non-null handle transfers ownership back exactly once, after every call using
/// it has returned, and must not be used again or destroyed concurrently.
pub unsafe extern "C" fn emuella_j2k_mj2_movie_destroy(movie: *mut EmuellaJ2kMj2Movie) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller transfers this matching handle exactly once after all uses have
        // quiesced.
        unsafe { destroy_handle::<EmuellaJ2kMj2Movie, Mj2MovieState>(movie) }
    }));
}

#[cfg(test)]
pub(crate) mod tests;
