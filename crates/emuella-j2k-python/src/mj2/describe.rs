//! The facade's description of a Motion JPEG 2000 file as dictionaries. The
//! keys are the names that the facade has.

use emuella_j2k_core::{
    Mj2AudioDescription, Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder,
    Mj2FrameDescription, Mj2Matrix, Mj2Media, Mj2Movie, Mj2OriginalFieldOrder, Mj2OriginalFormat,
    Mj2PcmDescription, Mj2Presented, Mj2Sample, Mj2Track, Mj2VideoDescription,
};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::dict::{dict, list};

type Matrix = (i32, i32, i32, i32, i32, i32);

fn matrix(one: Mj2Matrix) -> Matrix {
    (one.a, one.b, one.c, one.d, one.tx, one.ty)
}

pub(super) fn movie<'py>(py: Python<'py>, movie: &Mj2Movie<'_>) -> PyResult<Bound<'py, PyDict>> {
    let brands = movie.compatible_brands.iter();
    let brands = brands.map(|brand| PyBytes::new(py, brand));
    let tracks = movie.tracks.iter().map(|track| track.id);
    Ok(dict!(py, {
        "compatible_brands": brands.collect::<Vec<_>>(),
        "timescale": movie.timescale,
        "duration": movie.duration,
        "creation_time": movie.creation_time,
        "modification_time": movie.modification_time,
        "rate": movie.rate,
        "volume": movie.volume,
        "matrix": matrix(movie.matrix),
        "tracks": tracks.collect::<Vec<_>>(),
    }))
}

pub(super) fn track<'py>(py: Python<'py>, track: &Mj2Track<'_>) -> PyResult<Bound<'py, PyDict>> {
    let (media, descriptions) = match &track.media {
        Mj2Media::Video { descriptions, .. } => (
            "video",
            list(py, descriptions, |one| match one {
                Mj2VideoDescription::MotionJpeg2000(one) => frames(py, one),
                Mj2VideoDescription::Other(format) => other(py, Some(format)),
                _ => other(py, None),
            })?,
        ),
        Mj2Media::Audio { descriptions, .. } => (
            "audio",
            list(py, descriptions, |one| match one {
                Mj2AudioDescription::OffsetBinary(one) => pcm(py, "offset_binary", one),
                Mj2AudioDescription::TwosComplement(one) => pcm(py, "twos_complement", one),
                Mj2AudioDescription::Other(format) => other(py, Some(format)),
                _ => other(py, None),
            })?,
        ),
        Mj2Media::Other { formats, .. } => (
            "other",
            list(py, formats, |format| other(py, Some(format)))?,
        ),
        // Media that a later core release adds.
        _ => ("other", list(py, [(); 0], |()| other(py, None))?),
    };
    let dict = dict!(py, {
        "id": track.id,
        "media": media,
        "handler": PyBytes::new(py, &track.handler),
        "language": text(&track.language),
        "enabled": track.enabled,
        "in_movie": track.in_movie,
        "in_preview": track.in_preview,
        "size_is_aspect_ratio": track.size_is_aspect_ratio,
        "creation_time": track.creation_time,
        "modification_time": track.modification_time,
        "duration": track.duration,
        "timescale": track.timescale,
        "media_duration": track.media_duration,
        "layer": track.layer,
        "alternate_group": track.alternate_group,
        "volume": track.volume,
        "matrix": matrix(track.matrix),
        "width": track.width,
        "height": track.height,
        "sample_count": track.sample_count(),
        "sample_duration": track.sample_duration(),
        "edits": list(py, &track.edits, |one| edit(py, one))?,
        "descriptions": descriptions,
    });
    match &track.media {
        Mj2Media::Video {
            graphics_mode,
            opcolor,
            ..
        } => {
            dict.set_item("graphics_mode", graphics_mode.code())?;
            dict.set_item("opcolor", (opcolor[0], opcolor[1], opcolor[2]))?;
        }
        Mj2Media::Audio { balance, .. } => dict.set_item("balance", balance)?,
        _ => {}
    }
    Ok(dict)
}

/// The letters of a language, which the file packs so that they are ASCII.
fn text(letters: &[u8]) -> String {
    letters.iter().copied().map(char::from).collect()
}

fn edit<'py>(py: Python<'py>, one: &Mj2Edit) -> PyResult<Bound<'py, PyAny>> {
    let content = match one.content {
        Mj2EditContent::Empty => ("empty",).into_pyobject(py)?,
        Mj2EditContent::Media(time) => ("media", time).into_pyobject(py)?,
        Mj2EditContent::Dwell(time) => ("dwell", time).into_pyobject(py)?,
        // One that a later core release adds.
        _ => ("other",).into_pyobject(py)?,
    };
    Ok(dict!(py, { "duration": one.duration, "content": content }).into_any())
}

fn fields(one: Mj2FieldCoding) -> &'static str {
    match one {
        Mj2FieldCoding::Whole => "whole",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown) => "unknown_order",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst) => "top_first",
        Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => "bottom_first",
        // One that a later core release adds.
        _ => "other",
    }
}

fn original_format(one: Mj2OriginalFormat) -> &'static str {
    match one {
        Mj2OriginalFormat::Whole => "whole",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown) => "unknown_order",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier) => "top_earlier",
        Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater) => "top_later",
        // One that a later core release adds.
        _ => "other",
    }
}

fn clean_aperture<'py>(py: Python<'py>, one: Mj2CleanAperture) -> PyResult<Bound<'py, PyDict>> {
    Ok(dict!(py, {
        "width": (one.width[0], one.width[1]),
        "height": (one.height[0], one.height[1]),
        "horizontal_offset": one.horizontal_offset,
        "vertical_offset": one.vertical_offset,
    }))
}

/// A sample entry of Motion JPEG 2000 frames.
fn frames<'py>(py: Python<'py>, one: &Mj2FrameDescription<'_>) -> PyResult<Bound<'py, PyAny>> {
    let profiles = one.profiles.map(|profiles| {
        let profiles = profiles.iter();
        profiles
            .map(|profile| PyBytes::new(py, profile))
            .collect::<Vec<_>>()
    });
    let subsampling = one.subsampling.map(|one| {
        Ok::<_, PyErr>(dict!(py, {
            "horizontal": one.horizontal,
            "vertical": one.vertical,
            "horizontal_offset": one.horizontal_offset,
            "vertical_offset": one.vertical_offset,
        }))
    });
    let ratio = one.pixel_aspect_ratio;
    let aperture = one.clean_aperture.map(|one| clean_aperture(py, one));
    Ok(dict!(py, {
        "format": "motion_jpeg_2000",
        "width": one.width,
        "height": one.height,
        "components": one.components,
        "depth": one.depth,
        "horizontal_resolution": one.horizontal_resolution,
        "vertical_resolution": one.vertical_resolution,
        "fields": fields(one.fields),
        "original_format": one.original_format.map(original_format),
        "pixel_aspect_ratio": ratio.map(|one| (one.horizontal_spacing, one.vertical_spacing)),
        "clean_aperture": aperture.transpose()?,
        "subsampling": subsampling.transpose()?,
        "profiles": profiles,
        "jp2_header": PyBytes::new(py, one.jp2_header),
        "prefix": PyBytes::new(py, one.prefix),
    })
    .into_any())
}

/// A sample entry of uncompressed audio.
fn pcm<'py>(py: Python<'py>, format: &str, one: &Mj2PcmDescription) -> PyResult<Bound<'py, PyAny>> {
    Ok(dict!(py, {
        "format": format,
        "channels": one.channels,
        "bits_per_sample": one.bits_per_sample,
        "sample_rate": one.sample_rate,
        "sampling_rate": one.sampling_rate,
    })
    .into_any())
}

/// A sample entry of a format that is not read, or that a later core release
/// adds.
fn other<'py>(py: Python<'py>, format: Option<&[u8; 4]>) -> PyResult<Bound<'py, PyAny>> {
    Ok(dict!(py, {
        "format": "other",
        "other_format": format.map(|format| PyBytes::new(py, format)),
    })
    .into_any())
}

pub(super) fn sample<'py>(py: Python<'py>, one: &Mj2Sample<'_>) -> PyResult<Bound<'py, PyDict>> {
    Ok(dict!(py, {
        "index": one.index,
        "description": one.description,
        "offset": one.offset,
        "length": one.data.len(),
        "decode_time": one.decode_time,
        "composition_time": one.composition_time,
        "duration": one.duration,
    }))
}

pub(super) fn presented<'py>(
    py: Python<'py>,
    one: &Mj2Presented<'_>,
) -> PyResult<Bound<'py, PyDict>> {
    Ok(dict!(py, {
        "sample": sample(py, &one.sample)?,
        "media_time": one.media_time,
        "edit": one.edit,
    }))
}
