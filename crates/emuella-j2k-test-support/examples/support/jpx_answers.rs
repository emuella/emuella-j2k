//! The JPX files of `jpx_fixtures.rs`, and what the facade says of each: its
//! description, the bytes of its codestreams, its layers and its pictures, or
//! the refusal of any of them. Bytes are an object of their hexadecimal digits,
//! and what an adapter has as a tuple is an array.

use std::path::Path;

use emuella_j2k::{
    DecodeOptions, GridResolution, JpxChannelFormat, JpxChannelSource, JpxCodestream,
    JpxColorMethod, JpxColorSpecification, JpxEntity, JpxFile, JpxFrameLimits, JpxGridResolution,
    JpxInstruction, JpxInstructionSet, JpxLimits, JpxMetadata, JpxMetadataPlace, JpxOpacity,
    JpxRule, JpxSampleFormat, compose_jpx_thread, decode_jpx_layer, read_jpx, read_jpx_codestream,
};
use serde_json::{Value, json};

use super::icc_profile::{element, illuminant, profile};

/// The most pictures of one presentation, some of which have no end.
const FRAMES: usize = 12;

pub fn bytes(bytes: &[u8]) -> Value {
    let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
    json!({"bytes": digits.collect::<String>()})
}

/// A profile that is the grey of its samples, as light.
pub fn grey_profile() -> Vec<u8> {
    let linear = element(b"curv", &[0; 4]);
    let white = element(b"XYZ ", &illuminant());
    profile(b"mntr", b"GRAY", &[(b"kTRC", linear), (b"wtpt", white)])
}

fn departures(file: &JpxFile<'_>) -> Value {
    let departures = file.departures().iter().map(|one| {
        let rule = match one.rule {
            JpxRule::MinorVersion => "minor_version",
            JpxRule::RequirementsAfterFileType => "requirements_after_file_type",
            JpxRule::FragmentsListed => "fragments_listed",
            JpxRule::BaselineFragmentOrder => "baseline_fragment_order",
            JpxRule::BaselineHeaderPosition => "baseline_header_position",
            JpxRule::CrossReferencePlace => "cross_reference_place",
            JpxRule::ExtensionMetadataPlace => "extension_metadata_place",
            _ => panic!("a rule without a name"),
        };
        json!({
            "rule": rule,
            "clause": one.rule.clause(),
            "message": one.rule.to_string(),
            "offset": one.offset,
            "doubt": one.doubt,
        })
    });
    departures.collect()
}

fn instruction_sets(sets: &[JpxInstructionSet<'_>]) -> Value {
    let sets = sets.iter().map(|set| {
        json!({
            "repeats": set.repeats,
            "tick": set.tick,
            "instructions": set.len(),
            "reserved": set.reserved(),
        })
    });
    sets.collect()
}

fn info(file: &JpxFile<'_>) -> Value {
    let requirements = &file.requirements;
    let standard = requirements.standard.iter();
    let standard = standard.map(|one| json!({"feature": one.feature, "mask": one.mask}));
    let vendor = requirements.vendor.iter();
    let vendor = vendor.map(|one| json!({"id": bytes(&one.id), "mask": one.mask}));
    let extensions = file.extensions.iter().map(|one| {
        let groups = one.groups.iter().map(|group| {
            json!({
                "layer_headers": [group.layer_headers.start, group.layer_headers.end],
                "instruction_sets": instruction_sets(&group.instruction_sets),
            })
        });
        json!({
            "repetitions": one.repetitions,
            "codestream_headers": one.codestream_headers.len(),
            "layer_headers": one.layer_headers.len(),
            "groups": groups.collect::<Value>(),
            "threads": one.threads,
            "frames": one.frames,
            "start": one.start,
            "first_codestream": one.first_codestream,
            "first_layer": one.first_layer,
        })
    });
    let brands = file.compatible_brands.iter().map(|one| bytes(one));
    json!({
        "brand": bytes(&file.brand),
        "minor_version": file.minor_version,
        "compatible_brands": brands.collect::<Value>(),
        "requirements": {
            "fully_understand": requirements.fully_understand,
            "display": requirements.display,
            "standard": standard.collect::<Value>(),
            "vendor": vendor.collect::<Value>(),
        },
        "codestreams": file.codestreams.len(),
        "top_level_codestreams": file.top_level_codestreams,
        "layers": file.layers,
        "layer_count": file.layer_count(),
        "composition": file.composition.as_ref().map(|one| json!({
            "width": one.width,
            "height": one.height,
            "repeats": one.repeats,
            "instruction_sets": instruction_sets(&one.instruction_sets),
        })),
        "extensions": extensions.collect::<Value>(),
        "presentation_threads": file.presentation_threads(),
        "data_references": file.data_references,
        "departures": departures(file),
    })
}

fn instruction(one: JpxInstruction) -> Value {
    json!({
        "offset": [one.offset.0, one.offset.1],
        "size": one.size.map(|size| [size.0, size.1]),
        "persist": one.persist,
        "life": one.life,
        "next_use": one.next_use,
        "crop": one.crop.map(|crop| [crop.x, crop.y, crop.width, crop.height]),
        "quarter_turns": one.rotation.quarter_turns,
        "flipped": one.rotation.flipped,
    })
}

/// The instructions of every set: the arguments that name it, and what it has.
fn instructions(file: &JpxFile<'_>) -> Value {
    let composition = file.composition.iter();
    let composition = composition.map(|one| (None, None, &one.instruction_sets));
    let extensions = file.extensions.iter().enumerate();
    let extensions = extensions.flat_map(|(extension, one)| {
        let groups = one.groups.iter().enumerate();
        groups.map(move |(group, one)| (Some(extension), Some(group), &one.instruction_sets))
    });
    let sets = composition
        .chain(extensions)
        .flat_map(|(extension, group, sets)| {
            sets.iter().enumerate().map(move |(index, set)| {
                json!({
                    "set": index,
                    "extension": extension,
                    "group": group,
                    "instructions": set.instructions().map(instruction).collect::<Value>(),
                })
            })
        });
    sets.collect()
}

fn sample_format(one: JpxSampleFormat) -> Value {
    json!({"precision": one.bits_per_sample, "signed": one.signed})
}

fn codestream(file: &JpxFile<'_>, index: usize) -> Value {
    let (offset, length, fragments) = match &file.codestreams[index] {
        JpxCodestream::Contiguous { offset, length } => (Some(offset), Some(length), None),
        JpxCodestream::Fragmented(fragments) => (None, None, Some(fragments)),
        _ => panic!("a codestream without a place"),
    };
    let fragments = fragments.map(|fragments| {
        let fragments = fragments.iter().map(|one| {
            json!({
                "offset": one.offset,
                "length": one.length,
                "data_reference": one.data_reference,
            })
        });
        fragments.collect::<Value>()
    });
    let image = file.image_header(index);
    let formats = image.map(|image| {
        let formats = (0..image.components).map(|one| file.component_format(index, one));
        let formats = formats.map(|one| one.map(sample_format));
        formats.collect::<Vec<_>>()
    });
    let mapping = file.component_mapping(index).map(|mapping| {
        let mapping = mapping.iter().map(|one| match *one {
            JpxChannelSource::Component(component) => json!(component),
            JpxChannelSource::Palette { component, column } => json!([component, column]),
            _ => panic!("a channel without a source"),
        });
        mapping.collect::<Value>()
    });
    json!({
        "offset": offset,
        "length": length,
        "fragments": fragments,
        "image_header": image.map(|image| json!({
            "width": image.width,
            "height": image.height,
            "components": image.components,
            "sample_format": image.sample_format.map(sample_format),
            "compression_type": image.compression_type,
            "unknown_color_space": image.unknown_color_space,
            "intellectual_property": image.intellectual_property,
        })),
        "component_formats": formats,
        "palette": file.palette(index).map(|one| json!({
            "entries": one.entries,
            "columns": one.columns.iter().copied().map(sample_format).collect::<Value>(),
            "values": bytes(&one.values),
        })),
        "component_mapping": mapping,
    })
}

fn color(one: &JpxColorSpecification<'_>) -> Value {
    let mut value = match &one.method {
        JpxColorMethod::Enumerated { space, parameters } => json!({
            "method": "enumerated",
            "space": space,
            "parameters": bytes(parameters),
        }),
        JpxColorMethod::RestrictedIcc(profile) => json!({
            "method": "restricted_icc",
            "profile": bytes(profile),
        }),
        JpxColorMethod::AnyIcc(profile) => json!({
            "method": "any_icc",
            "profile": bytes(profile),
        }),
        JpxColorMethod::Vendor { id, parameters } => json!({
            "method": "vendor",
            "id": bytes(id),
            "parameters": bytes(parameters),
        }),
        JpxColorMethod::Parameterized {
            primaries,
            transfer,
            matrix,
            full_range,
        } => json!({
            "method": "parameterized",
            "primaries": primaries,
            "transfer": transfer,
            "matrix": matrix,
            "full_range": full_range,
        }),
        _ => panic!("a colour without a method"),
    };
    value["precedence"] = json!(one.precedence);
    value["approximation"] = json!(one.approximation);
    value
}

fn grid(one: Option<JpxGridResolution>) -> Value {
    let one = one.map(|one| {
        let vertical = (one.vertical_numerator, one.vertical_denominator);
        let horizontal = (one.horizontal_numerator, one.horizontal_denominator);
        GridResolution::new(
            (vertical.0, vertical.1, one.vertical_exponent),
            (horizontal.0, horizontal.1, one.horizontal_exponent),
        )
    });
    super::grid(one.as_ref())
}

fn layer(file: &JpxFile<'_>, index: usize) -> Value {
    let channels = file.channel_definitions(index).map(|definitions| {
        let definitions = definitions.iter().map(|one| {
            json!({
                "channel": one.channel,
                "kind": one.kind,
                "association": one.association,
            })
        });
        definitions.collect::<Value>()
    });
    let formats = file.pixel_formats(index).map(|formats| {
        let formats = formats.iter().map(|one| {
            let (format, bits) = match one.format {
                JpxChannelFormat::Integer => ("integer", None),
                JpxChannelFormat::Mantissa => ("mantissa", None),
                JpxChannelFormat::Exponent => ("exponent", None),
                JpxChannelFormat::FixedPoint { fraction_bits } => {
                    ("fixed_point", Some(fraction_bits))
                }
                JpxChannelFormat::FloatingPoint { mantissa_bits } => {
                    ("floating_point", Some(mantissa_bits))
                }
                _ => panic!("a channel without a format"),
            };
            json!({"channel": one.channel, "format": format, "bits": bits})
        });
        formats.collect::<Value>()
    });
    let registration = file.registration(index).map(|one| {
        let codestreams = one.codestreams.iter().map(|one| {
            json!({
                "codestream": one.codestream,
                "resolution": [one.resolution.0, one.resolution.1],
                "offset": [one.offset.0, one.offset.1],
            })
        });
        json!({
            "grid": [one.grid.0, one.grid.1],
            "codestreams": codestreams.collect::<Value>(),
        })
    });
    let opacity = file.opacity(index).map(|one| match one {
        JpxOpacity::LastChannel => json!({"kind": "last_channel"}),
        JpxOpacity::PremultipliedLastChannel => json!({"kind": "premultiplied_last_channel"}),
        JpxOpacity::ChromaKey { channels, values } => json!({
            "kind": "chroma_key",
            "channels": channels,
            "values": bytes(values),
        }),
        _ => panic!("opacity without a kind"),
    });
    let colors = file.color_specifications(index).iter().map(color);
    json!({
        "codestreams": file.layer_codestreams(index),
        "color_specifications": colors.collect::<Value>(),
        "channel_definitions": channels,
        "opacity": opacity,
        "registration": registration,
        "resolution": file.resolution(index).map(|one| json!({
            "capture": grid(one.capture),
            "default_display": grid(one.default_display),
        })),
        "pixel_formats": formats,
    })
}

fn entities(entities: &[JpxEntity]) -> Value {
    let entities = entities.iter().map(|one| match one {
        JpxEntity::RenderedResult => json!(["rendered_result"]),
        JpxEntity::Codestream(number) => json!(["codestream", number]),
        JpxEntity::Layer(number) => json!(["layer", number]),
        _ => panic!("an entity without a name"),
    });
    entities.collect()
}

fn metadata(file: &JpxFile<'_>) -> Value {
    let boxes = file.metadata.iter().enumerate().map(|(index, one)| {
        let place = match one.place {
            JpxMetadataPlace::File => json!(["file"]),
            JpxMetadataPlace::Jp2Header => json!(["jp2_header"]),
            JpxMetadataPlace::CodestreamHeader(index) => json!(["codestream_header", index]),
            JpxMetadataPlace::LayerHeader(index) => json!(["layer_header", index]),
            JpxMetadataPlace::FragmentTable(index) => json!(["fragment_table", index]),
            JpxMetadataPlace::MultipleCodestreams => json!(["multiple_codestreams"]),
            JpxMetadataPlace::LayerExtension(index) => json!(["layer_extension", index]),
            JpxMetadataPlace::ExtensionCodestreamHeader { extension, header } => {
                json!(["extension_codestream_header", extension, header])
            }
            JpxMetadataPlace::ExtensionLayerHeader { extension, header } => {
                json!(["extension_layer_header", extension, header])
            }
            _ => panic!("metadata without a place"),
        };
        let contents = match &one.contents {
            JpxMetadata::Association => json!(["association"]),
            JpxMetadata::Group => json!(["group"]),
            JpxMetadata::NumberList(list) => json!(["number_list", entities(list)]),
            JpxMetadata::Label(text) => json!(["label", text]),
            JpxMetadata::Identified { id, data } => json!(["identified", bytes(id), bytes(data)]),
            JpxMetadata::Contents(data) => json!(["contents", bytes(data)]),
            _ => panic!("metadata without a kind"),
        };
        // The third is a repetition that no fixture has.
        let repetitions = (0..3).map(|repetition| {
            let found = file.entities(index, repetition);
            found.map(|one| entities(&one))
        });
        json!({
            "box": {
                "place": place,
                "parent": one.parent,
                "type": bytes(&one.box_type),
                "box": contents,
            },
            "entities": repetitions.collect::<Vec<_>>(),
        })
    });
    boxes.collect()
}

/// The pictures of a thread, and the refusal that ends them, if one does.
fn frames(file: &JpxFile<'_>, thread: usize, destination: &Path, name: &str) -> Value {
    let (options, limits) = (DecodeOptions::default(), JpxFrameLimits::default());
    let mut composed = match compose_jpx_thread(file, thread, &options, &limits) {
        Ok(composed) => composed,
        Err(error) => return super::refusal(&error),
    };
    let mut frames = Vec::new();
    let mut ended = false;
    while frames.len() < FRAMES {
        let Some(frame) = composed.next() else {
            ended = true;
            break;
        };
        let frame = match frame {
            Ok(frame) => frame,
            Err(error) => {
                frames.push(super::refusal(&error));
                ended = true;
                break;
            }
        };
        let planes = format!("{name}-{thread}-{}.planes", frames.len());
        frames.push(json!({
            "duration": frame.duration,
            "start": frame.start,
            "image": super::decoded(Ok(frame.image), destination, &planes),
        }));
    }
    json!({"frames": frames, "ended": ended})
}

pub fn write(destination: &Path) {
    let limits = JpxLimits::default();
    let fixtures = super::capi::jpx_fixtures(&grey_profile());
    let fixtures = fixtures.iter().map(|fixture| {
        let name = fixture.name;
        let file = read_jpx(&fixture.bytes, &limits).unwrap();
        std::fs::write(destination.join(format!("{name}.jpx")), &fixture.bytes).unwrap();
        let codestreams = (0..file.codestreams.len()).map(|index| {
            let read = match read_jpx_codestream(&file, index) {
                Ok(read) => bytes(&read),
                Err(error) => super::refusal(&error),
            };
            json!({"info": codestream(&file, index), "bytes": read})
        });
        let layers = (0..file.layer_count()).map(|index| {
            json!({
                "info": layer(&file, index),
                "decode": super::decoded(
                    decode_jpx_layer(&file, index, &DecodeOptions::default()),
                    destination,
                    &format!("{name}-layer-{index}.planes"),
                ),
            })
        });
        // One more than there are, which is refused.
        let threads = (0..=file.presentation_threads() + 1)
            .map(|thread| frames(&file, thread, destination, name));
        json!({
            "name": name,
            "info": info(&file),
            "codestreams": codestreams.collect::<Value>(),
            "layers": layers.collect::<Value>(),
            "instructions": instructions(&file),
            "metadata": metadata(&file),
            "threads": threads.collect::<Value>(),
        })
    });
    let answers = json!({"fixtures": fixtures.collect::<Value>()});
    let answers = serde_json::to_string_pretty(&answers).unwrap();
    std::fs::write(destination.join("jpx.json"), answers).unwrap();
}
