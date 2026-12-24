//! The facade's description of a JPX file as objects. The properties are the
//! names that the facade has, in camel case.

use emuella_j2k::{
    GridResolution, JpxChannelFormat, JpxChannelSource, JpxCodestream, JpxColorMethod,
    JpxColorSpecification, JpxEntity, JpxFile, JpxGridResolution, JpxImageHeader, JpxInstruction,
    JpxInstructionSet, JpxMetadata, JpxMetadataBox, JpxMetadataPlace, JpxOpacity, JpxPalette,
    JpxPixelFormat, JpxRegistration, JpxRule, JpxSampleFormat,
};
use js_sys::{Array, BigInt};
use wasm_bindgen::prelude::*;

use crate::description::{grid as grid_object, object};
use crate::errors::{internal, invalid, number};
use crate::output::bytes;

/// Each of `items` as `describe` has it.
fn list<T>(
    items: impl IntoIterator<Item = T>,
    describe: impl Fn(T) -> Result<JsValue, JsValue>,
) -> Result<JsValue, JsValue> {
    let list = Array::new();
    for item in items {
        list.push(&describe(item)?);
    }
    Ok(list.into())
}

fn or_null<T>(
    value: Option<T>,
    describe: impl FnOnce(T) -> Result<JsValue, JsValue>,
) -> Result<JsValue, JsValue> {
    value.map_or(Ok(JsValue::NULL), describe)
}

/// `null`, or a value that is a number, a string or a boolean.
fn optional<T: Into<JsValue>>(value: Option<T>) -> JsValue {
    value.map_or(JsValue::NULL, Into::into)
}

/// The four bytes of a brand or a type, a character each.
fn code(code: [u8; 4]) -> JsValue {
    JsValue::from_str(&code.map(char::from).iter().collect::<String>())
}

fn pair([first, second]: [&str; 2], (one, other): (u32, u32)) -> JsValue {
    object(&[(first, one.into()), (second, other.into())])
}

fn point(x: impl Into<u32>, y: impl Into<u32>) -> JsValue {
    pair(["x", "y"], (x.into(), y.into()))
}

pub(super) fn departures(file: &JpxFile<'_>) -> Result<JsValue, JsValue> {
    list(file.departures(), |one| {
        let rule = match one.rule {
            JpxRule::MinorVersion => "minor_version",
            JpxRule::RequirementsAfterFileType => "requirements_after_file_type",
            JpxRule::FragmentsListed => "fragments_listed",
            JpxRule::BaselineFragmentOrder => "baseline_fragment_order",
            JpxRule::BaselineHeaderPosition => "baseline_header_position",
            JpxRule::CrossReferencePlace => "cross_reference_place",
            JpxRule::ExtensionMetadataPlace => "extension_metadata_place",
            // One that a later core release adds: the message still says it.
            _ => "other",
        };
        Ok(object(&[
            ("rule", rule.into()),
            ("clause", one.rule.clause().into()),
            ("message", one.rule.to_string().into()),
            ("offset", number(one.offset)),
            ("doubt", one.doubt.map_or(JsValue::NULL, number)),
        ]))
    })
}

pub(super) fn file(file: &JpxFile<'_>) -> Result<JsValue, JsValue> {
    let requirements = &file.requirements;
    let standard = list(&requirements.standard, |one| {
        Ok(object(&[
            ("feature", one.feature.into()),
            ("mask", BigInt::from(one.mask).into()),
        ]))
    })?;
    let vendor = list(&requirements.vendor, |one| {
        Ok(object(&[
            ("id", bytes(&one.id)?),
            ("mask", BigInt::from(one.mask).into()),
        ]))
    })?;
    let requirements = object(&[
        (
            "fullyUnderstand",
            BigInt::from(requirements.fully_understand).into(),
        ),
        ("display", BigInt::from(requirements.display).into()),
        ("standard", standard),
        ("vendor", vendor),
    ]);
    let composition = or_null(file.composition.as_ref(), |one| {
        Ok(object(&[
            ("width", one.width.into()),
            ("height", one.height.into()),
            ("repeats", optional(one.repeats)),
            ("instructionSets", instruction_sets(&one.instruction_sets)?),
        ]))
    })?;
    let extensions = list(&file.extensions, |one| {
        let groups = list(&one.groups, |group| {
            let headers = object(&[
                ("start", group.layer_headers.start.into()),
                ("end", group.layer_headers.end.into()),
            ]);
            Ok(object(&[
                ("layerHeaders", headers),
                (
                    "instructionSets",
                    instruction_sets(&group.instruction_sets)?,
                ),
            ]))
        })?;
        Ok(object(&[
            ("repetitions", one.repetitions.into()),
            ("codestreamHeaders", one.codestream_headers.len().into()),
            ("layerHeaders", one.layer_headers.len().into()),
            ("groups", groups),
            ("threads", one.threads.into()),
            ("frames", optional(one.frames)),
            ("start", optional(one.start)),
            ("firstCodestream", one.first_codestream.into()),
            ("firstLayer", one.first_layer.into()),
        ]))
    })?;
    Ok(object(&[
        ("brand", code(file.brand)),
        ("minorVersion", file.minor_version.into()),
        (
            "compatibleBrands",
            list(&file.compatible_brands, |&brand| Ok(code(brand)))?,
        ),
        ("requirements", requirements),
        ("codestreams", file.codestreams.len().into()),
        ("topLevelCodestreams", file.top_level_codestreams.into()),
        ("layers", file.layers.into()),
        ("layerCount", file.layer_count().into()),
        ("composition", composition),
        ("extensions", extensions),
        ("presentationThreads", file.presentation_threads().into()),
        (
            "dataReferences",
            list(&file.data_references, |&one| Ok(one.into()))?,
        ),
        ("departures", departures(file)?),
    ]))
}

/// Without the instructions, which can be many.
fn instruction_sets(sets: &[JpxInstructionSet<'_>]) -> Result<JsValue, JsValue> {
    list(sets, |set| {
        Ok(object(&[
            ("repeats", optional(set.repeats)),
            ("tick", set.tick.into()),
            ("instructions", set.len().into()),
            ("reserved", optional(set.reserved())),
        ]))
    })
}

/// Set `index` of the composition, or of a group of an extension.
pub(super) fn instruction_set<'f, 'a>(
    file: &'f JpxFile<'a>,
    owner: Option<(usize, usize)>,
    index: usize,
) -> Result<&'f JpxInstructionSet<'a>, JsValue> {
    let sets = match owner {
        None => file
            .composition
            .as_ref()
            .map(|one| &one.instruction_sets)
            .ok_or_else(|| invalid("the file has no Composition box"))?,
        Some((extension, group)) => {
            let extension = file
                .extensions
                .get(extension)
                .ok_or_else(|| invalid("the file has no layer extension of this number"))?;
            let group = extension
                .groups
                .get(group)
                .ok_or_else(|| invalid("the layer extension has no group of this number"))?;
            &group.instruction_sets
        }
    };
    sets.get(index)
        .ok_or_else(|| invalid("there is no instruction set of this number"))
}

pub(super) fn instructions(
    set: &JpxInstructionSet<'_>,
    start: usize,
    count: usize,
) -> Result<JsValue, JsValue> {
    let end = start.saturating_add(count).min(set.len());
    let instructions = (start..end).filter_map(|index| set.instruction(index));
    list(instructions, |one| Ok(instruction(&one)))
}

fn instruction(one: &JpxInstruction) -> JsValue {
    let crop = one.crop.map(|crop| {
        object(&[
            ("x", crop.x.into()),
            ("y", crop.y.into()),
            ("width", crop.width.into()),
            ("height", crop.height.into()),
        ])
    });
    object(&[
        ("offset", point(one.offset.0, one.offset.1)),
        (
            "size",
            optional(one.size.map(|size| pair(["width", "height"], size))),
        ),
        ("persist", one.persist.into()),
        ("life", optional(one.life)),
        ("nextUse", one.next_use.into()),
        ("crop", optional(crop)),
        ("quarterTurns", one.rotation.quarter_turns.into()),
        ("flipped", one.rotation.flipped.into()),
    ])
}

fn sample_format(one: JpxSampleFormat) -> JsValue {
    object(&[
        ("precision", one.bits_per_sample.into()),
        ("signed", one.signed.into()),
    ])
}

pub(super) fn codestream(file: &JpxFile<'_>, index: usize) -> Result<JsValue, JsValue> {
    let (offset, length, fragments) = match file.codestreams.get(index) {
        Some(JpxCodestream::Contiguous { offset, length }) => {
            (number(*offset), number(*length), JsValue::NULL)
        }
        Some(JpxCodestream::Fragmented(fragments)) => {
            let fragments = list(fragments, |one| {
                Ok(object(&[
                    ("offset", number(one.offset)),
                    ("length", one.length.into()),
                    ("dataReference", one.data_reference.into()),
                ]))
            })?;
            (JsValue::NULL, JsValue::NULL, fragments)
        }
        Some(_) => return Err(internal("the facade found a codestream in an unknown way")),
        None => return Err(invalid("the file has no codestream of this number")),
    };
    let image = file.image_header(index);
    let formats = or_null(image, |image| {
        list(0..image.components, |component| {
            Ok(optional(
                file.component_format(index, component).map(sample_format),
            ))
        })
    })?;
    let mapping = or_null(file.component_mapping(index), |mapping| {
        list(mapping, |source| {
            // As `FileOptions` takes them.
            let (component, column) = match *source {
                JpxChannelSource::Component(component) => (component, None),
                JpxChannelSource::Palette { component, column } => (component, Some(column)),
                _ => return Err(internal("the facade found a channel of an unknown source")),
            };
            Ok(object(&[
                ("component", component.into()),
                ("column", optional(column)),
            ]))
        })
    })?;
    Ok(object(&[
        ("offset", offset),
        ("length", length),
        ("fragments", fragments),
        ("imageHeader", optional(image.map(image_header))),
        ("componentFormats", formats),
        ("palette", or_null(file.palette(index), palette)?),
        ("componentMapping", mapping),
    ]))
}

fn image_header(one: &JpxImageHeader) -> JsValue {
    object(&[
        ("width", one.width.into()),
        ("height", one.height.into()),
        ("components", one.components.into()),
        (
            "sampleFormat",
            optional(one.sample_format.map(sample_format)),
        ),
        ("compressionType", one.compression_type.into()),
        ("unknownColorSpace", one.unknown_color_space.into()),
        ("intellectualProperty", one.intellectual_property.into()),
    ])
}

fn palette(one: &JpxPalette<'_>) -> Result<JsValue, JsValue> {
    Ok(object(&[
        ("entries", one.entries.into()),
        (
            "columns",
            list(&one.columns, |&column| Ok(sample_format(column)))?,
        ),
        ("values", bytes(&one.values)?),
    ]))
}

pub(super) fn layer(file: &JpxFile<'_>, index: usize) -> Result<JsValue, JsValue> {
    if index >= file.layer_count() {
        return Err(invalid("the file has no compositing layer of this number"));
    }
    let channels = or_null(file.channel_definitions(index), |definitions| {
        list(definitions, |one| {
            Ok(object(&[
                ("channel", one.channel.into()),
                ("kind", one.kind.into()),
                ("association", one.association.into()),
            ]))
        })
    })?;
    let resolution = or_null(file.resolution(index), |one| {
        Ok(object(&[
            ("capture", grid(one.capture)),
            ("defaultDisplay", grid(one.default_display)),
        ]))
    })?;
    let registration = or_null(file.registration(index), registration)?;
    let formats = or_null(file.pixel_formats(index), |formats| {
        list(formats, pixel_format)
    })?;
    Ok(object(&[
        (
            "codestreams",
            list(file.layer_codestreams(index), |one| Ok(one.into()))?,
        ),
        (
            "colorSpecifications",
            list(file.color_specifications(index), color)?,
        ),
        ("channelDefinitions", channels),
        ("opacity", or_null(file.opacity(index), opacity)?),
        ("registration", registration),
        ("resolution", resolution),
        ("pixelFormats", formats),
    ]))
}

fn pixel_format(one: &JpxPixelFormat) -> Result<JsValue, JsValue> {
    let (name, bits) = match one.format {
        JpxChannelFormat::Integer => ("integer", None),
        JpxChannelFormat::Mantissa => ("mantissa", None),
        JpxChannelFormat::Exponent => ("exponent", None),
        JpxChannelFormat::FixedPoint { fraction_bits } => ("fixed_point", Some(fraction_bits)),
        JpxChannelFormat::FloatingPoint { mantissa_bits } => {
            ("floating_point", Some(mantissa_bits))
        }
        _ => return Err(internal("the facade found an unknown pixel format")),
    };
    Ok(object(&[
        ("channel", one.channel.into()),
        ("format", name.into()),
        ("bits", optional(bits)),
    ]))
}

fn grid(one: Option<JpxGridResolution>) -> JsValue {
    let grid = one.map(|one| {
        GridResolution::new(
            (
                one.vertical_numerator,
                one.vertical_denominator,
                one.vertical_exponent,
            ),
            (
                one.horizontal_numerator,
                one.horizontal_denominator,
                one.horizontal_exponent,
            ),
        )
    });
    grid_object(grid.as_ref())
}

fn color(one: &JpxColorSpecification<'_>) -> Result<JsValue, JsValue> {
    let mut fields: Vec<(&str, JsValue)> = match &one.method {
        JpxColorMethod::Enumerated { space, parameters } => vec![
            ("method", "enumerated".into()),
            ("space", (*space).into()),
            ("parameters", bytes(parameters)?),
        ],
        JpxColorMethod::RestrictedIcc(profile) => vec![
            ("method", "restricted_icc".into()),
            ("profile", bytes(profile)?),
        ],
        JpxColorMethod::AnyIcc(profile) => {
            vec![("method", "any_icc".into()), ("profile", bytes(profile)?)]
        }
        JpxColorMethod::Vendor { id, parameters } => vec![
            ("method", "vendor".into()),
            ("id", bytes(id)?),
            ("parameters", bytes(parameters)?),
        ],
        JpxColorMethod::Parameterized {
            primaries,
            transfer,
            matrix,
            full_range,
        } => vec![
            ("method", "parameterized".into()),
            ("primaries", (*primaries).into()),
            ("transfer", (*transfer).into()),
            ("matrix", (*matrix).into()),
            ("fullRange", (*full_range).into()),
        ],
        _ => return Err(internal("the facade found a colour of an unknown method")),
    };
    fields.push(("precedence", one.precedence.into()));
    fields.push(("approximation", one.approximation.into()));
    Ok(object(&fields))
}

fn opacity(one: &JpxOpacity<'_>) -> Result<JsValue, JsValue> {
    Ok(match one {
        JpxOpacity::LastChannel => object(&[("kind", "last_channel".into())]),
        JpxOpacity::PremultipliedLastChannel => {
            object(&[("kind", "premultiplied_last_channel".into())])
        }
        JpxOpacity::ChromaKey { channels, values } => object(&[
            ("kind", "chroma_key".into()),
            ("channels", (*channels).into()),
            ("values", bytes(values)?),
        ]),
        _ => return Err(internal("the facade found an unknown opacity")),
    })
}

fn registration(one: &JpxRegistration) -> Result<JsValue, JsValue> {
    let codestreams = list(&one.codestreams, |one| {
        Ok(object(&[
            ("codestream", one.codestream.into()),
            ("resolution", point(one.resolution.0, one.resolution.1)),
            ("offset", point(one.offset.0, one.offset.1)),
        ]))
    })?;
    Ok(object(&[
        ("grid", point(one.grid.0, one.grid.1)),
        ("codestreams", codestreams),
    ]))
}

pub(super) fn metadata(file: &JpxFile<'_>) -> Result<JsValue, JsValue> {
    list(&file.metadata, metadata_box)
}

fn metadata_box(one: &JpxMetadataBox<'_>) -> Result<JsValue, JsValue> {
    let mut fields = vec![
        ("place", place(one.place)?),
        ("parent", optional(one.parent)),
        ("type", code(one.box_type)),
    ];
    fields.extend(match &one.contents {
        JpxMetadata::Association => vec![("kind", "association".into())],
        JpxMetadata::Group => vec![("kind", "group".into())],
        JpxMetadata::NumberList(numbers) => vec![
            ("kind", "number_list".into()),
            ("numbers", entities(numbers)?),
        ],
        JpxMetadata::Label(text) => {
            vec![("kind", "label".into()), ("text", text.as_str().into())]
        }
        JpxMetadata::Identified { id, data } => vec![
            ("kind", "identified".into()),
            ("id", bytes(id)?),
            ("data", bytes(data)?),
        ],
        JpxMetadata::Contents(data) => {
            vec![("kind", "contents".into()), ("data", bytes(data)?)]
        }
        _ => return Err(internal("the facade found metadata of an unknown kind")),
    });
    Ok(object(&fields))
}

/// What the box is in, and the numbers that say which.
fn place(place: JpxMetadataPlace) -> Result<JsValue, JsValue> {
    let named = |name: &str| ("in", JsValue::from_str(name));
    Ok(match place {
        JpxMetadataPlace::File => object(&[named("file")]),
        JpxMetadataPlace::Jp2Header => object(&[named("jp2_header")]),
        JpxMetadataPlace::CodestreamHeader(index) => {
            object(&[named("codestream_header"), ("codestream", index.into())])
        }
        JpxMetadataPlace::LayerHeader(index) => {
            object(&[named("layer_header"), ("layer", index.into())])
        }
        JpxMetadataPlace::FragmentTable(index) => {
            object(&[named("fragment_table"), ("codestream", index.into())])
        }
        JpxMetadataPlace::MultipleCodestreams => object(&[named("multiple_codestreams")]),
        JpxMetadataPlace::LayerExtension(index) => {
            object(&[named("layer_extension"), ("extension", index.into())])
        }
        JpxMetadataPlace::ExtensionCodestreamHeader { extension, header } => object(&[
            named("extension_codestream_header"),
            ("extension", extension.into()),
            ("header", header.into()),
        ]),
        JpxMetadataPlace::ExtensionLayerHeader { extension, header } => object(&[
            named("extension_layer_header"),
            ("extension", extension.into()),
            ("header", header.into()),
        ]),
        _ => return Err(internal("the facade found metadata in an unknown place")),
    })
}

pub(super) fn entities(entities: &[JpxEntity]) -> Result<JsValue, JsValue> {
    let numbered =
        |kind: &str, index: u32| object(&[("kind", kind.into()), ("index", index.into())]);
    list(entities, |entity| match *entity {
        JpxEntity::RenderedResult => Ok(object(&[("kind", "rendered_result".into())])),
        JpxEntity::Codestream(index) => Ok(numbered("codestream", index)),
        JpxEntity::Layer(index) => Ok(numbered("layer", index)),
        _ => Err(internal("the facade found an unknown entity")),
    })
}
