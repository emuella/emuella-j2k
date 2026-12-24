//! The facade's description of a Motion JPEG 2000 file as objects. The
//! properties are the names that the facade has, in camel case, and the strings
//! those of the command line's `info`.

use emuella_j2k::{
    Mj2AudioDescription, Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder,
    Mj2FrameDescription, Mj2GraphicsMode, Mj2Matrix, Mj2Media, Mj2Movie, Mj2OriginalFieldOrder,
    Mj2OriginalFormat, Mj2PcmDescription, Mj2Presented, Mj2Sample, Mj2Track, Mj2VideoDescription,
};
use wasm_bindgen::prelude::*;

use crate::description::{code, list, object, optional, or_null};
use crate::errors::number;
use crate::output::bytes;

fn numbers<T: Into<JsValue>>(numbers: impl IntoIterator<Item = T>) -> Result<JsValue, JsValue> {
    list(numbers, |one| Ok(one.into()))
}

fn matrix(one: &Mj2Matrix) -> Result<JsValue, JsValue> {
    numbers([one.a, one.b, one.c, one.d, one.tx, one.ty])
}

pub(super) fn movie(movie: &Mj2Movie<'_>) -> Result<JsValue, JsValue> {
    Ok(object(&[
        (
            "compatibleBrands",
            list(&movie.compatible_brands, |one| Ok(code(*one)))?,
        ),
        ("timescale", movie.timescale.into()),
        ("duration", optional(movie.duration.map(number))),
        ("creationTime", number(movie.creation_time)),
        ("modificationTime", number(movie.modification_time)),
        ("rate", movie.rate.into()),
        ("volume", movie.volume.into()),
        ("matrix", matrix(&movie.matrix)?),
        ("tracks", list(&movie.tracks, track)?),
    ]))
}

pub(super) fn track(track: &Mj2Track<'_>) -> Result<JsValue, JsValue> {
    Ok(object(&[
        ("id", track.id.into()),
        ("enabled", track.enabled.into()),
        ("inMovie", track.in_movie.into()),
        ("inPreview", track.in_preview.into()),
        ("sizeIsAspectRatio", track.size_is_aspect_ratio.into()),
        ("creationTime", number(track.creation_time)),
        ("modificationTime", number(track.modification_time)),
        ("duration", optional(track.duration.map(number))),
        ("layer", track.layer.into()),
        ("alternateGroup", track.alternate_group.into()),
        ("volume", track.volume.into()),
        ("matrix", matrix(&track.matrix)?),
        ("width", track.width.into()),
        ("height", track.height.into()),
        ("edits", list(&track.edits, edit)?),
        ("timescale", track.timescale.into()),
        ("mediaDuration", optional(track.media_duration.map(number))),
        ("language", code(track.language)),
        ("handler", code(track.handler)),
        ("sampleCount", optional(track.sample_count())),
        (
            "sampleDuration",
            optional(track.sample_duration().map(number)),
        ),
        ("media", media(&track.media)?),
    ]))
}

fn edit(edit: &Mj2Edit) -> Result<JsValue, JsValue> {
    let (content, time) = match edit.content {
        Mj2EditContent::Empty => ("empty", None),
        Mj2EditContent::Media(time) => ("media", Some(time)),
        Mj2EditContent::Dwell(time) => ("dwell", Some(time)),
        // One that a later core release adds.
        _ => ("other", None),
    };
    Ok(object(&[
        ("duration", number(edit.duration)),
        ("content", content.into()),
        ("time", optional(time.map(number))),
    ]))
}

fn media(media: &Mj2Media<'_>) -> Result<JsValue, JsValue> {
    Ok(match media {
        Mj2Media::Video {
            graphics_mode,
            opcolor,
            descriptions,
            ..
        } => object(&[
            ("kind", "video".into()),
            ("graphicsMode", mode(*graphics_mode).into()),
            ("graphicsModeCode", graphics_mode.code().into()),
            ("opcolor", numbers(*opcolor)?),
            ("descriptions", list(descriptions, video)?),
        ]),
        Mj2Media::Audio {
            balance,
            descriptions,
            ..
        } => object(&[
            ("kind", "audio".into()),
            ("balance", (*balance).into()),
            ("descriptions", list(descriptions, audio)?),
        ]),
        Mj2Media::Other { formats, .. } => object(&[
            ("kind", "other".into()),
            ("formats", list(formats, |one| Ok(code(*one)))?),
        ]),
        _ => object(&[("kind", "other".into()), ("formats", numbers([0_u8; 0])?)]),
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

fn video(one: &Mj2VideoDescription<'_>) -> Result<JsValue, JsValue> {
    match one {
        Mj2VideoDescription::MotionJpeg2000(one) => frames(one),
        Mj2VideoDescription::Other(format) => Ok(unread(code(*format))),
        _ => Ok(unread(JsValue::NULL)),
    }
}

/// A sample entry of another format.
fn unread(format: JsValue) -> JsValue {
    object(&[("format", format)])
}

fn frames(one: &Mj2FrameDescription<'_>) -> Result<JsValue, JsValue> {
    Ok(object(&[
        ("format", "mjp2".into()),
        ("width", one.width.into()),
        ("height", one.height.into()),
        ("components", one.components.into()),
        ("horizontalResolution", one.horizontal_resolution.into()),
        ("verticalResolution", one.vertical_resolution.into()),
        ("depth", one.depth.into()),
        ("jp2Header", bytes(one.jp2_header)?),
        ("fields", fields(one.fields).into()),
        (
            "originalFormat",
            optional(one.original_format.map(original)),
        ),
        (
            "profiles",
            or_null(one.profiles, |profiles| {
                list(profiles, |one| Ok(code(*one)))
            })?,
        ),
        ("prefix", bytes(one.prefix)?),
        (
            "subsampling",
            optional(one.subsampling.map(|one| {
                object(&[
                    ("horizontal", one.horizontal.into()),
                    ("vertical", one.vertical.into()),
                    ("horizontalOffset", one.horizontal_offset.into()),
                    ("verticalOffset", one.vertical_offset.into()),
                ])
            })),
        ),
        (
            "pixelAspectRatio",
            optional(one.pixel_aspect_ratio.map(|one| {
                object(&[
                    ("horizontalSpacing", one.horizontal_spacing.into()),
                    ("verticalSpacing", one.vertical_spacing.into()),
                ])
            })),
        ),
        (
            "cleanAperture",
            or_null(one.clean_aperture, |one| aperture(&one))?,
        ),
    ]))
}

fn aperture(one: &Mj2CleanAperture) -> Result<JsValue, JsValue> {
    let offset = |(numerator, denominator): (i32, u32)| {
        numbers([JsValue::from(numerator), denominator.into()])
    };
    Ok(object(&[
        ("width", numbers(one.width)?),
        ("height", numbers(one.height)?),
        ("horizontalOffset", offset(one.horizontal_offset)?),
        ("verticalOffset", offset(one.vertical_offset)?),
    ]))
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

fn audio(one: &Mj2AudioDescription) -> Result<JsValue, JsValue> {
    let pcm = |format: &str, one: &Mj2PcmDescription| {
        object(&[
            ("format", format.into()),
            ("channels", one.channels.into()),
            ("bitsPerSample", one.bits_per_sample.into()),
            ("sampleRate", one.sample_rate.into()),
            ("samplingRate", optional(one.sampling_rate)),
        ])
    };
    Ok(match one {
        Mj2AudioDescription::OffsetBinary(one) => pcm("raw ", one),
        Mj2AudioDescription::TwosComplement(one) => pcm("twos", one),
        Mj2AudioDescription::Other(format) => unread(code(*format)),
        _ => unread(JsValue::NULL),
    })
}

pub(super) fn sample(one: &Mj2Sample<'_>) -> Result<JsValue, JsValue> {
    Ok(object(&[
        ("index", one.index.into()),
        ("offset", number(one.offset)),
        ("length", number(one.data.len() as u64)),
        ("description", number(one.description as u64)),
        ("decodeTime", number(one.decode_time)),
        ("duration", one.duration.into()),
        ("compositionTime", number(one.composition_time)),
    ]))
}

pub(super) fn presented(one: &Mj2Presented<'_>) -> Result<JsValue, JsValue> {
    Ok(object(&[
        ("edit", optional(one.edit.map(|edit| number(edit as u64)))),
        ("mediaTime", number(one.media_time)),
        ("sample", sample(&one.sample)?),
    ]))
}
