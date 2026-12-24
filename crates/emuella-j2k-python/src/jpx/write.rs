//! Writing JPX files from the dictionaries that reading gives.
//!
//! The facade writes, checks and refuses. This module owns the spelling of a
//! file's contents, and refuses only what the facade's types cannot hold: a
//! key or a name that means nothing, one that is missing, and a list that goes
//! on without end.

use std::cell::Cell;

use emuella_j2k_core::{
    GridResolution, JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestreamGroup,
    JpxCodestreamHeader, JpxCodestreamItem, JpxCodestreamSource, JpxColorMethod,
    JpxColorSpecification, JpxComposition, JpxContents as Contents, JpxCrop, JpxEntity,
    JpxGridResolution, JpxImageHeader, JpxInstruction, JpxInstructionSet, JpxLayerExtension,
    JpxLayerHeader, JpxMetadata, JpxMetadataBox, JpxMetadataPlace, JpxOpacity, JpxPalette,
    JpxPixelFormat, JpxRegisteredCodestream, JpxRegistration, JpxResolution, JpxRotation,
    JpxSampleFormat, JpxVendorFeature,
};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBytes, PyDict, PyList, PyTuple};

use crate::dict::copied;
use crate::encode::file::{resolution, uuid};
use crate::encode::parameters::choice;
use crate::general::{codec_error, invalid};

/// Most entries of all lists of a file to write, each counted as often as
/// something names it. A list of codestream groups may be in itself.
const MAX_ENTRIES: usize = 1 << 20;

/// How many groups of codestreams may be in each other, which is the facade's
/// rule. It is kept here too, as a list may be in itself.
const MAX_GROUPS: usize = 32;

/// `value` as a `T`, or a refusal that says what of `parameter` it is.
fn as_type<'py, T>(parameter: &str, what: &str, value: &Bound<'py, PyAny>) -> PyResult<T>
where
    T: for<'a> FromPyObject<'a, 'py>,
{
    value.extract::<T>().map_err(|error| {
        let error: PyErr = error.into();
        if error.is_instance_of::<PyTypeError>(value.py()) {
            let error = error.value(value.py());
            return PyTypeError::new_err(format!("`{parameter}`: {what}: {error}"));
        }
        error
    })
}

fn refused(parameter: &str, message: &str) -> PyErr {
    invalid(&format!("invalid parameter `{parameter}`: {message}"))
}

/// A dictionary of `parameter`, whose keys are all known.
struct Fields<'py> {
    parameter: &'static str,
    dict: Bound<'py, PyDict>,
}

impl<'py> Fields<'py> {
    fn new(
        parameter: &'static str,
        what: &str,
        value: &Bound<'py, PyAny>,
        known: &[&str],
    ) -> PyResult<Self> {
        let dict: Bound<'py, PyDict> = value.cast::<PyDict>().cloned().map_err(|_| {
            let kind = value.get_type();
            PyTypeError::new_err(format!(
                "`{parameter}`: {what} is a dictionary, and not {kind}"
            ))
        })?;
        for key in dict.keys() {
            let key: String = as_type(parameter, "a key", &key)?;
            if !known.contains(&key.as_str()) {
                return Err(refused(
                    parameter,
                    &format!("{what} has no '{key}', but {}", known.join(", ")),
                ));
            }
        }
        Ok(Self { parameter, dict })
    }

    /// The value of `key`, which may be `None`, where there is one.
    fn given(&self, key: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        self.dict.get_item(key)
    }

    /// The value of `key`, unless it is absent or `None`.
    fn any(&self, key: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        Ok(self.given(key)?.filter(|value| !value.is_none()))
    }

    fn get<T>(&self, key: &str) -> PyResult<Option<T>>
    where
        T: for<'a> FromPyObject<'a, 'py>,
    {
        let value = self.any(key)?;
        value
            .map(|value| as_type(self.parameter, key, &value))
            .transpose()
    }

    fn need<T>(&self, key: &str) -> PyResult<T>
    where
        T: for<'a> FromPyObject<'a, 'py>,
    {
        self.get(key)?
            .ok_or_else(|| refused(self.parameter, &format!("it needs '{key}'")))
    }

    /// The bytes of `key`, or none.
    fn bytes(&self, key: &str) -> PyResult<Vec<u8>> {
        let bytes = self.get::<PyBackedBytes>(key)?;
        Ok(bytes.map_or_else(Vec::new, |bytes| bytes.to_vec()))
    }
}

/// A sample format as reading gives it.
fn sample_format(parameter: &'static str, value: &Bound<'_, PyAny>) -> PyResult<JpxSampleFormat> {
    let fields = Fields::new(
        parameter,
        "a sample format",
        value,
        &["precision", "signed"],
    )?;
    let signed = fields.get("signed")?.unwrap_or(false);
    Ok(JpxSampleFormat::new(fields.need("precision")?, signed))
}

fn image_header(parameter: &'static str, value: &Bound<'_, PyAny>) -> PyResult<JpxImageHeader> {
    let fields = Fields::new(
        parameter,
        "an image header",
        value,
        &[
            "width",
            "height",
            "components",
            "sample_format",
            "compression_type",
            "unknown_color_space",
            "intellectual_property",
        ],
    )?;
    let format = fields.any("sample_format")?;
    let format = format
        .map(|one| sample_format(parameter, &one))
        .transpose()?;
    let mut image = JpxImageHeader::new(
        fields.need("width")?,
        fields.need("height")?,
        fields.need("components")?,
        format,
    )
    .with_unknown_color_space(fields.get("unknown_color_space")?.unwrap_or(false))
    .with_intellectual_property(fields.get("intellectual_property")?.unwrap_or(false));
    if let Some(compression_type) = fields.get("compression_type")? {
        image.compression_type = compression_type;
    }
    Ok(image)
}

#[derive(FromPyObject)]
enum SourceArgument {
    Component(u16),
    Palette(u16, u8),
}

fn color(
    parameter: &'static str,
    value: &Bound<'_, PyAny>,
) -> PyResult<JpxColorSpecification<'static>> {
    let known: &[&str] = &[
        "method",
        "precedence",
        "approximation",
        "space",
        "parameters",
        "profile",
        "id",
        "primaries",
        "transfer",
        "matrix",
        "full_range",
    ];
    let fields = Fields::new(parameter, "a colour", value, known)?;
    let method: String = fields.need("method")?;
    let own = choice::<&[&str]>(
        parameter,
        &method,
        &[
            ("enumerated", &["space", "parameters"]),
            ("restricted_icc", &["profile"]),
            ("any_icc", &["profile"]),
            ("vendor", &["id", "parameters"]),
            (
                "parameterized",
                &["primaries", "transfer", "matrix", "full_range"],
            ),
        ],
    )?;
    let stray = known[3..].iter().find(|key| {
        let given = fields.any(key).is_ok_and(|value| value.is_some());
        given && !own.contains(*key)
    });
    if let Some(key) = stray {
        return Err(refused(
            parameter,
            &format!("a colour of the method '{method}' has no '{key}'"),
        ));
    }
    let method = match method.as_str() {
        "enumerated" => JpxColorMethod::Enumerated {
            space: fields.need("space")?,
            parameters: fields.bytes("parameters")?.into(),
        },
        "restricted_icc" | "any_icc" => {
            let profile = fields.need::<PyBackedBytes>("profile")?.to_vec().into();
            match method.as_str() {
                "any_icc" => JpxColorMethod::AnyIcc(profile),
                _ => JpxColorMethod::RestrictedIcc(profile),
            }
        }
        "vendor" => JpxColorMethod::Vendor {
            id: uuid(parameter, &fields.need("id")?)?,
            parameters: fields.bytes("parameters")?.into(),
        },
        _ => JpxColorMethod::Parameterized {
            primaries: fields.need("primaries")?,
            transfer: fields.need("transfer")?,
            matrix: fields.need("matrix")?,
            full_range: fields.need("full_range")?,
        },
    };
    let mut color = JpxColorSpecification::new(method);
    if let Some(precedence) = fields.get("precedence")? {
        color = color.with_precedence(precedence);
    }
    if let Some(approximation) = fields.get("approximation")? {
        color = color.with_approximation(approximation);
    }
    Ok(color)
}

fn opacity(parameter: &'static str, value: &Bound<'_, PyAny>) -> PyResult<JpxOpacity<'static>> {
    let known = ["kind", "channels", "values"];
    let fields = Fields::new(parameter, "an opacity", value, &known)?;
    let kind: String = fields.need("kind")?;
    let keyed = choice(
        parameter,
        &kind,
        &[
            ("last_channel", false),
            ("premultiplied_last_channel", false),
            ("chroma_key", true),
        ],
    )?;
    if keyed {
        return Ok(JpxOpacity::ChromaKey {
            channels: fields.need("channels")?,
            values: fields.need::<PyBackedBytes>("values")?.to_vec().into(),
        });
    }
    if fields.any("channels")?.is_some() || fields.any("values")?.is_some() {
        return Err(refused(
            parameter,
            "only a chroma key has 'channels' and 'values'",
        ));
    }
    Ok(match kind.as_str() {
        "last_channel" => JpxOpacity::LastChannel,
        _ => JpxOpacity::PremultipliedLastChannel,
    })
}

fn pixel_format(parameter: &'static str, value: &Bound<'_, PyAny>) -> PyResult<JpxPixelFormat> {
    let known = ["channel", "format", "bits"];
    let fields = Fields::new(parameter, "a pixel format", value, &known)?;
    let name: String = fields.need("format")?;
    let format = choice(
        parameter,
        &name,
        &[
            ("integer", JpxChannelFormat::Integer),
            ("mantissa", JpxChannelFormat::Mantissa),
            ("exponent", JpxChannelFormat::Exponent),
            (
                "fixed_point",
                JpxChannelFormat::FixedPoint { fraction_bits: 0 },
            ),
            (
                "floating_point",
                JpxChannelFormat::FloatingPoint { mantissa_bits: 0 },
            ),
        ],
    )?;
    let format = match format {
        JpxChannelFormat::FixedPoint { .. } => JpxChannelFormat::FixedPoint {
            fraction_bits: fields.need("bits")?,
        },
        JpxChannelFormat::FloatingPoint { .. } => JpxChannelFormat::FloatingPoint {
            mantissa_bits: fields.need("bits")?,
        },
        _ if fields.any("bits")?.is_some() => {
            return Err(refused(
                parameter,
                "only a fixed-point or floating-point format has 'bits'",
            ));
        }
        format => format,
    };
    Ok(JpxPixelFormat::new(fields.need("channel")?, format))
}

fn grid(fields: &Fields<'_>, key: &str) -> PyResult<Option<JpxGridResolution>> {
    let grid = fields.get::<Bound<'_, PyDict>>(key)?;
    let grid: Option<GridResolution> = grid.as_ref().map(resolution).transpose()?;
    Ok(grid.map(|one| JpxGridResolution {
        vertical_numerator: one.vertical_numerator,
        vertical_denominator: one.vertical_denominator,
        horizontal_numerator: one.horizontal_numerator,
        horizontal_denominator: one.horizontal_denominator,
        vertical_exponent: one.vertical_exponent,
        horizontal_exponent: one.horizontal_exponent,
    }))
}

fn instruction(parameter: &'static str, value: &Bound<'_, PyAny>) -> PyResult<JpxInstruction> {
    let fields = Fields::new(
        parameter,
        "an instruction",
        value,
        &[
            "offset",
            "size",
            "persist",
            "life",
            "next_use",
            "crop",
            "quarter_turns",
            "flipped",
        ],
    )?;
    let mut one = JpxInstruction::default().with_rotation(JpxRotation::new(
        fields.get("quarter_turns")?.unwrap_or(0),
        fields.get("flipped")?.unwrap_or(false),
    ));
    if let Some(offset) = fields.get("offset")? {
        one = one.with_offset(offset);
    }
    if let Some(size) = fields.get("size")? {
        one = one.with_size(size);
    }
    if let Some(persist) = fields.get("persist")? {
        one = one.with_persist(persist);
    }
    // `None` waits for the user.
    if fields.given("life")?.is_some() {
        one = one.with_life(fields.get("life")?);
    }
    if let Some(next_use) = fields.get("next_use")? {
        one = one.with_next_use(next_use);
    }
    if let Some((x, y, width, height)) = fields.get("crop")? {
        one = one.with_crop(JpxCrop::new(x, y, width, height));
    }
    Ok(one)
}

/// The name that a tuple of `parameter` begins with, and what follows it.
fn named<'py>(
    parameter: &'static str,
    what: &str,
    value: &Bound<'py, PyAny>,
) -> PyResult<(String, Vec<Bound<'py, PyAny>>)> {
    let tuple: Bound<'py, PyTuple> = as_type(parameter, what, value)?;
    let mut items = tuple.iter();
    let name = items
        .next()
        .ok_or_else(|| refused(parameter, &format!("{what} begins with its name")))?;
    Ok((as_type(parameter, what, &name)?, items.collect()))
}

/// What follows the name of `what`, when there is as much as it has.
fn rest<'a, 'py, const N: usize>(
    parameter: &'static str,
    name: &str,
    values: &'a [Bound<'py, PyAny>],
) -> PyResult<&'a [Bound<'py, PyAny>; N]> {
    values.try_into().map_err(|_| {
        let message = format!("{N} values follow '{name}', and not {}", values.len());
        refused(parameter, &message)
    })
}

fn place(value: &Bound<'_, PyAny>) -> PyResult<JpxMetadataPlace> {
    const PARAMETER: &str = "metadata";
    let (name, numbers) = named(PARAMETER, "a place", value)?;
    let number = |value| as_type::<usize>(PARAMETER, "a place", value);
    let one = |to: fn(usize) -> JpxMetadataPlace| {
        let [index] = rest(PARAMETER, &name, &numbers)?;
        Ok::<_, PyErr>(to(number(index)?))
    };
    let two = || {
        let [extension, header] = rest(PARAMETER, &name, &numbers)?;
        Ok::<_, PyErr>((number(extension)?, number(header)?))
    };
    let none = |place| rest::<0>(PARAMETER, &name, &numbers).map(|_| place);
    match name.as_str() {
        "file" => none(JpxMetadataPlace::File),
        "jp2_header" => none(JpxMetadataPlace::Jp2Header),
        "codestream_header" => one(JpxMetadataPlace::CodestreamHeader),
        "layer_header" => one(JpxMetadataPlace::LayerHeader),
        "fragment_table" => one(JpxMetadataPlace::FragmentTable),
        "multiple_codestreams" => none(JpxMetadataPlace::MultipleCodestreams),
        "layer_extension" => one(JpxMetadataPlace::LayerExtension),
        "extension_codestream_header" => {
            two().map(
                |(extension, header)| JpxMetadataPlace::ExtensionCodestreamHeader {
                    extension,
                    header,
                },
            )
        }
        "extension_layer_header" => {
            two().map(
                |(extension, header)| JpxMetadataPlace::ExtensionLayerHeader { extension, header },
            )
        }
        _ => Err(refused(PARAMETER, &format!("there is no place '{name}'"))),
    }
}

fn entity(value: &Bound<'_, PyAny>) -> PyResult<JpxEntity> {
    const PARAMETER: &str = "metadata";
    let (name, numbers) = named(PARAMETER, "an entity", value)?;
    let number = || {
        let [number] = rest(PARAMETER, &name, &numbers)?;
        as_type::<u32>(PARAMETER, "an entity", number)
    };
    match name.as_str() {
        "rendered_result" => {
            rest::<0>(PARAMETER, &name, &numbers).map(|_| JpxEntity::RenderedResult)
        }
        "codestream" => number().map(JpxEntity::Codestream),
        "layer" => number().map(JpxEntity::Layer),
        _ => Err(refused(PARAMETER, &format!("there is no entity '{name}'"))),
    }
}

/// What a file has in place of what reading gives, and how many entries its
/// lists may still have.
struct Reader {
    entries_left: Cell<usize>,
}

impl Reader {
    /// Each of the items of a list or tuple, as `read` has it.
    fn list<'py, T>(
        &self,
        parameter: &'static str,
        what: &str,
        value: &Bound<'py, PyAny>,
        read: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
    ) -> PyResult<Vec<T>> {
        if !value.is_instance_of::<PyList>() && !value.is_instance_of::<PyTuple>() {
            let kind = value.get_type();
            return Err(PyTypeError::new_err(format!(
                "`{parameter}`: {what} is a list, and not {kind}"
            )));
        }
        let left = self.entries_left.get().checked_sub(value.len()?);
        self.entries_left.set(left.ok_or_else(|| {
            refused(
                parameter,
                &format!("the lists of a file have at most {MAX_ENTRIES} entries together"),
            )
        })?);
        value.try_iter()?.map(|item| read(&item?)).collect()
    }

    /// The list `key` of `fields`, unless it is absent or `None`.
    fn field<'py, T>(
        &self,
        fields: &Fields<'py>,
        key: &str,
        read: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
    ) -> PyResult<Option<Vec<T>>> {
        let value = fields.any(key)?;
        value
            .map(|value| self.list(fields.parameter, key, &value, read))
            .transpose()
    }

    /// The list that an argument is, or none.
    fn argument<'py, T>(
        &self,
        parameter: &'static str,
        value: Option<&Bound<'py, PyAny>>,
        read: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
    ) -> PyResult<Vec<T>> {
        value.map_or_else(
            || Ok(Vec::new()),
            |value| self.list(parameter, "it", value, read),
        )
    }

    fn codestream(&self, parameter: &'static str, value: &Bound<'_, PyAny>) -> PyResult<Source> {
        if !value.is_instance_of::<PyTuple>() {
            return Ok(Source {
                bytes: as_type(parameter, "a codestream", value)?,
                pieces: Vec::new(),
            });
        }
        let (bytes, pieces): (Bound<'_, PyAny>, Bound<'_, PyAny>) = as_type(
            parameter,
            "a codestream and the lengths of its pieces",
            value,
        )?;
        let length = |one: &Bound<'_, PyAny>| as_type(parameter, "a length", one);
        Ok(Source {
            bytes: as_type(parameter, "a codestream", &bytes)?,
            pieces: self.list(parameter, "the lengths of pieces", &pieces, length)?,
        })
    }

    /// A group of codestreams that `depth` others are round.
    fn codestream_group(&self, value: &Bound<'_, PyAny>, depth: usize) -> PyResult<Vec<Item>> {
        const PARAMETER: &str = "codestream_groups";
        if depth == MAX_GROUPS {
            let message = format!("groups are at most {MAX_GROUPS} deep");
            return Err(refused(PARAMETER, &message));
        }
        self.list(PARAMETER, "a group", value, |item| {
            Ok(if item.is_instance_of::<PyList>() {
                Item::Group(self.codestream_group(item, depth + 1)?)
            } else {
                Item::Codestream(self.codestream(PARAMETER, item)?)
            })
        })
    }

    /// What `JpxFile.codestream` gives, or a part of it.
    fn codestream_header(
        &self,
        parameter: &'static str,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<JpxCodestreamHeader<'static>> {
        let fields = Fields::new(
            parameter,
            "a codestream header",
            value,
            &[
                "image_header",
                "component_formats",
                "palette",
                "component_mapping",
                // Where it was in the file that it was read from.
                "offset",
                "length",
                "fragments",
            ],
        )?;
        let mut header = JpxCodestreamHeader::default();
        let image = fields.any("image_header")?;
        header.image = image
            .map(|image| image_header(parameter, &image))
            .transpose()?;
        let format = |one: &Bound<'_, PyAny>| sample_format(parameter, one);
        header.component_formats = self.field(&fields, "component_formats", format)?;
        // Reading repeats the one format of an image header for each component.
        let whole = header
            .image
            .as_ref()
            .and_then(|image| Some((image.sample_format?, usize::from(image.components))));
        if let (Some((format, count)), Some(formats)) = (whole, &header.component_formats)
            && formats.len() == count
            && formats.iter().all(|one| *one == format)
        {
            header.component_formats = None;
        }
        if let Some(palette) = fields.any("palette")? {
            let known = ["entries", "columns", "values"];
            let fields = Fields::new(parameter, "a palette", &palette, &known)?;
            let columns = self.field(&fields, "columns", format)?.unwrap_or_default();
            let values = fields.need::<PyBackedBytes>("values")?.to_vec();
            header.palette = Some(JpxPalette::new(fields.need("entries")?, columns, values));
        }
        header.component_mapping = self.field(&fields, "component_mapping", |one| {
            Ok(match as_type(parameter, "component_mapping", one)? {
                SourceArgument::Component(component) => JpxChannelSource::Component(component),
                SourceArgument::Palette(component, column) => {
                    JpxChannelSource::Palette { component, column }
                }
            })
        })?;
        Ok(header)
    }

    /// What `JpxFile.layer` gives, or a part of it.
    fn layer_header(
        &self,
        parameter: &'static str,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<JpxLayerHeader<'static>> {
        let fields = Fields::new(
            parameter,
            "a layer header",
            value,
            &[
                "color_specifications",
                "channel_definitions",
                "opacity",
                "registration",
                "resolution",
                "pixel_formats",
                // What the registration or the number of the layer says.
                "codestreams",
            ],
        )?;
        let mut header = JpxLayerHeader::default();
        header.color_specifications =
            self.field(&fields, "color_specifications", |one| color(parameter, one))?;
        header.channel_definitions = self.field(&fields, "channel_definitions", |one| {
            let known = ["channel", "kind", "association"];
            let fields = Fields::new(parameter, "a channel definition", one, &known)?;
            Ok(JpxChannelDefinition::new(
                fields.need("channel")?,
                fields.need("kind")?,
                fields.need("association")?,
            ))
        })?;
        let given = fields.any("opacity")?;
        header.opacity = given.map(|one| opacity(parameter, &one)).transpose()?;
        if let Some(registration) = fields.any("registration")? {
            let known = ["grid", "codestreams"];
            let fields = Fields::new(parameter, "a registration", &registration, &known)?;
            let codestreams = self.field(&fields, "codestreams", |one| {
                let known = ["codestream", "resolution", "offset"];
                let fields = Fields::new(parameter, "a registered codestream", one, &known)?;
                Ok(JpxRegisteredCodestream::new(
                    fields.need("codestream")?,
                    fields.need("resolution")?,
                    fields.need("offset")?,
                ))
            })?;
            header.registration = Some(JpxRegistration::new(
                fields.need("grid")?,
                codestreams.unwrap_or_default(),
            ));
        }
        if let Some(resolution) = fields.any("resolution")? {
            let known = ["capture", "default_display"];
            let fields = Fields::new(parameter, "a resolution", &resolution, &known)?;
            header.resolution = Some(JpxResolution {
                capture: grid(&fields, "capture")?,
                default_display: grid(&fields, "default_display")?,
            });
        }
        header.pixel_formats =
            self.field(&fields, "pixel_formats", |one| pixel_format(parameter, one))?;
        Ok(header)
    }

    /// The instruction sets of `fields`.
    fn instruction_sets(
        &self,
        fields: &Fields<'_>,
    ) -> PyResult<Option<Vec<JpxInstructionSet<'static>>>> {
        let parameter = fields.parameter;
        self.field(fields, "instruction_sets", |set| {
            let known = ["instructions", "repeats", "tick", "reserved"];
            let fields = Fields::new(parameter, "an instruction set", set, &known)?;
            if fields.any("reserved")?.is_some() {
                return Err(refused(
                    parameter,
                    "an instruction set that the standard reserves cannot be written",
                ));
            }
            let instructions = self
                .field(&fields, "instructions", |one| instruction(parameter, one))?
                .unwrap_or_default();
            let mut set = JpxInstructionSet::new(&instructions).ok_or_else(|| {
                refused(
                    parameter,
                    "an instruction set has an instruction at least; all or none have a size, \
                     and all or none a crop, none of them empty; a life is below 2^31 - 1 and a \
                     next use below 2^31; and there are at most 3 quarter turns",
                )
            })?;
            // `None` has no end.
            if fields.given("repeats")?.is_some() {
                set = set.with_repeats(fields.get("repeats")?);
            }
            if let Some(tick) = fields.get("tick")? {
                set = set.with_tick(tick);
            }
            Ok(set)
        })
    }

    fn composition(&self, value: &Bound<'_, PyAny>) -> PyResult<JpxComposition<'static>> {
        let known = ["width", "height", "repeats", "instruction_sets"];
        let fields = Fields::new("composition", "it", value, &known)?;
        let sets = self.instruction_sets(&fields)?.unwrap_or_default();
        let mut one = JpxComposition::new(fields.need("width")?, fields.need("height")?, sets);
        if fields.given("repeats")?.is_some() {
            one = one.with_repeats(fields.get("repeats")?);
        }
        Ok(one)
    }

    fn extension(&self, value: &Bound<'_, PyAny>) -> PyResult<JpxLayerExtension<'static>> {
        const PARAMETER: &str = "extensions";
        let known = [
            "repetitions",
            "codestream_headers",
            "groups",
            "frames",
            "start",
        ];
        let fields = Fields::new(PARAMETER, "a layer extension", value, &known)?;
        let headers = self.field(&fields, "codestream_headers", |one| {
            self.codestream_header(PARAMETER, one)
        })?;
        let groups = self.field(&fields, "groups", |group| {
            let known = ["layer_headers", "instruction_sets"];
            let fields = Fields::new(PARAMETER, "a group", group, &known)?;
            let layers = self.field(&fields, "layer_headers", |one| {
                self.layer_header(PARAMETER, one)
            })?;
            let sets = self.instruction_sets(&fields)?;
            Ok((layers.unwrap_or_default(), sets.unwrap_or_default()))
        })?;
        let extension = JpxLayerExtension::new(
            fields.need("repetitions")?,
            headers.unwrap_or_default(),
            groups.unwrap_or_default(),
        );
        let (start, frames) = (fields.get("start")?, fields.get("frames")?);
        if start.is_none() && frames.is_none() {
            return Ok(extension);
        }
        Ok(extension.with_timing(start.unwrap_or(0), frames))
    }

    fn metadata(&self, value: &Bound<'_, PyAny>) -> PyResult<JpxMetadataBox<'static>> {
        const PARAMETER: &str = "metadata";
        let known = ["place", "parent", "type", "box"];
        let fields = Fields::new(PARAMETER, "a metadata box", value, &known)?;
        let kind: PyBackedBytes = fields.need("type")?;
        let kind = <[u8; 4]>::try_from(&*kind)
            .map_err(|_| refused(PARAMETER, "a box type has 4 bytes"))?;
        let (name, values) = named(PARAMETER, "a box", &fields.need("box")?)?;
        let bytes = |value| {
            let bytes: PyBackedBytes = as_type(PARAMETER, &name, value)?;
            Ok::<_, PyErr>(bytes.to_vec().into())
        };
        let contents = match name.as_str() {
            "association" => {
                rest::<0>(PARAMETER, &name, &values).map(|_| JpxMetadata::Association)?
            }
            "group" => rest::<0>(PARAMETER, &name, &values).map(|_| JpxMetadata::Group)?,
            "number_list" => {
                let [entities] = rest(PARAMETER, &name, &values)?;
                JpxMetadata::NumberList(self.list(PARAMETER, &name, entities, entity)?)
            }
            "label" => {
                let [text] = rest(PARAMETER, &name, &values)?;
                JpxMetadata::Label(as_type::<String>(PARAMETER, &name, text)?)
            }
            "identified" => {
                let [id, data] = rest(PARAMETER, &name, &values)?;
                JpxMetadata::Identified {
                    id: uuid(PARAMETER, id)?,
                    data: bytes(data)?,
                }
            }
            "contents" => {
                let [data] = rest(PARAMETER, &name, &values)?;
                JpxMetadata::Contents(bytes(data)?)
            }
            _ => return Err(refused(PARAMETER, &format!("there is no box '{name}'"))),
        };
        let one = JpxMetadataBox::new(place(&fields.need("place")?)?, kind, contents);
        Ok(match fields.get("parent")? {
            Some(parent) => one.with_parent(parent),
            None => one,
        })
    }
}

/// A codestream, and the lengths of its pieces.
struct Source {
    bytes: PyBackedBytes,
    pieces: Vec<u32>,
}

impl Source {
    fn describe(&self) -> JpxCodestreamSource<'_> {
        JpxCodestreamSource::new(&self.bytes[..]).with_pieces(self.pieces.clone())
    }
}

enum Item {
    Codestream(Source),
    Group(Vec<Item>),
}

fn group(items: &[Item]) -> JpxCodestreamGroup<'_> {
    let items = items.iter().map(|item| match item {
        Item::Codestream(source) => JpxCodestreamItem::Codestream(source.describe()),
        Item::Group(items) => JpxCodestreamItem::Group(group(items)),
    });
    JpxCodestreamGroup::new(items.collect())
}

/// What a JPX file is to have, for `write_jpx`.
///
/// `JpxContents(codestreams, color=None, *, codestream_groups=[],
/// piece_order=[], default_codestream_header=None, default_layer_header=None,
/// codestream_headers=[], layer_headers=[], composition=None, extensions=[],
/// metadata=[], stated_features=[], vendor_features=[], baseline=False)`.
///
/// A codestream is `bytes`, or `(bytes, lengths)` to write it in pieces, and a
/// group of them a list of codestreams and groups. `color` is that of every
/// layer without another, as the default layer header has it. The other
/// descriptions are the dictionaries that `JpxFile` gives, of which a key that
/// is `None` or absent leaves the box out.
///
/// It holds the bytes of codestreams without a copy, and copies the rest.
#[pyclass(frozen, module = "emuella_j2k")]
pub(super) struct JpxContents {
    codestreams: Vec<Source>,
    groups: Vec<Vec<Item>>,
    /// Everything but the codestreams.
    rest: Contents<'static>,
}

#[pymethods]
impl JpxContents {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (codestreams, color=None, *, codestream_groups=None, piece_order=None,
        default_codestream_header=None, default_layer_header=None, codestream_headers=None,
        layer_headers=None, composition=None, extensions=None, metadata=None,
        stated_features=None, vendor_features=None, baseline=false))]
    fn new(
        codestreams: &Bound<'_, PyAny>,
        color: Option<&Bound<'_, PyAny>>,
        codestream_groups: Option<&Bound<'_, PyAny>>,
        piece_order: Option<&Bound<'_, PyAny>>,
        default_codestream_header: Option<&Bound<'_, PyAny>>,
        default_layer_header: Option<&Bound<'_, PyAny>>,
        codestream_headers: Option<&Bound<'_, PyAny>>,
        layer_headers: Option<&Bound<'_, PyAny>>,
        composition: Option<&Bound<'_, PyAny>>,
        extensions: Option<&Bound<'_, PyAny>>,
        metadata: Option<&Bound<'_, PyAny>>,
        stated_features: Option<&Bound<'_, PyAny>>,
        vendor_features: Option<&Bound<'_, PyAny>>,
        baseline: bool,
    ) -> PyResult<Self> {
        let reader = Reader {
            entries_left: Cell::new(MAX_ENTRIES),
        };
        let mut rest = Contents::default();
        rest.baseline = baseline;
        if let Some(header) = default_codestream_header {
            rest.default_codestream_header =
                reader.codestream_header("default_codestream_header", header)?;
        }
        if let Some(header) = default_layer_header {
            rest.default_layer_header = reader.layer_header("default_layer_header", header)?;
        }
        if let Some(one) = color {
            let default = &mut rest.default_layer_header.color_specifications;
            if default.is_some() {
                return Err(refused(
                    "color",
                    "the default layer header has the colour already",
                ));
            }
            *default = Some(vec![self::color("color", one)?]);
        }
        rest.codestream_headers =
            reader.argument("codestream_headers", codestream_headers, |one| {
                reader.codestream_header("codestream_headers", one)
            })?;
        rest.layer_headers = reader.argument("layer_headers", layer_headers, |one| {
            reader.layer_header("layer_headers", one)
        })?;
        rest.composition = composition
            .map(|composition| reader.composition(composition))
            .transpose()?;
        rest.extensions = reader.argument("extensions", extensions, |one| reader.extension(one))?;
        rest.metadata = reader.argument("metadata", metadata, |one| reader.metadata(one))?;
        rest.piece_order = reader.argument("piece_order", piece_order, |one| {
            as_type("piece_order", "a piece", one)
        })?;
        rest.stated_features = reader.argument("stated_features", stated_features, |one| {
            as_type("stated_features", "a feature", one)
        })?;
        rest.vendor_features = reader.argument("vendor_features", vendor_features, |one| {
            let (id, display): (Bound<'_, PyAny>, bool) =
                as_type("vendor_features", "a feature", one)?;
            Ok(JpxVendorFeature::new(
                uuid("vendor_features", &id)?,
                display,
            ))
        })?;
        Ok(Self {
            codestreams: reader.argument("codestreams", Some(codestreams), |one| {
                reader.codestream("codestreams", one)
            })?,
            groups: reader.argument("codestream_groups", codestream_groups, |one| {
                reader.codestream_group(one, 0)
            })?,
            rest,
        })
    }
}

/// Write a JPX file of `contents`, a `JpxContents`, as `bytes`.
///
/// The codestreams are written as they are, from `Encoder` or from anywhere
/// else. What describes them is made, or checked against them, and the whole
/// file is read back before it is returned.
#[pyfunction]
pub(super) fn write_jpx<'py>(
    py: Python<'py>,
    contents: &Bound<'py, JpxContents>,
) -> PyResult<Bound<'py, PyBytes>> {
    let given = contents.get();
    let write = || {
        let mut contents: Contents<'_> = given.rest.clone();
        contents.codestreams = given.codestreams.iter().map(Source::describe).collect();
        contents.codestream_groups = given.groups.iter().map(|items| group(items)).collect();
        emuella_j2k_core::write_jpx(&contents)
    };
    let bytes = py.detach(write).map_err(|error| codec_error(py, error))?;
    copied(py, &bytes)
}
