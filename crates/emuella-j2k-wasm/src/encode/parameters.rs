//! How JavaScript spells the parameters of the general encoder.
//!
//! The names are the Python binding's in camel case, and the values and
//! defaults are the same.

use emuella_j2k::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeControl, GeneralEncodeFrameRate, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodeProfile, GeneralEncodeQuantization, GeneralEncodeStep,
    GeneralEncodeTileParts, GeneralEncodeTileProgression, GeneralEncodeVolume, ProgressionOrder,
};
use js_sys::JsString;
use wasm_bindgen::prelude::*;

use super::part2::Part2;
use super::samples::{Copies, Picture};
use crate::errors::invalid;
use crate::fields::{Fields, OPTIONS, choose, is_list, list, narrow, reserve};
use crate::input;

/// The default for `maxWorkingBytes`. The facade's own is no limit, which an
/// address space of 4 GiB does not have. The image and the codestream need
/// room beside it.
const DEFAULT_MAX_WORKING_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The default for `maxOutputBytes`: the most that one allocation can hold.
const DEFAULT_MAX_OUTPUT_BYTES: u64 = i32::MAX as u64;

/// The most entries of any list of the options: as many as an image can have
/// tiles or layers. The facade bounds each list itself.
const MAX_ENTRIES: u32 = 65_535;

pub(super) const WIDTH_HEIGHT: [&str; 2] = ["width", "height"];

const PROGRESSIONS: [(&str, ProgressionOrder); 5] = [
    ("LRCP", ProgressionOrder::Lrcp),
    ("RLCP", ProgressionOrder::Rlcp),
    ("RPCL", ProgressionOrder::Rpcl),
    ("PCRL", ProgressionOrder::Pcrl),
    ("CPRL", ProgressionOrder::Cprl),
];

/// How to encode an image: the coding, the markers and layers of the
/// codestream and the limits on storage.
pub(super) struct Encoding {
    options: GeneralEncodeOptions,
    pub(super) quantization: Quantization,
    pub(super) guard_bits: Option<u8>,
    /// The markers that borrow nothing.
    markers: GeneralEncodeMarkers<'static>,
    comments: Vec<Comment>,
    volumes: Vec<GeneralEncodeVolume>,
    tile_volumes: Vec<(u16, Vec<GeneralEncodeVolume>)>,
    layers: Layers,
    part2: Part2,
    pub(super) control: GeneralEncodeControl<'static>,
}

impl Encoding {
    pub(super) fn read(options: &JsValue) -> Result<Self, JsValue> {
        let fields = Fields::read(
            OPTIONS,
            options,
            &[&[
                "coding",
                "quantization",
                "guardBits",
                "progression",
                "componentTransform",
                "tileSize",
                "tileOrigin",
                "tileParts",
                "progressionVolumes",
                "tileProgressions",
                "startOfPacket",
                "endOfPacketHeader",
                "tilePartLengths",
                "packetLengths",
                "packetHeaders",
                "comments",
                "layers",
                "profile",
                "part2",
                "maxWorkingBytes",
                "maxOutputBytes",
            ]],
        )?;
        let coding = coding(&fields)?.unwrap_or_default();
        let (block_width, block_height) = coding.code_block_exponents;
        let (tile_x, tile_y) = fields.pair("tileOrigin", ["x", "y"])?.unwrap_or((0, 0));
        let mut options = GeneralEncodeOptions::default()
            .with_decomposition_levels(coding.decomposition_levels)
            .with_code_block_exponents(block_width, block_height)
            .with_code_block_style(coding.code_block_style)
            .with_block_coder(coding.block_coder)
            .with_precinct_exponents(coding.precinct_exponents)
            .with_progression(fields.choice(
                "progression",
                &PROGRESSIONS,
                ProgressionOrder::Lrcp,
            )?)
            .with_component_transform(fields.flag("componentTransform")?)
            .with_tile_origin(tile_x, tile_y)
            .with_tile_parts(fields.choice(
                "tileParts",
                &[
                    ("single", GeneralEncodeTileParts::Single),
                    ("by_resolution", GeneralEncodeTileParts::ByResolution),
                    ("by_component", GeneralEncodeTileParts::ByComponent),
                ],
                GeneralEncodeTileParts::Single,
            )?);
        if let Some((width, height)) = fields.pair("tileSize", WIDTH_HEIGHT)? {
            options = options.with_tile_size(width, height);
        }
        if let Some(profile) = fields.get("profile")? {
            options = options.with_profile(self::profile("profile", &profile)?);
        }
        let markers = GeneralEncodeMarkers::default()
            .with_start_of_packet(fields.flag("startOfPacket")?)
            .with_end_of_packet_header(fields.flag("endOfPacketHeader")?)
            .with_tile_part_lengths(fields.flag("tilePartLengths")?)
            .with_packet_lengths(fields.flag("packetLengths")?)
            .with_packet_headers(fields.choice(
                "packetHeaders",
                &[
                    ("bit_stream", GeneralEncodePacketHeaders::BitStream),
                    ("main_header", GeneralEncodePacketHeaders::MainHeader),
                    (
                        "tile_part_headers",
                        GeneralEncodePacketHeaders::TilePartHeaders,
                    ),
                ],
                GeneralEncodePacketHeaders::BitStream,
            )?);
        // One thread: a module of this package cannot start another.
        let control = GeneralEncodeControl::default()
            .with_max_threads(1)
            .with_max_working_bytes(
                fields
                    .integer("maxWorkingBytes")?
                    .unwrap_or(DEFAULT_MAX_WORKING_BYTES),
            )
            .with_max_output_bytes(
                fields
                    .integer("maxOutputBytes")?
                    .unwrap_or(DEFAULT_MAX_OUTPUT_BYTES),
            );
        Ok(Self {
            options,
            quantization: quantization(&fields)?.unwrap_or(Quantization::Reversible),
            guard_bits: fields.integer("guardBits")?,
            markers,
            comments: fields
                .list("comments", MAX_ENTRIES, |path, comment| {
                    Comment::read(&path.to_string(), comment)
                })?
                .unwrap_or_default(),
            volumes: fields
                .list("progressionVolumes", MAX_ENTRIES, |path, volume| {
                    self::volume(&path.to_string(), volume)
                })?
                .unwrap_or_default(),
            tile_volumes: fields
                .list("tileProgressions", MAX_ENTRIES, |path, tile| {
                    let path = path.to_string();
                    let tile = Fields::read_required(&path, tile, &[&["tile", "volumes"]])?;
                    let volumes = tile.get_required("volumes")?;
                    let volumes = list(
                        &tile.path("volumes"),
                        &volumes,
                        MAX_ENTRIES,
                        |path, volume| self::volume(&path.to_string(), volume),
                    )?;
                    Ok((tile.required("tile")?, volumes))
                })?
                .unwrap_or_default(),
            layers: Layers::read(&fields)?,
            part2: Part2::read(&fields)?,
            control,
        })
    }

    /// Call `code` with the facade's description of an image and of the way to
    /// encode it. The components have the samples of `copies`, or none. It fails
    /// when the module has no memory for the description.
    pub(super) fn describe<T>(
        &self,
        picture: &Picture,
        copies: Option<&Copies>,
        code: impl FnOnce(
            &GeneralEncodeImage<'_>,
            &GeneralEncodeOptions,
            &GeneralEncodeMarkers<'_>,
        ) -> T,
    ) -> Result<T, JsValue> {
        let components = picture.components(copies, self);
        let image = GeneralEncodeImage::new(picture.size.0, picture.size.1, &components)
            .with_origin(picture.origin.0, picture.origin.1);
        let tile_progressions: Vec<_> = self
            .tile_volumes
            .iter()
            .map(|(tile, volumes)| GeneralEncodeTileProgression::new(*tile, volumes))
            .collect();
        let comments: Vec<_> = self.comments.iter().map(Comment::describe).collect();
        let lent = self.part2.lent()?;
        let lists = self.part2.lists(&lent)?;
        let markers = self
            .markers
            .with_part2(self.part2.describe(&lists))
            .with_progression_volumes(&self.volumes)
            .with_tile_progressions(&tile_progressions)
            .with_comments(&comments)
            .with_quality_layers(self.layers.describe());
        Ok(code(&image, &self.options, &markers))
    }
}

/// Read a cinema profile and its frame rate.
pub(super) fn profile(path: &str, value: &JsValue) -> Result<GeneralEncodeProfile, JsValue> {
    let fields = Fields::read_required(path, value, &[&["name", "frameRate"]])?;
    let name = fields.required_choice("name", &[("cinema_2k", false), ("cinema_4k", true)])?;
    fields.get_required("frameRate")?;
    let (frames, seconds) = fields
        .pair("frameRate", ["frames", "seconds"])?
        .unwrap_or_default();
    let rate = GeneralEncodeFrameRate::new(frames, seconds);
    Ok(if name {
        GeneralEncodeProfile::Cinema4k(rate)
    } else {
        GeneralEncodeProfile::Cinema2k(rate)
    })
}

/// Read how to divide samples into code-blocks and code those, for a whole
/// image or one component.
pub(super) fn coding(fields: &Fields) -> Result<Option<GeneralEncodeCoding>, JsValue> {
    let Some(fields) = fields.object(
        "coding",
        &[
            "decompositionLevels",
            "codeBlockSize",
            "codeBlockStyle",
            "blockCoder",
            "htPasses",
            "precincts",
        ],
    )?
    else {
        return Ok(None);
    };
    let mut coding = GeneralEncodeCoding::default();
    if let Some(levels) = fields.integer("decompositionLevels")? {
        coding = coding.with_decomposition_levels(levels);
    }
    if let Some(size) = fields.get("codeBlockSize")? {
        let (width, height) = exponents(&fields.path("codeBlockSize"), &size)?;
        coding = coding.with_code_block_exponents(width, height);
    }
    let styles = fields.list("codeBlockStyle", MAX_ENTRIES, |path, name| {
        choose(
            path,
            name,
            &[
                ("bypass", GeneralEncodeCodeBlockStyle::BYPASS),
                (
                    "reset_contexts",
                    GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
                ),
                (
                    "terminate_each_pass",
                    GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
                ),
                (
                    "vertically_causal",
                    GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
                ),
                (
                    "predictable_termination",
                    GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
                ),
                (
                    "segmentation_symbols",
                    GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
                ),
            ],
        )
    })?;
    coding = coding
        .with_code_block_style(
            styles
                .unwrap_or_default()
                .into_iter()
                .fold(GeneralEncodeCodeBlockStyle::NONE, |all, style| {
                    all.with(style)
                }),
        )
        .with_block_coder(coder(&fields)?);
    if let Some(precincts) = fields.get("precincts")? {
        let path = fields.path("precincts");
        let mut all = coding.precinct_exponents;
        if is_list(&precincts)? {
            let levels = usize::from(coding.decomposition_levels) + 1;
            let sizes = list(&path, &precincts, MAX_ENTRIES, |path, size| {
                exponents(&path.to_string(), size)
            })?;
            if sizes.len() != levels || levels > all.len() {
                return Err(invalid(&format!(
                    "{path} must be one size, or an array with one for each of the \
                     decompositionLevels + 1 resolution levels"
                )));
            }
            all[..levels].copy_from_slice(&sizes);
        } else {
            all.fill(exponents(&path, &precincts)?);
        }
        coding = coding.with_precinct_exponents(all);
    }
    Ok(Some(coding))
}

/// The base-2 logarithms of a width and a height.
fn exponents(path: &str, size: &JsValue) -> Result<(u8, u8), JsValue> {
    let size = Fields::read_required(path, size, &[&WIDTH_HEIGHT])?;
    let exponent = |name: &str| {
        let side: u32 = size.required(name)?;
        if side.is_power_of_two() {
            Ok(side.trailing_zeros() as u8)
        } else {
            Err(invalid(&format!(
                "{} must be a power of two",
                size.path(name)
            )))
        }
    };
    Ok((exponent("width")?, exponent("height")?))
}

fn coder(fields: &Fields) -> Result<GeneralEncodeBlockCoder, JsValue> {
    let passes = fields.choice(
        "htPasses",
        &[
            ("cleanup", Some(GeneralEncodeHtPasses::Cleanup)),
            ("refinement", Some(GeneralEncodeHtPasses::Refinement)),
        ],
        None,
    )?;
    let ht = passes.unwrap_or_default();
    let coder = fields.choice(
        "blockCoder",
        &[
            ("classic", GeneralEncodeBlockCoder::Classic),
            (
                "high_throughput",
                GeneralEncodeBlockCoder::HighThroughput(ht),
            ),
            ("mixed", GeneralEncodeBlockCoder::Mixed(ht)),
        ],
        GeneralEncodeBlockCoder::Classic,
    )?;
    if passes.is_some() && coder == GeneralEncodeBlockCoder::Classic {
        return Err(invalid(&format!(
            "{} is not for classic code-blocks, which have no HT passes",
            fields.path("htPasses")
        )));
    }
    Ok(coder)
}

pub(super) enum Quantization {
    Reversible,
    Derived(GeneralEncodeStep),
    Expounded(Vec<GeneralEncodeStep>),
}

impl Quantization {
    pub(super) fn describe(&self) -> GeneralEncodeQuantization<'_> {
        match self {
            Self::Reversible => GeneralEncodeQuantization::Reversible,
            Self::Derived(step) => GeneralEncodeQuantization::ScalarDerived(*step),
            Self::Expounded(steps) => GeneralEncodeQuantization::ScalarExpounded(steps),
        }
    }
}

/// Read `"reversible"`, one step, or one for each sub-band.
pub(super) fn quantization(fields: &Fields) -> Result<Option<Quantization>, JsValue> {
    let Some(value) = fields.get("quantization")? else {
        return Ok(None);
    };
    let path = fields.path("quantization");
    Ok(Some(if value.is_string() {
        choose(&path, &value, &[("reversible", ())])?;
        Quantization::Reversible
    } else if is_list(&value)? {
        Quantization::Expounded(list(&path, &value, MAX_ENTRIES, |path, value| {
            step(&path.to_string(), value)
        })?)
    } else {
        Quantization::Derived(step(&path, &value)?)
    }))
}

fn step(path: &str, value: &JsValue) -> Result<GeneralEncodeStep, JsValue> {
    let fields = Fields::read_required(path, value, &[&["exponent", "mantissa"]])?;
    GeneralEncodeStep::new(fields.required("exponent")?, fields.required("mantissa")?).map_err(
        |_| {
            invalid(&format!(
                "{path} must have an exponent of 0 to 31 and a mantissa of 0 to 2047"
            ))
        },
    )
}

fn volume(path: &str, value: &JsValue) -> Result<GeneralEncodeVolume, JsValue> {
    let fields = Fields::read_required(
        path,
        value,
        &[&["progression", "resolutions", "components", "endLayer"]],
    )?;
    let mut volume =
        GeneralEncodeVolume::new(fields.required_choice("progression", &PROGRESSIONS)?);
    if let Some((first, end)) = fields.pair("resolutions", ["first", "end"])? {
        volume = volume.with_resolutions(first, end);
    }
    if let Some((first, end)) = fields.pair("components", ["first", "end"])? {
        volume = volume.with_components(first, end);
    }
    if let Some(end) = fields.integer("endLayer")? {
        volume = volume.with_end_layer(end);
    }
    Ok(volume)
}

/// A comment for the main header: a string, or bytes for binary data.
enum Comment {
    Binary(Vec<u8>),
    Latin(Vec<u8>),
}

impl Comment {
    fn read(path: &str, value: &JsValue) -> Result<Self, JsValue> {
        if !value.is_string() {
            return input::copy(path, value).map(Self::Binary);
        }
        let text = value.unchecked_ref::<JsString>();
        // A marker segment holds fewer bytes than this, and the facade refuses
        // a longer comment by its length alone.
        let length = text.length().min(MAX_ENTRIES);
        let mut bytes = Vec::new();
        reserve(&mut bytes, length as usize)?;
        for index in 0..length {
            bytes.push(latin_9(text.char_code_at(index) as u16).ok_or_else(|| {
                invalid(&format!(
                    "{path} has a character that is not in ISO/IEC 8859-15"
                ))
            })?);
        }
        Ok(Self::Latin(bytes))
    }

    fn describe(&self) -> GeneralEncodeComment<'_> {
        match self {
            Self::Binary(data) => GeneralEncodeComment::Binary(data),
            Self::Latin(text) => GeneralEncodeComment::Latin(text),
        }
    }
}

/// The ISO/IEC 8859-15 code of a UTF-16 code unit. That set differs from the
/// first 256 characters of Unicode in eight places.
fn latin_9(unit: u16) -> Option<u8> {
    const REPLACED: [(u8, u16); 8] = [
        (0xa4, 0x20ac),
        (0xa6, 0x0160),
        (0xa8, 0x0161),
        (0xb4, 0x017d),
        (0xb8, 0x017e),
        (0xbc, 0x0152),
        (0xbd, 0x0153),
        (0xbe, 0x0178),
    ];
    if let Some((code, _)) = REPLACED.iter().find(|(_, character)| *character == unit) {
        return Some(*code);
    }
    u8::try_from(unit)
        .ok()
        .filter(|unit| REPLACED.iter().all(|(code, _)| code != unit))
}

/// The quality layers: one, or one for each number of a kind.
enum Layers {
    One,
    Passes(Vec<u8>),
    Bytes(Vec<u64>),
    MillibitsPerSample(Vec<u32>),
    PsnrMillidecibels(Vec<u32>),
}

impl Layers {
    fn read(fields: &Fields) -> Result<Self, JsValue> {
        #[derive(Clone, Copy)]
        enum Kind {
            Passes,
            Bytes,
            MillibitsPerSample,
            PsnrMillidecibels,
        }
        let Some(fields) = fields.object("layers", &["kind", "values"])? else {
            return Ok(Self::One);
        };
        Ok(
            match fields.required_choice(
                "kind",
                &[
                    ("passes", Kind::Passes),
                    ("bytes", Kind::Bytes),
                    ("millibits_per_sample", Kind::MillibitsPerSample),
                    ("psnr_millidecibels", Kind::PsnrMillidecibels),
                ],
            )? {
                Kind::Passes => Self::Passes(targets(&fields, Some(u8::MAX))?),
                Kind::Bytes => Self::Bytes(targets(&fields, Some(u64::MAX))?),
                Kind::MillibitsPerSample => Self::MillibitsPerSample(targets(&fields, None)?),
                Kind::PsnrMillidecibels => {
                    Self::PsnrMillidecibels(targets(&fields, Some(u32::MAX))?)
                }
            },
        )
    }

    fn describe(&self) -> GeneralEncodeLayers<'_> {
        match self {
            Self::One => GeneralEncodeLayers::One,
            Self::Passes(passes) => GeneralEncodeLayers::Passes(passes),
            Self::Bytes(bytes) => GeneralEncodeLayers::Bytes(bytes),
            Self::MillibitsPerSample(rates) => GeneralEncodeLayers::MillibitsPerSample(rates),
            Self::PsnrMillidecibels(ratios) => GeneralEncodeLayers::PsnrMillidecibels(ratios),
        }
    }
}

/// The numbers of the layers, with `every_pass` for `null`.
fn targets<T: Copy + TryFrom<u64>>(
    fields: &Fields,
    every_pass: Option<T>,
) -> Result<Vec<T>, JsValue> {
    let values = fields.get_required("values")?;
    list(
        &fields.path("values"),
        &values,
        MAX_ENTRIES,
        |path, value| match every_pass {
            Some(every_pass) if value.is_null() => Ok(every_pass),
            _ => narrow(path, value),
        },
    )
}
