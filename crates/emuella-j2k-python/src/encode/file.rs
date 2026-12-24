//! How Python describes the JP2 and JPH files round a codestream.

use emuella_j2k_core::{
    ColorCodePoints, FileChannelAssociation, FileChannelDefinition, FileChannelKind,
    FileChannelSource, FileColor, FileFormat, FileImageHeader, FileMetadata, FilePalette,
    FileWriteOptions, GridResolution, ResolutionInfo, SampleFormat,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBytes, PyDict, PyTuple};

use super::parameters::choice;
use crate::dict::copied;
use crate::general::{codec_error, invalid};

/// `"grayscale"` or another name, a way to use an ICC profile and the profile,
/// or `"parameterized"` and those of Rec. ITU-T H.273: ColourPrimaries,
/// TransferCharacteristics, MatrixCoefficients and VideoFullRangeFlag.
#[derive(FromPyObject)]
enum ColorArgument {
    Name(String),
    Profile(String, PyBackedBytes),
    CodePoints(String, (u16, u16, u16, bool)),
}

enum Color {
    Enumerated(FileColor<'static>),
    Restricted(PyBackedBytes),
    Any(PyBackedBytes),
}

impl Color {
    fn new(argument: ColorArgument) -> PyResult<Self> {
        match argument {
            ColorArgument::Name(name) => choice(
                "color",
                &name,
                &[
                    ("grayscale", FileColor::Grayscale),
                    ("srgb", FileColor::Srgb),
                    ("sycc", FileColor::Sycc),
                    ("unspecified", FileColor::Unspecified),
                ],
            )
            .map(Self::Enumerated),
            ColorArgument::Profile(method, profile) => {
                let restricted = [("restricted_icc", true), ("any_icc", false)];
                Ok(if choice("color", &method, &restricted)? {
                    Self::Restricted(profile)
                } else {
                    Self::Any(profile)
                })
            }
            ColorArgument::CodePoints(method, (primaries, transfer, matrix, full_range)) => {
                let points = ColorCodePoints::new(primaries, transfer, matrix, full_range);
                choice(
                    "color",
                    &method,
                    &[("parameterized", FileColor::CodePoints(points))],
                )
                .map(Self::Enumerated)
            }
        }
    }

    fn describe(&self) -> FileColor<'_> {
        match self {
            Self::Enumerated(color) => *color,
            Self::Restricted(profile) => FileColor::RestrictedIccProfile(profile),
            Self::Any(profile) => FileColor::AnyIccProfile(profile),
        }
    }
}

/// A component of the codestream, or a component whose samples index a column
/// of the palette.
#[derive(FromPyObject)]
enum SourceArgument {
    Component(u16),
    Palette(u16, u8),
}

/// One colour of the file's colour space, counted from 1, or `"image"`.
#[derive(FromPyObject)]
enum AssociationArgument {
    Color(u16),
    Name(String),
}

/// A palette and the channels made with it.
#[pyclass(frozen, from_py_object, module = "emuella_j2k")]
#[derive(Clone)]
pub(super) struct Palette {
    columns: Vec<SampleFormat>,
    values: Vec<i64>,
    mapping: Vec<FileChannelSource>,
}

#[pymethods]
impl Palette {
    /// `columns` has the precision and sign of each column, as `(8, False)`.
    /// `entries` has one value for each column in every entry. `mapping` says
    /// where each channel comes from: `(component, column)` of the palette, or
    /// the number of a component whose samples are the channel's.
    #[new]
    fn new(
        columns: Vec<(u8, bool)>,
        entries: Vec<Vec<i64>>,
        mapping: Vec<SourceArgument>,
    ) -> PyResult<Self> {
        if entries.iter().any(|entry| entry.len() != columns.len()) {
            return Err(invalid(
                "invalid parameter `palette`: every entry needs one value for each column",
            ));
        }
        Ok(Self {
            columns: formats(columns),
            values: entries.concat(),
            mapping: mapping
                .into_iter()
                .map(|source| match source {
                    SourceArgument::Component(component) => FileChannelSource::Component(component),
                    SourceArgument::Palette(component, column) => {
                        FileChannelSource::Palette { component, column }
                    }
                })
                .collect(),
        })
    }
}

/// Precisions and signs, of which the facade ignores the byte order.
fn formats(formats: Vec<(u8, bool)>) -> Vec<SampleFormat> {
    formats
        .into_iter()
        .map(|(bits_per_sample, signed)| SampleFormat {
            bits_per_sample,
            signed,
            byte_order: None,
        })
        .collect()
}

enum Metadata {
    Xml(PyBackedBytes),
    Uuid([u8; 16], PyBackedBytes),
    UuidInfo(Vec<[u8; 16]>, String),
    IntellectualProperty(PyBackedBytes),
}

impl Metadata {
    fn new(metadata: &Bound<'_, PyTuple>) -> PyResult<Self> {
        if metadata.is_empty() {
            return Err(PyValueError::new_err("a metadata box needs its kind"));
        }
        let kind: String = metadata.get_item(0)?.extract()?;
        Ok(match kind.as_str() {
            "xml" => {
                let (_, document): (String, _) = metadata.extract()?;
                Self::Xml(document)
            }
            "uuid" => {
                let (_, id, data): (String, _, _) = metadata.extract()?;
                Self::Uuid(uuid("metadata", &id)?, data)
            }
            "uuid_info" => {
                let (_, ids, url): (String, Vec<Bound<'_, PyAny>>, _) = metadata.extract()?;
                Self::UuidInfo(
                    ids.iter()
                        .map(|id| uuid("metadata", id))
                        .collect::<PyResult<_>>()?,
                    url,
                )
            }
            "intellectual_property" => {
                let (_, data): (String, _) = metadata.extract()?;
                Self::IntellectualProperty(data)
            }
            _ => {
                return Err(invalid(&format!(
                    "invalid parameter `metadata`: '{kind}' is not one of 'xml', 'uuid', \
                     'uuid_info', 'intellectual_property'"
                )));
            }
        })
    }

    fn describe(&self) -> FileMetadata<'_> {
        match self {
            Self::Xml(document) => FileMetadata::Xml(document),
            Self::Uuid(id, data) => FileMetadata::Uuid { id: *id, data },
            Self::UuidInfo(ids, url) => FileMetadata::UuidInfo { ids, url },
            Self::IntellectualProperty(data) => FileMetadata::IntellectualProperty(data),
        }
    }
}

/// The 16 bytes of a `uuid.UUID`, or `bytes` of that length.
pub(crate) fn uuid(parameter: &str, id: &Bound<'_, PyAny>) -> PyResult<[u8; 16]> {
    let bytes = if id.is_instance_of::<PyBytes>() {
        id.clone()
    } else {
        id.getattr_opt("bytes")?
            .ok_or_else(|| PyTypeError::new_err("a UUID is a uuid.UUID or 16 bytes"))?
    };
    bytes
        .extract::<PyBackedBytes>()?
        .as_ref()
        .try_into()
        .map_err(|_| {
            invalid(&format!(
                "invalid parameter `{parameter}`: a UUID has 16 bytes"
            ))
        })
}

/// A grid resolution as `Decoder.info` gives it.
pub(crate) fn resolution(grid: &Bound<'_, PyDict>) -> PyResult<GridResolution> {
    let entry = |key: &str| {
        grid.get_item(key)?.ok_or_else(|| {
            invalid(&format!(
                "invalid parameter `resolution`: it has no '{key}'"
            ))
        })
    };
    let resolution = GridResolution::new(
        (
            entry("vertical_numerator")?.extract()?,
            entry("vertical_denominator")?.extract()?,
            entry("vertical_exponent")?.extract()?,
        ),
        (
            entry("horizontal_numerator")?.extract()?,
            entry("horizontal_denominator")?.extract()?,
            entry("horizontal_exponent")?.extract()?,
        ),
    );
    if grid.len() != 6 {
        return Err(invalid(
            "invalid parameter `resolution`: it has a key that a resolution does not",
        ));
    }
    Ok(resolution)
}

/// The width and height of an image area and the precision and sign of each
/// component.
type Header<Format> = (u32, u32, Vec<Format>);

/// What to write round a codestream: the format, colour and other boxes of a
/// JP2 or JPH file.
#[pyclass(frozen, module = "emuella_j2k")]
pub(crate) struct FileOptions {
    format: FileFormat,
    color: Color,
    palette: Option<Palette>,
    channels: Vec<FileChannelDefinition>,
    resolution: Option<ResolutionInfo>,
    metadata: Vec<Metadata>,
    header: Option<Header<SampleFormat>>,
}

impl FileOptions {
    /// Call `write` with the facade's description of the file.
    pub(crate) fn with<T>(&self, write: impl FnOnce(&FileWriteOptions<'_>) -> T) -> T {
        let metadata: Vec<_> = self.metadata.iter().map(Metadata::describe).collect();
        let mut options = FileWriteOptions::new(self.format, self.color.describe())
            .with_channels(&self.channels)
            .with_metadata(&metadata);
        if let Some(palette) = &self.palette {
            options = options.with_palette(FilePalette::new(
                &palette.columns,
                &palette.values,
                &palette.mapping,
            ));
        }
        if let Some(resolution) = self.resolution {
            options = options.with_resolution(resolution);
        }
        if let Some((width, height, components)) = &self.header {
            options = options.with_header(FileImageHeader::new(*width, *height, components));
        }
        write(&options)
    }
}

#[pymethods]
impl FileOptions {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (color, *, format="jp2", palette=None, channels=Vec::new(),
        capture_resolution=None, display_resolution=None, metadata=Vec::new(), header=None))]
    fn new(
        color: ColorArgument,
        format: &str,
        palette: Option<Palette>,
        channels: Vec<(u16, String, Option<AssociationArgument>)>,
        capture_resolution: Option<Bound<'_, PyDict>>,
        display_resolution: Option<Bound<'_, PyDict>>,
        metadata: Vec<Bound<'_, PyTuple>>,
        header: Option<Header<(u8, bool)>>,
    ) -> PyResult<Self> {
        let capture = capture_resolution.as_ref().map(resolution).transpose()?;
        let display = display_resolution.as_ref().map(resolution).transpose()?;
        Ok(Self {
            format: choice(
                "format",
                format,
                &[("jp2", FileFormat::Jp2), ("jph", FileFormat::Jph)],
            )?,
            color: Color::new(color)?,
            palette,
            channels: channels.into_iter().map(channel).collect::<PyResult<_>>()?,
            resolution: (capture.is_some() || display.is_some())
                .then(|| ResolutionInfo::new(capture, display)),
            metadata: metadata
                .iter()
                .map(Metadata::new)
                .collect::<PyResult<_>>()?,
            header: header.map(|(width, height, components)| (width, height, formats(components))),
        })
    }
}

fn channel(
    (channel, kind, association): (u16, String, Option<AssociationArgument>),
) -> PyResult<FileChannelDefinition> {
    let kind = choice(
        "channels",
        &kind,
        &[
            ("color", FileChannelKind::Color),
            ("opacity", FileChannelKind::Opacity),
            (
                "premultiplied_opacity",
                FileChannelKind::PremultipliedOpacity,
            ),
            ("application_defined", FileChannelKind::ApplicationDefined),
            ("unspecified", FileChannelKind::Unspecified),
        ],
    )?;
    let association = match association {
        None => FileChannelAssociation::None,
        Some(AssociationArgument::Color(color)) => FileChannelAssociation::Color(color),
        Some(AssociationArgument::Name(name)) => choice(
            "channels",
            &name,
            &[("image", FileChannelAssociation::Image)],
        )?,
    };
    Ok(FileChannelDefinition::new(channel, kind, association))
}

/// Wrap a complete raw codestream in a JP2 or JPH file, its bytes unchanged.
#[pyfunction]
pub(super) fn wrap_codestream<'py>(
    py: Python<'py>,
    codestream: &[u8],
    file: &Bound<'py, FileOptions>,
) -> PyResult<Bound<'py, PyBytes>> {
    let file = file.get();
    let bytes = py
        .detach(|| file.with(|file| emuella_j2k_core::wrap_codestream(codestream, file)))
        .map_err(|error| codec_error(py, error))?;
    copied(py, &bytes)
}
