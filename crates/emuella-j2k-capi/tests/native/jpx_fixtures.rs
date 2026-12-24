// Project-authored JPX files, shared through `include!` by the fixture
// generators of the bindings. `write_jpx` writes the whole ones, from
// codestreams of the project's encoder; those that break a rule are the same
// files with a box changed, added or moved by hand (ISO/IEC 15444-2 Annex M).

/// A file, and its name.
pub struct JpxFixture {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// A codestream whose components have the values `value(component, x, y)`.
fn jpx_codestream(
    (width, height): (u32, u32),
    precisions: &[u8],
    value: impl Fn(usize, u32, u32) -> u16,
) -> Vec<u8> {
    let planes = precisions
        .iter()
        .enumerate()
        .map(|(component, &precision)| {
            let samples = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
            let samples = samples.map(|(x, y)| value(component, x, y));
            if precision > 8 {
                samples.flat_map(u16::to_le_bytes).collect::<Vec<_>>()
            } else {
                samples.map(|one| one as u8).collect()
            }
        });
    let planes = planes.collect::<Vec<_>>();
    let components = planes.iter().zip(precisions).map(|(plane, &precision)| {
        let stride = plane.len() / height as usize;
        emuella_j2k::GeneralEncodeComponent::new(precision, false, plane, stride)
    });
    let components = components.collect::<Vec<_>>();
    emuella_j2k::encode_general(
        &emuella_j2k::GeneralEncodeImage::new(width, height, &components),
        &emuella_j2k::GeneralEncodeOptions::default(),
    )
    .unwrap()
}

/// A codestream in pieces of these lengths, and one of the rest.
fn jpx_source_in_pieces(
    stream: Vec<u8>,
    lengths: &[u32],
) -> emuella_j2k::JpxCodestreamSource<'static> {
    let rest = stream.len() as u32 - lengths.iter().sum::<u32>();
    let pieces = [lengths, &[rest]].concat();
    emuella_j2k::JpxCodestreamSource::new(stream).with_pieces(pieces)
}

fn jpx_color(space: u32) -> emuella_j2k::JpxColorSpecification<'static> {
    emuella_j2k::JpxColorSpecification::enumerated(space)
}

fn jpx_grid(vertical: u16) -> emuella_j2k::JpxGridResolution {
    emuella_j2k::JpxGridResolution {
        vertical_numerator: vertical,
        vertical_denominator: 7,
        horizontal_numerator: 90,
        horizontal_denominator: 11,
        vertical_exponent: 2,
        horizontal_exponent: -1,
    }
}

/// One layer of red, green and blue, that a baseline reader can show.
fn jpx_still() -> emuella_j2k::JpxContents<'static> {
    use emuella_j2k::{
        JpxCodestreamSource, JpxContents, JpxMetadata, JpxMetadataBox, JpxMetadataPlace,
    };
    let stream = jpx_codestream((5, 3), &[8; 3], |component, x, y| {
        (40 * component as u32 + 17 * x + 30 * y) as u16
    });
    let mut contents = JpxContents::new(vec![JpxCodestreamSource::new(stream)], jpx_color(16));
    contents.baseline = true;
    contents.metadata = vec![JpxMetadataBox::new(
        JpxMetadataPlace::File,
        *b"xml ",
        JpxMetadata::Contents(b"<still/>"[..].into()),
    )];
    contents
}

/// Layers with every kind of description, the last of a colour that nothing
/// renders. `profile` is an ICC profile of one grey channel.
fn jpx_described(profile: &[u8]) -> emuella_j2k::JpxContents<'static> {
    use emuella_j2k::{
        JpxChannelDefinition, JpxChannelFormat, JpxChannelSource, JpxCodestreamHeader,
        JpxCodestreamSource, JpxColorMethod, JpxColorSpecification, JpxContents, JpxLayerHeader,
        JpxOpacity, JpxPalette, JpxPixelFormat, JpxRegisteredCodestream, JpxRegistration,
        JpxResolution, JpxSampleFormat, JpxVendorFeature,
    };
    let source = JpxCodestreamSource::new;
    let ramp = |_: usize, x: u32, y: u32| (50 * x + 9 * y) as u16;
    let streams = vec![
        // Entries of the palette, and the green samples.
        source(jpx_codestream(
            (4, 4),
            &[8, 8],
            |component, x, y| match component {
                0 => ((x + y) % 3) as u16,
                _ => (200 - 20 * x - 9 * y) as u16,
            },
        )),
        source(jpx_codestream((2, 2), &[4], |_, x, y| {
            (5 * x + 6 * y) as u16
        })),
        source(jpx_codestream((3, 2), &[8, 10], |component, x, y| {
            (1 + x + 3 * y + 500 * component as u32) as u16
        })),
        jpx_source_in_pieces(jpx_codestream((4, 1), &[8], ramp), &[30, 25]),
        source(jpx_codestream((2, 1), &[8; 4], ramp)),
        source(jpx_codestream((2, 1), &[8; 3], ramp)),
        source(jpx_codestream((1, 1), &[8; 3], ramp)),
    ];
    let mut contents = JpxContents::new(streams, jpx_color(17));

    let mut header = JpxCodestreamHeader::default();
    header.palette = Some(JpxPalette::new(
        3,
        vec![JpxSampleFormat::new(8, false); 2],
        &[20, 250, 40, 30, 230, 50][..],
    ));
    let column = |column| JpxChannelSource::Palette {
        component: 0,
        column,
    };
    header.component_mapping = Some(vec![column(0), JpxChannelSource::Component(1), column(1)]);
    contents.codestream_headers = vec![JpxCodestreamHeader::default(); 7];
    contents.codestream_headers[0] = header;

    // Of one codestream each but for the first, which begins with its opacity
    // and has its colours in the order blue, green and red.
    let layer = |codestreams: &[u16], colors| {
        let one = |&number: &u16| match number {
            1 => JpxRegisteredCodestream::new(number, (2, 2), (0, 0)),
            _ => JpxRegisteredCodestream::new(number, (1, 1), (0, 0)),
        };
        let mut layer = JpxLayerHeader::default();
        layer.color_specifications = Some(colors);
        layer.registration = Some(JpxRegistration::new(
            (1, 1),
            codestreams.iter().map(one).collect(),
        ));
        layer
    };
    let any = JpxColorSpecification::new(JpxColorMethod::AnyIcc(profile.to_vec().into()));
    let mut first = layer(
        &[1, 0],
        vec![jpx_color(16).with_precedence(-2).with_approximation(1)],
    );
    first.channel_definitions = Some(vec![
        JpxChannelDefinition::new(0, 1, 0),
        JpxChannelDefinition::new(1, 0, 3),
        JpxChannelDefinition::new(2, 0, 2),
        JpxChannelDefinition::new(3, 0, 1),
    ]);
    first.resolution = Some(JpxResolution {
        capture: Some(jpx_grid(200)),
        default_display: None,
    });
    let mut second = layer(&[2], vec![jpx_color(17)]);
    second.channel_definitions = Some(vec![
        JpxChannelDefinition::new(0, 0, 1),
        JpxChannelDefinition::new(1, u16::MAX, u16::MAX),
    ]);
    second.pixel_formats = Some(vec![
        JpxPixelFormat::new(0, JpxChannelFormat::Integer),
        JpxPixelFormat::new(1, JpxChannelFormat::FixedPoint { fraction_bits: 6 }),
    ]);
    second.resolution = Some(JpxResolution {
        capture: Some(jpx_grid(201)),
        default_display: Some(jpx_grid(202)),
    });
    let restricted = JpxColorMethod::RestrictedIcc(profile.to_vec().into());
    let mut third = layer(&[3], vec![any, JpxColorSpecification::new(restricted)]);
    third.opacity = Some(JpxOpacity::ChromaKey {
        channels: 1,
        values: vec![100].into(),
    });
    let fourth = JpxColorMethod::Parameterized {
        primaries: 9,
        transfer: 1,
        matrix: 0,
        full_range: true,
    };
    let fifth = JpxColorMethod::Enumerated {
        space: 14,
        parameters: [100_u32, 0, 255, 128, 255, 96, 0x0044_3530]
            .iter()
            .flat_map(|one| one.to_be_bytes())
            .collect::<Vec<_>>()
            .into(),
    };
    let sixth = JpxColorMethod::Vendor {
        id: *b"\x00project-colour\x01",
        parameters: vec![1, 2, 3].into(),
    };
    let one = |number, method| layer(&[number], vec![JpxColorSpecification::new(method)]);
    let mut fourth = one(4, fourth);
    fourth.opacity = Some(JpxOpacity::LastChannel);
    contents.layer_headers = vec![first, second, third, fourth, one(5, fifth), one(6, sixth)];
    contents.vendor_features = vec![JpxVendorFeature::new(*b"\x00project-featur\x02", true)];
    contents
}

/// A composition that crops, turns, scales, keeps and drops layers, and two
/// extensions that add presentation threads, with metadata throughout. The
/// second thread has a picture fewer than the first extension says, which is
/// refused after the pictures before it.
fn jpx_presented() -> emuella_j2k::JpxContents<'static> {
    use emuella_j2k::{
        JpxCodestreamHeader, JpxCodestreamSource, JpxComposition, JpxContents, JpxCrop, JpxEntity,
        JpxInstruction, JpxInstructionSet, JpxLayerExtension, JpxLayerHeader, JpxMetadata,
        JpxMetadataBox, JpxMetadataPlace as Place, JpxRotation,
    };
    let streams = (0..9_u32).map(|index| {
        JpxCodestreamSource::new(jpx_codestream((3, 2), &[8], |_, x, y| {
            (25 * index + 7 * x + 3 * y) as u16
        }))
    });
    let mut contents = JpxContents::new(streams.collect(), jpx_color(17));
    contents.layer_headers = vec![JpxLayerHeader::default(); 4];
    let shown = |x, y, life| {
        JpxInstruction::default()
            .with_offset((x, y))
            .with_life(Some(life))
    };
    let set = |instructions: &[JpxInstruction]| JpxInstructionSet::new(instructions).unwrap();
    contents.composition = Some(
        JpxComposition::new(
            6,
            4,
            vec![
                set(&[shown(0, 0, 0).with_next_use(4).with_size((6, 4))]),
                set(&[shown(1, 1, 8).with_crop(JpxCrop::new(1, 0, 2, 2))]),
                set(&[shown(3, 0, 9)
                    .with_rotation(JpxRotation::new(1, true))
                    .with_persist(false)]),
                set(&[shown(2, 2, 5), shown(4, 1, 6)]).with_tick(20),
            ],
        )
        .with_repeats(Some(2)),
    );
    let codestreams = |count| vec![JpxCodestreamHeader::default(); count];
    let layer = || vec![JpxLayerHeader::default()];
    // The last picture stays until the user goes on.
    let waits = JpxInstruction::default().with_life(None);
    contents.extensions = vec![
        JpxLayerExtension::new(
            2,
            codestreams(2),
            vec![
                (layer(), vec![set(&[shown(3, 2, 15)]).with_repeats(None)]),
                (layer(), vec![set(&[shown(0, 2, 11)])]),
            ],
        )
        .with_timing(400, Some(2)),
        JpxLayerExtension::new(1, codestreams(1), vec![(layer(), vec![set(&[waits])])])
            .with_timing(500, None),
    ];

    let label = |place, text: &'static str| {
        JpxMetadataBox::new(place, *b"lbl ", JpxMetadata::Label(text.into()))
    };
    let numbers = |place, list: &[JpxEntity]| {
        JpxMetadataBox::new(place, *b"nlst", JpxMetadata::NumberList(list.to_vec()))
    };
    let extended = Place::LayerExtension(0);
    let header = Place::ExtensionCodestreamHeader {
        extension: 0,
        header: 1,
    };
    let headed = Place::ExtensionLayerHeader {
        extension: 0,
        header: 0,
    };
    let identified = |place, kind: &[u8; 4], id: &[u8; 16]| {
        let contents = JpxMetadata::Identified {
            id: *id,
            data: vec![9, 0, 255].into(),
        };
        JpxMetadataBox::new(place, *kind, contents)
    };
    contents.metadata = vec![
        JpxMetadataBox::new(Place::File, *b"asoc", JpxMetadata::Association),
        numbers(
            Place::File,
            &[
                JpxEntity::RenderedResult,
                JpxEntity::Codestream(3),
                JpxEntity::Layer(1),
            ],
        )
        .with_parent(0),
        JpxMetadataBox::new(Place::File, *b"grp ", JpxMetadata::Group).with_parent(0),
        label(Place::File, "Größe, 大きさ").with_parent(2),
        identified(Place::File, b"uuid", b"project-metadata").with_parent(2),
        identified(Place::Jp2Header, b"uuid", b"header--metadata"),
        label(Place::CodestreamHeader(0), "a codestream"),
        label(Place::LayerHeader(2), "a layer"),
        JpxMetadataBox::new(extended, *b"asoc", JpxMetadata::Association),
        numbers(extended, &[JpxEntity::Codestream(5), JpxEntity::Layer(4)]).with_parent(8),
        label(extended, "of each repetition").with_parent(8),
        identified(extended, b"uuid", b"repeated-details").with_parent(8),
        label(header, "a repeated codestream"),
        label(headed, "a repeated layer"),
    ];
    contents.codestream_headers = codestreams(4);
    contents
}

fn jpx_box(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = (contents.len() as u32 + 8).to_be_bytes();
    [&length[..], kind, contents].concat()
}

/// Where the box is that begins at `at`.
fn jpx_box_at(file: &[u8], at: usize) -> std::ops::Range<usize> {
    let length = u32::from_be_bytes(*file[at..].first_chunk().unwrap());
    at..at + length as usize
}

/// Where the first top-level box of `kind` is.
fn jpx_find(file: &[u8], kind: &[u8; 4]) -> std::ops::Range<usize> {
    let mut at = 0;
    loop {
        let found = jpx_box_at(file, at);
        if &file[at + 4..at + 8] == kind {
            return found;
        }
        at = found.end;
    }
}

/// The file with `added` in the first top-level box of `kind`, after `skipped`
/// bytes of its contents.
fn jpx_add(file: &[u8], kind: &[u8; 4], skipped: usize, added: &[u8]) -> Vec<u8> {
    let found = jpx_find(file, kind);
    let contents = &file[found.start + 8..found.end];
    let (before, after) = contents.split_at(skipped);
    let changed = jpx_box(kind, &[before, added, after].concat());
    [&file[..found.start], &changed, &file[found.end..]].concat()
}

/// The file with every fragment `by` bytes later, and in the data reference
/// `reference`.
fn jpx_move_fragments(mut file: Vec<u8>, by: u64, reference: u16) -> Vec<u8> {
    let mut list = jpx_find(&file, b"ftbl").start + 16;
    let count = u16::from_be_bytes(*file[list..].first_chunk().unwrap());
    list += 2;
    for _ in 0..count {
        let offset = u64::from_be_bytes(*file[list..].first_chunk().unwrap()) + by;
        file[list..list + 8].copy_from_slice(&offset.to_be_bytes());
        file[list + 12..list + 14].copy_from_slice(&reference.to_be_bytes());
        list += 14;
    }
    file
}

/// One grey layer whose codestream is in two pieces, in order or not.
fn jpx_pieces(swapped: bool) -> emuella_j2k::JpxContents<'static> {
    use emuella_j2k::JpxContents;
    let stream = jpx_codestream((3, 3), &[8], |_, x, y| (80 * x + y) as u16);
    let stream = jpx_source_in_pieces(stream, &[40]);
    let mut contents = JpxContents::new(vec![stream], jpx_color(17));
    if swapped {
        contents.piece_order = vec![(0, 1), (0, 0)];
    }
    contents
}

/// One layer whose components the arrays of Part 2 make of those that are
/// coded, so that the contents state their depths.
fn jpx_stages() -> emuella_j2k::JpxContents<'static> {
    use emuella_j2k::{
        GeneralEncodeComponent, GeneralEncodeComponentStage, GeneralEncodeControl,
        GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePart2,
        GeneralEncodeQuantization, GeneralEncodeStep, JpxCodestreamSource, JpxContents,
        JpxImageHeader, JpxSampleFormat,
    };
    let (width, height) = (7, 5);
    let bits = [8, 12, 8];
    let mut planes = [const { Vec::new() }; 3];
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let ramp = 20 * x + 13 * y;
        planes[0].push((30 + ramp) as u8);
        planes[1].extend(((3900 - 15 * ramp + x % 2) as u16).to_le_bytes());
        planes[2].push((250 - ramp - y % 3) as u8);
    }
    let mut components = planes.iter().zip(bits).map(|(plane, bits)| {
        let stride = plane.len() / height as usize;
        GeneralEncodeComponent::new(bits, false, plane, stride)
    });
    let mut components: [_; 3] = std::array::from_fn(|_| components.next().unwrap());

    let control = GeneralEncodeControl::default();
    let image = GeneralEncodeImage::new(width, height, &components);
    let part2 = GeneralEncodePart2::default();
    let all = [0, 1, 2];
    let arrays =
        emuella_j2k::general_encode_decorrelation(&image, &part2, &all, 3, &control).unwrap();
    let collections = [arrays.collection(&all, &all)];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    let part2 = part2.with_component_stages(&stages);
    // Steps so fine that every sample comes back.
    let depths = emuella_j2k::general_encode_component_depths(&image, &part2).unwrap();
    for (component, depth) in components.iter_mut().zip(depths) {
        let step = GeneralEncodeStep::new(depth + 7, 0).unwrap();
        *component = component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
    }
    let stream = emuella_j2k::encode_general_with(
        &GeneralEncodeImage::new(width, height, &components),
        &GeneralEncodeOptions::default().with_decomposition_levels(1),
        &GeneralEncodeMarkers::default().with_part2(part2),
        &control,
    )
    .unwrap();

    let mut contents = JpxContents::new(vec![JpxCodestreamSource::new(stream)], jpx_color(16));
    let header = &mut contents.default_codestream_header;
    header.image = Some(JpxImageHeader::new(width, height, 3, None));
    header.component_formats = Some(bits.map(|bits| JpxSampleFormat::new(bits, false)).to_vec());
    contents
}

/// What the whole files are written from, each under the name of its file.
/// `profile` is an ICC profile of one grey channel.
pub fn jpx_contents(profile: &[u8]) -> [(&'static str, emuella_j2k::JpxContents<'static>); 5] {
    [
        ("described", jpx_described(profile)),
        ("pieces", jpx_pieces(true)),
        ("presented", jpx_presented()),
        ("stages", jpx_stages()),
        ("still", jpx_still()),
    ]
}

/// Every file. `profile` is an ICC profile of one grey channel.
pub fn jpx_fixtures(profile: &[u8]) -> Vec<JpxFixture> {
    let write = |contents| emuella_j2k::write_jpx(&contents).unwrap();
    let whole = jpx_contents(profile).map(|(_, contents)| write(contents));
    let [described, pieces, presented, stages, still] = whole;
    let in_order = write(jpx_pieces(false));
    let brands = jpx_find(&still, b"ftyp");

    // Without a break, and also a JP2 file.
    let jp2_too = jpx_add(&still, b"ftyp", 8, b"jp2 ");
    // One that is a JP2 file too, and breaks a rule that a JP2 reader does not
    // know of.
    let mut minor_version = jp2_too.clone();
    minor_version[brands.start + 15] = 0;

    let (start, rest) = still.split_at(brands.end);
    let requirements = [start, &jpx_box(b"free", b""), rest].concat();

    let header = jpx_find(&still, b"jp2h");
    let header_position = [
        &still[..header.start],
        &still[header.end..],
        &still[header.clone()],
    ]
    .concat();

    // Feature 14 in place of 13.
    let mut fragments_listed = in_order.clone();
    let listed = jpx_find(&fragments_listed, b"rreq");
    let feature = fragments_listed[listed.clone()]
        .windows(2)
        .rposition(|two| two == [0, 13])
        .unwrap();
    fragments_listed[listed.start + feature + 1] = 14;

    let baseline = jpx_add(&pieces, b"ftyp", 12, b"jpxb");
    let fragment_order = jpx_move_fragments(baseline, 4, 0);

    // A reference to a box of this file, from the Composition box.
    let reference = |kind: &[u8; 4]| {
        let list = [0, 1, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0, 8, 0, 0];
        jpx_box(b"cref", &[&kind[..], &jpx_box(b"flst", &list)].concat())
    };
    let composition = jpx_find(&presented, b"comp");
    let end = composition.len() - 8;
    let cross_reference = jpx_add(&presented, b"comp", end, &reference(b"xml "));
    let in_doubt = jpx_add(&presented, b"comp", end, &reference(b"inst"));

    // After the `jlxi` box and the Codestream Header boxes.
    let extension = jpx_find(&presented, b"jclx");
    let mut at = extension.start + 8;
    while &presented[at + 4..at + 8] != b"jplh" {
        at = jpx_box_at(&presented, at).end;
    }
    let skipped = at - extension.start - 8;
    let extension_metadata = jpx_add(&presented, b"jclx", skipped, &jpx_box(b"lbl ", b"early"));

    // Pieces that are in a file of another name.
    let url = jpx_box(b"url ", b"\0\0\0\0elsewhere.jpx\0");
    let references = jpx_box(b"dtbl", &[&[0, 1], &url[..]].concat());
    let elsewhere = [jpx_move_fragments(in_order, 0, 1), references].concat();

    let fixture = |name, bytes| JpxFixture { name, bytes };
    vec![
        fixture("described", described),
        fixture("elsewhere", elsewhere),
        fixture("baseline_fragment_order", fragment_order),
        fixture("baseline_header_position", header_position),
        fixture("cross_reference_place", cross_reference),
        fixture("extension_metadata_place", extension_metadata),
        fixture("fragments_listed", fragments_listed),
        fixture("in_doubt", in_doubt),
        fixture("jp2_too", jp2_too),
        fixture("minor_version", minor_version),
        fixture("pieces", pieces),
        fixture("presented", presented),
        fixture("requirements_after_file_type", requirements),
        fixture("stages", stages),
        fixture("still", still),
    ]
}
