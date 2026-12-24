//! The facade's description of a JPX file as dictionaries. The keys are the
//! names that the facade has.

use emuella_j2k_core::{
    GridResolution, JpxChannelFormat, JpxChannelSource, JpxCodestream, JpxColorMethod,
    JpxColorSpecification, JpxEntity, JpxFile, JpxGridResolution, JpxImageHeader, JpxInstruction,
    JpxInstructionSet, JpxMetadata, JpxMetadataPlace, JpxOpacity, JpxPalette, JpxRegistration,
    JpxRule, JpxSampleFormat,
};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use crate::general::{grid_dict, internal, invalid};

/// A dictionary of these keys and values.
macro_rules! dict {
    ($py:expr, { $($key:literal: $value:expr),* $(,)? }) => {{
        let dict = PyDict::new($py);
        $(dict.set_item($key, $value)?;)*
        dict
    }};
}

/// Each of `items` as `describe` has it.
fn list<'py, T>(
    py: Python<'py>,
    items: impl IntoIterator<Item = T>,
    describe: impl Fn(T) -> PyResult<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for item in items {
        list.append(describe(item)?)?;
    }
    Ok(list)
}

pub(super) fn departures<'py>(py: Python<'py>, file: &JpxFile<'_>) -> PyResult<Bound<'py, PyList>> {
    list(py, file.departures(), |one| {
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
        Ok(dict!(py, {
            "rule": rule,
            "clause": one.rule.clause(),
            "message": one.rule.to_string(),
            "offset": one.offset,
            "doubt": one.doubt,
        })
        .into_any())
    })
}

pub(super) fn file<'py>(py: Python<'py>, file: &JpxFile<'_>) -> PyResult<Bound<'py, PyDict>> {
    let requirements = &file.requirements;
    let standard = list(py, &requirements.standard, |one| {
        Ok(dict!(py, { "feature": one.feature, "mask": one.mask }).into_any())
    })?;
    let vendor = list(py, &requirements.vendor, |one| {
        Ok(dict!(py, { "id": PyBytes::new(py, &one.id), "mask": one.mask }).into_any())
    })?;
    let composition = file.composition.as_ref().map(|one| {
        Ok::<_, PyErr>(dict!(py, {
            "width": one.width,
            "height": one.height,
            "repeats": one.repeats,
            "instruction_sets": instruction_sets(py, &one.instruction_sets)?,
        }))
    });
    let extensions = list(py, &file.extensions, |one| {
        let groups = list(py, &one.groups, |group| {
            Ok(dict!(py, {
                "layer_headers": (group.layer_headers.start, group.layer_headers.end),
                "instruction_sets": instruction_sets(py, &group.instruction_sets)?,
            })
            .into_any())
        })?;
        Ok(dict!(py, {
            "repetitions": one.repetitions,
            "codestream_headers": one.codestream_headers.len(),
            "layer_headers": one.layer_headers.len(),
            "groups": groups,
            "threads": one.threads,
            "frames": one.frames,
            "start": one.start,
            "first_codestream": one.first_codestream,
            "first_layer": one.first_layer,
        })
        .into_any())
    })?;
    let brands = file.compatible_brands.iter();
    let brands = brands.map(|brand| PyBytes::new(py, brand));
    Ok(dict!(py, {
        "brand": PyBytes::new(py, &file.brand),
        "minor_version": file.minor_version,
        "compatible_brands": brands.collect::<Vec<_>>(),
        "requirements": dict!(py, {
            "fully_understand": requirements.fully_understand,
            "display": requirements.display,
            "standard": standard,
            "vendor": vendor,
        }),
        "codestreams": file.codestreams.len(),
        "top_level_codestreams": file.top_level_codestreams,
        "layers": file.layers,
        "layer_count": file.layer_count(),
        "composition": composition.transpose()?,
        "extensions": extensions,
        "presentation_threads": file.presentation_threads(),
        "data_references": &file.data_references,
        "departures": departures(py, file)?,
    }))
}

/// Without the instructions, which can be many.
fn instruction_sets<'py>(
    py: Python<'py>,
    sets: &[JpxInstructionSet<'_>],
) -> PyResult<Bound<'py, PyList>> {
    list(py, sets, |set| {
        Ok(dict!(py, {
            "repeats": set.repeats,
            "tick": set.tick,
            "instructions": set.len(),
            "reserved": set.reserved(),
        })
        .into_any())
    })
}

/// Set `index` of the composition, or of a group of an extension.
pub(super) fn instruction_set<'f, 'a>(
    file: &'f JpxFile<'a>,
    owner: Option<(usize, usize)>,
    index: usize,
) -> PyResult<&'f JpxInstructionSet<'a>> {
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

pub(super) fn instructions<'py>(
    py: Python<'py>,
    set: &JpxInstructionSet<'_>,
    start: usize,
    count: usize,
) -> PyResult<Bound<'py, PyList>> {
    let end = start.saturating_add(count).min(set.len());
    let instructions = (start..end).filter_map(|index| set.instruction(index));
    list(
        py,
        instructions,
        |one| Ok(instruction(py, &one)?.into_any()),
    )
}

fn instruction<'py>(py: Python<'py>, one: &JpxInstruction) -> PyResult<Bound<'py, PyDict>> {
    let crop = one
        .crop
        .map(|crop| (crop.x, crop.y, crop.width, crop.height));
    Ok(dict!(py, {
        "offset": one.offset,
        "size": one.size,
        "persist": one.persist,
        "life": one.life,
        "next_use": one.next_use,
        "crop": crop,
        "quarter_turns": one.rotation.quarter_turns,
        "flipped": one.rotation.flipped,
    }))
}

fn sample_format<'py>(py: Python<'py>, one: JpxSampleFormat) -> PyResult<Bound<'py, PyDict>> {
    Ok(dict!(py, { "precision": one.bits_per_sample, "signed": one.signed }))
}

pub(super) fn codestream<'py>(
    py: Python<'py>,
    file: &JpxFile<'_>,
    index: usize,
) -> PyResult<Bound<'py, PyDict>> {
    let (offset, length, fragments) = match file.codestreams.get(index) {
        Some(JpxCodestream::Contiguous { offset, length }) => (Some(offset), Some(length), None),
        Some(JpxCodestream::Fragmented(fragments)) => {
            let fragments = list(py, fragments, |one| {
                Ok(dict!(py, {
                    "offset": one.offset,
                    "length": one.length,
                    "data_reference": one.data_reference,
                })
                .into_any())
            })?;
            (None, None, Some(fragments))
        }
        Some(_) => return Err(internal("the facade found a codestream in an unknown way")),
        None => return Err(invalid("the file has no codestream of this number")),
    };
    let image = file.image_header(index);
    let components = 0..image.map_or(0, |image| image.components);
    let formats = list(py, components, |component| {
        let format = file.component_format(index, component);
        let format = format.map(|one| sample_format(py, one)).transpose()?;
        Ok(format.into_pyobject(py)?.into_any())
    })?;
    let mapping = file.component_mapping(index).map(|mapping| {
        list(py, mapping, |source| match *source {
            // As `FileOptions` takes them.
            JpxChannelSource::Component(component) => Ok(component.into_pyobject(py)?.into_any()),
            JpxChannelSource::Palette { component, column } => {
                Ok((component, column).into_pyobject(py)?.into_any())
            }
            _ => Err(internal("the facade found a channel of an unknown source")),
        })
    });
    let palette = file.palette(index).map(|one| palette(py, one));
    Ok(dict!(py, {
        "offset": offset,
        "length": length,
        "fragments": fragments,
        "image_header": image.map(|image| image_header(py, image)).transpose()?,
        "component_formats": image.is_some().then_some(formats),
        "palette": palette.transpose()?,
        "component_mapping": mapping.transpose()?,
    }))
}

fn image_header<'py>(py: Python<'py>, one: &JpxImageHeader) -> PyResult<Bound<'py, PyDict>> {
    let format = one.sample_format.map(|one| sample_format(py, one));
    Ok(dict!(py, {
        "width": one.width,
        "height": one.height,
        "components": one.components,
        "sample_format": format.transpose()?,
        "compression_type": one.compression_type,
        "unknown_color_space": one.unknown_color_space,
        "intellectual_property": one.intellectual_property,
    }))
}

fn palette<'py>(py: Python<'py>, one: &JpxPalette<'_>) -> PyResult<Bound<'py, PyDict>> {
    let columns = list(py, &one.columns, |&column| {
        Ok(sample_format(py, column)?.into_any())
    })?;
    Ok(dict!(py, {
        "entries": one.entries,
        "columns": columns,
        "values": PyBytes::new(py, &one.values),
    }))
}

pub(super) fn layer<'py>(
    py: Python<'py>,
    file: &JpxFile<'_>,
    index: usize,
) -> PyResult<Bound<'py, PyDict>> {
    if index >= file.layer_count() {
        return Err(invalid("the file has no compositing layer of this number"));
    }
    let colors = list(py, file.color_specifications(index), |one| {
        Ok(color(py, one)?.into_any())
    })?;
    let channels = file.channel_definitions(index).map(|definitions| {
        list(py, definitions, |one| {
            Ok(dict!(py, {
                "channel": one.channel,
                "kind": one.kind,
                "association": one.association,
            })
            .into_any())
        })
    });
    let formats = file.pixel_formats(index).map(|formats| {
        list(py, formats, |one| {
            let (name, bits) = match one.format {
                JpxChannelFormat::Integer => ("integer", None),
                JpxChannelFormat::Mantissa => ("mantissa", None),
                JpxChannelFormat::Exponent => ("exponent", None),
                JpxChannelFormat::FixedPoint { fraction_bits } => {
                    ("fixed_point", Some(fraction_bits))
                }
                JpxChannelFormat::FloatingPoint { mantissa_bits } => {
                    ("floating_point", Some(mantissa_bits))
                }
                _ => return Err(internal("the facade found an unknown pixel format")),
            };
            Ok(dict!(py, { "channel": one.channel, "format": name, "bits": bits }).into_any())
        })
    });
    let resolution = file.resolution(index).map(|one| {
        Ok::<_, PyErr>(dict!(py, {
            "capture": grid(py, one.capture)?,
            "default_display": grid(py, one.default_display)?,
        }))
    });
    let registration = file.registration(index).map(|one| registration(py, one));
    let opacity = file.opacity(index).map(|one| opacity(py, one));
    Ok(dict!(py, {
        "codestreams": file.layer_codestreams(index),
        "color_specifications": colors,
        "channel_definitions": channels.transpose()?,
        "opacity": opacity.transpose()?,
        "registration": registration.transpose()?,
        "resolution": resolution.transpose()?,
        "pixel_formats": formats.transpose()?,
    }))
}

fn grid<'py>(
    py: Python<'py>,
    one: Option<JpxGridResolution>,
) -> PyResult<Option<Bound<'py, PyDict>>> {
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
    grid_dict(py, grid.as_ref())
}

fn color<'py>(py: Python<'py>, one: &JpxColorSpecification<'_>) -> PyResult<Bound<'py, PyDict>> {
    let bytes = |bytes: &[u8]| PyBytes::new(py, bytes);
    let dict = match &one.method {
        JpxColorMethod::Enumerated { space, parameters } => dict!(py, {
            "method": "enumerated",
            "space": space,
            "parameters": bytes(parameters),
        }),
        JpxColorMethod::RestrictedIcc(profile) => dict!(py, {
            "method": "restricted_icc",
            "profile": bytes(profile),
        }),
        JpxColorMethod::AnyIcc(profile) => dict!(py, {
            "method": "any_icc",
            "profile": bytes(profile),
        }),
        JpxColorMethod::Vendor { id, parameters } => dict!(py, {
            "method": "vendor",
            "id": bytes(id),
            "parameters": bytes(parameters),
        }),
        JpxColorMethod::Parameterized {
            primaries,
            transfer,
            matrix,
            full_range,
        } => dict!(py, {
            "method": "parameterized",
            "primaries": primaries,
            "transfer": transfer,
            "matrix": matrix,
            "full_range": full_range,
        }),
        _ => return Err(internal("the facade found a colour of an unknown method")),
    };
    dict.set_item("precedence", one.precedence)?;
    dict.set_item("approximation", one.approximation)?;
    Ok(dict)
}

fn opacity<'py>(py: Python<'py>, one: &JpxOpacity<'_>) -> PyResult<Bound<'py, PyDict>> {
    Ok(match one {
        JpxOpacity::LastChannel => dict!(py, { "kind": "last_channel" }),
        JpxOpacity::PremultipliedLastChannel => {
            dict!(py, { "kind": "premultiplied_last_channel" })
        }
        JpxOpacity::ChromaKey { channels, values } => dict!(py, {
            "kind": "chroma_key",
            "channels": channels,
            "values": PyBytes::new(py, values),
        }),
        _ => return Err(internal("the facade found an unknown opacity")),
    })
}

fn registration<'py>(py: Python<'py>, one: &JpxRegistration) -> PyResult<Bound<'py, PyDict>> {
    let codestreams = list(py, &one.codestreams, |one| {
        Ok(dict!(py, {
            "codestream": one.codestream,
            "resolution": one.resolution,
            "offset": one.offset,
        })
        .into_any())
    })?;
    Ok(dict!(py, { "grid": one.grid, "codestreams": codestreams }))
}

pub(super) fn metadata<'py>(py: Python<'py>, file: &JpxFile<'_>) -> PyResult<Bound<'py, PyList>> {
    list(py, &file.metadata, |one| {
        let bytes = |bytes: &[u8]| PyBytes::new(py, bytes);
        let contents = match &one.contents {
            JpxMetadata::Association => ("association",).into_pyobject(py)?.into_any(),
            JpxMetadata::Group => ("group",).into_pyobject(py)?.into_any(),
            JpxMetadata::NumberList(numbers) => ("number_list", entities(py, numbers)?)
                .into_pyobject(py)?
                .into_any(),
            JpxMetadata::Label(text) => ("label", text).into_pyobject(py)?.into_any(),
            JpxMetadata::Identified { id, data } => ("identified", bytes(id), bytes(data))
                .into_pyobject(py)?
                .into_any(),
            JpxMetadata::Contents(data) => ("contents", bytes(data)).into_pyobject(py)?.into_any(),
            _ => return Err(internal("the facade found metadata of an unknown kind")),
        };
        Ok(dict!(py, {
            "place": place(py, one.place)?,
            "parent": one.parent,
            "type": bytes(&one.box_type),
            "box": contents,
        })
        .into_any())
    })
}

/// A tuple of what the box is in, and of the numbers that say which.
fn place(py: Python<'_>, place: JpxMetadataPlace) -> PyResult<Bound<'_, PyAny>> {
    let one = |name: &str, index: usize| (name, index).into_pyobject(py).map(Bound::into_any);
    let two = |name: &str, extension: usize, header: usize| {
        (name, extension, header)
            .into_pyobject(py)
            .map(Bound::into_any)
    };
    match place {
        JpxMetadataPlace::File => ("file",).into_pyobject(py).map(Bound::into_any),
        JpxMetadataPlace::Jp2Header => ("jp2_header",).into_pyobject(py).map(Bound::into_any),
        JpxMetadataPlace::CodestreamHeader(index) => one("codestream_header", index),
        JpxMetadataPlace::LayerHeader(index) => one("layer_header", index),
        JpxMetadataPlace::FragmentTable(index) => one("fragment_table", index),
        JpxMetadataPlace::MultipleCodestreams => ("multiple_codestreams",)
            .into_pyobject(py)
            .map(Bound::into_any),
        JpxMetadataPlace::LayerExtension(index) => one("layer_extension", index),
        JpxMetadataPlace::ExtensionCodestreamHeader { extension, header } => {
            two("extension_codestream_header", extension, header)
        }
        JpxMetadataPlace::ExtensionLayerHeader { extension, header } => {
            two("extension_layer_header", extension, header)
        }
        _ => Err(internal("the facade found metadata in an unknown place")),
    }
}

pub(super) fn entities<'py>(
    py: Python<'py>,
    entities: &[JpxEntity],
) -> PyResult<Bound<'py, PyList>> {
    list(py, entities, |entity| {
        let named = |name: &str, number: u32| (name, number).into_pyobject(py).map(Bound::into_any);
        match *entity {
            JpxEntity::RenderedResult => {
                ("rendered_result",).into_pyobject(py).map(Bound::into_any)
            }
            JpxEntity::Codestream(number) => named("codestream", number),
            JpxEntity::Layer(number) => named("layer", number),
            _ => Err(internal("the facade found an unknown entity")),
        }
    })
}
