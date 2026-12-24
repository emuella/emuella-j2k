//! JPX files of several pictures: the layers, the times and the metadata that
//! the options of `encode` describe.
//!
//! Each input is a codestream, and a compositing layer unless `--codestreams`
//! says which are. What an option before `--layer` says is of every layer, and
//! what one after it says is of that layer alone.

use super::file::{Description, FileOptions};
use super::values::{choice, list, pair};
use crate::arguments::{Arguments, number, set};
use crate::source::{Kind, Source};
use emuella_j2k_core::{
    ComponentLayout, DecodeMode, DecodeOptions, FileChannelAssociation, FileChannelDefinition,
    FileChannelKind, FileColor, FileMetadata, GridResolution, InspectOptions, JpxChannelDefinition,
    JpxChannelSource, JpxCodestreamHeader, JpxCodestreamSource, JpxColorMethod,
    JpxColorSpecification, JpxComposition, JpxContents, JpxCrop, JpxEntity, JpxGridResolution,
    JpxImageHeader, JpxInstruction, JpxInstructionSet, JpxLayerHeader, JpxMetadata, JpxMetadataBox,
    JpxMetadataPlace, JpxPalette, JpxRegisteredCodestream, JpxRegistration, JpxResolution,
    JpxRotation, JpxSampleFormat, PartialDecodeOptions, decode_partial_component_info,
    decode_shape, inspect, write_jpx,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Most entries of all lists of a file to write, as in the other adapters.
/// What is said of every layer counts for each: a short command line can say
/// much of many layers.
const MAX_ENTRIES: usize = 1 << 20;

/// How many entries the lists of a file may still have.
struct Entries(usize);

impl Entries {
    fn take(&mut self, count: usize) -> Result<(), String> {
        self.0 = self.0.checked_sub(count).ok_or_else(|| {
            format!("the lists of a file have at most {MAX_ENTRIES} entries together")
        })?;
        Ok(())
    }
}

/// The options that only a JPX file has.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct JpxOptions {
    canvas: Option<(u32, u32)>,
    repeat: Option<Option<u8>>,
    baseline: Option<()>,
    /// What the options before `--layer` say. Their description of a file is
    /// apart, since JP2 and JPH files have it too.
    every: LayerOptions,
    /// What those after it say, by the number of the layer.
    layers: BTreeMap<usize, (LayerOptions, FileOptions)>,
    /// The layer that options are of now.
    current: Option<usize>,
    /// The first of these options that was given.
    first: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct LayerOptions {
    codestreams: Option<Vec<u16>>,
    label: Option<String>,
    placing: Placing,
}

/// How a layer is shown, by the instruction that has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Placing {
    /// The milliseconds, or `None` within for a wait.
    time: Option<Option<u32>>,
    at: Option<(u32, u32)>,
    scale: Option<(u32, u32)>,
    crop: Option<JpxCrop>,
    turn: Option<JpxRotation>,
    keep: Option<bool>,
}

impl Placing {
    /// These, and those of `every` that are not among them.
    fn over(&self, every: &Self) -> Self {
        Self {
            time: self.time.or(every.time),
            at: self.at.or(every.at),
            scale: self.scale.or(every.scale),
            crop: self.crop.or(every.crop),
            turn: self.turn.or(every.turn),
            keep: self.keep.or(every.keep),
        }
    }
}

/// An input: a codestream, and what was read of the picture that it is of.
#[derive(Debug)]
pub(super) struct Input {
    path: PathBuf,
    codestream: Vec<u8>,
    /// Without its samples.
    source: Source,
    width: u32,
    height: u32,
    components: u16,
    /// Of the components, when stages of Part 2 make them, which the
    /// codestream does not say in a word.
    formats: Option<Vec<JpxSampleFormat>>,
}

impl Input {
    /// `source` is of the picture, or of no kind when `codestream` is what the
    /// input has.
    pub(super) fn new(path: &Path, codestream: Vec<u8>, source: Source) -> Result<Self, String> {
        let shape = Shape::of(path, &codestream)?;
        let formats = match shape.stages {
            false => None,
            true => {
                let components =
                    decode_partial_component_info(&codestream, &PartialDecodeOptions::default())
                        .map_err(|error| cannot_read(path, error))?;
                let components = components.iter().map(|one| {
                    let format = &one.sample_format;
                    JpxSampleFormat::new(format.bits_per_sample, format.signed)
                });
                Some(components.collect::<Vec<_>>())
            }
        };
        let components = formats.as_ref().map(|formats| formats.len());
        Ok(Self {
            path: path.to_owned(),
            codestream,
            source,
            width: shape.width,
            height: shape.height,
            components: components
                .and_then(|count| u16::try_from(count).ok())
                .unwrap_or(shape.components),
            formats,
        })
    }

    /// The channels of a layer of this alone.
    fn channels(&self) -> usize {
        self.source.channels(self.components.into())
    }
}

/// Whether `bytes` begin a raw codestream.
pub(super) fn is_codestream(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0x4f, 0xff, 0x51])
}

fn cannot_read(path: &Path, error: impl std::fmt::Display) -> String {
    format!("cannot read {}: {error}", path.display())
}

/// How large the picture of a codestream is, and its components.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shape {
    width: u32,
    height: u32,
    pub(super) components: u16,
    /// Component stages of Part 2 make its components.
    stages: bool,
}

impl Shape {
    /// What `codestream`, of the input at `path`, says of its picture.
    pub(super) fn of(path: &Path, codestream: &[u8]) -> Result<Self, String> {
        let metadata = inspect(codestream, &InspectOptions::default())
            .map_err(|error| cannot_read(path, error))?;
        let part2 = metadata.codestream.and_then(|codestream| codestream.part2);
        let stages = part2.is_some_and(|part2| part2.reconstructed_components.is_some());
        let (width, height, components) = match metadata.image {
            Some(image) => (image.width, image.height, image.components),
            // Inspection has no image whose components are not alike.
            None => {
                let options = DecodeOptions::default()
                    .with_mode(DecodeMode::Components)
                    .with_target_layout(ComponentLayout::Planar);
                let shape =
                    decode_shape(codestream, &options).map_err(|error| cannot_read(path, error))?;
                (shape.width, shape.height, shape.codestream_components)
            }
        };
        Ok(Self {
            width,
            height,
            components,
            stages,
        })
    }
}

impl JpxOptions {
    /// Take the value of the option `name`, if it is one of these, or if it is
    /// of a file and comes after `--layer`.
    pub(super) fn take(&mut self, name: &str, arguments: &mut Arguments) -> Result<bool, String> {
        if name == "--layer" {
            let layer = arguments.number(name)?;
            if self.layers.insert(layer, Default::default()).is_some() {
                return Err(format!("{name} {layer} is given twice"));
            }
            self.current = Some(layer);
            self.first.get_or_insert_with(|| name.to_owned());
            return Ok(true);
        }
        let layer = match self.current {
            None => &mut self.every,
            Some(layer) => {
                let (layer, file) = self.layers.entry(layer).or_default();
                if file.take(name, arguments)? {
                    return Ok(true);
                }
                layer
            }
        };
        let placing = &mut layer.placing;
        match name {
            "--baseline" => set(&mut self.baseline, name, ())?,
            "--canvas" => {
                let value = pair(&arguments.value(name)?, name)?;
                set(&mut self.canvas, name, value)?;
            }
            "--repeat" => {
                let value = match arguments.value(name)?.as_str() {
                    "forever" => None,
                    // The field has 255 for no end.
                    count => Some(
                        number(count, name)
                            .ok()
                            .filter(|count| *count < u8::MAX)
                            .ok_or_else(|| {
                                format!("{name}: {count:?} is not forever or 0 to 254")
                            })?,
                    ),
                };
                set(&mut self.repeat, name, value)?;
            }
            "--codestreams" if self.current.is_some() => {
                let value = arguments.list(name)?;
                set(&mut layer.codestreams, name, value)?;
            }
            "--codestreams" => return Err(format!("{name} comes after the --layer that it is of")),
            "--label" => {
                let value = arguments.value(name)?;
                set(&mut layer.label, name, value)?;
            }
            "--time" => {
                let value = match arguments.value(name)?.as_str() {
                    "wait" => None,
                    // The greatest life is a wait.
                    time => Some(
                        number(time, name)
                            .ok()
                            .filter(|time| *time < u32::MAX >> 1)
                            .ok_or_else(|| {
                                format!("{name}: {time:?} is not wait or 0 to 2147483646")
                            })?,
                    ),
                };
                set(&mut placing.time, name, value)?;
            }
            "--at" => {
                let [x, y] = arguments.numbers(name)?;
                set(&mut placing.at, name, (x, y))?;
            }
            "--scale" => {
                let value = pair(&arguments.value(name)?, name)?;
                set(&mut placing.scale, name, value)?;
            }
            "--crop" => {
                let [x, y, width, height] = arguments.numbers(name)?;
                set(&mut placing.crop, name, JpxCrop::new(x, y, width, height))?;
            }
            "--turn" => {
                let turns = [("0", 0), ("90", 1), ("180", 2), ("270", 3), ("flip", 4)];
                let parts = list(&arguments.value(name)?, |part| choice(part, name, &turns))?;
                let value = match parts[..] {
                    [turns @ 0..4] => JpxRotation::new(turns, false),
                    [4] => JpxRotation::new(0, true),
                    [turns @ 0..4, 4] => JpxRotation::new(turns, true),
                    _ => return Err(format!("{name} is DEGREES, flip or DEGREES,flip")),
                };
                set(&mut placing.turn, name, value)?;
            }
            "--keep" => {
                let value = arguments.value(name)?;
                let value = choice(&value, name, &[("on", true), ("off", false)])?;
                set(&mut placing.keep, name, value)?;
            }
            _ => return Ok(false),
        }
        self.first.get_or_insert_with(|| name.to_owned());
        Ok(true)
    }

    /// Refuse options that contradict each other, or that the output, which
    /// need not be a JPX file, has no place for.
    pub(super) fn check(&self, jpx: bool) -> Result<(), String> {
        if let (false, Some(name)) = (jpx, &self.first) {
            return Err(format!("{name} is for JPX files, and OUTPUT is not one"));
        }
        for (_, file) in self.layers.values() {
            file.check(false)?;
        }
        let grouped = self.layers.values();
        match grouped.filter(|(one, _)| one.codestreams.is_some()).count() {
            0 => Ok(()),
            count if count == self.layers.len() && self.layers.keys().copied().eq(0..count) => {
                Ok(())
            }
            _ => Err(
                "with --codestreams, every layer from --layer 0 on says which are its own"
                    .to_owned(),
            ),
        }
    }

    /// The files that the options name.
    pub(super) fn files(&self) -> impl Iterator<Item = &Path> {
        self.layers.values().flat_map(|(_, file)| file.files())
    }

    /// The numbers of the codestreams of each layer, of `count` codestreams.
    fn codestreams(&self, count: usize) -> Result<Vec<Vec<u16>>, String> {
        let given = self.layers.values();
        let given = given.filter_map(|(one, _)| one.codestreams.clone());
        let given = given.collect::<Vec<_>>();
        if given.is_empty() {
            if let Some(layer) = self.layers.keys().find(|layer| **layer >= count) {
                return Err(format!(
                    "--layer {layer}: the file has layers 0 to {}",
                    count - 1
                ));
            }
            let number = |index| u16::try_from(index).map(|number| vec![number]);
            return (0..count)
                .map(number)
                .collect::<Result<_, _>>()
                .map_err(|_| "a JPX file has at most 65535 codestreams here".to_owned());
        }
        for (layer, codestreams) in given.iter().enumerate() {
            if let Some(number) = codestreams.iter().find(|one| usize::from(**one) >= count) {
                return Err(format!(
                    "--codestreams of --layer {layer}: there is no input {number}, since they are 0 to {}",
                    count - 1
                ));
            }
        }
        Ok(given)
    }

    /// The description of layer `index` as a file has it, with what `every`
    /// layer has.
    fn file(&self, index: usize, every: &FileOptions) -> FileOptions {
        let none = FileOptions::default();
        let own = self.layers.get(&index).map_or(&none, |(_, file)| file);
        own.over(every)
    }

    /// Whether components 0 to 2 of input `index` are red, green and blue as
    /// far as the options and `kind`, of what was read, tell.
    pub(super) fn rgb(&self, index: usize, every: &FileOptions, kind: Kind) -> bool {
        let first = |(layer, own): (&usize, &(LayerOptions, FileOptions))| {
            let codestreams = own.0.codestreams.as_ref()?;
            (codestreams.first().copied().map(usize::from) == Some(index)).then_some(*layer)
        };
        let grouped = self
            .layers
            .values()
            .any(|(one, _)| one.codestreams.is_some());
        let layer = match grouped {
            true => self.layers.iter().find_map(first),
            false => Some(index),
        };
        layer.is_some_and(|layer| self.file(layer, every).rgb(kind))
    }

    /// Write the file of `inputs`, of which `every` describes each layer and
    /// the whole. `files` has the contents of the files that any option names.
    pub(super) fn write(
        &self,
        every: &FileOptions,
        inputs: &[Input],
        files: &BTreeMap<PathBuf, Vec<u8>>,
    ) -> Result<Vec<u8>, String> {
        let codestreams = self.codestreams(inputs.len())?;
        let mut entries = Entries(MAX_ENTRIES);
        // Each codestream, with its header and the columns of a palette.
        for input in inputs {
            let palette = input.source.palette.as_ref();
            let formats = input.formats.as_ref().map_or(0, Vec::len);
            entries.take(2 + formats + palette.map_or(0, |palette| 2 * palette.columns.len()))?;
        }
        let own = codestreams.iter().enumerate().map(|(index, numbers)| {
            let file = self.file(index, every);
            // A header with a colour, and an instruction in a set.
            entries.take(4 + numbers.len() + file.channel_count())?;
            Ok(file)
        });
        let own = own.collect::<Result<Vec<_>, String>>()?;
        let mut described = Vec::with_capacity(own.len());
        for (index, (file, numbers)) in own.iter().zip(&codestreams).enumerate() {
            let first = &inputs[usize::from(numbers[0])];
            let contents = file.files().map(|path| files[path].as_slice());
            let of = format!("layer {index}, of {}", first.path.display());
            let description = file
                .describe(&first.source, contents)
                .map_err(|error| format!("{of}: {error}"))?;
            let mut described_layer =
                Layer::new(&description).map_err(|error| format!("{of}: {error}"))?;
            let mut all = numbers.iter().map(|number| &inputs[usize::from(*number)]);
            let opacity = all.find(|input| input.source.opacity);
            if let Some(input) = opacity.filter(|_| numbers.len() > 1 && !file.has_channels()) {
                return Err(format!(
                    "layer {index} has several codestreams, and {} has opacity; say with --channels what each channel is",
                    input.path.display()
                ));
            }
            described_layer.count = numbers
                .iter()
                .map(|number| inputs[usize::from(*number)].channels())
                .sum();
            description
                .check_channels(described_layer.count)
                .map_err(|error| format!("{of}, {error}"))?;
            described.push(described_layer);
        }

        // The JP2 Header box has what the first layer is, for a reader that
        // shows that one alone.
        let first = &described[0];
        let sources = inputs.iter().map(|input| &input.codestream[..]);
        let sources = sources.map(JpxCodestreamSource::new).collect();
        let mut contents = JpxContents::new(sources, first.color.clone());
        contents.baseline = self.baseline.is_some();
        contents.default_layer_header.channel_definitions = first.channels.clone();
        // Nothing takes away a resolution of the JP2 Header box, so it has one
        // only when every layer has.
        let common = first.resolution;
        let common = common.filter(|_| described.iter().all(|layer| layer.resolution.is_some()));
        contents.default_layer_header.resolution = common;

        let palettes: Vec<_> = inputs.iter().map(header).collect();
        if palettes.iter().all(|palette| *palette == palettes[0]) {
            contents.default_codestream_header = palettes[0].clone();
        } else {
            contents.codestream_headers = palettes;
        }

        let registered = codestreams.iter().any(|numbers| numbers.len() > 1)
            || self
                .layers
                .values()
                .any(|(one, _)| one.codestreams.is_some());
        let headers = described.iter().zip(&codestreams).map(|(layer, numbers)| {
            let mut header = JpxLayerHeader::default();
            if layer.color != first.color {
                header.color_specifications = Some(vec![layer.color.clone()]);
            }
            if layer.channels != first.channels {
                // Nothing takes away the definitions of the JP2 Header box, so
                // a layer of colours alone says so.
                header.channel_definitions = Some(match &layer.channels {
                    Some(channels) => channels.clone(),
                    None => {
                        let count = layer.count.min(u16::MAX.into());
                        entries.take(count)?;
                        (0..count as u16)
                            .map(|channel| JpxChannelDefinition::new(channel, 0, channel + 1))
                            .collect()
                    }
                });
            }
            if layer.resolution != common {
                header.resolution = layer.resolution;
            }
            if registered {
                let all = numbers.iter();
                let all = all.map(|one| JpxRegisteredCodestream::new(*one, (1, 1), (0, 0)));
                header.registration = Some(JpxRegistration::new((1, 1), all.collect()));
            }
            Ok(header)
        });
        let headers = headers.collect::<Result<Vec<_>, String>>()?;

        self.describe(every, files, &mut contents)?;
        entries.take(contents.metadata.len())?;
        let in_header =
            |place: &JpxMetadataBox<'_>| matches!(place.place, JpxMetadataPlace::LayerHeader(_));
        if headers.iter().any(|one| *one != JpxLayerHeader::default())
            || contents.metadata.iter().any(in_header)
        {
            contents.layer_headers = headers;
        }
        contents.composition = self.composition(inputs, &codestreams)?;
        write_jpx(&contents).map_err(|error| error.to_string())
    }

    /// Add the metadata: of the whole at the top level of the file, and of a
    /// layer in its header.
    fn describe<'a>(
        &'a self,
        every: &'a FileOptions,
        files: &'a BTreeMap<PathBuf, Vec<u8>>,
        contents: &mut JpxContents<'a>,
    ) -> Result<(), String> {
        let label = |place, text: &str| {
            JpxMetadataBox::new(place, *b"lbl ", JpxMetadata::Label(text.to_owned()))
        };
        if let Some(text) = &self.every.label {
            let all = JpxMetadata::NumberList(vec![JpxEntity::RenderedResult]);
            let file = JpxMetadataPlace::File;
            contents.metadata = vec![
                JpxMetadataBox::new(file, *b"asoc", JpxMetadata::Association),
                JpxMetadataBox::new(file, *b"nlst", all).with_parent(0),
                label(file, text).with_parent(0),
            ];
        }
        let mut add = |place, file: &'a FileOptions| {
            let data = file.files().map(|path| files[path].as_slice());
            for one in file.metadata(data) {
                contents.metadata.push(metadata(place, one)?);
            }
            Ok::<_, String>(())
        };
        add(JpxMetadataPlace::File, every)?;
        for (index, (_, file)) in &self.layers {
            add(JpxMetadataPlace::LayerHeader(*index), file)?;
        }
        for (index, (layer, _)) in &self.layers {
            if let Some(text) = &layer.label {
                let place = JpxMetadataPlace::LayerHeader(*index);
                contents.metadata.push(label(place, text));
            }
        }
        Ok(())
    }

    /// The instructions, one for each layer in turn, when an option asks for
    /// any.
    fn composition(
        &self,
        inputs: &[Input],
        codestreams: &[Vec<u16>],
    ) -> Result<Option<JpxComposition<'static>>, String> {
        let none = Placing::default();
        let own = self.layers.values().map(|(layer, _)| &layer.placing);
        if self.canvas.is_none()
            && self.repeat.is_none()
            && self.every.placing == none
            && own.into_iter().all(|placing| *placing == none)
        {
            return Ok(None);
        }
        let mut canvas = (0, 0);
        let mut instructions = Vec::with_capacity(codestreams.len());
        for (index, numbers) in codestreams.iter().enumerate() {
            let own = self.layers.get(&index).map_or(&none, |one| &one.0.placing);
            let placing = own.over(&self.every.placing);
            // A layer is what all of its codestreams cover.
            let all = numbers.iter().map(|number| &inputs[usize::from(*number)]);
            let (width, height) = all.fold((u32::MAX, u32::MAX), |(width, height), input| {
                (width.min(input.width), height.min(input.height))
            });
            let part = placing.crop;
            let part = part.unwrap_or(JpxCrop::new(0, 0, width, height));
            let within = |start: u32, length, whole| {
                length != 0 && start.checked_add(length).is_some_and(|end| end <= whole)
            };
            if !within(part.x, part.width, width) || !within(part.y, part.height, height) {
                return Err(format!(
                    "--crop: layer {index} is of {width}x{height}, which does not have all of that part"
                ));
            }
            let turn = placing.turn.unwrap_or_default();
            let size = placing.scale.unwrap_or(match turn.quarter_turns % 2 {
                0 => (part.width, part.height),
                _ => (part.height, part.width),
            });
            if size.0 == 0 || size.1 == 0 {
                return Err(format!("--scale leaves nothing of layer {index}"));
            }
            let at = placing.at.unwrap_or_default();
            canvas.0 = canvas.0.max(at.0.saturating_add(size.0));
            canvas.1 = canvas.1.max(at.1.saturating_add(size.1));
            let mut instruction = JpxInstruction::default()
                .with_offset(at)
                .with_life(placing.time.unwrap_or(Some(0)))
                .with_persist(placing.keep.unwrap_or(true))
                .with_rotation(turn);
            instruction.size = placing.scale;
            instruction.crop = placing.crop;
            instructions.push(instruction);
        }
        let (width, height) = self.canvas.unwrap_or(canvas);
        // The instructions of one box all have a size or none has, and so with
        // a crop.
        let sets = instructions
            .chunk_by(|one, next| {
                (one.size.is_some(), one.crop.is_some())
                    == (next.size.is_some(), next.crop.is_some())
            })
            .map(JpxInstructionSet::new)
            .collect::<Option<Vec<_>>>()
            .ok_or("the layers cannot be placed so")?;
        let composition = JpxComposition::new(width, height, sets);
        Ok(Some(
            composition.with_repeats(self.repeat.unwrap_or(Some(0))),
        ))
    }
}

/// What a layer's header says of it.
struct Layer<'a> {
    color: JpxColorSpecification<'a>,
    channels: Option<Vec<JpxChannelDefinition>>,
    resolution: Option<JpxResolution>,
    /// How many channels it has.
    count: usize,
}

impl<'a> Layer<'a> {
    fn new(description: &Description<'a>) -> Result<Self, String> {
        let color = match description.color {
            FileColor::Grayscale => JpxColorSpecification::enumerated(17),
            FileColor::Srgb => JpxColorSpecification::enumerated(16),
            FileColor::Sycc => JpxColorSpecification::enumerated(18),
            FileColor::RestrictedIccProfile(profile) => {
                JpxColorSpecification::new(JpxColorMethod::RestrictedIcc(profile.into()))
            }
            FileColor::AnyIccProfile(profile) => {
                JpxColorSpecification::new(JpxColorMethod::AnyIcc(profile.into()))
            }
            _ => return Err("a layer of a JPX file has a colour; choose another --color".into()),
        };
        let channels = description.channels.iter().map(channel);
        let channels = channels.collect::<Result<Vec<_>, _>>()?;
        let resolution = description.resolution.map(|one| JpxResolution {
            capture: one.capture.map(grid),
            default_display: one.default_display.map(grid),
        });
        Ok(Self {
            color,
            channels: (!channels.is_empty()).then_some(channels),
            resolution,
            count: 0,
        })
    }
}

fn channel(one: &FileChannelDefinition) -> Result<JpxChannelDefinition, String> {
    let kind = match one.kind {
        FileChannelKind::Color => 0,
        FileChannelKind::Opacity => 1,
        FileChannelKind::PremultipliedOpacity => 2,
        FileChannelKind::Unspecified => u16::MAX,
        _ => return Err("--channels: a JPX file has no channel of that kind".to_owned()),
    };
    let association = match one.association {
        FileChannelAssociation::Image => 0,
        FileChannelAssociation::Color(color) => color,
        FileChannelAssociation::None => u16::MAX,
        _ => return Err("--channels: a JPX file has no such association".to_owned()),
    };
    Ok(JpxChannelDefinition::new(one.channel, kind, association))
}

fn grid(one: GridResolution) -> JpxGridResolution {
    JpxGridResolution {
        vertical_numerator: one.vertical_numerator,
        vertical_denominator: one.vertical_denominator,
        horizontal_numerator: one.horizontal_numerator,
        horizontal_denominator: one.horizontal_denominator,
        vertical_exponent: one.vertical_exponent,
        horizontal_exponent: one.horizontal_exponent,
    }
}

/// The palette of a picture that keeps one, and the channels that are made
/// from it. The library finds the rest, unless stages of Part 2 make the
/// components.
fn header(input: &Input) -> JpxCodestreamHeader<'static> {
    let mut header = JpxCodestreamHeader::default();
    if let Some(formats) = &input.formats {
        let alike = formats.iter().all(|one| *one == formats[0]);
        let format = alike.then(|| formats[0]);
        let (width, height, components) = (input.width, input.height, input.components);
        header.image = Some(JpxImageHeader::new(width, height, components, format));
        header.component_formats = (!alike).then(|| formats.clone());
    }
    if let Some(palette) = &input.source.palette {
        let columns = palette.columns.iter();
        let columns = columns.map(|one| JpxSampleFormat::new(one.bits_per_sample, one.signed));
        let columns: Vec<_> = columns.collect();
        let entries = palette.values.len() / columns.len().max(1);
        let lengths = columns.iter().cycle();
        let lengths = lengths.map(|one| usize::from(one.bits_per_sample).div_ceil(8));
        let values = palette.values.iter().zip(lengths);
        let values = values.flat_map(|(value, length)| {
            let bytes = value.to_be_bytes();
            bytes.into_iter().skip(bytes.len() - length)
        });
        let values: Vec<_> = values.collect();
        header.component_mapping = Some(
            (0..columns.len() as u8)
                .map(|column| JpxChannelSource::Palette {
                    component: 0,
                    column,
                })
                .collect(),
        );
        header.palette = Some(JpxPalette::new(entries as u16, columns, values));
    }
    header
}

fn metadata(place: JpxMetadataPlace, one: FileMetadata<'_>) -> Result<JpxMetadataBox<'_>, String> {
    let (kind, contents) = match one {
        FileMetadata::Xml(data) => (*b"xml ", JpxMetadata::Contents(data.into())),
        FileMetadata::Uuid { id, data } => {
            let data = data.into();
            (*b"uuid", JpxMetadata::Identified { id, data })
        }
        FileMetadata::IntellectualProperty(data) => (*b"jp2i", JpxMetadata::Contents(data.into())),
        _ => return Err("--uuid-info is for JP2 and JPH files".to_owned()),
    };
    Ok(JpxMetadataBox::new(place, kind, contents))
}
