//! What `info --mj2` tells of a Motion JPEG 2000 file. Every list that it goes
//! through is one of the file, so the description is of the order of the file.

use crate::info::{Text, plural};
use crate::json::Json;
use emuella_j2k_core::{
    Mj2AudioDescription, Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder,
    Mj2FrameDescription, Mj2GraphicsMode, Mj2Matrix, Mj2Media, Mj2Movie, Mj2OriginalFieldOrder,
    Mj2OriginalFormat, Mj2PcmDescription, Mj2Track, Mj2VideoDescription,
};

/// The movie, or the track of an identifier alone.
pub(crate) fn json(movie: &Mj2Movie<'_>, bytes: usize, track: Option<&Mj2Track<'_>>) -> Json {
    if let Some(track) = track {
        return track_json(track);
    }
    Json::Object(vec![
        ("format", "mj2".into()),
        ("bytes", Json::count(bytes)),
        (
            "compatible_brands",
            Json::list(&movie.compatible_brands, |&one| code(one)),
        ),
        ("timescale", movie.timescale.into()),
        ("duration", Json::or_null(movie.duration, Json::from)),
        ("creation_time", movie.creation_time.into()),
        ("modification_time", movie.modification_time.into()),
        ("rate", movie.rate.into()),
        ("volume", movie.volume.into()),
        ("matrix", matrix(&movie.matrix)),
        ("tracks", Json::list(&movie.tracks, track_json)),
    ])
}

/// A code of four characters, or another text of ISO/IEC 8859-1.
fn code<const N: usize>(code: [u8; N]) -> Json {
    Json::string(code_text(code))
}

fn code_text<const N: usize>(code: [u8; N]) -> String {
    code.map(char::from).iter().collect()
}

fn matrix(one: &Mj2Matrix) -> Json {
    Json::list([one.a, one.b, one.c, one.d, one.tx, one.ty], Json::from)
}

fn track_json(track: &Mj2Track<'_>) -> Json {
    Json::Object(vec![
        ("id", track.id.into()),
        ("enabled", track.enabled.into()),
        ("in_movie", track.in_movie.into()),
        ("in_preview", track.in_preview.into()),
        ("size_is_aspect_ratio", track.size_is_aspect_ratio.into()),
        ("creation_time", track.creation_time.into()),
        ("modification_time", track.modification_time.into()),
        ("duration", Json::or_null(track.duration, Json::from)),
        ("layer", track.layer.into()),
        ("alternate_group", track.alternate_group.into()),
        ("volume", track.volume.into()),
        ("matrix", matrix(&track.matrix)),
        ("width", track.width.into()),
        ("height", track.height.into()),
        ("edits", Json::list(&track.edits, edit_json)),
        ("timescale", track.timescale.into()),
        (
            "media_duration",
            Json::or_null(track.media_duration, Json::from),
        ),
        ("language", code(track.language)),
        ("handler", code(track.handler)),
        (
            "sample_count",
            Json::or_null(track.sample_count(), Json::from),
        ),
        (
            "sample_duration",
            Json::or_null(track.sample_duration(), Json::from),
        ),
        ("media", media_json(&track.media)),
    ])
}

fn edit_json(edit: &Mj2Edit) -> Json {
    let (content, time) = match edit.content {
        Mj2EditContent::Empty => ("empty", None),
        Mj2EditContent::Media(time) => ("media", Some(time)),
        Mj2EditContent::Dwell(time) => ("dwell", Some(time)),
        // One that a later library adds.
        _ => ("other", None),
    };
    Json::Object(vec![
        ("duration", edit.duration.into()),
        ("content", content.into()),
        ("time", Json::or_null(time, Json::from)),
    ])
}

fn media_json(media: &Mj2Media<'_>) -> Json {
    Json::Object(match media {
        Mj2Media::Video {
            graphics_mode,
            opcolor,
            descriptions,
            ..
        } => vec![
            ("kind", "video".into()),
            ("graphics_mode", mode(*graphics_mode).into()),
            ("graphics_mode_code", graphics_mode.code().into()),
            ("opcolor", Json::list(*opcolor, Json::from)),
            ("descriptions", Json::list(descriptions, video_json)),
        ],
        Mj2Media::Audio {
            balance,
            descriptions,
            ..
        } => vec![
            ("kind", "audio".into()),
            ("balance", (*balance).into()),
            ("descriptions", Json::list(descriptions, audio_json)),
        ],
        Mj2Media::Other { formats, .. } => vec![
            ("kind", "other".into()),
            ("formats", Json::list(formats, |&one| code(one))),
        ],
        _ => vec![("kind", "other".into())],
    })
}

fn mode(mode: Mj2GraphicsMode) -> &'static str {
    match mode {
        Mj2GraphicsMode::Copy => "copy",
        Mj2GraphicsMode::Transparent => "transparent",
        Mj2GraphicsMode::Alpha => "alpha",
        Mj2GraphicsMode::PremultipliedBlackAlpha => "premultiplied_black_alpha",
        Mj2GraphicsMode::ComponentAlpha => "component_alpha",
        _ => "other",
    }
}

fn video_json(one: &Mj2VideoDescription<'_>) -> Json {
    match one {
        Mj2VideoDescription::MotionJpeg2000(one) => frame_json(one),
        Mj2VideoDescription::Other(format) => Json::Object(vec![("format", code(*format))]),
        _ => Json::Object(vec![("format", Json::Null)]),
    }
}

fn frame_json(one: &Mj2FrameDescription<'_>) -> Json {
    Json::Object(vec![
        ("format", "mjp2".into()),
        ("width", one.width.into()),
        ("height", one.height.into()),
        ("components", one.components.into()),
        ("horizontal_resolution", one.horizontal_resolution.into()),
        ("vertical_resolution", one.vertical_resolution.into()),
        ("depth", one.depth.into()),
        ("jp2_header_bytes", Json::count(one.jp2_header.len())),
        ("fields", fields(one.fields).into()),
        (
            "original_format",
            Json::or_null(one.original_format, |format| original(format).into()),
        ),
        (
            "profiles",
            Json::or_null(one.profiles, |profiles| {
                Json::list(profiles, |&one| code(one))
            }),
        ),
        ("prefix_bytes", Json::count(one.prefix.len())),
        (
            "subsampling",
            Json::or_null(one.subsampling, |one| {
                Json::Object(vec![
                    ("horizontal", one.horizontal.into()),
                    ("vertical", one.vertical.into()),
                    ("horizontal_offset", one.horizontal_offset.into()),
                    ("vertical_offset", one.vertical_offset.into()),
                ])
            }),
        ),
        (
            "pixel_aspect_ratio",
            Json::or_null(one.pixel_aspect_ratio, |one| {
                Json::Object(vec![
                    ("horizontal_spacing", one.horizontal_spacing.into()),
                    ("vertical_spacing", one.vertical_spacing.into()),
                ])
            }),
        ),
        (
            "clean_aperture",
            Json::or_null(one.clean_aperture, |one| aperture(&one)),
        ),
    ])
}

fn aperture(one: &Mj2CleanAperture) -> Json {
    let offset = |(numerator, denominator): (i32, u32)| {
        Json::Array(vec![numerator.into(), denominator.into()])
    };
    Json::Object(vec![
        ("width", Json::list(one.width, Json::from)),
        ("height", Json::list(one.height, Json::from)),
        ("horizontal_offset", offset(one.horizontal_offset)),
        ("vertical_offset", offset(one.vertical_offset)),
    ])
}

fn fields(coding: Mj2FieldCoding) -> &'static str {
    match coding {
        Mj2FieldCoding::Whole => "whole",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown) => "unknown_order",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => "top_first",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => "bottom_first",
        _ => "other",
    }
}

fn original(format: Mj2OriginalFormat) -> &'static str {
    match format {
        Mj2OriginalFormat::Whole => "whole",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown) => "unknown_order",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier) => "top_earlier",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater) => "top_later",
        _ => "other",
    }
}

fn audio_json(one: &Mj2AudioDescription) -> Json {
    let pcm = |format: &'static str, one: &Mj2PcmDescription| {
        Json::Object(vec![
            ("format", format.into()),
            ("channels", one.channels.into()),
            ("bits_per_sample", one.bits_per_sample.into()),
            ("sample_rate", one.sample_rate.into()),
            (
                "sampling_rate",
                Json::or_null(one.sampling_rate, Json::from),
            ),
        ])
    };
    match one {
        Mj2AudioDescription::OffsetBinary(one) => pcm("raw ", one),
        Mj2AudioDescription::TwosComplement(one) => pcm("twos", one),
        Mj2AudioDescription::Other(format) => Json::Object(vec![("format", code(*format))]),
        _ => Json::Object(vec![("format", Json::Null)]),
    }
}

/// Lines for the movie, and for each track, sample description and edit; or
/// for the track of an identifier alone.
pub(crate) fn text(movie: &Mj2Movie<'_>, bytes: usize, track: Option<&Mj2Track<'_>>) -> String {
    let mut text = Text::default();
    if let Some(track) = track {
        track_text(&mut text, movie, track);
        return text.0;
    }
    text.line(
        "Format",
        format_args!("Motion JPEG 2000 file, {bytes} bytes"),
    );
    let brands = movie.compatible_brands.iter().map(|&one| code_text(one));
    text.line(
        "Brands",
        format_args!("compatible with {:?}", brands.collect::<Vec<_>>()),
    );
    text.line("Movie", lasting(movie.duration, movie.timescale));
    for track in &movie.tracks {
        track_text(&mut text, movie, track);
    }
    text.0
}

/// A length of time in units, and in seconds.
fn lasting(duration: Option<u64>, timescale: u32) -> String {
    match duration {
        Some(duration) => format!(
            "{} s, {} of 1/{timescale} s",
            seconds(duration, timescale),
            units(duration)
        ),
        None => format!("of a length that is not told, in units of 1/{timescale} s"),
    }
}

fn units(count: u64) -> String {
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} unit{ending}")
}

/// Seconds, rounded down to a thousandth.
fn seconds(duration: u64, timescale: u32) -> String {
    let thousandths = u128::from(duration) * 1000 / u128::from(timescale.max(1));
    format!("{}.{:03}", thousandths / 1000, thousandths % 1000)
}

fn track_text(text: &mut Text, movie: &Mj2Movie<'_>, track: &Mj2Track<'_>) {
    let kind = match &track.media {
        Mj2Media::Video { .. } => "video",
        Mj2Media::Audio { .. } => "audio",
        _ => "other media",
    };
    let count = match track.sample_count() {
        Some(count) => format!("{count} {}, ", plural(count, "sample")),
        None => String::new(),
    };
    let mut notes = String::new();
    if code_text(track.language) != "und" {
        notes += &format!(", in {:?}", code_text(track.language));
    }
    if !track.enabled {
        notes += ", not enabled";
    }
    if !track.in_movie {
        notes += ", not of the movie";
    }
    text.line(
        &format!("Track {}", track.id),
        format_args!(
            "{kind}, {count}{}{notes}",
            lasting(
                track.sample_duration().or(track.media_duration),
                track.timescale
            )
        ),
    );
    let mut line = |index: usize, one: String| text.line(&format!("  Format {index}"), one);
    match &track.media {
        Mj2Media::Video { descriptions, .. } => {
            for (index, one) in descriptions.iter().enumerate() {
                line(index, video_text(one));
            }
        }
        Mj2Media::Audio { descriptions, .. } => {
            for (index, one) in descriptions.iter().enumerate() {
                line(index, audio_text(one));
            }
        }
        Mj2Media::Other { formats, .. } => {
            for (index, one) in formats.iter().enumerate() {
                line(index, unread(*one));
            }
        }
        _ => {}
    }
    for (index, edit) in track.edits.iter().enumerate() {
        let lasts = lasting(Some(edit.duration), movie.timescale);
        let of = |time| {
            let scale = track.timescale;
            format!(
                "{} s of the media ({} of 1/{scale} s)",
                seconds(time, scale),
                units(time)
            )
        };
        let content = match edit.content {
            Mj2EditContent::Empty => "nothing".to_owned(),
            Mj2EditContent::Media(time) => format!("from {}", of(time)),
            Mj2EditContent::Dwell(time) => format!("held at {}", of(time)),
            _ => "another kind".to_owned(),
        };
        text.line(
            &format!("  Edit {index}"),
            format_args!("{lasts}: {content}"),
        );
    }
}

fn unread(format: [u8; 4]) -> String {
    format!("{:?}, which is not read", code_text(format))
}

fn video_text(one: &Mj2VideoDescription<'_>) -> String {
    let one = match one {
        Mj2VideoDescription::MotionJpeg2000(one) => one,
        Mj2VideoDescription::Other(format) => return unread(*format),
        _ => return "another, which is not read".to_owned(),
    };
    let fields = match one.fields {
        Mj2FieldCoding::Whole => "",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => ", two fields with the top one first",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => {
            ", two fields with the bottom one first"
        }
        _ => ", two fields",
    };
    format!(
        "{} x {}, {} {}, depth {}{fields}",
        one.width,
        one.height,
        one.components,
        plural(one.components, "component"),
        one.depth
    )
}

fn audio_text(one: &Mj2AudioDescription) -> String {
    let (coding, one) = match one {
        Mj2AudioDescription::OffsetBinary(one) => ("offset binary", one),
        Mj2AudioDescription::TwosComplement(one) => ("two's complement", one),
        Mj2AudioDescription::Other(format) => return unread(*format),
        _ => return "another, which is not read".to_owned(),
    };
    let rate = match one.sampling_rate {
        Some(rate) => rate.to_string(),
        None => {
            let (whole, part) = (one.sample_rate >> 16, one.sample_rate & 0xffff);
            match part {
                0 => whole.to_string(),
                part => format!("{whole} and {part}/65536"),
            }
        }
    };
    format!(
        "{} {} of {} bits in {coding}, {rate} samples a second",
        one.channels,
        plural(one.channels, "channel"),
        one.bits_per_sample
    )
}
