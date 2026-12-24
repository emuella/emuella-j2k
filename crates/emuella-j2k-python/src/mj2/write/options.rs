//! What Python says of a movie, a track or an edit, for the facade's writer.
//! It has the form that reading gives.

use emuella_j2k_core::{
    FileFormat, Mj2AudioEncoding, Mj2AudioOptions, Mj2CleanAperture, Mj2Edit, Mj2EditContent,
    Mj2FieldCoding, Mj2FieldOrder, Mj2GraphicsMode, Mj2Matrix, Mj2OriginalFieldOrder,
    Mj2OriginalFormat, Mj2PixelAspectRatio, Mj2TrackOptions, Mj2VideoOptions,
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

use crate::encode::file::FileOptions;
use crate::encode::parameters::choice;
use crate::general::invalid;

/// `(a, b, c, d, tx, ty)`.
pub(super) type Matrix = (i32, i32, i32, i32, i32, i32);

pub(super) fn matrix((a, b, c, d, tx, ty): Matrix) -> Mj2Matrix {
    Mj2Matrix::new([a, b, c, d], [tx, ty])
}

/// The place of any track in the movie.
pub(super) struct Place<'a> {
    pub(super) enabled: bool,
    pub(super) in_movie: bool,
    pub(super) alternate_group: i16,
    pub(super) language: &'a str,
}

impl Place<'_> {
    pub(super) fn options(&self) -> PyResult<Mj2TrackOptions> {
        let language = self.language.as_bytes().try_into().map_err(|_| {
            invalid("invalid parameter `language`: a language has three letters of ISO 639-2")
        })?;
        Ok(Mj2TrackOptions::new()
            .with_enabled(self.enabled)
            .with_in_movie(self.in_movie)
            .with_alternate_group(self.alternate_group)
            .with_language(language))
    }
}

pub(super) fn fields(name: &str) -> PyResult<Mj2FieldCoding> {
    choice(
        "fields",
        name,
        &[
            ("whole", Mj2FieldCoding::Whole),
            (
                "unknown_order",
                Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown),
            ),
            (
                "top_first",
                Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst),
            ),
            (
                "bottom_first",
                Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst),
            ),
        ],
    )
}

pub(super) fn original_format(name: &str) -> PyResult<Mj2OriginalFormat> {
    choice(
        "original_format",
        name,
        &[
            ("whole", Mj2OriginalFormat::Whole),
            (
                "unknown_order",
                Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::Unknown),
            ),
            (
                "top_earlier",
                Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopEarlier),
            ),
            (
                "top_later",
                Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater),
            ),
        ],
    )
}

pub(super) fn encoding(name: &str) -> PyResult<Mj2AudioEncoding> {
    choice(
        "encoding",
        name,
        &[
            ("offset_binary", Mj2AudioEncoding::OffsetBinary),
            ("twos_complement", Mj2AudioEncoding::TwosComplement),
        ],
    )
}

/// A graphics mode by its number, and its colour.
type Graphics = (Mj2GraphicsMode, [u16; 3]);

pub(super) fn graphics_mode(
    code: Option<u16>,
    opcolor: Option<(u16, u16, u16)>,
) -> PyResult<Option<Graphics>> {
    let Some(code) = code else {
        return match opcolor {
            None => Ok(None),
            Some(_) => Err(invalid("opcolor needs a graphics_mode")),
        };
    };
    let mode = [
        Mj2GraphicsMode::Copy,
        Mj2GraphicsMode::Transparent,
        Mj2GraphicsMode::Alpha,
        Mj2GraphicsMode::PremultipliedBlackAlpha,
        Mj2GraphicsMode::ComponentAlpha,
    ]
    .into_iter()
    .find(|mode| mode.code() == code)
    .unwrap_or(Mj2GraphicsMode::Other(code));
    Ok(Some((mode, opcolor.unwrap_or_default().into())))
}

/// The value of `key`, which `parameter` must have.
fn entry<'py>(
    parameter: &str,
    dict: &Bound<'py, PyDict>,
    key: &str,
) -> PyResult<Bound<'py, PyAny>> {
    dict.get_item(key)?.ok_or_else(|| {
        invalid(&format!(
            "invalid parameter `{parameter}`: it has no '{key}'"
        ))
    })
}

/// Refuse a dictionary with more keys than the `known` ones, all of which it
/// has.
fn check_keys(parameter: &str, dict: &Bound<'_, PyDict>, known: usize) -> PyResult<()> {
    if dict.len() == known {
        return Ok(());
    }
    Err(invalid(&format!(
        "invalid parameter `{parameter}`: it has a key that is not known"
    )))
}

pub(super) fn clean_aperture(dict: &Bound<'_, PyDict>) -> PyResult<Mj2CleanAperture> {
    let entry = |key| entry("clean_aperture", dict, key);
    let aperture = Mj2CleanAperture::new(
        [entry("width")?.extract()?, entry("height")?.extract()?],
        [
            entry("horizontal_offset")?.extract()?,
            entry("vertical_offset")?.extract()?,
        ],
    );
    check_keys("clean_aperture", dict, 4)?;
    Ok(aperture)
}

pub(super) fn read_edit(dict: &Bound<'_, PyDict>) -> PyResult<Mj2Edit> {
    let duration = entry("edits", dict, "duration")?.extract()?;
    let content = entry("edits", dict, "content")?;
    check_keys("edits", dict, 2)?;
    let content = content.cast::<PyTuple>()?;
    if content.is_empty() {
        return Err(PyValueError::new_err(
            "the content of an edit needs its kind",
        ));
    }
    let kind: String = content.get_item(0)?.extract()?;
    let time = || Ok::<_, PyErr>(content.extract::<(String, u64)>()?.1);
    let content = match kind.as_str() {
        "empty" => {
            content.extract::<(String,)>()?;
            Mj2EditContent::Empty
        }
        "media" => Mj2EditContent::Media(time()?),
        "dwell" => Mj2EditContent::Dwell(time()?),
        _ => {
            return Err(invalid(&format!(
                "invalid parameter `edits`: '{kind}' is not one of 'empty', 'media', 'dwell'"
            )));
        }
    };
    Ok(Mj2Edit::new(duration, content))
}

/// A track of frames, without what its `FileOptions` say.
pub(super) struct VideoTrack {
    pub(super) timescale: u32,
    pub(super) fields: Mj2FieldCoding,
    pub(super) original_format: Option<Mj2OriginalFormat>,
    pub(super) graphics_mode: Option<Graphics>,
    pub(super) pixel_aspect_ratio: Option<(u32, u32)>,
    pub(super) clean_aperture: Option<Mj2CleanAperture>,
    pub(super) display_size: Option<(u32, u32)>,
    pub(super) matrix: Option<Mj2Matrix>,
    pub(super) layer: i16,
    pub(super) place: Mj2TrackOptions,
}

impl VideoTrack {
    /// Call `add` with the facade's description of the track.
    pub(super) fn with<T>(
        &self,
        file: &FileOptions,
        add: impl FnOnce(&Mj2VideoOptions<'_>) -> PyResult<T>,
    ) -> PyResult<T> {
        file.with(|file| {
            if file.format != FileFormat::Jp2 || file.header.is_some() || !file.metadata.is_empty()
            {
                return Err(invalid(
                    "file must be of a JP2 file without a header or metadata",
                ));
            }
            let mut options = Mj2VideoOptions::new(self.timescale, file.color)
                .with_channels(file.channels)
                .with_fields(self.fields)
                .with_layer(self.layer)
                .with_track(self.place);
            if let Some(palette) = file.palette {
                options = options.with_palette(palette);
            }
            if let Some(resolution) = file.resolution {
                options = options.with_resolution(resolution);
            }
            if let Some(format) = self.original_format {
                options = options.with_original_format(format);
            }
            if let Some((mode, opcolor)) = self.graphics_mode {
                options = options.with_graphics_mode(mode, opcolor);
            }
            if let Some((horizontal, vertical)) = self.pixel_aspect_ratio {
                options =
                    options.with_pixel_aspect_ratio(Mj2PixelAspectRatio::new(horizontal, vertical));
            }
            if let Some(aperture) = self.clean_aperture {
                options = options.with_clean_aperture(aperture);
            }
            if let Some((width, height)) = self.display_size {
                options = options.with_display_size(width, height);
            }
            if let Some(matrix) = self.matrix {
                options = options.with_matrix(matrix);
            }
            add(&options)
        })
    }
}

/// A track of audio.
pub(super) struct AudioTrack {
    pub(super) encoding: Mj2AudioEncoding,
    pub(super) channels: u16,
    pub(super) bits_per_sample: u16,
    pub(super) sample_rate: u32,
    pub(super) balance: i16,
    pub(super) volume: Option<i16>,
    pub(super) place: Mj2TrackOptions,
}

impl AudioTrack {
    pub(super) fn options(&self) -> Mj2AudioOptions {
        let options = Mj2AudioOptions::new(
            self.encoding,
            self.channels,
            self.bits_per_sample,
            self.sample_rate,
        )
        .with_balance(self.balance)
        .with_track(self.place);
        match self.volume {
            Some(volume) => options.with_volume(volume),
            None => options,
        }
    }
}
