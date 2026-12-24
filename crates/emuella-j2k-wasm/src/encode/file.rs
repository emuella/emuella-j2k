//! How JavaScript describes the JP2 or JPH file round a codestream.

use emuella_j2k::{
    FileChannelAssociation, FileChannelDefinition, FileChannelKind, FileChannelSource, FileColor,
    FileFormat, FileImageHeader, FileMetadata, FilePalette, FileWriteOptions, GridResolution,
    ResolutionInfo, SampleFormat,
};
use js_sys::JsString;
use wasm_bindgen::prelude::*;

use crate::errors::{allocation_failed, invalid};
use crate::fields::{Fields, choose, list, narrow, narrow_signed, reserve};
use crate::input;
use crate::options::MAX_COMPONENTS;

/// The most entries of any list here. The facade bounds each list itself.
const MAX_ENTRIES: u32 = 65_536;

enum Color {
    Enumerated(FileColor<'static>),
    Restricted(Vec<u8>),
    Any(Vec<u8>),
}

impl Color {
    fn read(fields: &Fields) -> Result<Self, JsValue> {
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
            .map(Self::Enumerated);
        }
        let color = Fields::read_required(&path, &color, &[&["kind", "profile"]])?;
        let restricted =
            color.required_choice("kind", &[("restricted_icc", true), ("any_icc", false)])?;
        let profile = bytes(&color, "profile")?;
        Ok(if restricted {
            Self::Restricted(profile)
        } else {
            Self::Any(profile)
        })
    }

    fn describe(&self) -> FileColor<'_> {
        match self {
            Self::Enumerated(color) => *color,
            Self::Restricted(profile) => FileColor::RestrictedIccProfile(profile),
            Self::Any(profile) => FileColor::AnyIccProfile(profile),
        }
    }
}

fn bytes(fields: &Fields, name: &str) -> Result<Vec<u8>, JsValue> {
    input::copy(&fields.path(name), &fields.get_required(name)?)
}

struct Palette {
    columns: Vec<SampleFormat>,
    values: Vec<i64>,
    mapping: Vec<FileChannelSource>,
}

impl Palette {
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
    list(
        &fields.path(name),
        &value,
        MAX_COMPONENTS,
        |path, format| {
            let format =
                Fields::read_required(&path.to_string(), format, &[&["precision", "signed"]])?;
            Ok(SampleFormat {
                bits_per_sample: format.required("precision")?,
                signed: format.flag("signed")?,
                byte_order: None,
            })
        },
    )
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

fn uuid(path: &str, value: &JsValue) -> Result<[u8; 16], JsValue> {
    input::copy(path, value)?
        .as_slice()
        .try_into()
        .map_err(|_| invalid(&format!("{path} must have 16 bytes")))
}

/// A string as UTF-8, whose storage may be refused.
fn text(fields: &Fields, name: &str) -> Result<String, JsValue> {
    let value = fields.get_required(name)?;
    let path = fields.path(name);
    if !value.is_string() {
        return Err(invalid(&format!("{path} must be a string")));
    }
    let value = value.unchecked_ref::<JsString>();
    let mut units = Vec::new();
    reserve(&mut units, value.length() as usize)?;
    units.extend((0..value.length()).map(|index| value.char_code_at(index) as u16));
    let mut text = String::new();
    // A UTF-16 code unit takes at most three bytes of UTF-8.
    text.try_reserve_exact(units.len().saturating_mul(3))
        .map_err(|_| allocation_failed("the module has no memory for a copy of the options"))?;
    for character in char::decode_utf16(units) {
        text.push(character.map_err(|_| invalid(&format!("{path} has half of a surrogate pair")))?);
    }
    Ok(text)
}

/// Read a grid resolution, as `Decoder.info` gives it.
fn resolution(fields: &Fields, name: &str) -> Result<Option<GridResolution>, JsValue> {
    let Some(grid) = fields.object(
        name,
        &[
            "verticalNumerator",
            "verticalDenominator",
            "verticalExponent",
            "horizontalNumerator",
            "horizontalDenominator",
            "horizontalExponent",
        ],
    )?
    else {
        return Ok(None);
    };
    let exponent = |name: &str| narrow_signed(grid.path(name), &grid.get_required(name)?);
    Ok(Some(GridResolution::new(
        (
            grid.required("verticalNumerator")?,
            grid.required("verticalDenominator")?,
            exponent("verticalExponent")?,
        ),
        (
            grid.required("horizontalNumerator")?,
            grid.required("horizontalDenominator")?,
            exponent("horizontalExponent")?,
        ),
    )))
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
        let capture = resolution(&fields, "captureResolution")?;
        let display = resolution(&fields, "displayResolution")?;
        Ok(Self {
            format: fields.choice(
                "format",
                &[("jp2", FileFormat::Jp2), ("jph", FileFormat::Jph)],
                FileFormat::Jp2,
            )?,
            color: Color::read(&fields)?,
            palette: fields
                .object("palette", &["columns", "entries", "mapping"])?
                .map(|palette| Palette::read(&palette))
                .transpose()?,
            channels: fields
                .list("channels", MAX_ENTRIES, |path, value| {
                    channel(&path.to_string(), value)
                })?
                .unwrap_or_default(),
            resolution: (capture.is_some() || display.is_some())
                .then(|| ResolutionInfo::new(capture, display)),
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
            options = options.with_palette(FilePalette::new(
                &palette.columns,
                &palette.values,
                &palette.mapping,
            ));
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
