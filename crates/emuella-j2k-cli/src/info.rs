//! `info`: describe a file without decoding a sample of it.

use crate::arguments::{Argument, Arguments, set};
use crate::json::Json;
use crate::{jpx, mj2, print_text, read_input};
use emuella_j2k_core::{
    CodestreamKind, CodingInfo, ColorModel, ComponentInfo, ComponentLayout, DecodeMode,
    DecodeOptions, FileColorInfo, FileIccProfile, FileMetadata, FileMetadataBox,
    FileMetadataLimits, FileMetadataPlace, GridResolution, IccRenderingIntent, InputFormat,
    InspectOptions, J2kError, Metadata, PartialDecodeOptions, ProgressionOrder, SampleFormat,
    WaveletTransform, decode_partial_component_info, decode_shape, inspect, inspect_coding,
    inspect_file_color, read_file_icc_profiles, read_file_metadata,
};
use std::ffi::OsString;
use std::fmt::{self, Write};

pub(crate) const HELP: &str = "\
usage: emuella-j2k info [--json] INPUT
       emuella-j2k info --jpx [--json] [--max-boxes N] INPUT
       emuella-j2k info --mj2 [--track ID] [--json] INPUT

Describe a raw codestream, or a JP2 or JPH file, without decoding a sample.
With --jpx, describe everything in a JPX file, and tell on standard error which
rules of the standard it breaks. With --mj2, describe a Motion JPEG 2000 file:
the movie and its tracks.

options:
  --jpx           read a JPX file, which can be a JP2 file too
  --mj2           read a Motion JPEG 2000 file
  --track ID      describe this track alone
  --json          write JSON instead of text
  --max-boxes N   refuse a JPX file of more boxes than N
  --help          show this help
";

pub(crate) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let mut arguments = Arguments::new(arguments);
    let mut input = None;
    let mut json = None;
    let mut as_jpx = None;
    let mut max_boxes = None;
    let mut as_mj2 = None;
    let mut track = None;
    while let Some(argument) = arguments.next()? {
        match argument {
            Argument::Option(name) => match name.as_str() {
                "--json" => set(&mut json, &name, ())?,
                "--jpx" => set(&mut as_jpx, &name, ())?,
                "--max-boxes" => {
                    let value = arguments.number(&name)?;
                    set(&mut max_boxes, &name, value)?;
                }
                "--mj2" => set(&mut as_mj2, &name, ())?,
                "--track" => {
                    let value = arguments.number(&name)?;
                    set(&mut track, &name, value)?;
                }
                "--help" => {
                    return print_text(HELP);
                }
                _ => return Err(format!("info has no option {name:?}\n{HELP}")),
            },
            Argument::Positional(path) => {
                if input.replace(path).is_some() {
                    return Err(format!("info takes one INPUT\n{HELP}"));
                }
            }
        }
    }
    let input = input.ok_or_else(|| format!("info needs an INPUT\n{HELP}"))?;
    if max_boxes.is_some() && as_jpx.is_none() {
        return Err("--max-boxes needs --jpx".to_owned());
    }
    if track.is_some() && as_mj2.is_none() {
        return Err("--track needs --mj2".to_owned());
    }
    if as_jpx.is_some() && as_mj2.is_some() {
        return Err("--jpx and --mj2 do not go together".to_owned());
    }
    let bytes = read_input(&input)?;
    let failed = |error: String| format!("cannot describe {}: {error}", input.display());
    if as_jpx.is_some() {
        let file = jpx::read(&bytes, &jpx::limits(max_boxes), &input).map_err(failed)?;
        jpx::check_description(&file).map_err(failed)?;
        return print_text(&if json.is_some() {
            format!("{}\n", jpx::json(&file, bytes.len()))
        } else {
            jpx::text(&file, bytes.len())
        });
    }
    if as_mj2.is_some() {
        let movie = mj2::read(&bytes).map_err(failed)?;
        let track = track.map(|id| mj2::track(&movie, id));
        let track = track.transpose().map_err(failed)?;
        return print_text(&if json.is_some() {
            format!("{}\n", mj2::json(&movie, bytes.len(), track))
        } else {
            mj2::text(&movie, bytes.len(), track)
        });
    }
    let description = Description::read(&bytes).map_err(|error| {
        let hint = jpx::hint(&bytes, "--jpx describes a JPX file")
            + &mj2::hint(&bytes, "--mj2 describes a Motion JPEG 2000 file");
        failed(format!("{error}{hint}"))
    })?;
    print_text(&if json.is_some() {
        format!("{}\n", description.json())
    } else {
        description.text()
    })
}

/// What `decode` answers to the whole image, as far as the headers tell.
struct Decodes {
    /// Whether it renders, or why not.
    rendered: Result<(), J2kError>,
    /// Whether it renders only when `--icc-intent` is given.
    needs_icc_intent: bool,
    /// The components it gives with `--components all`, or why none.
    components: Result<Vec<ComponentInfo>, J2kError>,
}

impl Decodes {
    fn read(bytes: &[u8], color: Option<FileColorInfo>) -> Self {
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Rendered)
            .with_target_layout(ComponentLayout::Planar);
        let render = |options: &DecodeOptions| decode_shape(bytes, options).map(|_| ());
        let mut rendered = render(&options);
        let mut needs_icc_intent = false;
        if rendered.is_err() && color == Some(FileColorInfo::AnyIccProfile) {
            let options = options.with_any_icc_profile(Some(IccRenderingIntent::Perceptual));
            rendered = render(&options);
            needs_icc_intent = rendered.is_ok();
        }
        Self {
            rendered,
            needs_icc_intent,
            components: decode_partial_component_info(bytes, &PartialDecodeOptions::default()),
        }
    }

    fn json(&self) -> Json {
        fn reason<T>(result: &Result<T, J2kError>) -> Json {
            Json::or_null(result.as_ref().err(), |error| {
                Json::string(error.to_string())
            })
        }
        Json::Object(vec![
            ("rendered", self.rendered.is_ok().into()),
            ("rendered_error", reason(&self.rendered)),
            ("needs_icc_intent", self.needs_icc_intent.into()),
            ("components", self.components.is_ok().into()),
            ("components_error", reason(&self.components)),
        ])
    }

    fn text(&self) -> String {
        let intent = if self.needs_icc_intent {
            " with --icc-intent"
        } else {
            ""
        };
        match (&self.rendered, &self.components) {
            (Ok(()), Ok(_)) => format!("rendered{intent}, and as components"),
            (Ok(()), Err(error)) => format!("rendered{intent}, but not as components: {error}"),
            (Err(error), Ok(_)) => format!("as components, but not rendered: {error}"),
            (Err(_), Err(error)) => format!("no: {error}"),
        }
    }
}

pub(crate) struct Description<'a> {
    bytes: usize,
    metadata: Metadata,
    decodes: Decodes,
    /// What the main header says, where Part 1 alone describes it.
    coding: Option<CodingInfo>,
    /// The components, unless no decode reaches them.
    components: Vec<ComponentInfo>,
    color: Option<FileColorInfo>,
    /// The metadata boxes, or why they are not readable. A raw codestream has
    /// none.
    boxes: Result<Vec<FileMetadataBox<'a>>, J2kError>,
    /// The same of the ICC profiles.
    profiles: Result<Vec<FileIccProfile<'a>>, J2kError>,
}

impl<'a> Description<'a> {
    pub(crate) fn read(bytes: &'a [u8]) -> Result<Self, J2kError> {
        let metadata = inspect(bytes, &InspectOptions::default())?;
        let coding = inspect_coding(bytes)?;
        let color = inspect_file_color(bytes)?;
        let decodes = Decodes::read(bytes, color);
        let components = match &coding {
            Some(coding) => coding
                .components
                .iter()
                .map(|component| component.component.clone())
                .collect(),
            None => decodes.components.clone().unwrap_or_default(),
        };
        let (boxes, profiles) = if metadata.container.is_some() {
            let limits = FileMetadataLimits::default();
            (
                read_file_metadata(bytes, &limits),
                read_file_icc_profiles(bytes, &limits),
            )
        } else {
            (Ok(Vec::new()), Ok(Vec::new()))
        };
        Ok(Self {
            bytes: bytes.len(),
            color,
            metadata,
            decodes,
            coding,
            components,
            boxes,
            profiles,
        })
    }

    pub(crate) fn json(&self) -> Json {
        fn listed<T>(items: &Result<Vec<T>, J2kError>, json: impl Fn(&T) -> Json) -> [Json; 2] {
            match items {
                Ok(items) => [Json::Array(items.iter().map(json).collect()), Json::Null],
                Err(error) => [Json::Null, Json::string(error.to_string())],
            }
        }
        let [boxes, boxes_error] = listed(&self.boxes, box_json);
        let [profiles, profiles_error] = listed(&self.profiles, |found| {
            Json::Object(vec![
                ("specification", Json::count(found.specification)),
                ("method", method_name(found).into()),
                ("bytes", Json::count(found.profile.len())),
            ])
        });
        Json::Object(vec![
            ("format", format_name(self.metadata.format).into()),
            ("bytes", Json::count(self.bytes)),
            ("decodes", self.decodes.json()),
            (
                "image",
                Json::or_null(self.metadata.image.as_ref(), |image| {
                    Json::Object(vec![
                        ("width", image.width.into()),
                        ("height", image.height.into()),
                        ("components", image.components.into()),
                        ("color_model", color_model_name(image.color_model).into()),
                    ])
                }),
            ),
            ("components", self.components_json()),
            ("codestream", self.codestream_json()),
            ("container", self.container_json()),
            ("metadata", boxes),
            ("metadata_error", boxes_error),
            ("icc_profiles", profiles),
            ("icc_profiles_error", profiles_error),
        ])
    }

    fn components_json(&self) -> Json {
        let coded = self.coding.as_ref().map(|coding| &coding.components);
        let component = |(index, component): (usize, &ComponentInfo)| {
            let coded = coded.and_then(|coded| coded.get(index));
            Json::Object(vec![
                ("index", Json::count(index)),
                ("width", component.width.into()),
                ("height", component.height.into()),
                ("x_origin", component.x_origin.into()),
                ("y_origin", component.y_origin.into()),
                (
                    "horizontal_separation",
                    component.horizontal_separation.into(),
                ),
                ("vertical_separation", component.vertical_separation.into()),
                ("precision", component.sample_format.bits_per_sample.into()),
                ("signed", component.sample_format.signed.into()),
                (
                    "decomposition_levels",
                    Json::or_null(coded, |coded| coded.decomposition_levels.into()),
                ),
                (
                    "transform",
                    Json::or_null(coded, |coded| transform_name(coded.transform).into()),
                ),
                (
                    "code_block_width",
                    Json::or_null(coded, |coded| coded.code_block_width.into()),
                ),
                (
                    "code_block_height",
                    Json::or_null(coded, |coded| coded.code_block_height.into()),
                ),
            ])
        };
        Json::Array(self.components.iter().enumerate().map(component).collect())
    }

    fn codestream_json(&self) -> Json {
        Json::or_null(self.metadata.codestream.as_ref(), |codestream| {
            let coding = self.coding.as_ref();
            let tiles = codestream.tile_grid;
            Json::Object(vec![
                ("kind", codestream_kind_name(codestream.kind).into()),
                (
                    "tile_width",
                    Json::or_null(tiles, |tiles| tiles.tile_width.into()),
                ),
                (
                    "tile_height",
                    Json::or_null(tiles, |tiles| tiles.tile_height.into()),
                ),
                (
                    "tile_origin_x",
                    Json::or_null(tiles, |tiles| tiles.tile_origin_x.into()),
                ),
                (
                    "tile_origin_y",
                    Json::or_null(tiles, |tiles| tiles.tile_origin_y.into()),
                ),
                (
                    "layers",
                    Json::or_null(coding, |coding| coding.layers.into()),
                ),
                (
                    "progression",
                    Json::or_null(coding, |coding| {
                        progression_name(coding.progression_order).into()
                    }),
                ),
                (
                    "component_transform",
                    Json::or_null(coding, |coding| coding.component_transform.into()),
                ),
                (
                    "part2_extensions",
                    Json::Array(
                        codestream
                            .part2
                            .iter()
                            .flat_map(|part2| &part2.used)
                            .map(|extension| extension.name().into())
                            .collect(),
                    ),
                ),
            ])
        })
    }

    fn container_json(&self) -> Json {
        Json::or_null(self.metadata.container.as_ref(), |container| {
            let grid = |grid: Option<GridResolution>| {
                Json::or_null(grid, |grid| {
                    Json::Object(vec![
                        ("horizontal_numerator", grid.horizontal_numerator.into()),
                        ("horizontal_denominator", grid.horizontal_denominator.into()),
                        ("horizontal_exponent", grid.horizontal_exponent.into()),
                        ("vertical_numerator", grid.vertical_numerator.into()),
                        ("vertical_denominator", grid.vertical_denominator.into()),
                        ("vertical_exponent", grid.vertical_exponent.into()),
                    ])
                })
            };
            let resolution = container.resolution;
            Json::Object(vec![
                (
                    "brand",
                    Json::or_null(container.brand.as_deref(), Json::from),
                ),
                (
                    "compatible_brands",
                    Json::Array(
                        container
                            .compatible_brands
                            .iter()
                            .map(|brand| brand.as_str().into())
                            .collect(),
                    ),
                ),
                ("codestreams", container.codestream_count.into()),
                (
                    "color",
                    Json::or_null(self.color, |color| Json::string(color_name(color))),
                ),
                (
                    "capture_resolution",
                    grid(resolution.and_then(|resolution| resolution.capture)),
                ),
                (
                    "display_resolution",
                    grid(resolution.and_then(|resolution| resolution.default_display)),
                ),
            ])
        })
    }

    pub(crate) fn text(&self) -> String {
        let mut text = Text::default();
        text.line(
            "Format",
            format_args!(
                "{}, {} bytes",
                format_description(self.metadata.format),
                self.bytes
            ),
        );
        text.line("Decodes", self.decodes.text());
        if let Some(image) = &self.metadata.image {
            text.line(
                "Image",
                format_args!(
                    "{} x {}, {} {}, {}",
                    image.width,
                    image.height,
                    image.components,
                    plural(image.components, "component"),
                    color_model_name(image.color_model)
                ),
            );
        }
        self.components_text(&mut text);
        self.codestream_text(&mut text);
        self.container_text(&mut text);
        match &self.boxes {
            Ok(boxes) => {
                for item in boxes {
                    text.line("Metadata", box_text(item));
                }
            }
            Err(error) => text.line("Metadata", format_args!("not readable: {error}")),
        }
        match &self.profiles {
            Ok(profiles) => {
                for found in profiles {
                    text.line(
                        &format!("ICC profile {}", found.specification),
                        format_args!("{}, {} bytes", method_name(found), found.profile.len()),
                    );
                }
            }
            Err(error) => text.line("ICC profile", format_args!("not readable: {error}")),
        }
        text.0
    }

    /// One line for each run of components that are alike.
    fn components_text(&self, text: &mut Text) {
        let coded = self.coding.as_ref().map(|coding| &coding.components);
        let describe = |index: usize| {
            let component = &self.components[index];
            let mut line = format!(
                "{} x {}, {}",
                component.width,
                component.height,
                sample_format_text(component.sample_format)
            );
            let separation = (
                component.horizontal_separation,
                component.vertical_separation,
            );
            // Writing to a string does not fail.
            if separation != (1, 1) {
                let _ = write!(line, ", sampled {} x {}", separation.0, separation.1);
            }
            if let Some(coded) = coded.and_then(|coded| coded.get(index)) {
                let _ = write!(
                    line,
                    ", {} {} of {}, code-blocks {} x {}",
                    coded.decomposition_levels,
                    plural(coded.decomposition_levels, "level"),
                    match coded.transform {
                        WaveletTransform::Reversible53 => "reversible 5/3",
                        WaveletTransform::Irreversible97 => "irreversible 9/7",
                        _ => "another transform",
                    },
                    coded.code_block_width,
                    coded.code_block_height
                );
            }
            line
        };
        let mut start = 0;
        while start < self.components.len() {
            let line = describe(start);
            let end = (start + 1..self.components.len())
                .find(|index| describe(*index) != line)
                .unwrap_or(self.components.len());
            let label = if end == start + 1 {
                format!("Component {start}")
            } else {
                format!("Components {start}-{}", end - 1)
            };
            text.line(&label, line);
            start = end;
        }
    }

    fn codestream_text(&self, text: &mut Text) {
        let Some(codestream) = &self.metadata.codestream else {
            return;
        };
        let coder = match codestream.kind {
            CodestreamKind::Htj2k => "high-throughput block coding",
            _ => "arithmetic block coding",
        };
        text.line("Codestream", coder);
        if let Some(tiles) = codestream.tile_grid {
            text.line(
                "Tiles",
                format_args!(
                    "{} x {} from {}, {}",
                    tiles.tile_width, tiles.tile_height, tiles.tile_origin_x, tiles.tile_origin_y
                ),
            );
        }
        if let Some(coding) = &self.coding {
            text.line(
                "Layers",
                format_args!(
                    "{}, progression {}",
                    coding.layers,
                    progression_name(coding.progression_order)
                ),
            );
            text.line(
                "Transform",
                if coding.component_transform {
                    "between the first three components"
                } else {
                    "none between components"
                },
            );
        }
        let extensions = codestream.part2.iter().flat_map(|part2| &part2.used);
        let extensions = extensions.map(|extension| extension.name());
        let extensions = extensions.collect::<Vec<_>>().join(", ");
        if !extensions.is_empty() {
            text.line("Part 2", extensions);
        }
    }

    fn container_text(&self, text: &mut Text) {
        let Some(container) = &self.metadata.container else {
            return;
        };
        text.line(
            "Brand",
            format_args!(
                "{:?}, compatible with {:?}",
                container.brand.as_deref().unwrap_or_default(),
                container.compatible_brands
            ),
        );
        if container.codestream_count != 1 {
            text.line(
                "Codestreams",
                format_args!("{}, the first described here", container.codestream_count),
            );
        }
        if let Some(color) = self.color {
            text.line("Colour", color_name(color));
        }
        let resolution = container.resolution;
        for (label, grid) in [
            ("Captured at", resolution.and_then(|value| value.capture)),
            (
                "Shown at",
                resolution.and_then(|value| value.default_display),
            ),
        ] {
            let Some(grid) = grid else { continue };
            let points = |numerator: u16, denominator: u16, exponent: i8| {
                f64::from(numerator) / f64::from(denominator) * 10_f64.powi(exponent.into())
            };
            text.line(
                label,
                format_args!(
                    "{} x {} points a metre",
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
                ),
            );
        }
    }
}

/// Lines of a label and a value.
#[derive(Default)]
pub(crate) struct Text(pub(crate) String);

impl Text {
    /// Control characters are escaped, so that a file's text cannot drive the
    /// terminal it is printed on or forge a line.
    pub(crate) fn line(&mut self, label: &str, value: impl fmt::Display) {
        // Writing to a string does not fail.
        let _ = write!(self.0, "{label:<15} ");
        for character in value.to_string().chars() {
            if character.is_control() {
                self.0.extend(character.escape_default());
            } else {
                self.0.push(character);
            }
        }
        self.0.push('\n');
    }
}

pub(crate) fn plural(count: impl Into<u32>, noun: &str) -> String {
    let ending = if count.into() == 1 { "" } else { "s" };
    format!("{noun}{ending}")
}

pub(crate) fn uuid(id: [u8; 16]) -> String {
    let mut text = String::new();
    for (index, byte) in id.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        // Writing to a string does not fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn box_json(item: &FileMetadataBox<'_>) -> Json {
    let mut members = vec![(
        "place",
        match item.place {
            FileMetadataPlace::File => "file".into(),
            FileMetadataPlace::Jp2Header => "jp2_header".into(),
            _ => Json::Null,
        },
    )];
    members.extend(match item.metadata {
        FileMetadata::Xml(data) => vec![("kind", "xml".into()), ("bytes", Json::count(data.len()))],
        FileMetadata::Uuid { id, data } => vec![
            ("kind", "uuid".into()),
            ("id", Json::string(uuid(id))),
            ("bytes", Json::count(data.len())),
        ],
        FileMetadata::UuidInfo { ids, url } => vec![
            ("kind", "uuid_info".into()),
            (
                "ids",
                Json::Array(ids.iter().map(|id| Json::string(uuid(*id))).collect()),
            ),
            ("url", url.into()),
        ],
        FileMetadata::IntellectualProperty(data) => vec![
            ("kind", "intellectual_property".into()),
            ("bytes", Json::count(data.len())),
        ],
        _ => vec![("kind", "other".into())],
    });
    Json::Object(members)
}

fn box_text(item: &FileMetadataBox<'_>) -> String {
    let text = match item.metadata {
        FileMetadata::Xml(data) => format!("XML, {} bytes", data.len()),
        FileMetadata::Uuid { id, data } => format!("UUID {}, {} bytes", uuid(id), data.len()),
        FileMetadata::UuidInfo { ids, url } => {
            let ids = ids.iter().map(|id| uuid(*id)).collect::<Vec<_>>();
            format!("UUID Info for {} at {url}", ids.join(", "))
        }
        FileMetadata::IntellectualProperty(data) => {
            format!("Intellectual Property, {} bytes", data.len())
        }
        _ => "another box".to_owned(),
    };
    match item.place {
        FileMetadataPlace::Jp2Header => format!("{text}, in the JP2 Header box"),
        _ => text,
    }
}

fn sample_format_text(format: SampleFormat) -> String {
    format!(
        "{} {} {}",
        format.bits_per_sample,
        plural(format.bits_per_sample, "bit"),
        if format.signed { "signed" } else { "unsigned" }
    )
}

fn format_name(format: InputFormat) -> &'static str {
    match format {
        InputFormat::Jp2 => "jp2",
        InputFormat::J2kCodestream => "j2k",
        InputFormat::Jph => "jph",
        InputFormat::Htj2kCodestream => "htj2k",
        _ => "unknown",
    }
}

fn format_description(format: InputFormat) -> &'static str {
    match format {
        InputFormat::Jp2 => "JP2 file",
        InputFormat::J2kCodestream => "JPEG 2000 codestream",
        InputFormat::Jph => "JPH file",
        InputFormat::Htj2kCodestream => "HTJ2K codestream",
        _ => "unknown format",
    }
}

fn color_model_name(model: ColorModel) -> &'static str {
    match model {
        ColorModel::Grayscale => "grayscale",
        ColorModel::Rgb => "rgb",
        ColorModel::Rgba => "rgba",
        ColorModel::RgbaPremultiplied => "rgba_premultiplied",
        ColorModel::YCbCr => "ycbcr",
        ColorModel::Cmyk => "cmyk",
        _ => "unknown",
    }
}

fn codestream_kind_name(kind: CodestreamKind) -> &'static str {
    match kind {
        CodestreamKind::J2k => "j2k",
        CodestreamKind::Htj2k => "htj2k",
        _ => "unknown",
    }
}

fn progression_name(order: ProgressionOrder) -> &'static str {
    match order {
        ProgressionOrder::Lrcp => "LRCP",
        ProgressionOrder::Rlcp => "RLCP",
        ProgressionOrder::Rpcl => "RPCL",
        ProgressionOrder::Pcrl => "PCRL",
        ProgressionOrder::Cprl => "CPRL",
    }
}

fn transform_name(transform: WaveletTransform) -> &'static str {
    match transform {
        WaveletTransform::Reversible53 => "reversible_5_3",
        WaveletTransform::Irreversible97 => "irreversible_9_7",
        _ => "unknown",
    }
}

/// The method of the box that holds a profile, by the names that a JPX file's has.
fn method_name(found: &FileIccProfile<'_>) -> &'static str {
    if found.restricted {
        "restricted_icc"
    } else {
        "any_icc"
    }
}

fn color_name(color: FileColorInfo) -> String {
    match color {
        FileColorInfo::Grayscale => "grayscale".to_owned(),
        FileColorInfo::Srgb => "srgb".to_owned(),
        FileColorInfo::Sycc => "sycc".to_owned(),
        FileColorInfo::RestrictedIccProfile => "restricted_icc_profile".to_owned(),
        FileColorInfo::AnyIccProfile => "any_icc_profile".to_owned(),
        FileColorInfo::OtherEnumerated(number) => format!("enumerated_{number}"),
        FileColorInfo::OtherMethod(number) => format!("method_{number}"),
        _ => "unknown".to_owned(),
    }
}
