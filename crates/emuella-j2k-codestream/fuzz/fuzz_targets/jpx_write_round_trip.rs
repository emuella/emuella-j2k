#![no_main]

use emuella_j2k_core::{
    ColorModel, GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeOptions, ImageData, J2kError, JpxChannelDefinition,
    JpxChannelFormat, JpxChannelSource, JpxCodestreamGroup, JpxCodestreamHeader, JpxCodestreamItem,
    JpxCodestreamSource, JpxColorSpecification, JpxComposition, JpxContents, JpxCrop, JpxEntity,
    JpxFile, JpxFrameLimits, JpxGridResolution, JpxInstruction, JpxInstructionSet,
    JpxLayerExtension, JpxLayerHeader, JpxLimits, JpxMetadata, JpxMetadataBox, JpxMetadataPlace,
    JpxOpacity, JpxPalette, JpxPixelFormat, JpxRegisteredCodestream, JpxRegistration,
    JpxResolution, JpxRotation, JpxSampleFormat, compose_jpx, compose_jpx_thread, decode_jpx_layer,
    encode_general, read_jpx, read_jpx_codestream, write_jpx, write_jpx_into,
};
use libfuzzer_sys::fuzz_target;

#[path = "support/jpx.rs"]
mod jpx;

/// The bytes that choose the file, and zeros after them.
struct Choices<'a>(&'a [u8]);

impl Choices<'_> {
    fn byte(&mut self) -> u8 {
        self.0.split_off_first().copied().unwrap_or(0)
    }

    /// A number below `end`.
    fn below(&mut self, end: u8) -> u8 {
        self.byte() % end
    }

    /// A number from 1 to `most`.
    fn up_to(&mut self, most: u8) -> u32 {
        1 + u32::from(self.below(most))
    }

    /// One time in `count`, and not where the choices have run out.
    fn one_in(&mut self, count: u8) -> bool {
        self.below(count) == count - 1
    }

    /// A number that is as often small as large, and not zero.
    fn number(&mut self) -> u32 {
        let word = u32::from_be_bytes([(); 4].map(|()| self.byte()));
        (word >> self.below(32)).max(1)
    }

    fn axis(&mut self) -> (u16, u16, i8) {
        let mut part = || self.number() as u16 | 1;
        (part(), part(), self.byte().cast_signed())
    }

    fn resolution(&mut self) -> JpxGridResolution {
        let (vertical, horizontal) = (self.axis(), self.axis());
        JpxGridResolution {
            vertical_numerator: vertical.0,
            vertical_denominator: vertical.1,
            horizontal_numerator: horizontal.0,
            horizontal_denominator: horizontal.1,
            vertical_exponent: vertical.2,
            horizontal_exponent: horizontal.2,
        }
    }
}

/// What the channels of a layer are.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    colours: usize,
    /// By an Opacity box, by a Channel Definition box, or neither.
    opacity: Option<Told>,
    premultiplied: bool,
    /// Whether the channels are columns of a palette for the one component.
    palette: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Told {
    Opacity,
    Definitions,
}

impl Look {
    fn new(choices: &mut Choices<'_>) -> Self {
        Self {
            colours: if choices.one_in(2) { 3 } else { 1 },
            opacity: match choices.below(4) {
                0 | 1 => None,
                2 => Some(Told::Opacity),
                _ => Some(Told::Definitions),
            },
            premultiplied: choices.one_in(4),
            palette: choices.one_in(4),
        }
    }

    fn channels(self) -> usize {
        self.colours + usize::from(self.opacity.is_some())
    }

    fn header(self, choices: &mut Choices<'_>) -> JpxLayerHeader<'static> {
        let mut header = JpxLayerHeader::default();
        let space = if self.colours == 3 { 16 } else { 17 };
        let mut colour = JpxColorSpecification::enumerated(space);
        colour = colour.with_precedence(choices.byte().cast_signed());
        header.color_specifications = Some(vec![colour.with_approximation(1 + choices.below(4))]);
        match self.opacity {
            None => {}
            Some(Told::Opacity) if self.premultiplied => {
                header.opacity = Some(JpxOpacity::PremultipliedLastChannel);
            }
            Some(Told::Opacity) => header.opacity = Some(JpxOpacity::LastChannel),
            Some(Told::Definitions) => {
                let colours = 0..self.colours as u16;
                let colours = colours.map(|one| JpxChannelDefinition::new(one, 0, one + 1));
                let kind = 1 + u16::from(self.premultiplied);
                let opacity = JpxChannelDefinition::new(self.colours as u16, kind, 0);
                header.channel_definitions = Some(colours.chain([opacity]).collect());
            }
        }
        if choices.one_in(4) {
            let channels = 0..self.channels() as u16;
            let formats = channels.map(|one| JpxPixelFormat::new(one, JpxChannelFormat::Integer));
            header.pixel_formats = Some(formats.collect());
        }
        if choices.one_in(4) {
            header.resolution = Some(JpxResolution {
                capture: Some(choices.resolution()),
                default_display: choices.one_in(2).then(|| choices.resolution()),
            });
        }
        header
    }
}

/// What a header says of a codestream, and of each other that it is for.
#[derive(Clone)]
struct Form {
    look: Look,
    size: (u32, u32),
    /// The depth of each channel.
    depths: Vec<u8>,
    /// The entries for each channel when there is a palette.
    table: Vec<Vec<u32>>,
}

/// The depth of an index of a palette, of eight entries at most.
const INDEX_BITS: u8 = 3;

/// Numbers below `end`.
fn numbers(state: &mut u32, end: u32, count: usize) -> Vec<u32> {
    let next = |_| {
        *state = state.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        (*state >> 16) % end
    };
    (0..count).map(next).collect()
}

impl Form {
    fn new(look: Look, choices: &mut Choices<'_>) -> Self {
        let depths: Vec<_> = (0..look.channels())
            .map(|_| 1 + choices.below(12))
            .collect();
        let mut state = choices.number();
        let mut table = Vec::new();
        if look.palette {
            let entries = choices.up_to(1 << INDEX_BITS) as usize;
            let columns = depths.iter();
            table.extend(columns.map(|bits| numbers(&mut state, 1 << bits, entries)));
        }
        Self {
            look,
            size: (choices.up_to(9), choices.up_to(9)),
            depths,
            table,
        }
    }

    fn header(&self) -> JpxCodestreamHeader<'static> {
        let mut header = JpxCodestreamHeader::default();
        let Some(entries) = self.table.first().map(Vec::len) else {
            return header;
        };
        let mut values = Vec::new();
        for entry in 0..entries {
            for (column, bits) in self.table.iter().zip(&self.depths) {
                let bytes = usize::from(bits.div_ceil(8));
                values.extend_from_slice(&column[entry].to_be_bytes()[4 - bytes..]);
            }
        }
        let depths = self.depths.iter();
        let columns = depths.map(|bits| JpxSampleFormat::new(*bits, false));
        header.palette = Some(JpxPalette::new(entries as u16, columns.collect(), values));
        let columns = (0..self.depths.len() as u8).map(|column| JpxChannelSource::Palette {
            component: 0,
            column,
        });
        header.component_mapping = Some(columns.collect());
        header
    }
}

/// A codestream, and the layer that it is alone.
struct Part {
    form: Form,
    bytes: Vec<u8>,
    /// The samples of each channel of the layer.
    channels: Vec<Vec<u32>>,
}

impl Part {
    fn new(form: Form, choices: &mut Choices<'_>) -> Self {
        let size = form.size;
        let points = (size.0 * size.1) as usize;
        let mut state = choices.number();
        let (channels, components);
        if let Some(entries) = form.table.first().map(Vec::len) {
            let indexes = numbers(&mut state, entries as u32, points);
            let columns = form.table.iter().map(|column| {
                let samples = indexes.iter().map(|index| column[*index as usize]);
                samples.collect()
            });
            channels = columns.collect();
            components = vec![(INDEX_BITS, native(INDEX_BITS, &indexes))];
        } else {
            let depths = form.depths.iter();
            channels = depths
                .map(|bits| numbers(&mut state, 1 << bits, points))
                .collect::<Vec<_>>();
            let depths = form.depths.iter().zip(&channels);
            components = depths
                .map(|(bits, plane)| (*bits, native(*bits, plane)))
                .collect();
        }
        let components: Vec<_> = components
            .iter()
            .map(|(bits, plane)| {
                let stride = size.0 as usize * usize::from(bits.div_ceil(8));
                GeneralEncodeComponent::new(*bits, false, plane, stride)
            })
            .collect();
        let passes = GeneralEncodeHtPasses::Refinement;
        let coding = GeneralEncodeOptions::default()
            .with_decomposition_levels(choices.below(3))
            .with_block_coder(match choices.below(3) {
                0 => GeneralEncodeBlockCoder::Classic,
                1 => GeneralEncodeBlockCoder::HighThroughput(passes),
                _ => GeneralEncodeBlockCoder::Mixed(passes),
            });
        let image = GeneralEncodeImage::new(size.0, size.1, &components);
        Self {
            form,
            bytes: encode_general(&image, &coding).expect("a sound image"),
            channels,
        }
    }

    /// The image of the layer that this is alone.
    fn check(&self, file: &JpxFile<'_>, layer: usize) {
        let image = decode_jpx_layer(file, layer, &jpx::options()).expect("a written layer");
        let look = self.form.look;
        assert_eq!((image.info.width, image.info.height), self.form.size);
        let depths = self.form.depths.iter();
        let mut expected: Vec<_> = depths
            .zip(&self.channels)
            .map(|(bits, plane)| native(*bits, plane))
            .collect();
        let model = match (look.colours, look.opacity) {
            (1, None) => ColorModel::Grayscale,
            (_, None) => ColorModel::Rgb,
            _ if look.premultiplied => ColorModel::RgbaPremultiplied,
            _ => ColorModel::Rgba,
        };
        if self.channels.len() == 2 {
            expected.splice(..0, [expected[0].clone(), expected[0].clone()]);
        }
        assert_eq!(image.info.color_model, model);
        assert!(image.data == ImageData::Planes(expected), "layer {layer}");
    }

    fn source(&self, choices: &mut Choices<'_>) -> JpxCodestreamSource<'_> {
        let source = JpxCodestreamSource::new(&self.bytes[..]);
        if !choices.one_in(3) {
            return source;
        }
        let mut left = self.bytes.len() as u32;
        let mut pieces = Vec::new();
        while left > 0 && pieces.len() < 3 {
            let piece = 1 + choices.number() % left;
            pieces.push(piece);
            left -= piece;
        }
        if left > 0 {
            pieces.push(left);
        }
        source.with_pieces(pieces)
    }
}

/// Samples as they are in a plane.
fn native(bits: u8, plane: &[u32]) -> Vec<u8> {
    let bytes = usize::from(bits.div_ceil(8));
    let samples = plane.iter().map(|sample| sample.to_le_bytes());
    samples
        .flat_map(|sample| sample.into_iter().take(bytes))
        .collect()
}

/// Instructions for layers of `sizes`, each used once or, by the instruction
/// after it, twice. All of them have a life if `lasting`.
fn instructions(
    choices: &mut Choices<'_>,
    sizes: &[(u32, u32)],
    lasting: bool,
) -> Vec<JpxInstruction> {
    let [scaled, cropped] = [(); 2].map(|()| choices.one_in(3));
    let mut all = Vec::new();
    for &size in sizes {
        let again = choices.one_in(4);
        for use_again in [again, false].into_iter().take(1 + usize::from(again)) {
            let life = match choices.below(4) {
                0 if !lasting => Some(0),
                1 if !lasting && choices.one_in(4) => None,
                _ => Some(choices.up_to(50)),
            };
            let offset = (choices.below(8).into(), choices.below(8).into());
            let mut one = JpxInstruction::default()
                .with_offset(offset)
                .with_persist(!choices.one_in(3))
                .with_life(life)
                .with_next_use(use_again.into());
            if choices.one_in(3) {
                let turns = choices.below(4);
                one = one.with_rotation(JpxRotation::new(turns, choices.one_in(2)));
            }
            if scaled {
                one = one.with_size((choices.up_to(12), choices.up_to(12)));
            }
            if cropped {
                let mut cut = |size: u32| {
                    let start = u32::from(choices.byte()) % size;
                    (start, 1 + u32::from(choices.byte()) % (size - start))
                };
                let (across, down) = (cut(size.0), cut(size.1));
                one = one.with_crop(JpxCrop::new(across.0, down.0, across.1, down.1));
            }
            all.push(one);
        }
    }
    all
}

/// One set of `instructions`, or several that go through them in turn, with
/// their ticks.
fn sets(
    choices: &mut Choices<'_>,
    instructions: &[JpxInstruction],
) -> Vec<JpxInstructionSet<'static>> {
    let length = 1 + usize::from(choices.byte()) % instructions.len();
    let sets = instructions.chunks(length).map(|chunk| {
        let set = JpxInstructionSet::new(chunk).expect("instructions of one kind");
        match set.tick {
            0 => set,
            _ => set.with_tick(choices.up_to(20)),
        }
    });
    sets.collect()
}

/// Boxes at `place`, with `numbers` for lists of codestreams and layers.
fn describe(
    choices: &mut Choices<'_>,
    place: JpxMetadataPlace,
    numbers: &[JpxEntity],
    all: &mut Vec<JpxMetadataBox<'static>>,
) {
    let mut add = |kind: &[u8; 4], contents: JpxMetadata<'static>, parent: Option<usize>| {
        let one = JpxMetadataBox::new(place, *kind, contents);
        all.push(match parent {
            Some(parent) => one.with_parent(parent),
            None => one,
        });
        all.len() - 1
    };
    let xml = || JpxMetadata::Contents((&b"<a/>"[..]).into());
    for _ in 0..choices.below(3) {
        match choices.below(5) {
            0 => _ = add(b"xml ", xml(), None),
            1 => {
                let data = vec![7; choices.below(20).into()].into();
                _ = add(b"uuid", JpxMetadata::Identified { id: [9; 16], data }, None);
            }
            2 => {
                let group = add(b"grp ", JpxMetadata::Group, None);
                add(b"xml ", xml(), Some(group));
                add(
                    b"jp2i",
                    JpxMetadata::Contents(vec![0; 3].into()),
                    Some(group),
                );
            }
            _ => {
                let outer = add(b"asoc", JpxMetadata::Association, None);
                let count = 1 + usize::from(choices.below(3));
                let first = usize::from(choices.byte()) % (numbers.len() - count + 1);
                let list = numbers[first..first + count].to_vec();
                add(b"nlst", JpxMetadata::NumberList(list), Some(outer));
                let inner = add(b"asoc", JpxMetadata::Association, Some(outer));
                add(b"lbl ", JpxMetadata::Label("\u{e9}tat".into()), Some(inner));
                add(b"xml ", xml(), Some(inner));
            }
        }
    }
}

/// Change something that may make the file unsound.
fn spoil(contents: &mut JpxContents<'_>, choices: &mut Choices<'_>) {
    let number = choices.number();
    let small = choices.below(6);
    let codestream = usize::from(small).min(contents.codestreams.len() - 1);
    match choices.below(20) {
        0 => _ = contents.codestreams.pop(),
        1 => _ = contents.codestream_headers.pop(),
        2 => _ = contents.layer_headers.pop(),
        3 => contents.baseline = true,
        4 => contents.composition = None,
        5 => _ = contents.extensions.pop(),
        6 => contents.piece_order.push((codestream, small.into())),
        7 => _ = contents.piece_order.pop(),
        8 => contents.codestreams[codestream].pieces.push(number),
        9 => {
            let bytes = contents.codestreams[codestream].bytes.to_mut();
            let at = number as usize % bytes.len();
            bytes[at] = choices.byte();
        }
        10 => {
            let spaces = [0, 1, 12, 14, 15, 18, 21, number];
            let one = JpxColorSpecification::enumerated(spaces[usize::from(choices.below(8))]);
            contents.default_layer_header.color_specifications = Some(vec![one]);
        }
        11 => {
            let one = JpxChannelDefinition::new(small.into(), choices.below(3).into(), 1);
            contents.default_layer_header.channel_definitions = Some(vec![one]);
        }
        12 => {
            let header = &mut contents.default_layer_header;
            header.opacity = Some(JpxOpacity::PremultipliedLastChannel);
        }
        13 => {
            contents.default_codestream_header.component_mapping =
                Some(vec![JpxChannelSource::Component(small.into())]);
        }
        14 => {
            if let Some(one) = contents.metadata.last_mut() {
                one.place = JpxMetadataPlace::LayerHeader(small.into());
            }
        }
        15 => {
            if let Some(one) = contents.extensions.last_mut() {
                one.repetitions = number;
            }
        }
        16 => {
            if let Some(one) = contents.layer_headers.last_mut() {
                let place =
                    JpxRegisteredCodestream::new(small.into(), (1, choices.below(3)), (0, 0));
                one.registration = Some(JpxRegistration::new((1, 1), vec![place]));
            }
        }
        17 => contents.stated_features.push(number as u16),
        18 => {
            let mut signature = vec![choices.below(8), choices.below(3)];
            signature.extend((0..usize::from(choices.below(60))).map(|_| choices.byte()));
            contents.metadata.push(JpxMetadataBox::new(
                JpxMetadataPlace::File,
                *b"chck",
                JpxMetadata::Contents(signature.into()),
            ));
        }
        _ => {
            if let Some(composition) = &mut contents.composition {
                let one = JpxInstruction::default().with_next_use(small.into());
                composition
                    .instruction_sets
                    .extend(JpxInstructionSet::new(&[one]));
            }
        }
    }
}

// The input chooses codestreams of one to nine samples a side, in grey or
// colour, with or without opacity and a palette, and what the file has beside
// them: headers, a registration, pieces, groups, a composition, an extension
// with a thread for each of its layers, and metadata. The file is written, has
// what it was written from, and each layer that is a codestream alone has its
// samples. The threads give the pictures that the instructions make. Then the
// description is changed: what is still written is read, and what is not is
// refused by a rule. Then the file is damaged, and may not be read.
fuzz_target!(|data: &[u8]| {
    let mut choices = Choices(data);
    let top = 1 + usize::from(choices.below(3));
    let look = Look::new(&mut choices);
    // Each repetition of an extension has codestreams of its own.
    let extended = usize::from(choices.below(3));
    let repetitions = if extended == 0 {
        0
    } else {
        1 + usize::from(choices.below(2))
    };
    let alike = choices.one_in(2);
    let mut parts: Vec<Part> = Vec::new();
    for index in 0..top + extended * repetitions {
        // What an extension repeats is as its header says each time.
        let form = match index.checked_sub(extended) {
            Some(before) if before >= top => parts[before].form.clone(),
            _ if alike => Form::new(look, &mut choices),
            _ => Form::new(Look::new(&mut choices), &mut choices),
        };
        let part = Part::new(form, &mut choices);
        parts.push(part);
    }

    let mut contents = JpxContents::default();
    contents.default_layer_header.color_specifications =
        Some(vec![JpxColorSpecification::enumerated(17)]);
    let grouped = if choices.one_in(3) {
        parts.len() - top
    } else {
        0
    };
    let sources: Vec<_> = parts.iter().map(|part| part.source(&mut choices)).collect();
    let (first, last) = sources.split_at(parts.len() - grouped);
    contents.codestreams = first.to_vec();
    if !last.is_empty() {
        let mut items: Vec<_> = last
            .iter()
            .cloned()
            .map(JpxCodestreamItem::Codestream)
            .collect();
        if choices.one_in(2) {
            let inner = items.split_off(items.len() / 2);
            items.push(JpxCodestreamItem::Group(JpxCodestreamGroup::new(inner)));
        }
        contents.codestream_groups = vec![JpxCodestreamGroup::new(items)];
    }
    if choices.one_in(2) {
        let pieces = sources.iter().enumerate();
        let pieces =
            pieces.flat_map(|(at, one)| (0..one.pieces.len()).map(move |piece| (at, piece)));
        contents.piece_order = pieces.collect();
        for at in 1..contents.piece_order.len() {
            let other = usize::from(choices.byte()) % (at + 1);
            contents.piece_order.swap(at, other);
        }
    }
    let headers = |range: std::ops::Range<usize>, choices: &mut Choices<'_>| {
        let parts = parts[range].iter();
        let headers = parts.map(|part| (part.form.header(), part.form.look.header(choices)));
        headers.unzip::<_, _, Vec<_>, Vec<_>>()
    };
    (contents.codestream_headers, contents.layer_headers) = headers(0..top, &mut choices);

    let mut sizes: Vec<_> = parts.iter().map(|part| part.form.size).collect();
    // A layer more, of the first channel of one codestream where another is
    // too, on a grid of as many points or of half as many.
    let registered = extended == 0 && choices.one_in(3);
    let mut both = None;
    if registered {
        let alone = |number: usize| JpxRegisteredCodestream::new(number as u16, (1, 1), (0, 0));
        for (number, header) in contents.layer_headers.iter_mut().enumerate() {
            header.registration = Some(JpxRegistration::new((1, 1), vec![alone(number)]));
        }
        if top > 1 {
            let step = choices.below(2) + 1;
            let first = usize::from(choices.below(top as u8 - 1));
            let [one, other] = [&parts[first], &parts[first + 1]];
            let mut second = alone(first + 1);
            second.resolution = (step, step);
            let mut header = JpxLayerHeader::default();
            header.registration = Some(JpxRegistration::new((1, 1), vec![alone(first), second]));
            let channels = 0..(one.channels.len() + other.channels.len()) as u16;
            let definitions = channels.map(|channel| match channel {
                0 => JpxChannelDefinition::new(0, 0, 1),
                _ => JpxChannelDefinition::new(channel, u16::MAX, u16::MAX),
            });
            header.channel_definitions = Some(definitions.collect());
            contents.layer_headers.push(header);
            let covered = |one: u32, other: u32| one.min(other * u32::from(step));
            let size = (
                covered(one.form.size.0, other.form.size.0),
                covered(one.form.size.1, other.form.size.1),
            );
            let (bits, plane) = (one.form.depths[0], &one.channels[0]);
            let rows = plane.chunks(one.form.size.0 as usize).take(size.1 as usize);
            let cut = rows.flat_map(|row| &row[..size.0 as usize]).copied();
            both = Some((size, native(bits, &cut.collect::<Vec<_>>())));
            sizes.push(size);
        }
    }
    let composed = extended != 0 || choices.one_in(2);
    if composed {
        let used = instructions(
            &mut choices,
            &sizes[..top + usize::from(both.is_some())],
            false,
        );
        let sets = sets(&mut choices, &used);
        let size = (choices.up_to(16), choices.up_to(16));
        let composition = JpxComposition::new(size.0, size.1, sets);
        contents.composition = Some(composition.with_repeats(Some(choices.below(255))));
    }
    // The start of the extension, and the lives of the instructions of each of
    // its groups.
    let mut threads = Vec::new();
    let start = choices.number() >> 8;
    if extended != 0 {
        let (codestream_headers, layer_headers) = headers(top..top + extended, &mut choices);
        let groups = layer_headers.into_iter().zip(&sizes[top..]);
        let groups = groups.map(|(header, size)| {
            let mut used = instructions(&mut choices, &[*size], true);
            used.truncate(1);
            used[0].next_use = 0;
            let mut set = JpxInstructionSet::new(&used).expect("one instruction");
            set = set.with_repeats(Some(repetitions as u16 - 1));
            threads.push(used[0].life);
            (vec![header], vec![set])
        });
        let extension =
            JpxLayerExtension::new(repetitions as u32, codestream_headers, groups.collect());
        let frames = Some(repetitions as u32);
        contents.extensions = vec![extension.with_timing(start, frames)];
    }

    let mut numbers = vec![JpxEntity::RenderedResult];
    for number in 0..top as u32 {
        numbers.extend([JpxEntity::Codestream(number), JpxEntity::Layer(number)]);
    }
    let mut places = vec![JpxMetadataPlace::File, JpxMetadataPlace::Jp2Header];
    places.push(JpxMetadataPlace::CodestreamHeader(top - 1));
    places.push(JpxMetadataPlace::LayerHeader(0));
    if extended != 0 {
        places.push(JpxMetadataPlace::LayerExtension(0));
        places.push(JpxMetadataPlace::ExtensionLayerHeader {
            extension: 0,
            header: extended - 1,
        });
    }
    let mut metadata = Vec::new();
    for place in places {
        describe(&mut choices, place, &numbers, &mut metadata);
    }
    contents.metadata = metadata;
    let xml = |one: &JpxMetadataBox<'_>| one.box_type == *b"xml ";
    if contents.metadata.iter().any(xml) && choices.one_in(4) {
        contents.stated_features = vec![[36, 37, 38, 67][usize::from(choices.below(4))]];
    }

    let mut file = write_jpx(&contents).expect("a sound description");
    let mut same = vec![0; file.len()];
    assert_eq!(write_jpx_into(&contents, &mut same), Ok(file.len()));
    assert!(same == file);
    let read = read_jpx(&file, &JpxLimits::default()).expect("a written file");
    assert!(read.departures().is_empty());
    assert_eq!(read.codestreams.len(), parts.len());
    assert_eq!(
        read.layer_count(),
        parts.len() + usize::from(both.is_some())
    );
    assert_eq!(read.metadata.len(), contents.metadata.len());
    assert_eq!(read.layer_headers, contents.layer_headers);
    assert_eq!(read.composition, contents.composition);
    for (index, part) in parts.iter().enumerate() {
        let bytes = read_jpx_codestream(&read, index).expect("a written codestream");
        assert!(*bytes == part.bytes[..]);
        assert_eq!(read.layer_codestreams(index), [index]);
        part.check(&read, index);
    }
    if let Some((size, plane)) = both {
        let image = decode_jpx_layer(&read, parts.len(), &jpx::options()).expect("a sound layer");
        assert_eq!((image.info.width, image.info.height), size);
        assert!(image.data == ImageData::Planes(vec![plane]));
    }
    let limits = JpxFrameLimits::default();
    if composed {
        let frames = compose_jpx(&read, &jpx::options(), &limits).expect("a written composition");
        let frames = frames.map(|frame| frame.expect("a sound picture"));
        // Every picture but the last is shown for a time, or until the user
        // goes on.
        let lives: Vec<_> = frames.map(|frame| frame.duration).collect();
        let last = lives.len().saturating_sub(1);
        assert!(lives[..last].iter().all(|life| *life != Some(0)));
    }
    assert_eq!(read.presentation_threads(), threads.len());
    for (life, thread) in threads.iter().zip(1..) {
        let frames = compose_jpx_thread(&read, thread, &jpx::options(), &limits);
        let frames = frames
            .expect("a written thread")
            .map(|frame| frame.expect("a sound picture"));
        let frames: Vec<_> = frames.collect();
        let own = &frames[frames.len() - repetitions..];
        let life = u64::from(life.expect("a life"));
        for (frame, repetition) in own.iter().zip(0..) {
            assert_eq!(frame.duration, Some(life));
            assert_eq!(frame.start, Some(u64::from(start) + repetition * life));
        }
    }
    jpx::walk(&file);

    for _ in 0..1 + choices.below(3) {
        spoil(&mut contents, &mut choices);
        if contents.codestreams.is_empty() {
            assert!(write_jpx(&contents).is_err());
            return;
        }
        match write_jpx(&contents) {
            Ok(bytes) => jpx::walk(&bytes),
            Err(error) => {
                assert!(
                    matches!(
                        error,
                        J2kError::InvalidParameter { .. }
                            | J2kError::InvalidInput { .. }
                            | J2kError::TruncatedInput { .. }
                            | J2kError::Unsupported { .. }
                    ),
                    "{error}"
                );
            }
        }
    }

    for _ in 0..1 + choices.below(4) {
        let at = choices.number() as usize % file.len();
        file[at] = choices.byte();
    }
    if choices.one_in(4) {
        file.truncate(choices.number() as usize % file.len());
    }
    jpx::walk(&file);
});
