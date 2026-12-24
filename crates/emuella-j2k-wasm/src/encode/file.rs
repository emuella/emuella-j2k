//! How JavaScript describes the JP2 or JPH file round a codestream.

use emuella_j2k::{
    ColorCodePoints, FileChannelAssociation, FileChannelDefinition, FileChannelKind,
    FileChannelSource, FileColor, FileFormat, FileImageHeader, FileMetadata, FilePalette,
    FileWriteOptions, ResolutionInfo, SampleFormat,
};
use wasm_bindgen::prelude::*;

use crate::errors::{allocation_failed, invalid};
use crate::fields::{Fields, choose, list, narrow, narrow_signed};
use crate::options::MAX_COMPONENTS;
use crate::values::{bytes, format, resolution, text, uuid};

/// The most entries of any list here. The facade bounds each list itself.
const MAX_ENTRIES: u32 = 65_536;

pub(super) enum Color {
    Named(FileColor<'static>),
    Restricted(Vec<u8>),
    Any(Vec<u8>),
}

impl Color {
    pub(super) fn read(fields: &Fields) -> Result<Self, JsValue> {
        let color = fields.get_required("color")?;
        let path = fields.path("color");
        if color.is_string() {
            return choose(
                &path,
                &color,
                &[
                    ("grayscale", FileColor::Grayscale),
                    ("srgb", FileColor::Srgb),
                    ("sycc", FileColor::Sycc),
                    ("unspecified", FileColor::Unspecified),
                ],
            )
            .map(Self::Named);
        }
        let points = ["primaries", "transfer", "matrix", "fullRange"];
        let kind = Fields::read_required(&path, &color, &[&["kind", "profile"], &points])?;
        let profile = |make: fn(Vec<u8>) -> Self| {
            let color = Fields::read_required(&path, &color, &[&["kind", "profile"]])?;
            bytes(&color, "profile").map(make)
        };
        match kind.required_choice(
            "kind",
            &[("restricted_icc", 0), ("any_icc", 1), ("parameterized", 2)],
        )? {
            0 => profile(Self::Restricted),
            1 => profile(Self::Any),
            _ => {
                let color = Fields::read_required(&path, &color, &[&["kind"], &points])?;
                Ok(Self::Named(FileColor::CodePoints(ColorCodePoints::new(
                    color.required("primaries")?,
                    color.required("transfer")?,
                    color.required("matrix")?,
                    color.flag("fullRange")?,
                ))))
            }
        }
    }

    pub(super) fn describe(&self) -> FileColor<'_> {
        match self {
            Self::Named(color) => *color,
            Self::Restricted(profile) => FileColor::RestrictedIccProfile(profile),
            Self::Any(profile) => FileColor::AnyIccProfile(profile),
        }
    }
}

pub(super) struct Palette {
    columns: Vec<SampleFormat>,
    values: Vec<i64>,
    mapping: Vec<FileChannelSource>,
}

impl Palette {
    /// The `palette` of a file or of a track.
    pub(super) fn of(fields: &Fields) -> Result<Option<Self>, JsValue> {
        fields
            .object("palette", &["columns", "entries", "mapping"])?
            .map(|palette| Self::read(&palette))
            .transpose()
    }

    pub(super) fn describe(&self) -> FilePalette<'_> {
        FilePalette::new(&self.columns, &self.values, &self.mapping)
    }

    fn read(fields: &Fields) -> Result<Self, JsValue> {
        let columns = formats(fields, "columns")?;
        let mut values = Vec::new();
        let entries = fields.get_required("entries")?;
        list(
            &fields.path("entries"),
            &entries,
            MAX_ENTRIES,
            |path, entry| {
                let entry: Vec<i64> = list(path, entry, columns.len() as u32, |path, value| {
                    narrow_signed(path, value)
                })?;
                if entry.len() != columns.len() {
                    return Err(invalid(&format!(
                        "{path} must have one value for each column"
                    )));
                }
                if values.try_reserve(entry.len()).is_err() {
                    return Err(allocation_failed(
                        "the module has no memory for the palette",
                    ));
                }
                values.extend(entry);
                Ok(())
            },
        )?;
        let mapping = fields.get_required("mapping")?;
        let mapping = list(
            &fields.path("mapping"),
            &mapping,
            MAX_ENTRIES,
            |path, source| {
                let source =
                    Fields::read_required(&path.to_string(), source, &[&["component", "column"]])?;
                let component = source.required("component")?;
                Ok(match source.integer("column")? {
                    None => FileChannelSource::Component(component),
                    Some(column) => FileChannelSource::Palette { component, column },
                })
            },
        )?;
        Ok(Self {
            columns,
            values,
            mapping,
        })
    }
}

/// Precisions and signs, of which the facade ignores the byte order.
fn formats(fields: &Fields, name: &str) -> Result<Vec<SampleFormat>, JsValue> {
    let value = fields.get_required(name)?;
    list(&fields.path(name), &value, MAX_COMPONENTS, |path, value| {
        let (bits_per_sample, signed) = format(path, value)?;
        Ok(SampleFormat {
            bits_per_sample,
            signed,
            byte_order: None,
        })
    })
}

enum Metadata {
    Xml(Vec<u8>),
    Uuid([u8; 16], Vec<u8>),
    UuidInfo(Vec<[u8; 16]>, String),
    IntellectualProperty(Vec<u8>),
}

impl Metadata {
    fn read(path: &str, value: &JsValue) -> Result<Self, JsValue> {
        let kind = Fields::read_required(
            path,
            value,
            &[&["kind", "document", "id", "data", "ids", "url"]],
        )?
        .required_choice(
            "kind",
            &[
                ("xml", 0),
                ("uuid", 1),
                ("uuid_info", 2),
                ("intellectual_property", 3),
            ],
        )?;
        // Read again with the names of its kind alone.
        let of = |names: &[&str]| Fields::read_required(path, value, &[&["kind"], names]);
        Ok(match kind {
            0 => Self::Xml(bytes(&of(&["document"])?, "document")?),
            1 => {
                let fields = of(&["id", "data"])?;
                let id = uuid(&fields.path("id"), &fields.get_required("id")?)?;
                Self::Uuid(id, bytes(&fields, "data")?)
            }
            2 => {
                let fields = of(&["ids", "url"])?;
                let ids = fields.get_required("ids")?;
                let ids = list(&fields.path("ids"), &ids, MAX_ENTRIES, |path, id| {
                    uuid(&path.to_string(), id)
                })?;
                Self::UuidInfo(ids, text(&fields, "url")?)
            }
            _ => Self::IntellectualProperty(bytes(&of(&["data"])?, "data")?),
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

fn channel(path: &str, value: &JsValue) -> Result<FileChannelDefinition, JsValue> {
    let fields = Fields::read_required(path, value, &[&["channel", "kind", "association"]])?;
    let kind = fields.required_choice(
        "kind",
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
    let association = match fields.get("association")? {
        None => FileChannelAssociation::None,
        Some(value) if value.is_string() => choose(
            fields.path("association"),
            &value,
            &[("image", FileChannelAssociation::Image)],
        )?,
        Some(value) => FileChannelAssociation::Color(narrow(fields.path("association"), &value)?),
    };
    Ok(FileChannelDefinition::new(
        fields.required("channel")?,
        kind,
        association,
    ))
}

/// The `channels` of a file or of a track.
pub(super) fn channels(fields: &Fields) -> Result<Vec<FileChannelDefinition>, JsValue> {
    let channels = fields.list("channels", MAX_ENTRIES, |path, value| {
        channel(&path.to_string(), value)
    })?;
    Ok(channels.unwrap_or_default())
}

/// The two resolutions of a file or of a track.
pub(super) fn resolutions(fields: &Fields) -> Result<Option<ResolutionInfo>, JsValue> {
    let capture = resolution(fields, "captureResolution")?;
    let display = resolution(fields, "displayResolution")?;
    Ok((capture.is_some() || display.is_some()).then(|| ResolutionInfo::new(capture, display)))
}

struct Header {
    width: u32,
    height: u32,
    components: Vec<SampleFormat>,
}

/// What to write round a codestream: the format, colour and other boxes of a
/// JP2 or JPH file.
pub(super) struct File {
    format: FileFormat,
    color: Color,
    palette: Option<Palette>,
    channels: Vec<FileChannelDefinition>,
    resolution: Option<ResolutionInfo>,
    metadata: Vec<Metadata>,
    header: Option<Header>,
}

impl File {
    pub(super) fn read(file: &JsValue) -> Result<Self, JsValue> {
        let fields = Fields::read_required(
            "file",
            file,
            &[&[
                "format",
                "color",
                "palette",
                "channels",
                "captureResolution",
                "displayResolution",
                "metadata",
                "header",
            ]],
        )?;
        Ok(Self {
            format: fields.choice(
                "format",
                &[("jp2", FileFormat::Jp2), ("jph", FileFormat::Jph)],
                FileFormat::Jp2,
            )?,
            color: Color::read(&fields)?,
            palette: Palette::of(&fields)?,
            channels: channels(&fields)?,
            resolution: resolutions(&fields)?,
            metadata: fields
                .list("metadata", MAX_ENTRIES, |path, value| {
                    Metadata::read(&path.to_string(), value)
                })?
                .unwrap_or_default(),
            header: fields
                .object("header", &["width", "height", "components"])?
                .map(|header| {
                    Ok::<_, JsValue>(Header {
                        width: header.required("width")?,
                        height: header.required("height")?,
                        components: formats(&header, "components")?,
                    })
                })
                .transpose()?,
        })
    }

    /// Call `write` with the facade's description of the file.
    pub(super) fn describe<T>(&self, write: impl FnOnce(&FileWriteOptions<'_>) -> T) -> T {
        let metadata: Vec<_> = self.metadata.iter().map(Metadata::describe).collect();
        let mut options = FileWriteOptions::new(self.format, self.color.describe())
            .with_channels(&self.channels)
            .with_metadata(&metadata);
        if let Some(palette) = &self.palette {
            options = options.with_palette(palette.describe());
        }
        if let Some(resolution) = self.resolution {
            options = options.with_resolution(resolution);
        }
        if let Some(header) = &self.header {
            options = options.with_header(FileImageHeader::new(
                header.width,
                header.height,
                &header.components,
            ));
        }
        write(&options)
    }
}
