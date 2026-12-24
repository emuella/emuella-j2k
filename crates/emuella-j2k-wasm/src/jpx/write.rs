//! How JavaScript describes the JPX file to write. The properties are those of
//! the facade's `JpxContents`, in camel case, and what they hold has the form
//! in which `JpxFile` gives it.

use std::fmt::Display;

use emuella_j2k::{
    JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestreamGroup,
    JpxCodestreamHeader, JpxCodestreamItem, JpxCodestreamSource, JpxColorMethod,
    JpxColorSpecification, JpxComposition, JpxContents, JpxCrop, JpxEntity, JpxGridResolution,
    JpxImageHeader, JpxInstruction, JpxInstructionSet, JpxLayerExtension, JpxLayerHeader,
    JpxMetadata, JpxMetadataBox, JpxMetadataPlace, JpxOpacity, JpxPalette, JpxPixelFormat,
    JpxRegisteredCodestream, JpxRegistration, JpxResolution, JpxRotation, JpxSampleFormat,
    JpxVendorFeature, write_jpx as write,
};
use js_sys::JsString;
use wasm_bindgen::prelude::*;

use crate::errors::{codec, invalid};
use crate::fields::{Fields, is_list, list, narrow, narrow_signed};
use crate::values::{bytes, format, resolution, text, uuid};
use crate::{guard, output};

/// The most entries of a list. The facade has the bounds of each, and there may
/// be no memory for that many.
const MOST: u32 = u32::MAX;
/// How deep the facade lets groups of codestreams be in one another.
const MAX_GROUP_DEPTH: usize = 32;

const HEADER_NAMES: [&str; 4] = [
    "imageHeader",
    "componentFormats",
    "palette",
    "componentMapping",
];
const LAYER_NAMES: [&str; 6] = [
    "colorSpecifications",
    "channelDefinitions",
    "opacity",
    "registration",
    "resolution",
    "pixelFormats",
];

/// Write a JPX file of codestreams, which it has as they are.
///
/// The headers of the codestreams and the reader requirements are made from the
/// contents, and the file is read back before it is given. `JpxFile` then finds
/// no departures in it.
#[wasm_bindgen(js_name = writeJpx, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
pub fn write_jpx(
    #[wasm_bindgen(unchecked_param_type = "JpxContents")] contents: JsValue,
) -> Result<JsValue, JsValue> {
    guard::check()?;
    let contents = read(&contents)?;
    guard::run(|| output::bytes(&write(&contents).map_err(codec)?))
}

fn read(contents: &JsValue) -> Result<JpxContents<'static>, JsValue> {
    let fields = Fields::read_required(
        "contents",
        contents,
        &[&[
            "codestreams",
            "codestreamGroups",
            "pieceOrder",
            "defaultCodestreamHeader",
            "defaultLayerHeader",
            "codestreamHeaders",
            "layerHeaders",
            "composition",
            "extensions",
            "metadata",
            "statedFeatures",
            "vendorFeatures",
            "baseline",
        ]],
    )?;
    let mut contents = JpxContents::default();
    contents.codestreams = all(&fields, "codestreams", source)?;
    contents.codestream_groups = some(&fields, "codestreamGroups", |path, value| {
        group(path, value, 0)
    })?;
    contents.piece_order = some(&fields, "pieceOrder", |path, value| {
        let piece = Fields::read_required(&path.to_string(), value, &[&["codestream", "piece"]])?;
        Ok((piece.required("codestream")?, piece.required("piece")?))
    })?;
    if let Some(header) = fields.object("defaultCodestreamHeader", &HEADER_NAMES)? {
        contents.default_codestream_header = codestream_header(&header)?;
    }
    let name = "defaultLayerHeader";
    contents.default_layer_header = layer_header(&Fields::read_required(
        &fields.path(name),
        &fields.get_required(name)?,
        &[&LAYER_NAMES],
    )?)?;
    contents.codestream_headers = some(&fields, "codestreamHeaders", codestream_header_at)?;
    contents.layer_headers = some(&fields, "layerHeaders", layer_header_at)?;
    contents.composition = fields
        .object(
            "composition",
            &["width", "height", "repeats", "instructionSets"],
        )?
        .map(|one| composition(&one))
        .transpose()?;
    contents.extensions = some(&fields, "extensions", extension)?;
    contents.metadata = some(&fields, "metadata", metadata)?;
    contents.stated_features = some(&fields, "statedFeatures", |path, value| narrow(path, value))?;
    contents.vendor_features = some(&fields, "vendorFeatures", |path, value| {
        let feature = Fields::read_required(&path.to_string(), value, &[&["id", "display"]])?;
        Ok(JpxVendorFeature::new(
            id(&feature)?,
            feature.flag("display")?,
        ))
    })?;
    contents.baseline = fields.flag("baseline")?;
    Ok(contents)
}

/// The items of a list that may be absent, which is then empty.
fn some<T>(
    fields: &Fields,
    name: &str,
    read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
) -> Result<Vec<T>, JsValue> {
    Ok(fields.list(name, MOST, read)?.unwrap_or_default())
}

/// The items of a list that must be there.
fn all<T>(
    fields: &Fields,
    name: &str,
    read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
) -> Result<Vec<T>, JsValue> {
    list(&fields.path(name), &fields.get_required(name)?, MOST, read)
}

fn required_pair<T: TryFrom<u64>>(
    fields: &Fields,
    name: &str,
    names: [&str; 2],
) -> Result<(T, T), JsValue> {
    fields
        .pair(name, names)?
        .ok_or_else(|| invalid(&format!("{} is missing", fields.path(name))))
}

fn id(fields: &Fields) -> Result<[u8; 16], JsValue> {
    uuid(&fields.path("id"), &fields.get_required("id")?)
}

fn source(path: &dyn Display, value: &JsValue) -> Result<JpxCodestreamSource<'static>, JsValue> {
    let fields = Fields::read_required(&path.to_string(), value, &[&["data", "pieces"]])?;
    let source = JpxCodestreamSource::new(bytes(&fields, "data")?);
    Ok(
        match fields.list("pieces", MOST, |path, value| narrow(path, value))? {
            Some(pieces) => source.with_pieces(pieces),
            None => source,
        },
    )
}

/// An array of codestreams and of further groups. The depth is bounded here,
/// since an array can also hold itself.
fn group(
    path: &dyn Display,
    value: &JsValue,
    depth: usize,
) -> Result<JpxCodestreamGroup<'static>, JsValue> {
    if depth >= MAX_GROUP_DEPTH {
        return Err(invalid(&format!(
            "codestreamGroups must be at most {MAX_GROUP_DEPTH} groups in one another"
        )));
    }
    let items = list(path, value, MOST, |path, item| {
        Ok(if is_list(item)? {
            JpxCodestreamItem::Group(group(path, item, depth + 1)?)
        } else {
            JpxCodestreamItem::Codestream(source(path, item)?)
        })
    })?;
    Ok(JpxCodestreamGroup::new(items))
}

fn codestream_header_at(
    path: &dyn Display,
    value: &JsValue,
) -> Result<JpxCodestreamHeader<'static>, JsValue> {
    codestream_header(&Fields::read_required(
        &path.to_string(),
        value,
        &[&HEADER_NAMES],
    )?)
}

fn sample_format(path: &dyn Display, value: &JsValue) -> Result<JpxSampleFormat, JsValue> {
    let (precision, signed) = format(path, value)?;
    Ok(JpxSampleFormat::new(precision, signed))
}

fn codestream_header(fields: &Fields) -> Result<JpxCodestreamHeader<'static>, JsValue> {
    let mut header = JpxCodestreamHeader::default();
    header.image = fields
        .object(
            "imageHeader",
            &[
                "width",
                "height",
                "components",
                "sampleFormat",
                "compressionType",
                "unknownColorSpace",
                "intellectualProperty",
            ],
        )?
        .map(|image| image_header(&image))
        .transpose()?;
    header.component_formats = fields.list("componentFormats", MOST, sample_format)?;
    header.palette = fields
        .object("palette", &["entries", "columns", "values"])?
        .map(|palette| {
            Ok::<_, JsValue>(JpxPalette::new(
                palette.required("entries")?,
                all(&palette, "columns", sample_format)?,
                bytes(&palette, "values")?,
            ))
        })
        .transpose()?;
    header.component_mapping = fields.list("componentMapping", MOST, |path, value| {
        let source = Fields::read_required(&path.to_string(), value, &[&["component", "column"]])?;
        let component = source.required("component")?;
        Ok(match source.integer("column")? {
            None => JpxChannelSource::Component(component),
            Some(column) => JpxChannelSource::Palette { component, column },
        })
    })?;
    Ok(header)
}

fn image_header(fields: &Fields) -> Result<JpxImageHeader, JsValue> {
    let format = fields
        .get("sampleFormat")?
        .map(|value| sample_format(&fields.path("sampleFormat"), &value))
        .transpose()?;
    let mut header = JpxImageHeader::new(
        fields.required("width")?,
        fields.required("height")?,
        fields.required("components")?,
        format,
    )
    .with_unknown_color_space(fields.flag("unknownColorSpace")?)
    .with_intellectual_property(fields.flag("intellectualProperty")?);
    if let Some(compression) = fields.integer("compressionType")? {
        header.compression_type = compression;
    }
    Ok(header)
}

fn layer_header_at(
    path: &dyn Display,
    value: &JsValue,
) -> Result<JpxLayerHeader<'static>, JsValue> {
    layer_header(&Fields::read_required(
        &path.to_string(),
        value,
        &[&LAYER_NAMES],
    )?)
}

fn layer_header(fields: &Fields) -> Result<JpxLayerHeader<'static>, JsValue> {
    let mut header = JpxLayerHeader::default();
    header.color_specifications = fields.list("colorSpecifications", MOST, |path, value| {
        color(&path.to_string(), value)
    })?;
    header.channel_definitions = fields.list("channelDefinitions", MOST, |path, value| {
        let one = Fields::read_required(
            &path.to_string(),
            value,
            &[&["channel", "kind", "association"]],
        )?;
        Ok(JpxChannelDefinition::new(
            one.required("channel")?,
            one.required("kind")?,
            one.required("association")?,
        ))
    })?;
    header.opacity = fields
        .get("opacity")?
        .map(|value| opacity(&fields.path("opacity"), &value))
        .transpose()?;
    header.registration = fields
        .object("registration", &["grid", "codestreams"])?
        .map(|one| registration(&one))
        .transpose()?;
    header.resolution = fields
        .object("resolution", &["capture", "defaultDisplay"])?
        .map(|one| {
            Ok::<_, JsValue>(JpxResolution {
                capture: grid(&one, "capture")?,
                default_display: grid(&one, "defaultDisplay")?,
            })
        })
        .transpose()?;
    header.pixel_formats = fields.list("pixelFormats", MOST, pixel_format)?;
    Ok(header)
}

fn color(path: &str, value: &JsValue) -> Result<JpxColorSpecification<'static>, JsValue> {
    const COMMON: [&str; 3] = ["method", "precedence", "approximation"];
    let of = |names: &[&str]| Fields::read_required(path, value, &[&COMMON, names]);
    let every = [
        "space",
        "parameters",
        "profile",
        "id",
        "primaries",
        "transfer",
        "matrix",
        "fullRange",
    ];
    // Which method it is, and then with the names of that alone.
    let fields = of(&every)?;
    let method = match fields.required_choice(
        "method",
        &[
            ("enumerated", 0),
            ("restricted_icc", 1),
            ("any_icc", 2),
            ("vendor", 3),
            ("parameterized", 4),
        ],
    )? {
        0 => {
            let fields = of(&["space", "parameters"])?;
            let parameters = match fields.get("parameters")? {
                Some(_) => bytes(&fields, "parameters")?,
                None => Vec::new(),
            };
            JpxColorMethod::Enumerated {
                space: fields.required("space")?,
                parameters: parameters.into(),
            }
        }
        kind @ (1 | 2) => {
            let profile = bytes(&of(&["profile"])?, "profile")?.into();
            if kind == 1 {
                JpxColorMethod::RestrictedIcc(profile)
            } else {
                JpxColorMethod::AnyIcc(profile)
            }
        }
        3 => {
            let fields = of(&["id", "parameters"])?;
            JpxColorMethod::Vendor {
                id: id(&fields)?,
                parameters: bytes(&fields, "parameters")?.into(),
            }
        }
        _ => {
            let fields = of(&["primaries", "transfer", "matrix", "fullRange"])?;
            JpxColorMethod::Parameterized {
                primaries: fields.required("primaries")?,
                transfer: fields.required("transfer")?,
                matrix: fields.required("matrix")?,
                full_range: fields.flag("fullRange")?,
            }
        }
    };
    let mut color = JpxColorSpecification::new(method);
    if let Some(precedence) = fields.get("precedence")? {
        color = color.with_precedence(narrow_signed(fields.path("precedence"), &precedence)?);
    }
    if let Some(approximation) = fields.integer("approximation")? {
        color = color.with_approximation(approximation);
    }
    Ok(color)
}

fn opacity(path: &str, value: &JsValue) -> Result<JpxOpacity<'static>, JsValue> {
    let of = |names: &[&str]| Fields::read_required(path, value, &[&["kind"], names]);
    let chroma_key = ["channels", "values"];
    let kind = of(&chroma_key)?.required_choice(
        "kind",
        &[
            ("last_channel", Some(JpxOpacity::LastChannel)),
            (
                "premultiplied_last_channel",
                Some(JpxOpacity::PremultipliedLastChannel),
            ),
            ("chroma_key", None),
        ],
    )?;
    if let Some(last) = kind {
        of(&[])?;
        return Ok(last);
    }
    let fields = of(&chroma_key)?;
    Ok(JpxOpacity::ChromaKey {
        channels: fields.required("channels")?,
        values: bytes(&fields, "values")?.into(),
    })
}

fn registration(fields: &Fields) -> Result<JpxRegistration, JsValue> {
    const POINT: [&str; 2] = ["x", "y"];
    let grid = required_pair(fields, "grid", POINT)?;
    let codestreams = all(fields, "codestreams", |path, value| {
        let one = Fields::read_required(
            &path.to_string(),
            value,
            &[&["codestream", "resolution", "offset"]],
        )?;
        Ok(JpxRegisteredCodestream::new(
            one.required("codestream")?,
            required_pair(&one, "resolution", POINT)?,
            required_pair(&one, "offset", POINT)?,
        ))
    })?;
    Ok(JpxRegistration::new(grid, codestreams))
}

fn grid(fields: &Fields, name: &str) -> Result<Option<JpxGridResolution>, JsValue> {
    Ok(resolution(fields, name)?.map(|grid| JpxGridResolution {
        vertical_numerator: grid.vertical_numerator,
        vertical_denominator: grid.vertical_denominator,
        horizontal_numerator: grid.horizontal_numerator,
        horizontal_denominator: grid.horizontal_denominator,
        vertical_exponent: grid.vertical_exponent,
        horizontal_exponent: grid.horizontal_exponent,
    }))
}

fn pixel_format(path: &dyn Display, value: &JsValue) -> Result<JpxPixelFormat, JsValue> {
    let fields =
        Fields::read_required(&path.to_string(), value, &[&["channel", "format", "bits"]])?;
    let (format, has_bits) = fields.required_choice(
        "format",
        &[
            ("integer", (JpxChannelFormat::Integer, false)),
            ("mantissa", (JpxChannelFormat::Mantissa, false)),
            ("exponent", (JpxChannelFormat::Exponent, false)),
            (
                "fixed_point",
                (JpxChannelFormat::FixedPoint { fraction_bits: 0 }, true),
            ),
            (
                "floating_point",
                (JpxChannelFormat::FloatingPoint { mantissa_bits: 0 }, true),
            ),
        ],
    )?;
    if !has_bits && fields.get("bits")?.is_some() {
        return Err(invalid(&format!(
            "{} is of the formats 'fixed_point' and 'floating_point'",
            fields.path("bits")
        )));
    }
    let format = match format {
        JpxChannelFormat::FixedPoint { .. } => JpxChannelFormat::FixedPoint {
            fraction_bits: fields.required("bits")?,
        },
        JpxChannelFormat::FloatingPoint { .. } => JpxChannelFormat::FloatingPoint {
            mantissa_bits: fields.required("bits")?,
        },
        other => other,
    };
    Ok(JpxPixelFormat::new(fields.required("channel")?, format))
}

fn composition(fields: &Fields) -> Result<JpxComposition<'static>, JsValue> {
    let composition = JpxComposition::new(
        fields.required("width")?,
        fields.required("height")?,
        all(fields, "instructionSets", instruction_set)?,
    );
    let repeats = fields.integer_or_none("repeats", composition.repeats)?;
    Ok(composition.with_repeats(repeats))
}

fn instruction_set(
    path: &dyn Display,
    value: &JsValue,
) -> Result<JpxInstructionSet<'static>, JsValue> {
    let fields = Fields::read_required(
        &path.to_string(),
        value,
        &[&["instructions", "repeats", "tick"]],
    )?;
    let instructions = all(&fields, "instructions", instruction)?;
    let set = guard::run(|| Ok(JpxInstructionSet::new(&instructions)))?;
    let mut set = set.ok_or_else(|| {
        invalid(&format!(
            "{} must be one instruction or more, of which all or none have a size and all or \
             none a crop, neither of them empty, with life below 2^31 - 1, nextUse at most that \
             and at most 3 quarterTurns",
            fields.path("instructions")
        ))
    })?;
    if let Some(tick) = fields.integer("tick")? {
        set = set.with_tick(tick);
    }
    let repeats = fields.integer_or_none("repeats", set.repeats)?;
    Ok(set.with_repeats(repeats))
}

fn instruction(path: &dyn Display, value: &JsValue) -> Result<JpxInstruction, JsValue> {
    let fields = Fields::read_required(
        &path.to_string(),
        value,
        &[&[
            "offset",
            "size",
            "persist",
            "life",
            "nextUse",
            "crop",
            "quarterTurns",
            "flipped",
        ]],
    )?;
    let mut one = JpxInstruction::default();
    if let Some(offset) = fields.pair("offset", ["x", "y"])? {
        one = one.with_offset(offset);
    }
    if let Some(size) = fields.pair("size", ["width", "height"])? {
        one = one.with_size(size);
    }
    // It is the one flag that is set unless the caller says otherwise.
    if fields.get("persist")?.is_some() {
        one = one.with_persist(fields.flag("persist")?);
    }
    one = one.with_life(fields.integer_or_none("life", one.life)?);
    if let Some(next) = fields.integer("nextUse")? {
        one = one.with_next_use(next);
    }
    if let Some(crop) = fields.object("crop", &["x", "y", "width", "height"])? {
        one = one.with_crop(JpxCrop::new(
            crop.required("x")?,
            crop.required("y")?,
            crop.required("width")?,
            crop.required("height")?,
        ));
    }
    let turns = fields.integer("quarterTurns")?.unwrap_or(0);
    Ok(one.with_rotation(JpxRotation::new(turns, fields.flag("flipped")?)))
}

fn extension(path: &dyn Display, value: &JsValue) -> Result<JpxLayerExtension<'static>, JsValue> {
    let fields = Fields::read_required(
        &path.to_string(),
        value,
        &[&[
            "repetitions",
            "codestreamHeaders",
            "groups",
            "start",
            "frames",
        ]],
    )?;
    let groups = all(&fields, "groups", |path, value| {
        let group = Fields::read_required(
            &path.to_string(),
            value,
            &[&["layerHeaders", "instructionSets"]],
        )?;
        Ok((
            some(&group, "layerHeaders", layer_header_at)?,
            some(&group, "instructionSets", instruction_set)?,
        ))
    })?;
    let mut extension = JpxLayerExtension::new(
        fields.required("repetitions")?,
        some(&fields, "codestreamHeaders", codestream_header_at)?,
        groups,
    );
    if let Some(start) = fields.integer("start")? {
        extension.start = Some(start);
    }
    extension.frames = fields.integer("frames")?;
    Ok(extension)
}

fn metadata(path: &dyn Display, value: &JsValue) -> Result<JpxMetadataBox<'static>, JsValue> {
    const COMMON: [&str; 4] = ["place", "parent", "type", "kind"];
    let path = path.to_string();
    let of = |names: &[&str]| Fields::read_required(&path, value, &[&COMMON, names]);
    let fields = of(&["numbers", "text", "id", "data"])?;
    let (kind, usual) = fields.required_choice(
        "kind",
        &[
            ("association", (0, Some(*b"asoc"))),
            ("group", (1, Some(*b"grp "))),
            ("number_list", (2, Some(*b"nlst"))),
            ("label", (3, Some(*b"lbl "))),
            ("identified", (4, Some(*b"uuid"))),
            ("contents", (5, None)),
        ],
    )?;
    let contents = match kind {
        0 | 1 => {
            of(&[])?;
            if kind == 0 {
                JpxMetadata::Association
            } else {
                JpxMetadata::Group
            }
        }
        2 => JpxMetadata::NumberList(all(&of(&["numbers"])?, "numbers", entity)?),
        3 => JpxMetadata::Label(text(&of(&["text"])?, "text")?),
        4 => {
            let fields = of(&["id", "data"])?;
            JpxMetadata::Identified {
                id: id(&fields)?,
                data: bytes(&fields, "data")?.into(),
            }
        }
        _ => JpxMetadata::Contents(bytes(&of(&["data"])?, "data")?.into()),
    };
    let box_type = match (fields.get("type")?, usual) {
        (None, Some(usual)) => usual,
        _ => code(&fields, "type")?,
    };
    let place = match fields.get("place")? {
        Some(value) => place(&fields.path("place"), &value)?,
        None => JpxMetadataPlace::File,
    };
    let one = JpxMetadataBox::new(place, box_type, contents);
    Ok(match fields.integer("parent")? {
        Some(parent) => one.with_parent(parent),
        None => one,
    })
}

/// The four bytes of a type, a character each.
fn code(fields: &Fields, name: &str) -> Result<[u8; 4], JsValue> {
    let value = fields.get_required(name)?;
    let refused = || {
        invalid(&format!(
            "{} must be a string of 4 characters below U+0100",
            fields.path(name)
        ))
    };
    if !value.is_string() {
        return Err(refused());
    }
    let value = value.unchecked_ref::<JsString>();
    if value.length() != 4 {
        return Err(refused());
    }
    let mut code = [0; 4];
    for (index, byte) in code.iter_mut().enumerate() {
        let unit = value.char_code_at(index as u32);
        if !(0.0..256.0).contains(&unit) {
            return Err(refused());
        }
        *byte = unit as u8;
    }
    Ok(code)
}

fn place(path: &str, value: &JsValue) -> Result<JpxMetadataPlace, JsValue> {
    let of = |names: &[&str]| Fields::read_required(path, value, &[&["in"], names]);
    let extended = ["extension", "header"];
    let fields = of(&["codestream", "layer", "extension", "header"])?;
    let kind = fields.required_choice(
        "in",
        &[
            ("file", 0),
            ("jp2_header", 1),
            ("codestream_header", 2),
            ("layer_header", 3),
            ("fragment_table", 4),
            ("multiple_codestreams", 5),
            ("layer_extension", 6),
            ("extension_codestream_header", 7),
            ("extension_layer_header", 8),
        ],
    )?;
    let one = |name: &str| of(&[name])?.required(name);
    Ok(match kind {
        2 => JpxMetadataPlace::CodestreamHeader(one("codestream")?),
        3 => JpxMetadataPlace::LayerHeader(one("layer")?),
        4 => JpxMetadataPlace::FragmentTable(one("codestream")?),
        6 => JpxMetadataPlace::LayerExtension(one("extension")?),
        7 | 8 => {
            let fields = of(&extended)?;
            let extension = fields.required("extension")?;
            let header = fields.required("header")?;
            if kind == 7 {
                JpxMetadataPlace::ExtensionCodestreamHeader { extension, header }
            } else {
                JpxMetadataPlace::ExtensionLayerHeader { extension, header }
            }
        }
        _ => {
            of(&[])?;
            match kind {
                0 => JpxMetadataPlace::File,
                1 => JpxMetadataPlace::Jp2Header,
                _ => JpxMetadataPlace::MultipleCodestreams,
            }
        }
    })
}

fn entity(path: &dyn Display, value: &JsValue) -> Result<JpxEntity, JsValue> {
    let path = path.to_string();
    let of = |names: &[&str]| Fields::read_required(&path, value, &[&["kind"], names]);
    let numbered = of(&["index"])?;
    match numbered.required_choice(
        "kind",
        &[("rendered_result", 0), ("codestream", 1), ("layer", 2)],
    )? {
        0 => of(&[]).map(|_| JpxEntity::RenderedResult),
        1 => numbered.required("index").map(JpxEntity::Codestream),
        _ => numbered.required("index").map(JpxEntity::Layer),
    }
}
