//! The library's description of a JPX file, as JSON with the names that it has
//! there, and as text.

use crate::info::{Text, plural, uuid};
use crate::json::Json;
use emuella_j2k_core::{
    JpxChannelFormat, JpxChannelSource, JpxCodestream, JpxColorMethod, JpxColorSpecification,
    JpxDeparture, JpxEntity, JpxFile, JpxGridResolution, JpxImageHeader, JpxInstruction,
    JpxInstructionSet, JpxLayerExtension, JpxMetadata, JpxMetadataBox, JpxMetadataPlace,
    JpxOpacity, JpxRegistration, JpxRule, JpxSampleFormat,
};

/// The most items of its lists that a description gives. Defaults apply to
/// every codestream and layer, so a small file can have them many times over.
const MAX_ITEMS: usize = 1 << 20;

/// Refuse a description of more than [`MAX_ITEMS`].
pub(crate) fn check(file: &JpxFile<'_>) -> Result<(), String> {
    if items(file).any(|items| items > MAX_ITEMS) {
        return Err(format!(
            "its codestreams, layers, instructions and metadata have more than {MAX_ITEMS} items"
        ));
    }
    Ok(())
}

/// The items of a description, as a sum that grows.
fn items(file: &JpxFile<'_>) -> impl Iterator<Item = usize> {
    let codestreams = file.codestreams.iter().enumerate().map(|(index, one)| {
        let fragments = match one {
            JpxCodestream::Fragmented(fragments) => fragments.len(),
            _ => 0,
        };
        1 + fragments
            + file
                .image_header(index)
                .map_or(0, |one| one.components.into())
            + file.palette(index).map_or(0, |one| one.columns.len())
            + file.component_mapping(index).map_or(0, <[_]>::len)
    });
    let layers = (0..file.layers).chain(file.extensions.iter().flat_map(|one| layers(file, one)));
    let layers = layers.map(|index| {
        // `layer_codestreams` lists as many as `registration` does, or one.
        1 + file.color_specifications(index).len()
            + file.channel_definitions(index).map_or(0, <[_]>::len)
            + file
                .registration(index)
                .map_or(1, |one| 2 * one.codestreams.len())
            + file.pixel_formats(index).map_or(0, <[_]>::len)
    });
    let composition = file.composition.iter();
    let sets = composition
        .flat_map(|one| &one.instruction_sets)
        .chain(file.extensions.iter().flat_map(|extension| {
            let groups = extension.groups.iter();
            groups.flat_map(|group| &group.instruction_sets)
        }))
        .map(|set| 1 + set.len());
    let groups = file.extensions.iter().map(|one| 1 + one.groups.len());
    let metadata = file.metadata.iter().map(|one| match &one.contents {
        JpxMetadata::NumberList(numbers) => 1 + numbers.len(),
        _ => 1,
    });
    let brands = file.compatible_brands.len() + file.data_references.len();
    std::iter::once(brands)
        .chain(codestreams)
        .chain(layers)
        .chain(sets)
        .chain(groups)
        .chain(metadata)
        .scan(0_usize, |sum, one| {
            *sum = sum.saturating_add(one);
            Some(*sum)
        })
}

/// The layers of the first repetition of `extension`. The others differ in the
/// numbers of their codestreams alone.
fn layers(file: &JpxFile<'_>, extension: &JpxLayerExtension<'_>) -> std::ops::Range<usize> {
    let first = extension.first_layer;
    let headers = if extension.repetitions == 0 {
        0
    } else {
        extension.layer_headers.len()
    };
    first..first.saturating_add(headers).min(file.layer_count())
}

pub(crate) fn json(file: &JpxFile<'_>, bytes: usize) -> Json {
    let requirements = &file.requirements;
    Json::Object(vec![
        ("format", "jpx".into()),
        ("bytes", Json::count(bytes)),
        ("brand", code(file.brand)),
        ("minor_version", file.minor_version.into()),
        (
            "compatible_brands",
            Json::list(&file.compatible_brands, |&brand| code(brand)),
        ),
        ("departures", Json::list(file.departures(), departure_json)),
        (
            "requirements",
            Json::Object(vec![
                ("fully_understand", mask(requirements.fully_understand)),
                ("display", mask(requirements.display)),
                (
                    "standard",
                    Json::list(&requirements.standard, |one| {
                        Json::Object(vec![
                            ("feature", one.feature.into()),
                            ("mask", mask(one.mask)),
                        ])
                    }),
                ),
                (
                    "vendor",
                    Json::list(&requirements.vendor, |one| {
                        Json::Object(vec![
                            ("id", Json::string(uuid(one.id))),
                            ("mask", mask(one.mask)),
                        ])
                    }),
                ),
            ]),
        ),
        (
            "data_references",
            Json::list(&file.data_references, |&url| url.into()),
        ),
        (
            "top_level_codestreams",
            Json::count(file.top_level_codestreams),
        ),
        ("layer_count", Json::count(file.layer_count())),
        (
            "presentation_threads",
            Json::count(file.presentation_threads()),
        ),
        (
            "codestreams",
            Json::list(0..file.codestreams.len(), |index| {
                codestream_json(file, index)
            }),
        ),
        (
            "layers",
            Json::list(0..file.layers, |index| layer_json(file, index)),
        ),
        (
            "composition",
            Json::or_null(file.composition.as_ref(), |one| {
                Json::Object(vec![
                    ("width", one.width.into()),
                    ("height", one.height.into()),
                    ("repeats", Json::or_null(one.repeats, Json::from)),
                    ("instruction_sets", sets_json(&one.instruction_sets)),
                ])
            }),
        ),
        (
            "extensions",
            Json::list(&file.extensions, |one| {
                Json::Object(vec![
                    ("repetitions", one.repetitions.into()),
                    (
                        "codestream_headers",
                        Json::count(one.codestream_headers.len()),
                    ),
                    ("layer_headers", Json::count(one.layer_headers.len())),
                    ("first_codestream", Json::count(one.first_codestream)),
                    ("first_layer", Json::count(one.first_layer)),
                    (
                        "layers",
                        Json::list(layers(file, one), |index| layer_json(file, index)),
                    ),
                    ("threads", Json::count(one.threads)),
                    ("frames", Json::or_null(one.frames, Json::from)),
                    ("start", Json::or_null(one.start, Json::from)),
                    (
                        "groups",
                        Json::list(&one.groups, |group| {
                            Json::Object(vec![
                                (
                                    "layer_headers",
                                    Json::Object(vec![
                                        ("start", Json::count(group.layer_headers.start)),
                                        ("end", Json::count(group.layer_headers.end)),
                                    ]),
                                ),
                                ("instruction_sets", sets_json(&group.instruction_sets)),
                            ])
                        }),
                    ),
                ])
            }),
        ),
        ("metadata", Json::list(&file.metadata, metadata_json)),
    ])
}

/// Four characters, of which any that is not ASCII is one of ISO/IEC 8859-1.
fn code(code: [u8; 4]) -> Json {
    Json::string(code_text(code))
}

fn code_text(code: [u8; 4]) -> String {
    code.map(char::from).iter().collect()
}

/// The bits of a mask. Many readers of JSON do not keep a number of 64 bits.
fn mask(mask: u64) -> Json {
    Json::string(format!("{mask:#x}"))
}

fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn departure_json(one: &JpxDeparture) -> Json {
    let rule = match one.rule {
        JpxRule::MinorVersion => "minor_version",
        JpxRule::RequirementsAfterFileType => "requirements_after_file_type",
        JpxRule::FragmentsListed => "fragments_listed",
        JpxRule::BaselineFragmentOrder => "baseline_fragment_order",
        JpxRule::BaselineHeaderPosition => "baseline_header_position",
        JpxRule::CrossReferencePlace => "cross_reference_place",
        JpxRule::ExtensionMetadataPlace => "extension_metadata_place",
        // One that a later library adds: the message still says it.
        _ => "other",
    };
    Json::Object(vec![
        ("rule", rule.into()),
        ("clause", one.rule.clause().into()),
        ("message", Json::string(one.rule.to_string())),
        ("offset", one.offset.into()),
        ("doubt", Json::or_null(one.doubt, Json::from)),
    ])
}

fn sample_format_json(one: JpxSampleFormat) -> Json {
    Json::Object(vec![
        ("precision", one.bits_per_sample.into()),
        ("signed", one.signed.into()),
    ])
}

fn codestream_json(file: &JpxFile<'_>, index: usize) -> Json {
    let (offset, length, fragments) = match &file.codestreams[index] {
        JpxCodestream::Contiguous { offset, length } => {
            ((*offset).into(), (*length).into(), Json::Null)
        }
        JpxCodestream::Fragmented(fragments) => {
            let fragments = Json::list(fragments, |one| {
                Json::Object(vec![
                    ("offset", one.offset.into()),
                    ("length", one.length.into()),
                    ("data_reference", one.data_reference.into()),
                ])
            });
            (Json::Null, Json::Null, fragments)
        }
        _ => (Json::Null, Json::Null, Json::Null),
    };
    let image = file.image_header(index);
    Json::Object(vec![
        ("index", Json::count(index)),
        ("offset", offset),
        ("length", length),
        ("fragments", fragments),
        (
            "image_header",
            Json::or_null(image, |one| {
                Json::Object(vec![
                    ("width", one.width.into()),
                    ("height", one.height.into()),
                    ("components", one.components.into()),
                    (
                        "sample_format",
                        Json::or_null(one.sample_format, sample_format_json),
                    ),
                    ("compression_type", one.compression_type.into()),
                    ("unknown_color_space", one.unknown_color_space.into()),
                    ("intellectual_property", one.intellectual_property.into()),
                ])
            }),
        ),
        (
            "component_formats",
            Json::or_null(image, |image| {
                Json::list(0..image.components, |component| {
                    Json::or_null(file.component_format(index, component), sample_format_json)
                })
            }),
        ),
        (
            "palette",
            Json::or_null(file.palette(index), |one| {
                Json::Object(vec![
                    ("entries", one.entries.into()),
                    (
                        "columns",
                        Json::list(&one.columns, |&one| sample_format_json(one)),
                    ),
                ])
            }),
        ),
        (
            "component_mapping",
            Json::or_null(file.component_mapping(index), |mapping| {
                Json::list(mapping, |one| {
                    let (component, column) = match *one {
                        JpxChannelSource::Component(component) => {
                            (Some(component), None::<u8>.map(Json::from))
                        }
                        JpxChannelSource::Palette { component, column } => {
                            (Some(component), Some(column.into()))
                        }
                        _ => (None, None),
                    };
                    Json::Object(vec![
                        ("component", Json::or_null(component, Json::from)),
                        ("column", column.unwrap_or(Json::Null)),
                    ])
                })
            }),
        ),
    ])
}

fn layer_json(file: &JpxFile<'_>, index: usize) -> Json {
    Json::Object(vec![
        ("index", Json::count(index)),
        (
            "codestreams",
            Json::list(file.layer_codestreams(index), Json::count),
        ),
        (
            "color_specifications",
            Json::list(file.color_specifications(index), color_json),
        ),
        (
            "channel_definitions",
            Json::or_null(file.channel_definitions(index), |definitions| {
                Json::list(definitions, |one| {
                    Json::Object(vec![
                        ("channel", one.channel.into()),
                        ("kind", one.kind.into()),
                        ("association", one.association.into()),
                    ])
                })
            }),
        ),
        (
            "opacity",
            Json::or_null(file.opacity(index), |one| {
                Json::Object(match one {
                    JpxOpacity::LastChannel => vec![("kind", "last_channel".into())],
                    JpxOpacity::PremultipliedLastChannel => {
                        vec![("kind", "premultiplied_last_channel".into())]
                    }
                    JpxOpacity::ChromaKey { channels, values } => vec![
                        ("kind", "chroma_key".into()),
                        ("channels", (*channels).into()),
                        ("values", Json::string(hexadecimal(values))),
                    ],
                    _ => vec![("kind", "other".into())],
                })
            }),
        ),
        (
            "registration",
            Json::or_null(file.registration(index), registration_json),
        ),
        (
            "resolution",
            Json::or_null(file.resolution(index), |one| {
                Json::Object(vec![
                    ("capture", Json::or_null(one.capture, grid_json)),
                    (
                        "default_display",
                        Json::or_null(one.default_display, grid_json),
                    ),
                ])
            }),
        ),
        (
            "pixel_formats",
            Json::or_null(file.pixel_formats(index), |formats| {
                Json::list(formats, |one| {
                    let (format, bits) = pixel_format(one.format);
                    Json::Object(vec![
                        ("channel", one.channel.into()),
                        ("format", format.into()),
                        ("bits", Json::or_null(bits, Json::from)),
                    ])
                })
            }),
        ),
    ])
}

/// The name of a format, and the bits of a fraction or a mantissa.
fn pixel_format(format: JpxChannelFormat) -> (&'static str, Option<u16>) {
    match format {
        JpxChannelFormat::Integer => ("integer", None),
        JpxChannelFormat::Mantissa => ("mantissa", None),
        JpxChannelFormat::Exponent => ("exponent", None),
        JpxChannelFormat::FixedPoint { fraction_bits } => ("fixed_point", Some(fraction_bits)),
        JpxChannelFormat::FloatingPoint { mantissa_bits } => {
            ("floating_point", Some(mantissa_bits))
        }
        _ => ("other", None),
    }
}

/// A profile or parameters are given by their size.
fn color_json(one: &JpxColorSpecification<'_>) -> Json {
    let mut members = match &one.method {
        JpxColorMethod::Enumerated { space, parameters } => vec![
            ("method", "enumerated".into()),
            ("space", (*space).into()),
            ("bytes", Json::count(parameters.len())),
        ],
        JpxColorMethod::RestrictedIcc(profile) => vec![
            ("method", "restricted_icc".into()),
            ("bytes", Json::count(profile.len())),
        ],
        JpxColorMethod::AnyIcc(profile) => vec![
            ("method", "any_icc".into()),
            ("bytes", Json::count(profile.len())),
        ],
        JpxColorMethod::Vendor { id, parameters } => vec![
            ("method", "vendor".into()),
            ("id", Json::string(uuid(*id))),
            ("bytes", Json::count(parameters.len())),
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
            ("full_range", (*full_range).into()),
        ],
        _ => vec![("method", "other".into())],
    };
    members.push(("precedence", one.precedence.into()));
    members.push(("approximation", one.approximation.into()));
    Json::Object(members)
}

/// Two numbers, across and down.
fn pair_json((x, y): (impl Into<Json>, impl Into<Json>)) -> Json {
    Json::Object(vec![("x", x.into()), ("y", y.into())])
}

fn registration_json(one: &JpxRegistration) -> Json {
    Json::Object(vec![
        ("grid", pair_json(one.grid)),
        (
            "codestreams",
            Json::list(&one.codestreams, |one| {
                Json::Object(vec![
                    ("codestream", one.codestream.into()),
                    ("resolution", pair_json(one.resolution)),
                    ("offset", pair_json(one.offset)),
                ])
            }),
        ),
    ])
}

fn grid_json(grid: JpxGridResolution) -> Json {
    Json::Object(vec![
        ("horizontal_numerator", grid.horizontal_numerator.into()),
        ("horizontal_denominator", grid.horizontal_denominator.into()),
        ("horizontal_exponent", grid.horizontal_exponent.into()),
        ("vertical_numerator", grid.vertical_numerator.into()),
        ("vertical_denominator", grid.vertical_denominator.into()),
        ("vertical_exponent", grid.vertical_exponent.into()),
    ])
}

fn sets_json(sets: &[JpxInstructionSet<'_>]) -> Json {
    Json::list(sets, |set| {
        Json::Object(vec![
            ("repeats", Json::or_null(set.repeats, Json::from)),
            ("tick", set.tick.into()),
            ("reserved", Json::or_null(set.reserved(), Json::from)),
            (
                "instructions",
                Json::list(0..set.len(), |index| {
                    Json::or_null(set.instruction(index), instruction_json)
                }),
            ),
        ])
    })
}

fn instruction_json(one: JpxInstruction) -> Json {
    let size =
        |(width, height): (u32, u32)| vec![("width", width.into()), ("height", height.into())];
    Json::Object(vec![
        ("offset", pair_json(one.offset)),
        (
            "size",
            Json::or_null(one.size, |one| Json::Object(size(one))),
        ),
        ("persist", one.persist.into()),
        ("life", Json::or_null(one.life, Json::from)),
        ("next_use", one.next_use.into()),
        (
            "crop",
            Json::or_null(one.crop, |crop| {
                let mut members = vec![("x", crop.x.into()), ("y", crop.y.into())];
                members.extend(size((crop.width, crop.height)));
                Json::Object(members)
            }),
        ),
        ("quarter_turns", one.rotation.quarter_turns.into()),
        ("flipped", one.rotation.flipped.into()),
    ])
}

/// What a metadata box is in: a name, and the numbers that say which.
fn place(place: JpxMetadataPlace) -> (&'static str, Vec<(&'static str, usize)>) {
    match place {
        JpxMetadataPlace::File => ("file", vec![]),
        JpxMetadataPlace::Jp2Header => ("jp2_header", vec![]),
        JpxMetadataPlace::CodestreamHeader(index) => {
            ("codestream_header", vec![("codestream", index)])
        }
        JpxMetadataPlace::LayerHeader(index) => ("layer_header", vec![("layer", index)]),
        JpxMetadataPlace::FragmentTable(index) => ("fragment_table", vec![("codestream", index)]),
        JpxMetadataPlace::MultipleCodestreams => ("multiple_codestreams", vec![]),
        JpxMetadataPlace::LayerExtension(index) => ("layer_extension", vec![("extension", index)]),
        JpxMetadataPlace::ExtensionCodestreamHeader { extension, header } => (
            "extension_codestream_header",
            vec![("extension", extension), ("header", header)],
        ),
        JpxMetadataPlace::ExtensionLayerHeader { extension, header } => (
            "extension_layer_header",
            vec![("extension", extension), ("header", header)],
        ),
        _ => ("other", vec![]),
    }
}

fn metadata_json(one: &JpxMetadataBox<'_>) -> Json {
    let (name, numbers) = place(one.place);
    let mut members = vec![("in", name.into())];
    members.extend(
        numbers
            .into_iter()
            .map(|(name, number)| (name, Json::count(number))),
    );
    let mut all = vec![
        ("place", Json::Object(members)),
        ("parent", Json::or_null(one.parent, Json::count)),
        ("type", code(one.box_type)),
    ];
    all.extend(match &one.contents {
        JpxMetadata::Association => vec![("kind", "association".into())],
        JpxMetadata::Group => vec![("kind", "group".into())],
        JpxMetadata::NumberList(numbers) => vec![
            ("kind", "number_list".into()),
            ("numbers", Json::list(numbers, |&one| entity_json(one))),
        ],
        JpxMetadata::Label(text) => vec![("kind", "label".into()), ("text", text.as_str().into())],
        JpxMetadata::Identified { id, data } => vec![
            ("kind", "identified".into()),
            ("id", Json::string(uuid(*id))),
            ("bytes", Json::count(data.len())),
        ],
        JpxMetadata::Contents(data) => vec![
            ("kind", "contents".into()),
            ("bytes", Json::count(data.len())),
        ],
        _ => vec![("kind", "other".into())],
    });
    Json::Object(all)
}

fn entity_json(entity: JpxEntity) -> Json {
    Json::Object(match entity {
        JpxEntity::RenderedResult => vec![("kind", "rendered_result".into())],
        JpxEntity::Codestream(number) => {
            vec![("kind", "codestream".into()), ("index", number.into())]
        }
        JpxEntity::Layer(number) => vec![("kind", "layer".into()), ("index", number.into())],
        _ => vec![("kind", "other".into())],
    })
}

/// A line for each codestream, layer, instruction and metadata box.
pub(crate) fn text(file: &JpxFile<'_>, bytes: usize) -> String {
    let mut text = Text::default();
    text.line("Format", format_args!("JPX file, {bytes} bytes"));
    let brands = file.compatible_brands.iter().map(|&one| code_text(one));
    text.line(
        "Brand",
        format_args!(
            "{:?}, compatible with {:?}",
            code_text(file.brand),
            brands.collect::<Vec<_>>()
        ),
    );
    let requirements = &file.requirements;
    let standard = requirements.standard.iter().map(|one| one.feature);
    let standard = standard.map(|one| one.to_string());
    let vendor = requirements.vendor.iter().map(|one| uuid(one.id));
    let features = standard.chain(vendor).collect::<Vec<_>>();
    text.line(
        "Features",
        if features.is_empty() {
            "none listed".to_owned()
        } else {
            features.join(", ")
        },
    );
    for (index, url) in file.data_references.iter().enumerate() {
        text.line(&format!("Other file {}", index + 1), url);
    }
    for index in 0..file.codestreams.len() {
        text.line(&format!("Codestream {index}"), codestream_text(file, index));
    }
    for index in 0..file.layers {
        text.line(&format!("Layer {index}"), layer_text(file, index));
    }
    if let Some(one) = &file.composition {
        text.line(
            "Composition",
            format_args!(
                "{} x {}{}",
                one.width,
                one.height,
                repeated(one.repeats.map(u16::from))
            ),
        );
        sets_text(&mut text, &one.instruction_sets);
    }
    for (index, one) in file.extensions.iter().enumerate() {
        let layers = layers(file, one);
        text.line(
            &format!("Extension {index}"),
            format_args!(
                "{} {} of {} {} and {} {}{}{}",
                one.repetitions,
                plural(one.repetitions, "repetition"),
                one.codestream_headers.len(),
                plural_of(one.codestream_headers.len(), "codestream"),
                one.layer_headers.len(),
                plural_of(one.layer_headers.len(), "layer"),
                Option::unwrap_or_default(
                    one.frames
                        .map(|frames| { format!(", {frames} {}", plural(frames, "picture")) })
                ),
                Option::unwrap_or_default(one.start.map(|start| format!(", from {start} ms"))),
            ),
        );
        for index in layers {
            text.line(&format!("Layer {index}"), layer_text(file, index));
        }
        for (index, group) in one.groups.iter().enumerate() {
            let headers = &group.layer_headers;
            text.line(
                &format!("Group {index}"),
                format_args!(
                    "{} {} of a repetition, from {}",
                    headers.len(),
                    plural_of(headers.len(), "layer"),
                    headers.start
                ),
            );
            sets_text(&mut text, &group.instruction_sets);
        }
    }
    if file.presentation_threads() != 0 {
        text.line("Threads", file.presentation_threads());
    }
    for (index, one) in file.metadata.iter().enumerate() {
        text.line(&format!("Metadata {index}"), metadata_text(one));
    }
    text.0
}

fn plural_of(count: usize, noun: &str) -> String {
    plural(u32::try_from(count).unwrap_or(u32::MAX), noun)
}

fn repeated(repeats: Option<u16>) -> String {
    match repeats {
        Some(0) => String::new(),
        Some(repeats) => format!(", repeated {repeats} {}", plural(repeats, "time")),
        None => ", repeated without end".to_owned(),
    }
}

fn format_text(one: JpxSampleFormat) -> String {
    let sign = if one.signed { "signed" } else { "unsigned" };
    format!(
        "{} {} {sign}",
        one.bits_per_sample,
        plural(one.bits_per_sample, "bit")
    )
}

fn codestream_text(file: &JpxFile<'_>, index: usize) -> String {
    let mut parts = Vec::new();
    match file.image_header(index) {
        Some(image) => components_text(file, index, image, &mut parts),
        None => parts.push("no Image Header box".to_owned()),
    }
    if let Some(one) = file.palette(index) {
        let columns = one.columns.len();
        parts.push(format!(
            "a palette of {} {} in {columns} {}",
            one.entries,
            if one.entries == 1 { "entry" } else { "entries" },
            plural_of(columns, "column")
        ));
    }
    if let Some(mapping) = file.component_mapping(index) {
        let channels = mapping.iter().map(|one| match *one {
            JpxChannelSource::Component(component) => component.to_string(),
            JpxChannelSource::Palette { component, column } => format!("{component}:{column}"),
            _ => "?".to_owned(),
        });
        let channels = channels.collect::<Vec<_>>().join(", ");
        parts.push(format!("channels from components {channels}"));
    }
    parts.push(match &file.codestreams[index] {
        JpxCodestream::Contiguous { offset, length } => {
            format!("{length} bytes at byte {offset}")
        }
        JpxCodestream::Fragmented(fragments) => {
            let bytes = fragments
                .iter()
                .fold(0_u128, |sum, one| sum + u128::from(one.length));
            let mut text = format!(
                "{bytes} bytes in {} {}",
                fragments.len(),
                plural_of(fragments.len(), "fragment")
            );
            if fragments.iter().any(|one| one.data_reference != 0) {
                text += ", some in another file";
            }
            text
        }
        _ => "in an unknown place".to_owned(),
    });
    parts.join(", ")
}

/// The size, and the components, those next to each other that are alike
/// together.
fn components_text(
    file: &JpxFile<'_>,
    index: usize,
    image: &JpxImageHeader,
    parts: &mut Vec<String>,
) {
    parts.push(format!("{} x {}", image.width, image.height));
    let count = image.components;
    let format = |component| {
        file.component_format(index, component)
            .map(format_text)
            .unwrap_or_else(|| "unknown depth".to_owned())
    };
    let mut start = 0;
    while start < count {
        let alike = format(start);
        let end = (start + 1..count)
            .find(|&component| format(component) != alike)
            .unwrap_or(count);
        parts.push(if (start, end) == (0, count) {
            format!("{count} {} of {alike}", plural(count, "component"))
        } else if end - start == 1 {
            format!("component {start} of {alike}")
        } else {
            format!("components {start}-{} of {alike}", end - 1)
        });
        start = end;
    }
}

fn layer_text(file: &JpxFile<'_>, index: usize) -> String {
    let codestreams = file.layer_codestreams(index);
    let numbers = codestreams.iter().map(ToString::to_string);
    let mut parts = vec![format!(
        "{} {}",
        plural_of(codestreams.len(), "codestream"),
        numbers.collect::<Vec<_>>().join(", ")
    )];
    parts.extend(file.color_specifications(index).iter().map(color_text));
    if let Some(definitions) = file.channel_definitions(index) {
        let channels = definitions.iter().map(|one| {
            let kind = match one.kind {
                0 => "color".to_owned(),
                1 => "opacity".to_owned(),
                2 => "premultiplied-opacity".to_owned(),
                u16::MAX => "unspecified".to_owned(),
                kind => format!("kind-{kind}"),
            };
            // Of the whole image, and of nothing.
            let association = match one.association {
                0 | u16::MAX => String::new(),
                association => format!(":{association}"),
            };
            format!("{}={kind}{association}", one.channel)
        });
        let channels = channels.collect::<Vec<_>>().join(",");
        parts.push(format!("channels {channels}"));
    }
    match file.opacity(index) {
        None => {}
        Some(JpxOpacity::LastChannel) => parts.push("opacity last".to_owned()),
        Some(JpxOpacity::PremultipliedLastChannel) => {
            parts.push("premultiplied opacity last".to_owned());
        }
        Some(JpxOpacity::ChromaKey { values, .. }) => {
            parts.push(format!("transparent where it is {}", hexadecimal(values)));
        }
        Some(_) => parts.push("another opacity".to_owned()),
    }
    if let Some(one) = file.registration(index) {
        let codestreams = one.codestreams.iter().map(|one| {
            format!(
                "{} every {} x {} from {}, {}",
                one.codestream, one.resolution.0, one.resolution.1, one.offset.0, one.offset.1
            )
        });
        parts.push(format!(
            "registered on a grid of {} x {}: {}",
            one.grid.0,
            one.grid.1,
            codestreams.collect::<Vec<_>>().join("; ")
        ));
    }
    if let Some(one) = file.resolution(index) {
        for (name, grid) in [("captured", one.capture), ("shown", one.default_display)] {
            if let Some(grid) = grid {
                parts.push(format!("{name} at {} points a metre", points(grid)));
            }
        }
    }
    if let Some(formats) = file.pixel_formats(index) {
        let formats = formats.iter().map(|one| {
            let (name, bits) = pixel_format(one.format);
            let name = name.replace('_', "-");
            let bits = bits.map(|bits| format!(":{bits}")).unwrap_or_default();
            format!("{}={name}{bits}", one.channel)
        });
        let formats = formats.collect::<Vec<_>>().join(",");
        parts.push(format!("samples {formats}"));
    }
    parts.join(", ")
}

/// Across and down.
fn points(grid: JpxGridResolution) -> String {
    let points = |numerator: u16, denominator: u16, exponent: i8| {
        f64::from(numerator) / f64::from(denominator) * 10_f64.powi(exponent.into())
    };
    format!(
        "{} x {}",
        points(
            grid.horizontal_numerator,
            grid.horizontal_denominator,
            grid.horizontal_exponent
        ),
        points(
            grid.vertical_numerator,
            grid.vertical_denominator,
            grid.vertical_exponent
        )
    )
}

fn color_text(one: &JpxColorSpecification<'_>) -> String {
    match &one.method {
        JpxColorMethod::Enumerated { space, .. } => format!("enumerated colour {space}"),
        JpxColorMethod::RestrictedIcc(profile) => {
            format!("restricted ICC profile of {} bytes", profile.len())
        }
        JpxColorMethod::AnyIcc(profile) => format!("ICC profile of {} bytes", profile.len()),
        JpxColorMethod::Vendor { id, .. } => format!("colour of the vendor's method {}", uuid(*id)),
        JpxColorMethod::Parameterized {
            primaries,
            transfer,
            matrix,
            full_range,
        } => format!(
            "colour code points {primaries}, {transfer}, {matrix} of the {} range",
            if *full_range { "full" } else { "limited" }
        ),
        _ => "colour of an unknown method".to_owned(),
    }
}

fn sets_text(text: &mut Text, sets: &[JpxInstructionSet<'_>]) {
    for (number, set) in sets.iter().enumerate() {
        text.line(
            &format!("Instructions {number}"),
            format_args!(
                "{} of {} ms a tick{}{}",
                set.len(),
                set.tick,
                repeated(set.repeats),
                set.reserved()
                    .map(|reserved| format!(", not to be executed: {reserved}"))
                    .unwrap_or_default()
            ),
        );
        for index in 0..set.len() {
            text.line(
                &format!("  {number}.{index}"),
                set.instruction(index)
                    .map_or("reserved".to_owned(), instruction_text),
            );
        }
    }
}

fn instruction_text(one: JpxInstruction) -> String {
    let mut parts = vec![format!("at {}, {}", one.offset.0, one.offset.1)];
    if let Some(crop) = one.crop {
        parts.push(format!(
            "{} x {} from {}, {} of the layer",
            crop.width, crop.height, crop.x, crop.y
        ));
    }
    if one.rotation.quarter_turns != 0 {
        parts.push(format!(
            "turned {} degrees",
            90 * u32::from(one.rotation.quarter_turns)
        ));
    }
    if one.rotation.flipped {
        parts.push("flipped".to_owned());
    }
    if let Some((width, height)) = one.size {
        parts.push(format!("scaled to {width} x {height}"));
    }
    parts.push(match one.life {
        Some(life) => format!("for {life} {}", plural(life, "tick")),
        None => "until the user goes on".to_owned(),
    });
    if !one.persist {
        parts.push("then taken away".to_owned());
    }
    if one.next_use != 0 {
        parts.push(format!(
            "layer used again {} {} on",
            one.next_use,
            plural(one.next_use, "instruction")
        ));
    }
    parts.join(", ")
}

fn metadata_text(one: &JpxMetadataBox<'_>) -> String {
    let mut text = match &one.contents {
        JpxMetadata::Association => "association".to_owned(),
        JpxMetadata::Group => "group".to_owned(),
        JpxMetadata::NumberList(numbers) => {
            let numbers = numbers.iter().map(|one| match one {
                JpxEntity::RenderedResult => "the rendered result".to_owned(),
                JpxEntity::Codestream(number) => format!("codestream {number}"),
                JpxEntity::Layer(number) => format!("layer {number}"),
                _ => "something unknown".to_owned(),
            });
            format!("about {}", numbers.collect::<Vec<_>>().join(", "))
        }
        JpxMetadata::Label(label) => format!("label {label:?}"),
        JpxMetadata::Identified { id, data } => {
            format!(
                "{:?} {}, {} bytes",
                code_text(one.box_type),
                uuid(*id),
                data.len()
            )
        }
        JpxMetadata::Contents(data) => {
            format!("{:?}, {} bytes", code_text(one.box_type), data.len())
        }
        _ => format!("{:?}", code_text(one.box_type)),
    };
    if let Some(parent) = one.parent {
        text += &format!(", in metadata {parent}");
    }
    match one.place {
        JpxMetadataPlace::File => {}
        JpxMetadataPlace::Jp2Header => text += ", in the JP2 Header box",
        other => {
            let (name, numbers) = place(other);
            text += &format!(", in the {}", name.replace('_', " "));
            for (name, number) in numbers {
                text += &format!(", {name} {number}");
            }
        }
    }
    text
}
