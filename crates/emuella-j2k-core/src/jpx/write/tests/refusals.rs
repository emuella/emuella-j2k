//! Descriptions of files that would break a rule, each named by the clause that
//! has it, and codestreams that are none.

use super::*;

/// What is wrong with the refusal of `contents`, if it is not one whose
/// parameter or text is what `named` is.
fn other_than(contents: &JpxContents<'_>, named: &str) -> Option<String> {
    match write_jpx(contents) {
        Err(J2kError::InvalidParameter { parameter, message })
            if parameter == named || message.contains(named) =>
        {
            None
        }
        Err(J2kError::InvalidInput { message, .. }) if message.contains(named) => None,
        other => Some(std::format!("{named}: {:?}", other.map(|file| file.len()))),
    }
}

#[track_caller]
pub(super) fn refused(contents: &JpxContents<'_>, named: &str) {
    assert_eq!(other_than(contents, named), None);
}

/// Of a colour of which no text at hand says how many channels it has.
const PARAMETERISED: JpxColorMethod<'static> = JpxColorMethod::Parameterized {
    primaries: 1,
    transfer: 1,
    matrix: 0,
    full_range: true,
};

type Change = (&'static str, fn(&mut JpxContents<'_>));

/// Make each change to what `contents` gives alone, and find it refused.
#[track_caller]
fn all_refused<'a>(contents: impl Fn() -> JpxContents<'a>, changes: &[Change]) {
    write_jpx(&contents()).unwrap();
    let others = changes.iter().filter_map(|(named, change)| {
        let mut changed = contents();
        change(&mut changed);
        other_than(&changed, named)
    });
    assert_eq!(others.collect::<Vec<_>>(), Vec::<String>::new());
}

fn first_color<'c, 'a>(contents: &'c mut JpxContents<'a>) -> &'c mut JpxColorSpecification<'a> {
    let colors = contents.default_layer_header.color_specifications.as_mut();
    &mut colors.unwrap()[0]
}

/// The header of the first codestream alone.
fn own_header<'c, 'a>(contents: &'c mut JpxContents<'a>) -> &'c mut JpxCodestreamHeader<'a> {
    let headers = &mut contents.codestream_headers;
    if headers.is_empty() {
        headers.push(JpxCodestreamHeader::default());
    }
    &mut headers[0]
}

fn enumerated(space: u32, parameters: &'static [u8]) -> JpxColorMethod<'static> {
    JpxColorMethod::Enumerated {
        space,
        parameters: parameters.into(),
    }
}

fn image(contents: &JpxContents<'_>) -> JpxImageHeader {
    let file = write_jpx(contents).unwrap();
    read(&file).default_codestream_header.image.unwrap()
}

/// M.11.5 to M.11.7 (pages 187 to 207) and Part 1, I.5.3.
#[test]
fn headers_that_say_what_is_not_so_are_refused() {
    let stream = Stream::new((2, 1), &[plane(8, &[1, 2]), signed(8, &[3, 4])]);
    let contents = || {
        let mut contents = JpxContents::new(vec![source(&stream)], color(17));
        contents.default_layer_header.channel_definitions = Some(vec![
            JpxChannelDefinition::new(0, 0, 1),
            JpxChannelDefinition::new(1, u16::MAX, 0),
        ]);
        contents
    };
    all_refused(
        contents,
        &[
            ("no Opacity", |c| {
                c.default_layer_header.opacity = Some(JpxOpacity::LastChannel);
            }),
            ("no Codestream Registration", |c| {
                let one = JpxRegisteredCodestream::new(0, (1, 1), (0, 0));
                c.default_layer_header.registration = Some(JpxRegistration::new((1, 1), vec![one]));
            }),
            ("and not both", |c| {
                let mut header = c.default_layer_header.clone();
                header.opacity = Some(JpxOpacity::LastChannel);
                c.layer_headers = vec![header];
            }),
            ("codestream_headers", |c| {
                c.codestream_headers = vec![JpxCodestreamHeader::default(); 2];
            }),
            ("jplh boxes than codestreams", |c| {
                c.layer_headers = vec![JpxLayerHeader::default(); 2];
            }),
            ("one at least", |c| {
                c.default_layer_header.color_specifications = Some(vec![]);
            }),
            ("colr", |c| {
                c.default_layer_header.color_specifications = None
            }),
            ("not one that ISO/IEC 15444-2 lists", |c| {
                first_color(c).method = enumerated(2, &[]);
            }),
            ("parameters", |c| {
                first_color(c).method = enumerated(17, &[0; 4])
            }),
            ("APPROX", |c| first_color(c).approximation = 0),
            ("APPROX", |c| first_color(c).approximation = 5),
            ("color", |c| {
                first_color(c).method = JpxColorMethod::RestrictedIcc(vec![0; 200].into());
            }),
            ("color", |c| {
                first_color(c).method = JpxColorMethod::AnyIcc(vec![0; 200].into());
            }),
            ("no channel for a colour", |c| *first_color(c) = color(16)),
            ("colourspaces do not have", |c| {
                let header = &mut c.default_layer_header;
                header.channel_definitions.as_mut().unwrap()[0].association = 2;
            }),
            ("opacity channel has signed", |c| {
                let header = &mut c.default_layer_header;
                header.channel_definitions.as_mut().unwrap()[1].kind = 1;
            }),
            ("reserved channel type", |c| {
                let header = &mut c.default_layer_header;
                header.channel_definitions.as_mut().unwrap()[1].kind = 3;
            }),
            ("the layer does not have", |c| {
                let header = &mut c.default_layer_header;
                header.channel_definitions.as_mut().unwrap()[1].channel = 2;
            }),
            ("1 to 65535", |c| {
                c.default_layer_header.channel_definitions = Some(vec![]);
            }),
            ("one entry for each channel", |c| {
                c.default_layer_header.pixel_formats =
                    Some(vec![JpxPixelFormat::new(0, JpxChannelFormat::Integer)]);
            }),
            ("4095", |c| {
                let format = JpxChannelFormat::FixedPoint {
                    fraction_bits: 0x1000,
                };
                c.default_layer_header.pixel_formats = Some(vec![JpxPixelFormat::new(0, format)]);
            }),
            ("capture or a default", |c| {
                c.default_layer_header.resolution = Some(container::ResolutionBox {
                    capture: None,
                    default_display: None,
                });
            }),
            ("are not zero", |c| {
                let grid = container::GridResolution {
                    vertical_numerator: 1,
                    vertical_denominator: 1,
                    horizontal_numerator: 1,
                    horizontal_denominator: 0,
                    vertical_exponent: 0,
                    horizontal_exponent: 0,
                };
                c.default_layer_header.resolution = Some(container::ResolutionBox {
                    capture: Some(grid),
                    default_display: None,
                });
            }),
            ("1 to 255 columns", |c| {
                own_header(c).palette = Some(JpxPalette::new(1, vec![], vec![]));
            }),
            ("38 bits", |c| {
                let format = JpxSampleFormat::new(39, false);
                own_header(c).palette = Some(JpxPalette::new(1, vec![format], vec![0; 5]));
            }),
            ("has no cmap", |c| {
                let format = JpxSampleFormat::new(8, false);
                own_header(c).palette = Some(JpxPalette::new(1, vec![format], vec![0]));
            }),
            ("palette payload length", |c| {
                let format = JpxSampleFormat::new(8, false);
                own_header(c).palette = Some(JpxPalette::new(2, vec![format], vec![0]));
                own_header(c).component_mapping = Some(vec![JpxChannelSource::Palette {
                    component: 0,
                    column: 0,
                }]);
            }),
            ("size, components and formats", |c| {
                let format = Some(JpxSampleFormat::new(8, false));
                own_header(c).image = Some(JpxImageHeader::new(2, 1, 2, format));
            }),
            ("size, components and formats", |c| {
                own_header(c).image = Some(JpxImageHeader::new(1, 1, 2, None));
            }),
            ("size, components and formats", |c| {
                let format = Some(JpxSampleFormat::new(8, false));
                own_header(c).image = Some(JpxImageHeader::new(2, 1, 1, format));
            }),
            ("stated with the image header", |c| {
                c.default_codestream_header.component_formats =
                    Some(vec![JpxSampleFormat::new(8, false); 2]);
            }),
            ("intellectual property", |c| {
                c.default_codestream_header.image =
                    Some(JpxImageHeader::new(2, 1, 2, None).with_intellectual_property(true));
            }),
            ("stated_features", |c| c.stated_features = vec![36]),
            ("stated_features", |c| c.stated_features = vec![2]),
            ("vendor_features", |c| {
                c.vendor_features = vec![JpxVendorFeature::new([1; 16], true); 2];
            }),
            ("vendor_features", |c| {
                let ids = 0..70;
                let ids = ids.map(|id| JpxVendorFeature::new([id; 16], false));
                c.vendor_features = ids.collect();
            }),
            ("vendor_features", |c| {
                c.vendor_features = vec![JpxVendorFeature::new([1; 16], false)];
                first_color(c).method = JpxColorMethod::Vendor {
                    id: [1; 16],
                    parameters: vec![].into(),
                };
            }),
        ],
    );

    // Of another compression type there is no codestream here.
    let mut other = contents();
    let mut header = image(&other);
    header.compression_type = 1;
    other.default_codestream_header.image = Some(header);
    let error = write_jpx(&other).unwrap_err();
    assert!(matches!(error, J2kError::Unsupported { .. }), "{error}");
}

/// The key and the pixel formats have to fit the channels whatever is known of
/// the colours (M.11.7.6 and M.11.7.8, pages 204 and 207).
#[test]
fn channels_that_do_not_fit_are_refused_with_any_colour() {
    let stream = Stream::new((1, 1), &[plane(8, &[1]), plane(8, &[2]), plane(8, &[3])]);
    let methods = [
        enumerated(16, &[]),
        PARAMETERISED,
        JpxColorMethod::Vendor {
            id: [1; 16],
            parameters: vec![].into(),
        },
    ];
    let format = |c: &mut JpxContents<'_>, formats: [JpxChannelFormat; 3]| {
        let formats = [0, 1, 2].map(|one| JpxPixelFormat::new(one, formats[usize::from(one)]));
        c.default_layer_header.pixel_formats = Some(formats.into());
    };
    let key = |values: &[u8]| {
        let mut header = JpxLayerHeader::default();
        header.opacity = Some(JpxOpacity::ChromaKey {
            channels: 3,
            values: values.to_vec().into(),
        });
        vec![header]
    };
    let integer = JpxChannelFormat::Integer;
    for method in methods {
        let contents = || {
            let color = JpxColorSpecification::new(method.clone());
            let mut contents = JpxContents::new(vec![source(&stream)], color);
            contents.vendor_features = vec![JpxVendorFeature::new([1; 16], true)];
            contents
        };
        let mut changed = contents();
        changed.layer_headers = key(&[1, 2, 3]);
        write_jpx(&changed).unwrap();
        changed.layer_headers = key(&[1, 2]);
        refused(&changed, "length of the opct box");
        changed.layer_headers = key(&[1, 2, 3, 4]);
        refused(&changed, "more bytes");

        let fixed = |fraction_bits| JpxChannelFormat::FixedPoint { fraction_bits };
        let floating = |mantissa_bits| JpxChannelFormat::FloatingPoint { mantissa_bits };
        let mut changed = contents();
        format(&mut changed, [fixed(8), floating(6), integer]);
        write_jpx(&changed).unwrap();
        for one in [fixed(9), floating(7), floating(23)] {
            format(&mut changed, [integer, one, integer]);
            refused(&changed, "more bits than the samples");
        }
        format(&mut changed, [integer, JpxChannelFormat::Mantissa, integer]);
        refused(&changed, "no channel of exponents");
    }

    // One exponent for all of the image, and a channel of 12 bits.
    let stream = Stream::new((1, 1), &[plane(8, &[1]), plane(8, &[2]), plane(12, &[3])]);
    let mut contents = JpxContents::new(vec![source(&stream)], color(17));
    contents.default_layer_header.channel_definitions = Some(vec![
        JpxChannelDefinition::new(0, 0, 1),
        JpxChannelDefinition::new(1, 0, 0),
    ]);
    let (mantissa, exponent) = (JpxChannelFormat::Mantissa, JpxChannelFormat::Exponent);
    format(&mut contents, [mantissa, exponent, integer]);
    write_jpx(&contents).unwrap();
    // The third channel, which nothing defines, has no exponent of its own.
    format(&mut contents, [mantissa, integer, mantissa]);
    refused(&contents, "no channel of exponents");
    // Without definitions each channel is of a colour of its own, so this
    // exponent is not for the first one.
    contents.default_layer_header.channel_definitions = None;
    first_color(&mut contents).method = PARAMETERISED;
    format(&mut contents, [mantissa, integer, exponent]);
    refused(&contents, "no channel of exponents");
    contents.default_layer_header.pixel_formats = None;
    first_color(&mut contents).method = enumerated(16, &[]);
    contents.layer_headers = key(&[1, 2, 3]);
    refused(&contents, "fewer bytes");
    contents.layer_headers = key(&[1, 2, 0x10, 3]);
    refused(&contents, "precision does not hold");
}

/// Table M.25 (page 196).
#[test]
fn bi_level_samples_are_of_one_bit() {
    let written = |space, planes: &[_]| {
        let stream = Stream::new((1, 1), planes);
        let mut contents = JpxContents::new(vec![source(&stream)], color(space));
        write_jpx(&contents)?;
        // With one more colour, which says nothing of the samples.
        let colors = contents.default_layer_header.color_specifications.as_mut();
        colors
            .unwrap()
            .push(JpxColorSpecification::new(PARAMETERISED));
        write_jpx(&contents)
    };
    for space in [0, 15] {
        written(space, &[plane(1, &[1])]).unwrap();
        for wrong in [plane(8, &[1]), signed(1, &[-1]), plane(2, &[1])] {
            let error = written(space, &[wrong]).unwrap_err();
            assert!(
                std::format!("{error}").contains("integers of one bit"),
                "{error}"
            );
        }
    }
}

/// Without registrations, a repetition of an extension is of codestreams of its
/// own (M.11.21, page 224).
#[test]
fn the_layers_of_every_repetition_count() {
    let one_bit = Stream::new((1, 1), &[plane(1, &[1])]);
    let wide = Stream::new((2, 1), &[plane(1, &[1, 0])]);
    let grey = grey((1, 1), &[1]);
    let layer = || JpxLayerHeader::default();
    let contents = |last| {
        let streams = [&one_bit, &one_bit, last].map(source);
        let mut contents = JpxContents::new(streams.into(), color(15));
        contents.layer_headers = vec![layer()];
        // Each layer in one place of one sample, for a time.
        let shown = JpxInstruction::default()
            .with_offset((0, 0))
            .with_size((1, 1));
        let set = |life| JpxInstructionSet::new(&[shown.with_life(Some(life))]).unwrap();
        contents.composition = Some(JpxComposition::new(1, 1, vec![set(5)]));
        let groups = vec![(vec![layer()], vec![set(6).with_repeats(None)])];
        let extension = JpxLayerExtension::new(2, vec![], groups);
        contents.extensions = vec![extension.with_timing(5, Some(2))];
        contents
    };
    refused(&contents(&grey), "integers of one bit");

    // Only the second repetition is of the codestream in pieces, and is scaled.
    let mut last = contents(&wide);
    last.codestreams[2].pieces = vec![wide.bytes.len() as u32];
    let file = write_jpx(&last).unwrap();
    let requirements = read(&file).requirements;
    let listed = requirements.standard.iter().map(|one| one.feature);
    assert_eq!(listed.collect::<Vec<_>>(), [2, 5, 13, 17, 25, 33, 48]);
    let masks = (requirements.fully_understand, requirements.display);
    assert_eq!(masks, (0xfe, 0xfe));
}

/// An image header is completed, and says that a box states rights in the image
/// (M.11.5.1, pages 189 to 191).
#[test]
fn rights_are_in_the_image_headers_of_what_they_are_of() {
    let streams = [grey((1, 1), &[1]), grey((1, 1), &[2])];
    let mut contents = greys(&streams);
    contents.metadata = vec![metadata(Place::CodestreamHeader(1), b"jp2i", b"<r/>")];
    let file = write_jpx(&contents).unwrap();
    let read = read(&file);
    let stated = |index| read.image_header(index).unwrap().intellectual_property;
    assert_eq!((stated(0), stated(1)), (false, true));
    let listed = read.requirements.standard.iter().map(|one| one.feature);
    assert_eq!(listed.collect::<Vec<_>>(), [2, 5, 35]);
    contents.metadata[0].place = Place::File;
    assert!(image(&contents).intellectual_property);
}

/// M.11.7.7 (pages 204 to 206).
#[test]
fn a_registration_that_places_nothing_is_refused() {
    let streams = [grey((1, 1), &[1]), grey((1, 1), &[2])];
    let contents = || {
        let mut contents = JpxContents::new(streams.iter().map(source).collect(), color(17));
        let one = |number| JpxRegisteredCodestream::new(number, (1, 1), (0, 0));
        let layer = |number| {
            let mut header = JpxLayerHeader::default();
            header.registration = Some(JpxRegistration::new((1, 1), vec![one(number)]));
            header
        };
        contents.layer_headers = vec![layer(0), layer(1)];
        contents
    };
    fn placed<'c>(c: &'c mut JpxContents<'_>) -> &'c mut JpxRegistration {
        c.layer_headers[1].registration.as_mut().unwrap()
    }
    all_refused(
        contents,
        &[
            ("some distance", |c| placed(c).grid.0 = 0),
            ("some distance", |c| {
                placed(c).codestreams[0].resolution.1 = 0;
            }),
            ("creg", |c| placed(c).codestreams[0].offset.0 = 1),
            ("creg", |c| placed(c).codestreams[0].codestream = 2),
            ("creg", |c| placed(c).codestreams.clear()),
            ("creg", |c| c.layer_headers[1].registration = None),
        ],
    );
}

/// M.11.10 (pages 208 to 212) and M.11.21 (pages 222 to 225).
#[test]
fn a_presentation_that_the_boxes_cannot_say_is_refused() {
    fn composition<'c, 'a>(c: &'c mut JpxContents<'a>) -> &'c mut JpxComposition<'a> {
        c.composition.as_mut().unwrap()
    }
    let streams = seven();
    all_refused(
        || presented(&streams),
        &[
            ("composition", |c| composition(c).repeats = Some(255)),
            ("composition", |c| {
                composition(c).instruction_sets[0].repeats = Some(65535);
            }),
            ("copt", |c| composition(c).width = 0),
            ("inst", |c| composition(c).instruction_sets.clear()),
            ("tick of 0", |c| {
                let still = JpxInstructionSet::new(&[JpxInstruction::default()]).unwrap();
                composition(c).instruction_sets = vec![still.with_tick(1)];
            }),
            ("before the comp box", |c| c.composition = None),
            ("extensions", |c| {
                c.metadata.clear();
                c.extensions[0].repetitions = 0;
            }),
            ("codestream_headers", |c| c.extensions[0].repetitions = 3),
            ("codestream_headers", |c| {
                c.extensions[0].repetitions = u32::MAX
            }),
            ("codestream_headers", |c| {
                c.extensions[0].codestream_headers.clear();
                c.extensions[0].repetitions = 7;
                c.codestream_headers = vec![JpxCodestreamHeader::default(); 2];
            }),
            ("start time", |c| c.extensions[0].start = None),
            ("how many pictures", |c| c.extensions[0].frames = None),
            ("how many pictures", |c| c.extensions[0].frames = Some(0)),
            ("in order", |c| {
                c.extensions[0].groups[1].layer_headers = 0..2
            }),
            ("in order", |c| {
                c.extensions[0].groups[1].layer_headers = 1..1
            }),
            ("in order", |c| {
                c.extensions[0].groups.pop();
            }),
            ("each group", |c| {
                c.extensions[0].groups[0].instruction_sets.clear();
            }),
            // A second extension has two meanings of the numbers beyond those of
            // the top level.
            ("two meanings", |c| {
                let place = Place::LayerExtension(1);
                c.metadata.push(asoc(place));
                let parent = c.metadata.len() - 1;
                let list = numbers(place, &[JpxEntity::Codestream(2)]);
                c.metadata.push(list.with_parent(parent));
                c.metadata.push(label(place, "which").with_parent(parent));
            }),
        ],
    );

    // Each instruction has one layer.
    let streams = [grey((1, 1), &[1]), grey((1, 1), &[2])];
    let mut contents = greys(&streams);
    let again = |next_use| JpxInstruction::default().with_next_use(next_use);
    let sets = JpxInstructionSet::new(&[again(2), again(1), again(0)]).unwrap();
    contents.composition = Some(JpxComposition::new(1, 1, vec![sets]));
    let error = write_jpx(&contents).unwrap_err();
    assert!(matches!(error, J2kError::Unsupported { .. }), "{error}");
}

/// The places and contents of M.11.11 to M.11.28 (pages 213 to 228).
#[test]
fn metadata_where_it_cannot_be_is_refused() {
    fn add<'a>(c: &mut JpxContents<'a>, boxes: impl IntoIterator<Item = JpxMetadataBox<'a>>) {
        // Each with its parent from the first of them.
        let first = c.metadata.len();
        c.metadata.extend(boxes.into_iter().map(|mut one| {
            one.parent = one.parent.map(|parent| parent + first);
            one
        }));
    }
    let xml = |place| metadata(place, b"xml ", b"<a/>");
    let stream = grey((1, 1), &[1]);
    // The profile of a printing process (M.11.15.1, page 216), and checksums of
    // all bytes before the box (M.11.17, pages 220 and 221).
    let mut profile = part2::icc_profile();
    profile[12..16].copy_from_slice(b"prtr");
    let reproductions = boxed(b"gtso", &profile);
    const MD5: [u8; 18] = [0; 18];
    const SHA_1: [u8; 22] = {
        let mut contents = [0; 22];
        contents[0] = 1;
        contents
    };
    let contents = || {
        let mut contents = greys([&stream]);
        contents.codestream_headers = vec![JpxCodestreamHeader::default()];
        contents.layer_headers = vec![JpxLayerHeader::default()];
        contents.metadata = vec![
            asoc(Place::File),
            metadata(Place::File, b"dxml", b"<a>").with_parent(0),
            xml(Place::File).with_parent(0),
            asoc(Place::File).with_parent(0),
            metadata(Place::File, b"hxml", b"<b>").with_parent(3),
            xml(Place::File).with_parent(3),
            metadata(Place::File, b"chck", &MD5),
            metadata(Place::File, b"drep", &reproductions),
            metadata(Place::Jp2Header, b"roid", &REGION),
        ];
        contents
    };
    let file = write_jpx(&contents()).unwrap();
    let listed: Vec<_> = read(&file).requirements.standard;
    let listed: Vec<_> = listed.iter().map(|one| (one.feature, one.mask)).collect();
    assert_eq!(listed, [(5, 0x80), (34, 0x40), (40, 0x20), (41, 0x10)]);

    all_refused(
        contents,
        &[
            ("a place that the file has", |c| {
                add(c, [label(Place::LayerHeader(1), "a")]);
            }),
            ("a place that the file has", |c| {
                add(c, [label(Place::CodestreamHeader(1), "a")]);
            }),
            ("a place that the file has", |c| {
                add(c, [asoc(Place::LayerExtension(0))]);
            }),
            ("a place that the file has", |c| {
                add(c, [metadata(Place::MultipleCodestreams, b"xml ", b"")]);
            }),
            ("comes before it", |c| {
                add(c, [label(Place::File, "a").with_parent(0)]);
            }),
            ("comes before it", |c| {
                add(
                    c,
                    [
                        asoc(Place::File),
                        label(Place::Jp2Header, "a").with_parent(0),
                    ],
                );
            }),
            ("comes before it", |c| {
                let place = Place::File;
                add(
                    c,
                    [
                        metadata(place, b"xml ", b""),
                        label(place, "a").with_parent(0),
                    ],
                );
            }),
            ("32 deep", |c| {
                add(
                    c,
                    (0..40).map(|depth| match depth {
                        0 => asoc(Place::File),
                        _ => asoc(Place::File).with_parent(depth - 1),
                    }),
                );
            }),
            ("asoc", |c| add(c, [asoc(Place::File)])),
            ("asoc", |c| {
                add(
                    c,
                    [asoc(Place::File), label(Place::File, "a").with_parent(0)],
                );
            }),
            ("asoc", |c| {
                let group = JpxMetadataBox::new(Place::File, *b"grp ", JpxMetadata::Group);
                let one = metadata(Place::File, b"xml ", b"").with_parent(1);
                let other = label(Place::File, "a").with_parent(0);
                add(c, [asoc(Place::File), group.with_parent(0), one, other]);
            }),
            ("Number List box is in", |c| {
                add(c, [numbers(Place::File, &[JpxEntity::RenderedResult])]);
            }),
            ("numbers of codestreams", |c| {
                let list = numbers(Place::File, &[JpxEntity::Codestream(1)]).with_parent(0);
                let other = label(Place::File, "a").with_parent(0);
                add(c, [asoc(Place::File), list, other]);
            }),
            ("numbers of codestreams", |c| {
                let list = numbers(Place::File, &[JpxEntity::Layer(1)]).with_parent(0);
                let other = label(Place::File, "a").with_parent(0);
                add(c, [asoc(Place::File), list, other]);
            }),
            ("Label box is in", |c| add(c, [label(Place::File, "a")])),
            ("Label box is in", |c| {
                add(c, [label(Place::Jp2Header, "a")])
            }),
            ("lbl", |c| {
                add(c, [label(Place::LayerHeader(0), "a/b\u{1}")])
            }),
            ("type of a metadata box", |c| {
                add(c, [metadata(Place::File, b"jp2c", b"")]);
            }),
            ("type of a metadata box", |c| {
                add(c, [metadata(Place::File, b"what", b"")]);
            }),
            ("type of a metadata box", |c| {
                let text = JpxMetadata::Label("a".into());
                add(
                    c,
                    [JpxMetadataBox::new(Place::LayerHeader(0), *b"xml ", text)],
                );
            }),
            ("ROI Description", |c| {
                add(c, [metadata(Place::LayerHeader(0), b"roid", &REGION)]);
            }),
            ("a type and a source", |c| {
                add(c, [metadata(Place::File, b"chck", &[6, 0, 1])]);
            }),
            ("a type and a source", |c| {
                add(c, [metadata(Place::File, b"chck", &[0, 2, 1])]);
            }),
            ("a type and a source", |c| {
                add(c, [metadata(Place::File, b"chck", &[0, 1, 1])]);
            }),
            ("a type and a source", |c| {
                add(c, [metadata(Place::Jp2Header, b"chck", &MD5)]);
            }),
            ("a type and a source", |c| {
                let signature = metadata(Place::File, b"chck", &MD5).with_parent(0);
                let other = label(Place::File, "a").with_parent(0);
                add(c, [asoc(Place::File), signature, other]);
            }),
            ("length that its type has", |c| {
                add(c, [metadata(Place::File, b"chck", &MD5[..17])]);
            }),
            ("length that its type has", |c| {
                add(c, [metadata(Place::File, b"chck", &SHA_1[..21])]);
            }),
            ("length that its type has", |c| {
                add(c, [metadata(Place::File, b"chck", &[2, 0, 1])]);
            }),
            ("length that its type has", |c| {
                add(c, [metadata(Place::File, b"chck", &[3, 0])]);
            }),
            ("one Desired Reproductions", |c| {
                add(c, [metadata(Place::File, b"drep", &[])]);
            }),
            ("Decomposed XML", |c| {
                add(c, [metadata(Place::File, b"dxml", &[])]);
            }),
            ("Decomposed XML", |c| {
                add(c, [metadata(Place::File, b"dxml", &[]).with_parent(0)]);
                c.metadata.last_mut().unwrap().parent = Some(0);
            }),
            ("Decomposed XML", |c| {
                let header = metadata(Place::File, b"hxml", &[]).with_parent(0);
                let other = label(Place::File, "a").with_parent(0);
                add(c, [asoc(Place::File), header, other]);
            }),
            ("only XML boxes", |c| {
                add(c, [label(Place::File, "a")]);
                c.metadata.last_mut().unwrap().parent = Some(0);
            }),
        ],
    );
}

/// Table M.51 (page 221): a range begins with a box beside the signature, and
/// has only whole boxes.
#[test]
fn a_signature_is_of_whole_boxes() {
    let stream = grey((1, 1), &[1]);
    // A signature in an Association box, and one that is in none.
    let write_with = |kind: &[u8; 4], ranges: [(u64, u64); 2]| {
        let fields = |(from, length): (u64, u64)| {
            let range = [from.to_be_bytes(), length.to_be_bytes()].concat();
            [&[1, 1][..], &range, &[7; 20]].concat()
        };
        let [within, beside] = ranges.map(fields);
        let mut contents = greys([&stream]);
        contents.metadata = vec![
            asoc(Place::File),
            label(Place::File, "a").with_parent(0),
            metadata(Place::File, b"xml ", b"<a/>").with_parent(0),
            metadata(Place::File, kind, &within).with_parent(0),
            metadata(Place::File, b"chck", &beside),
        ];
        write_jpx(&contents)
    };
    let write = |ranges| write_with(b"chck", ranges);
    let all = (0, 0);
    // From one of the boxes in the association up to the end of the file is
    // whole boxes too, wherever the box is.
    let header = write([all; 2]).unwrap_err();
    assert!(matches!(
        header,
        J2kError::InvalidParameter {
            parameter: "metadata",
            message
        } if message.contains("begins with a box that is beside it")
    ));
    // The signature box, the File Type box, the Reader Requirements box and the
    // JP2 Header box of a grey file, and then the association: its header, a
    // label of 9 bytes, 12 bytes of XML and signatures of 46.
    let association = 12 + 20 + 21 + 45_u64;
    let (first, end) = (association + 8, association + 8 + 9 + 12 + 46);
    let file = write([(first, 21), all]).unwrap();
    let at = |offset: u64| &file[offset as usize + 4..][..4];
    assert_eq!((at(association), at(first)), (&b"asoc"[..], &b"lbl "[..]));
    assert_eq!((at(end), at(end + 46)), (&b"chck"[..], &b"jp2c"[..]));
    let length = file.len() as u64;
    // With an XML box in the place of the one in the association, the others
    // are where they will be.
    let draft = write_with(b"xml ", [all; 2]).unwrap();
    let place = (end - 46) as usize;
    assert_eq!(draft[place + 4..][..4], *b"xml ");
    assert_eq!(draft[..place], file[..place]);
    assert_eq!(draft.len(), file.len());

    let sound = [
        [(first, 9), (0, 12)],
        [(first + 9, 12), (association, end - association)],
        [(first, end - first), (0, length)],
        [(first, 0), (end + 46, 0)],
        [(first + 9, length - first - 9), (end, 46)],
    ];
    for ranges in sound {
        let file = write(ranges).unwrap();
        assert_eq!(file.len() as u64, length);
    }
    let unsound = [
        // Not at a box, or not at the end of one.
        [(first + 1, 8), all],
        [(first, 8), all],
        [(first, 22), all],
        [(first, 21), (4, 0)],
        [(first, 21), (0, 13)],
        // Not beside the signature.
        [(association, end - association), all],
        [(first, end - first + 46), all],
        [(first, 21), (first, 9)],
        // Not in the file.
        [(first, 21), (length, 0)],
        [(first, 21), (0, length + 1)],
        [(first, 21), (u64::MAX, 0)],
        [(first, 21), (12, u64::MAX)],
    ];
    for ranges in unsound {
        assert_eq!(write(ranges), Err(header.clone()), "{ranges:?}");
    }
}

/// M.11.3 (pages 186 and 187), M.11.23 and M.11.24 (pages 225 to 227).
#[test]
fn codestreams_that_cannot_be_placed_are_refused() {
    let stream = grey((1, 1), &[1]);
    let length = stream.bytes.len() as u32;
    let contents = || {
        let mut contents = greys([&stream]);
        contents.codestreams[0].pieces = vec![1, length - 1];
        let one = JpxCodestreamItem::Codestream(source(&stream));
        contents.codestream_groups = vec![JpxCodestreamGroup::new(vec![one])];
        contents.layer_headers = vec![registered(&[0])];
        contents
    };
    all_refused(
        contents,
        &[
            ("all of it", |c| c.codestreams[0].pieces = vec![1]),
            ("not empty", |c| c.codestreams[0].pieces.push(0)),
            ("piece_order", |c| c.piece_order = vec![(0, 0)]),
            ("piece_order", |c| c.piece_order = vec![(0, 0), (0, 0)]),
            ("piece_order", |c| c.piece_order = vec![(0, 0), (1, 0)]),
            ("piece_order", |c| c.piece_order = vec![(0, 0), (7, 0)]),
            ("group of codestreams has one", |c| {
                c.codestream_groups[0].items.clear();
            }),
            ("32 deep", |c| {
                for _ in 0..40 {
                    let group = core::mem::take(&mut c.codestream_groups[0]);
                    let items = vec![JpxCodestreamItem::Group(group)];
                    c.codestream_groups[0] = JpxCodestreamGroup::new(items);
                }
            }),
            ("that no group has", |c| c.codestreams.clear()),
            ("is in no group", |c| c.layer_headers.clear()),
            ("is in no group", |c| {
                c.layer_headers = vec![JpxLayerHeader::default()];
            }),
            ("names a codestream that is not there", |c| {
                c.layer_headers = vec![registered(&[1])];
            }),
        ],
    );
}

/// M.9.2 (pages 175 to 177).
#[test]
fn a_file_that_a_baseline_reader_cannot_show_does_not_claim_it() {
    let stream = grey((1, 1), &[1]);
    let contents = || {
        let mut contents = greys([&stream, &stream]);
        contents.baseline = true;
        contents.codestreams[0].pieces = vec![1, stream.bytes.len() as u32 - 1];
        contents.layer_headers = vec![JpxLayerHeader::default(); 2];
        contents
    };
    all_refused(
        contents,
        &[
            ("out of order", |c| c.piece_order = vec![(0, 1), (0, 0)]),
            ("a colour that the baseline lists", |c| {
                first_color(c).method = PARAMETERISED;
            }),
            ("approximated", |c| first_color(c).approximation = 4),
            ("not their own headers", |c| {
                c.layer_headers[0].color_specifications = Some(vec![color(17)]);
            }),
            ("not their own headers", |c| {
                let format = JpxPixelFormat::new(0, JpxChannelFormat::Integer);
                c.layer_headers[0].pixel_formats = Some(vec![format]);
            }),
            ("samples that are integers", |c| {
                let format = JpxChannelFormat::FixedPoint { fraction_bits: 8 };
                let formats = vec![JpxPixelFormat::new(0, format)];
                c.default_layer_header.pixel_formats = Some(formats);
            }),
            ("no chroma key", |c| {
                c.layer_headers[0].opacity = Some(JpxOpacity::ChromaKey {
                    channels: 1,
                    values: vec![1].into(),
                });
            }),
        ],
    );
    let mut changed = contents();
    changed.layer_headers = vec![registered(&[1])];
    refused(&changed, "first codestream alone");
    changed.layer_headers = vec![registered(&[0])];
    write_jpx(&changed).unwrap();

    let (bytes, _) = part2::stream(false, &[(8, false); 3]);
    let mut contents = JpxContents::new(vec![JpxCodestreamSource::new(bytes)], color(16));
    contents.default_codestream_header.image = Some(JpxImageHeader::new(
        part2::WIDTH,
        part2::HEIGHT,
        3,
        Some(JpxSampleFormat::new(8, false)),
    ));
    let file = write_jpx(&contents).unwrap();
    let listed = read(&file).requirements.standard;
    assert_eq!(
        listed.iter().map(|one| one.feature).collect::<Vec<_>>(),
        [6]
    );
    contents.baseline = true;
    refused(&contents, "nonlinear");
    contents.baseline = false;
    contents.default_codestream_header.image = None;
    refused(&contents, "states what they are");
}

/// Whatever the bytes of a codestream are, the answer is a file or an error.
#[test]
fn what_is_not_a_codestream_is_refused() {
    let stream = grey((2, 2), &[1, 2, 3, 4]);
    let written = |bytes: Vec<u8>| {
        write_jpx(&JpxContents::new(
            vec![JpxCodestreamSource::new(bytes)],
            color(17),
        ))
    };
    for length in 0..stream.bytes.len() {
        assert!(
            written(stream.bytes[..length].to_vec()).is_err(),
            "{length}"
        );
    }
    let mut more = stream.bytes.clone();
    more.push(0);
    refused(
        &JpxContents::new(vec![JpxCodestreamSource::new(more)], color(17)),
        "nothing follows",
    );
    let file = written(stream.bytes.clone()).unwrap();
    refused(
        &JpxContents::new(vec![JpxCodestreamSource::new(file)], color(17)),
        "in no file",
    );
    for at in 0..stream.bytes.len() {
        for bit in 0..8 {
            let mut changed = stream.bytes.clone();
            changed[at] ^= 1 << bit;
            if let Ok(file) = written(changed.clone()) {
                let read = read(&file);
                assert_eq!(read_jpx_codestream(&read, 0).unwrap(), changed);
            }
        }
    }
}
