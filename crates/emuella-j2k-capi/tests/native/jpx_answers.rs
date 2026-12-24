// What the facade says of a JPX file, in the numbers of the C ABI: a line for
// each structure that the ABI fills in, with its fields after the prefix in
// their order, and a line for each result or refusal. `jpx.h` and the Rust tests
// write the same lines from what the ABI gives, and the two texts must agree.

/// The most pictures that are taken of one presentation, some of which have no
/// end.
pub const JPX_ANSWER_PICTURES: usize = 12;

/// Files that only options or the C ABI treat differently: one that needs an
/// intent for its ICC profile, and one of a layer in CMYK.
pub fn jpx_color_fixtures(profile: &[u8]) -> Vec<JpxFixture> {
    use emuella_j2k::{
        JpxCodestreamSource, JpxColorMethod, JpxColorSpecification, JpxComposition, JpxContents,
        JpxInstruction, JpxInstructionSet,
    };
    let stream = |components: usize| {
        JpxCodestreamSource::new(jpx_codestream(
            (3, 2),
            &vec![8; components],
            |component, x, y| (60 * component as u32 + 20 * x + 9 * y) as u16,
        ))
    };
    let any = JpxColorSpecification::new(JpxColorMethod::AnyIcc(profile.to_vec().into()));
    let mut any = JpxContents::new(vec![stream(3)], any);
    let shown = JpxInstructionSet::new(&[JpxInstruction::default()]).unwrap();
    any.composition = Some(JpxComposition::new(3, 2, vec![shown]));
    let cmyk = JpxContents::new(vec![stream(4)], jpx_color(12));
    [("any_icc", any), ("cmyk", cmyk)]
        .map(|(name, contents)| JpxFixture {
            name,
            bytes: emuella_j2k::write_jpx(&contents).unwrap(),
        })
        .into()
}

/// A small file that says it has billions of layers: a layer extension that
/// repeats one header, of a layer that is registered to a base codestream.
pub fn jpx_many_layers(profile: &[u8]) -> Vec<u8> {
    let write = |contents| emuella_j2k::write_jpx(&contents).unwrap();
    let presented = write(jpx_presented());
    let composition = &presented[jpx_find(&presented, b"comp")];
    let info = [u32::MAX, 0, 1, 0, 0].map(u32::to_be_bytes).concat();
    let registration = jpx_box(b"creg", &[0, 1, 0, 1, 0, 0, 1, 1, 0, 0]);
    let header = jpx_box(b"jplh", &registration);
    let extension = jpx_box(b"jclx", &[jpx_box(b"jlxi", &info), header].concat());
    [&write(jpx_described(profile))[..], composition, &extension].concat()
}

/// What the facade says of the last layer of a file.
pub fn jpx_last_layer_answer(bytes: &[u8]) -> String {
    let file = emuella_j2k::read_jpx(bytes, &emuella_j2k::JpxLimits::default()).unwrap();
    jpx_layer_answer(&file, file.layer_count() - 1)
}

/// Hexadecimal digits, after a letter so that none is a word of its own.
pub fn jpx_hex(bytes: &[u8]) -> String {
    let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
    format!("x{}", digits.collect::<String>())
}

/// The options that every layer and picture is asked for with: none, and ICC
/// profiles of any kind.
pub fn jpx_answer_options() -> [emuella_j2k::DecodeOptions; 2] {
    let any = emuella_j2k::DecodeOptions::default()
        .with_any_icc_profile(Some(
            emuella_j2k::IccRenderingIntent::MediaRelativeColorimetric,
        ))
        .with_icc_black_point_compensation(true);
    [emuella_j2k::DecodeOptions::default(), any]
}

fn jpx_refused(error: &emuella_j2k::J2kError) -> String {
    let [status, feature] = expected_refusal(error);
    format!("refused {status} {feature} {error}\n")
}

/// A decoded image, or its refusal.
pub fn jpx_image_answer(image: &Result<emuella_j2k::Image, emuella_j2k::J2kError>) -> String {
    let image = match image {
        Ok(image) => image,
        Err(error) => return jpx_refused(error),
    };
    let emuella_j2k::ImageData::Planes(planes) = &image.data else {
        panic!("a JPX image that is not planar");
    };
    let info = &image.info;
    let model = expected_color_model(info.color_model);
    let mut text = format!("image {model} {} {} {}\n", info.width, info.height, planes.len());
    for (component, plane) in image.component_info.iter().zip(planes) {
        let format = component.sample_format;
        let (bits, signed) = (format.bits_per_sample, u8::from(format.signed));
        text += &format!("plane {bits} {signed} {}\n", jpx_hex(plane));
    }
    text
}

fn jpx_set_answer(set: &emuella_j2k::JpxInstructionSet<'_>) -> String {
    let mut text = format!(
        "set {} {} {} {} {}\n",
        set.len(),
        set.tick,
        set.repeats.unwrap_or(0),
        u8::from(set.repeats.is_none()),
        set.reserved().unwrap_or(""),
    );
    for index in 0..set.len() {
        let Some(one) = set.instruction(index) else {
            text += "instruction 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1\n";
            continue;
        };
        let (width, height) = one.size.unwrap_or((0, 0));
        let crop = one.crop.map_or([0; 4], |crop| [crop.x, crop.y, crop.width, crop.height]);
        text += &format!(
            "instruction {} {} {width} {height} {} {} {} {} {} {} {} {} {} {} {} {} 0\n",
            one.offset.0,
            one.offset.1,
            crop[0],
            crop[1],
            crop[2],
            crop[3],
            one.life.unwrap_or(0),
            one.next_use,
            u8::from(one.size.is_some()),
            u8::from(one.crop.is_some()),
            u8::from(one.persist),
            u8::from(one.life.is_none()),
            one.rotation.quarter_turns,
            u8::from(one.rotation.flipped),
        );
    }
    text
}

fn jpx_file_answer(file: &emuella_j2k::JpxFile<'_>) -> String {
    use emuella_j2k::JpxRule;
    let requirements = &file.requirements;
    let composition = file.composition.as_ref();
    let own_sets = composition.map_or(0, |one| one.instruction_sets.len());
    let groups = || file.extensions.iter().flat_map(|one| &one.groups);
    let sets = own_sets + groups().map(|one| one.instruction_sets.len()).sum::<usize>();
    let mut text = format!(
        "file {} {} {} {} {} {} {} {} {} {} {} {sets} {own_sets} {} {} {} {} {} {} {} {} {} {}\n",
        requirements.fully_understand,
        requirements.display,
        file.departures().len(),
        file.compatible_brands.len(),
        requirements.standard.len() + requirements.vendor.len(),
        file.codestreams.len(),
        file.top_level_codestreams,
        file.layer_count(),
        file.layers,
        file.presentation_threads(),
        file.extensions.len(),
        file.data_references.len(),
        file.metadata.len(),
        file.minor_version,
        composition.map_or(0, |one| one.width),
        composition.map_or(0, |one| one.height),
        jpx_hex(&file.brand),
        u8::from(composition.is_some()),
        composition.and_then(|one| one.repeats).unwrap_or(0),
        u8::from(composition.is_some_and(|one| one.repeats.is_none())),
        jpx_hex(&file.compatible_brands.concat()),
    );
    for one in file.departures() {
        let rule = match one.rule {
            JpxRule::MinorVersion => 1,
            JpxRule::RequirementsAfterFileType => 2,
            JpxRule::FragmentsListed => 3,
            JpxRule::BaselineFragmentOrder => 4,
            JpxRule::BaselineHeaderPosition => 5,
            JpxRule::CrossReferencePlace => 6,
            JpxRule::ExtensionMetadataPlace => 7,
            _ => 255,
        };
        text += &format!(
            "departure {} {} {rule} {} {} ({})\n",
            one.offset,
            one.doubt.unwrap_or(0),
            u8::from(one.doubt.is_some()),
            one.rule,
            one.rule.clause(),
        );
    }
    for one in &requirements.standard {
        text += &format!("requirement {} {} {} 0\n", one.mask, jpx_hex(&[0; 16]), one.feature);
    }
    for one in &requirements.vendor {
        text += &format!("requirement {} {} 0 1\n", one.mask, jpx_hex(&one.id));
    }
    for one in &file.data_references {
        text += &format!("reference {one}\n");
    }
    let mut first = own_sets;
    for one in &file.extensions {
        text += &format!(
            "extension {} {} {} {} {} {} {} {} {} {} {}\n",
            one.first_codestream,
            one.first_layer,
            one.codestream_headers.len(),
            one.layer_headers.len(),
            one.groups.len(),
            one.threads,
            one.repetitions,
            one.frames.unwrap_or(0),
            one.start.unwrap_or(0),
            u8::from(one.frames.is_some()),
            u8::from(one.start.is_some()),
        );
        for group in &one.groups {
            let layers = &group.layer_headers;
            let count = group.instruction_sets.len();
            text += &format!("group {} {} {first} {count}\n", layers.start, layers.len());
            first += count;
        }
    }
    let own = composition.into_iter().flat_map(|one| &one.instruction_sets);
    for set in own.chain(groups().flat_map(|one| &one.instruction_sets)) {
        text += &jpx_set_answer(set);
    }
    text
}

fn jpx_codestream_answer(file: &emuella_j2k::JpxFile<'_>, index: usize) -> String {
    use emuella_j2k::{JpxChannelSource, JpxCodestream};
    let none = Vec::new();
    let (kind, offset, length, fragments) = match &file.codestreams[index] {
        JpxCodestream::Contiguous { offset, length } => (0, *offset, *length, &none),
        JpxCodestream::Fragmented(fragments) => (1, 0, 0, fragments),
        _ => (255, 0, 0, &none),
    };
    let image = file.image_header(index);
    let palette = file.palette(index);
    let mapping = file.component_mapping(index);
    let format = |one: Option<emuella_j2k::JpxSampleFormat>| {
        let (bits, signed) = one.map_or((0, 0), |one| (one.bits_per_sample, one.signed.into()));
        format!("{bits} {signed}")
    };
    let mut text = format!(
        "codestream {offset} {length} {} {} {} {} {} {} {} {} {kind} {} {} {} {} {} {} {}\n",
        fragments.len(),
        palette.map_or(0, |one| one.values.len()),
        mapping.map_or(0, |one| one.len()),
        image.map_or(0, |one| one.width),
        image.map_or(0, |one| one.height),
        image.map_or(0, |one| one.components),
        palette.map_or(0, |one| one.entries),
        palette.map_or(0, |one| one.columns.len()),
        u8::from(image.is_some()),
        format(image.and_then(|one| one.sample_format)),
        image.map_or(0, |one| one.compression_type),
        u8::from(image.is_some_and(|one| one.unknown_color_space)),
        u8::from(image.is_some_and(|one| one.intellectual_property)),
        u8::from(palette.is_some()),
        u8::from(mapping.is_some()),
    );
    for one in fragments {
        text += &format!("fragment {} {} {}\n", one.offset, one.length, one.data_reference);
    }
    for one in 0..image.map_or(0, |one| one.components) {
        text += &format!("component {}\n", format(file.component_format(index, one)));
    }
    if let Some(palette) = palette {
        for one in &palette.columns {
            text += &format!("column {}\n", format(Some(*one)));
        }
        text += &format!("palette {}\n", jpx_hex(&palette.values));
    }
    for one in mapping.unwrap_or_default() {
        let (component, column, kind) = match *one {
            JpxChannelSource::Component(component) => (component, 0, 0),
            JpxChannelSource::Palette { component, column } => (component, column, 1),
            _ => (0, 0, 255),
        };
        text += &format!("mapping {component} {column} {kind}\n");
    }
    match emuella_j2k::read_jpx_codestream(file, index) {
        Ok(bytes) => text + &format!("bytes {}\n", jpx_hex(&bytes)),
        Err(error) => text + &jpx_refused(&error),
    }
}

fn jpx_layer_answer(file: &emuella_j2k::JpxFile<'_>, index: usize) -> String {
    use emuella_j2k::{JpxChannelFormat, JpxColorMethod, JpxOpacity};
    let channels = file.channel_definitions(index);
    let formats = file.pixel_formats(index);
    let registration = file.registration(index);
    let (opacity, key_channels, key) = match file.opacity(index) {
        None => (0, 0, &[][..]),
        Some(JpxOpacity::LastChannel) => (1, 0, &[][..]),
        Some(JpxOpacity::PremultipliedLastChannel) => (2, 0, &[][..]),
        Some(JpxOpacity::ChromaKey { channels, values }) => (3, *channels, &values[..]),
        Some(_) => (255, 0, &[][..]),
    };
    let resolution = file.resolution(index);
    let capture = resolution.and_then(|one| one.capture);
    let display = resolution.and_then(|one| one.default_display);
    let grid = |one: Option<emuella_j2k::JpxGridResolution>| {
        one.map_or("0 0 0 0 0 0".to_owned(), |one| {
            format!(
                "{} {} {} {} {} {}",
                one.vertical_numerator,
                one.vertical_denominator,
                one.horizontal_numerator,
                one.horizontal_denominator,
                one.vertical_exponent,
                one.horizontal_exponent,
            )
        })
    };
    let codestreams = file.layer_codestreams(index);
    let colors = file.color_specifications(index);
    let mut text = format!(
        "layer {} {} {} {} {} {} {} {} {} {} {opacity} {key_channels} {} {} {} {} {}\n",
        codestreams.len(),
        colors.len(),
        channels.map_or(0, |one| one.len()),
        registration.map_or(0, |one| one.codestreams.len()),
        formats.map_or(0, |one| one.len()),
        key.len(),
        grid(capture),
        grid(display),
        registration.map_or(0, |one| one.grid.0),
        registration.map_or(0, |one| one.grid.1),
        u8::from(channels.is_some()),
        u8::from(registration.is_some()),
        u8::from(formats.is_some()),
        u8::from(capture.is_some()),
        u8::from(display.is_some()),
    );
    for one in codestreams {
        text += &format!("of {one}\n");
    }
    for one in colors {
        let mut id = [0; 16];
        let mut numbers = [0; 4];
        let mut full = false;
        let mut data = &[][..];
        let method = match &one.method {
            JpxColorMethod::Enumerated { space, parameters } => {
                numbers[0] = *space;
                data = &parameters[..];
                0
            }
            JpxColorMethod::RestrictedIcc(profile) => {
                data = &profile[..];
                1
            }
            JpxColorMethod::AnyIcc(profile) => {
                data = &profile[..];
                2
            }
            JpxColorMethod::Vendor { id: vendor, parameters } => {
                id = *vendor;
                data = &parameters[..];
                3
            }
            JpxColorMethod::Parameterized {
                primaries,
                transfer,
                matrix,
                full_range,
            } => {
                numbers = [0, *primaries, *transfer, *matrix].map(u32::from);
                full = *full_range;
                4
            }
            _ => 255,
        };
        let [space, primaries, transfer, matrix] = numbers;
        text += &format!(
            "color {} {} {space} {primaries} {transfer} {matrix} {method} {} {} {} {}\n",
            data.len(),
            jpx_hex(&id),
            one.precedence,
            one.approximation,
            u8::from(full),
            jpx_hex(data),
        );
    }
    for one in channels.unwrap_or_default() {
        text += &format!("channel {} {} {}\n", one.channel, one.kind, one.association);
    }
    text += &format!("key {}\n", jpx_hex(key));
    for one in registration.iter().flat_map(|one| &one.codestreams) {
        text += &format!(
            "registered {} {} {} {} {}\n",
            one.codestream, one.resolution.0, one.resolution.1, one.offset.0, one.offset.1,
        );
    }
    for one in formats.unwrap_or_default() {
        let (format, bits) = match one.format {
            JpxChannelFormat::Integer => (0, 0),
            JpxChannelFormat::Mantissa => (1, 0),
            JpxChannelFormat::Exponent => (2, 0),
            JpxChannelFormat::FixedPoint { fraction_bits } => (3, fraction_bits),
            JpxChannelFormat::FloatingPoint { mantissa_bits } => (4, mantissa_bits),
            _ => (255, 0),
        };
        text += &format!("pixel {} {bits} {format}\n", one.channel);
    }
    for options in &jpx_answer_options() {
        text += &jpx_image_answer(&emuella_j2k::decode_jpx_layer(file, index, options));
    }
    text
}

fn jpx_metadata_answer(file: &emuella_j2k::JpxFile<'_>, index: usize) -> String {
    use emuella_j2k::{JpxEntity, JpxMetadata, JpxMetadataPlace as Place};
    let one = &file.metadata[index];
    let mut id = [0; 16];
    let (contents, entities, data) = match &one.contents {
        JpxMetadata::Association => (0, 0, &[][..]),
        JpxMetadata::Group => (1, 0, &[][..]),
        JpxMetadata::NumberList(list) => (2, list.len(), &[][..]),
        JpxMetadata::Label(text) => (3, 0, text.as_bytes()),
        JpxMetadata::Identified { id: of, data } => {
            id = *of;
            (4, 0, &data[..])
        }
        JpxMetadata::Contents(data) => (5, 0, &data[..]),
        _ => (255, 0, &[][..]),
    };
    let (place, place_index, header) = match one.place {
        Place::File => (0, 0, 0),
        Place::Jp2Header => (1, 0, 0),
        Place::CodestreamHeader(index) => (2, index, 0),
        Place::LayerHeader(index) => (3, index, 0),
        Place::FragmentTable(index) => (4, index, 0),
        Place::MultipleCodestreams => (5, 0, 0),
        Place::LayerExtension(index) => (6, index, 0),
        Place::ExtensionCodestreamHeader { extension, header } => (7, extension, header),
        Place::ExtensionLayerHeader { extension, header } => (8, extension, header),
        _ => (255, 0, 0),
    };
    let mut text = format!(
        "metadata {} {entities} {} {place_index} {header} {} {} {contents} {place} {} {}\n",
        data.len(),
        one.parent.unwrap_or(0),
        jpx_hex(&id),
        jpx_hex(&one.box_type),
        u8::from(one.parent.is_some()),
        jpx_hex(data),
    );
    // The third is a repetition that no fixture has.
    for repetition in 0..3 {
        let Some(entities) = file.entities(index, repetition) else {
            text += "entities none\n";
            continue;
        };
        for one in entities {
            let (number, kind) = match one {
                JpxEntity::RenderedResult => (0, 0),
                JpxEntity::Codestream(number) => (number, 1),
                JpxEntity::Layer(number) => (number, 2),
                _ => (0, 255),
            };
            text += &format!("entity {number} {kind}\n");
        }
    }
    text
}

fn jpx_thread_answer(
    file: &emuella_j2k::JpxFile<'_>,
    thread: usize,
    options: &emuella_j2k::DecodeOptions,
) -> String {
    let limits = emuella_j2k::JpxFrameLimits::default();
    let pictures = match emuella_j2k::compose_jpx_thread(file, thread, options, &limits) {
        Ok(pictures) => pictures,
        Err(error) => return jpx_refused(&error),
    };
    let mut text = String::new();
    let mut last = "more\n";
    let mut pictures = pictures.fuse();
    for _ in 0..JPX_ANSWER_PICTURES {
        match pictures.next() {
            None => {
                last = "end\n";
                break;
            }
            Some(Err(error)) => text += &jpx_refused(&error),
            Some(Ok(one)) => {
                text += &format!(
                    "picture {} {} {} {}\n",
                    one.duration.unwrap_or(0),
                    one.start.unwrap_or(0),
                    u8::from(one.duration.is_some()),
                    u8::from(one.start.is_some()),
                );
                text += &jpx_image_answer(&Ok(one.image));
            }
        }
    }
    text + last
}

/// Everything that the facade says of `bytes`.
pub fn jpx_answers(bytes: &[u8]) -> String {
    let file = match emuella_j2k::read_jpx(bytes, &emuella_j2k::JpxLimits::default()) {
        Ok(file) => file,
        Err(error) => return jpx_refused(&error),
    };
    let mut text = jpx_file_answer(&file);
    for index in 0..file.codestreams.len() {
        text += &jpx_codestream_answer(&file, index);
    }
    for index in 0..file.layer_count() {
        text += &jpx_layer_answer(&file, index);
    }
    for index in 0..file.metadata.len() {
        text += &jpx_metadata_answer(&file, index);
    }
    // One more than there are, which is refused.
    for thread in 0..=file.presentation_threads() + 1 {
        for options in &jpx_answer_options() {
            text += &format!("thread {thread}\n");
            text += &jpx_thread_answer(&file, thread, options);
        }
    }
    text
}
