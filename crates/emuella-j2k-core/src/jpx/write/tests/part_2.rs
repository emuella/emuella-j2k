//! Codestreams that this encoder makes with the component stages of Part 2, its
//! point transforms or its start of the arithmetic coding bypass, in files.

use super::refusals::refused;
use super::*;

const SIZE: (u32, u32) = (9, 7);
const BITS: [u8; 3] = [8, 10, 8];
const ALL: [u16; 3] = [0, 1, 2];

/// Three planes that nearly follow one another.
fn picture() -> [Vec<i64>; 3] {
    let of = |sample: fn(i64, i64) -> i64| -> Vec<i64> {
        let (width, height) = (i64::from(SIZE.0), i64::from(SIZE.1));
        let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        places.map(|(x, y)| sample(9 * x + 5 * y, x)).collect()
    };
    [
        of(|ramp, _| 40 + ramp),
        of(|ramp, x| 900 - 6 * ramp + x % 3),
        of(|ramp, x| 220 - ramp + x % 2),
    ]
}

/// The planes as one byte a sample, or two with the low one first.
fn bytes(planes: &[Vec<i64>]) -> Vec<Vec<u8>> {
    let planes = planes.iter().zip(BITS);
    planes
        .map(|(plane, bits)| {
            let of = |one: &i64| one.to_le_bytes()[..usize::from(bits.div_ceil(8))].to_vec();
            plane.iter().flat_map(of).collect()
        })
        .collect()
}

/// `planes` with the components that `stages` give back, in steps so fine that
/// every sample is itself again.
fn coded(planes: &[Vec<u8>], stages: &[GeneralEncodeComponentStage<'_>], ht: bool) -> Vec<u8> {
    let components: Vec<_> = components_of(planes);
    let image = GeneralEncodeImage::new(SIZE.0, SIZE.1, &components);
    let part2 = GeneralEncodePart2::default().with_component_stages(stages);
    let depths = general_encode_component_depths(&image, &part2).unwrap();
    let mut fine = components.clone();
    for (component, depth) in fine.iter_mut().zip(depths) {
        let step = GeneralEncodeStep::new(depth + 7, 0).unwrap();
        *component = component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step));
    }
    let mut options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    if ht {
        let passes = GeneralEncodeHtPasses::Cleanup;
        options = options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(passes));
    }
    encode_general_with(
        &GeneralEncodeImage::new(SIZE.0, SIZE.1, &fine),
        &options,
        &GeneralEncodeMarkers::default().with_part2(part2),
        &GeneralEncodeControl::default(),
    )
    .unwrap()
}

fn components_of(planes: &[Vec<u8>]) -> Vec<GeneralEncodeComponent<'_>> {
    let planes = planes.iter().zip(BITS);
    planes
        .map(|(plane, bits)| {
            let stride = SIZE.0 as usize * usize::from(bits.div_ceil(8));
            GeneralEncodeComponent::new(bits, false, plane, stride)
        })
        .collect()
}

/// Such a codestream gives the depths of the components that are coded where a
/// file header would take those of the image, so that the caller states them.
/// Then the file has the codestream as it was, and shows what was coded.
fn written_and_read(codestream: &[u8], planes: &[Vec<u8>]) {
    let source = JpxCodestreamSource::new(codestream);
    let mut contents = JpxContents::new(vec![source.clone(), source], color(16));
    contents.layer_headers = vec![registered(&[0]), registered(&[1])];
    refused(&contents, "states what they are");

    let header = &mut contents.default_codestream_header;
    header.image = Some(JpxImageHeader::new(SIZE.0, SIZE.1, 3, None));
    header.component_formats = Some(BITS.map(|bits| JpxSampleFormat::new(bits, false)).to_vec());
    let file = write_jpx(&contents).unwrap();
    let read = read(&file);
    assert!(read.departures().is_empty());
    let mut features = read.requirements.standard.iter().map(|one| one.feature);
    assert!(features.any(|feature| feature == 6));

    let rendered = part2::components().with_mode(DecodeMode::Rendered);
    for index in 0..2 {
        let within = read_jpx_codestream(&read, index).unwrap();
        assert_eq!(within, codestream);
        let decoded = decode(&within, &part2::components()).unwrap();
        assert_eq!(part2::planes(&decoded), planes);
        let layer = decode_jpx_layer(&read, index, &rendered).unwrap();
        assert_eq!(part2::planes(&layer), planes);
    }
}

#[test]
fn derived_arrays_are_undone_from_the_file() {
    let planes = bytes(&picture());
    let components = components_of(&planes);
    let image = GeneralEncodeImage::new(SIZE.0, SIZE.1, &components);
    let part2 = GeneralEncodePart2::default();
    let control = GeneralEncodeControl::default();
    let arrays = general_encode_decorrelation(&image, &part2, &ALL, 3, &control).unwrap();
    let collections = [arrays.collection(&ALL, &ALL)];
    let stages = [GeneralEncodeComponentStage::new(&collections)];
    for ht in [false, true] {
        written_and_read(&coded(&planes, &stages, ht), &planes);
    }
}

#[test]
fn arrays_of_the_caller_are_undone_from_the_file() {
    // The first component is coded as it is, and the others as what is left of
    // them without their multiple of it.
    let last = [GeneralEncodeComponentCollection::new(&ALL, &ALL)
        .with_array(GeneralEncodeArray::Signed16(&[1, 0, 0, -6, 1, 0, -1, 0, 1]))
        .with_offsets(GeneralEncodeArray::Signed16(&[0, 1140, 260]))];
    // Before it, the third is added to the second.
    let first = [
        GeneralEncodeComponentCollection::new(&[0], &[0]),
        GeneralEncodeComponentCollection::new(&[1, 2], &[1, 2])
            .with_array(GeneralEncodeArray::Signed16(&[1, 1, 0, 1])),
    ];
    let stages = [&first[..], &last].map(GeneralEncodeComponentStage::new);
    let planes = bytes(&picture());
    for ht in [false, true] {
        written_and_read(&coded(&planes, &stages[1..], ht), &planes);
        written_and_read(&coded(&planes, &stages, ht), &planes);
    }
}

/// SIZ has the depth of the values that are coded, and a file that of the
/// samples: here 8 bits, which a table takes to 10 and 12.
#[test]
fn a_file_has_the_depths_after_a_point_transform() {
    let plane: Vec<u8> = (0..63).map(|at| at * 4).collect();
    let wide: Vec<u8> = plane.iter().flat_map(|one| [*one, 3]).collect();
    let curve = |bits| {
        let line = GeneralEncodePointTable::new(8, &[0, 255], bits);
        GeneralEncodePart2Component::default()
            .with_point_transform(GeneralEncodePointTransform::Table(line))
    };
    let narrow = GeneralEncodeComponent::new(8, false, &plane, 9);
    let wide = GeneralEncodeComponent::new(10, false, &wide, 18);
    let none = GeneralEncodePart2Component::default();
    for (components, own, coded, stated) in [
        (vec![narrow], vec![curve(10)], vec![10], Some(8)),
        (
            vec![narrow; 2],
            vec![curve(10), curve(12)],
            vec![10, 12],
            Some(8),
        ),
        (
            vec![narrow, wide],
            vec![curve(10), none],
            vec![10, 10],
            None,
        ),
    ] {
        let part2 = GeneralEncodePart2::default().with_components(&own);
        let codestream = encode_general_with(
            &GeneralEncodeImage::new(SIZE.0, SIZE.1, &components),
            &GeneralEncodeOptions::default(),
            &GeneralEncodeMarkers::default().with_part2(part2),
            &GeneralEncodeControl::default(),
        )
        .unwrap();
        for (component, bits) in coded.iter().enumerate() {
            assert_eq!(codestream[42 + 3 * component], bits - 1);
        }
        let count = components.len() as u16;
        let mut contents = JpxContents::new(vec![JpxCodestreamSource::new(codestream)], color(17));
        contents.default_layer_header.channel_definitions = Some(
            (0..count)
                .map(|channel| match channel {
                    0 => JpxChannelDefinition::new(0, 0, 1),
                    _ => JpxChannelDefinition::new(channel, u16::MAX, u16::MAX),
                })
                .collect(),
        );
        let file = write_jpx(&contents).unwrap();
        let read = read(&file);
        let format = |bits| Some(JpxSampleFormat::new(bits, false));
        let header = &read.default_codestream_header;
        let image = header.image.as_ref().unwrap();
        assert_eq!(image.sample_format, stated.and_then(format));
        assert_eq!(header.component_formats.is_some(), stated.is_none());
        let rendered = part2::components().with_mode(DecodeMode::Rendered);
        let layer = decode_jpx_layer(&read, 0, &rendered).unwrap();
        assert_eq!(part2::planes(&layer)[0], plane);

        // A caller can say the same, and nothing else.
        let mut given = contents.clone();
        given.default_codestream_header.image =
            Some(JpxImageHeader::new(SIZE.0, SIZE.1, count, format(8)));
        if stated.is_some() {
            assert_eq!(write_jpx(&given).unwrap(), file);
        }
        let mut own = given.default_codestream_header.clone();
        own.image = Some(JpxImageHeader::new(SIZE.0, SIZE.1, count, format(10)));
        given.codestream_headers = vec![own];
        refused(&given, "one format for all components when they have one");
    }
}

/// Rsiz has no bit for a start of the bypass, and a reader has to know of it all
/// the same: features 6 and 84. No baseline reader does.
#[test]
fn a_start_of_the_bypass_is_required_of_a_reader() {
    let plane: Vec<u8> = (0..63).map(|at| (at * 37 % 251) as u8).collect();
    let components = [GeneralEncodeComponent::new(8, false, &plane, 9)];
    let image = GeneralEncodeImage::new(SIZE.0, SIZE.1, &components);
    let markers = GeneralEncodeMarkers::default().with_part2(
        GeneralEncodePart2::default().with_bypass_start(GeneralEncodeBypassStart::ThirdBitplane),
    );
    let options =
        GeneralEncodeOptions::default().with_code_block_style(GeneralEncodeCodeBlockStyle::BYPASS);
    let control = GeneralEncodeControl::default();
    let codestream = encode_general_with(&image, &options, &markers, &control).unwrap();
    let source = JpxCodestreamSource::new(&codestream[..]);
    let mut contents = JpxContents::new(vec![source], color(17));
    let file = write_jpx(&contents).unwrap();
    let read = read(&file);
    assert!(read.departures().is_empty());
    let listed = read.requirements.standard.iter().map(|one| one.feature);
    assert_eq!(listed.collect::<Vec<_>>(), [6, 84]);
    let rendered = part2::components().with_mode(DecodeMode::Rendered);
    let layer = decode_jpx_layer(&read, 0, &rendered).unwrap();
    assert_eq!(part2::planes(&layer), [&plane[..]]);

    contents.baseline = true;
    refused(&contents, "as its one extension");
}

/// The lengths of precincts only help a reader to find them (A.3.14, page 51),
/// so the baseline admits them (M.9.2.3, page 176): feature 72.
#[test]
fn lengths_of_precincts_are_in_the_baseline() {
    let plane: Vec<u8> = (0..63).collect();
    let components = [GeneralEncodeComponent::new(8, false, &plane, 9)];
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(0)
        .with_progression(ProgressionOrder::Rpcl);
    let plain = encode_general_with(
        &GeneralEncodeImage::new(SIZE.0, SIZE.1, &components),
        &options,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
    )
    .unwrap();
    // One tile-part of one precinct, whose packets are all between SOD and EOC.
    let after = |marker: [u8; 2]| 2 + plain.windows(2).position(|two| two == marker).unwrap();
    let (header, data) = (after([0xff, 0x90]) + 10, after([0xff, 0x93]));
    assert_eq!(data, header + 2);
    let length = u32::try_from(plain.len() - 2 - data).unwrap();
    let mut lengths = vec![0xff, 0x95, 0, 10, 0x80, 0, 0, 1];
    lengths.extend(length.to_be_bytes());
    let mut codestream = plain;
    codestream[6..8].copy_from_slice(&[0x80, 0]);
    let part = header - 6;
    let size = u32::from_be_bytes(*codestream[part..].first_chunk().unwrap());
    codestream[part..part + 4].copy_from_slice(&(size + 12).to_be_bytes());
    codestream.splice(header..header, lengths);

    let mut contents = JpxContents::new(vec![JpxCodestreamSource::new(codestream)], color(17));
    contents.baseline = true;
    let file = write_jpx(&contents).unwrap();
    let read = read(&file);
    assert!(read.departures().is_empty());
    let listed = read.requirements.standard.iter().map(|one| one.feature);
    assert_eq!(listed.collect::<Vec<_>>(), [72]);
    let layer = decode_jpx_layer(&read, 0, &DecodeOptions::default()).unwrap();
    assert_eq!(part2::planes(&layer), [&plane[..]]);
}
