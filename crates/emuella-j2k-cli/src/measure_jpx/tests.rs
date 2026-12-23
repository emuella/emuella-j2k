use super::tiff::tests::{fields, tiff};
use super::*;
use emuella_j2k_core::{
    GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, JpxChannelSource,
    JpxCodestreamHeader, JpxCodestreamSource, JpxColorSpecification, JpxContents, JpxImageHeader,
    JpxLayerHeader, JpxPixelFormat, JpxRule, JpxSampleFormat, encode_general, write_jpx,
};

const SIZE: (u32, u32) = (3, 2);

/// A lossless codestream of three points by two.
fn codestream(bits: u8, signed: bool, planes: &[Vec<u8>]) -> JpxCodestreamSource<'static> {
    let stride = SIZE.0 as usize * usize::from(bits.div_ceil(8));
    let components: Vec<_> = planes
        .iter()
        .map(|plane| GeneralEncodeComponent::new(bits, signed, plane, stride))
        .collect();
    let image = GeneralEncodeImage::new(SIZE.0, SIZE.1, &components);
    JpxCodestreamSource::new(encode_general(&image, &GeneralEncodeOptions::default()).unwrap())
}

fn colour(picture: u8, channel: u8) -> Vec<u8> {
    (0..6)
        .map(|index| 10 + 60 * picture + 20 * channel + index)
        .collect()
}

/// Two sRGB layers and a grey one, of 8 bits.
fn three_layers() -> Vec<u8> {
    let rgb = |picture| codestream(8, false, &[0, 1, 2].map(|channel| colour(picture, channel)));
    let grey = codestream(8, false, &[colour(3, 0)]);
    let mut contents = JpxContents::new(
        vec![rgb(0), rgb(1), grey],
        JpxColorSpecification::enumerated(16),
    );
    let mut header = JpxLayerHeader::default();
    header.color_specifications = Some(vec![JpxColorSpecification::enumerated(17)]);
    contents.layer_headers = vec![JpxLayerHeader::default(), JpxLayerHeader::default(), header];
    write_jpx(&contents).unwrap()
}

/// The reference of a colour layer, with `change` in its samples.
fn reference(picture: u8, change: impl Fn(usize, u8) -> u8) -> Option<Vec<u8>> {
    let planes = [0, 1, 2].map(|channel| colour(picture, channel));
    let samples = (0..18).map(|at| change(at, planes[at % 3][at / 3]));
    let mut opaque: Vec<u8> = Vec::new();
    for (at, sample) in samples.enumerate() {
        opaque.push(sample);
        if at % 3 == 2 {
            opaque.push(255);
        }
    }
    let mut fields = fields(SIZE, 2, 4, (8, 1));
    fields.push((338, 3, vec![1]));
    fields.push((34675, 7, vec![0; 9]));
    Some(tiff(true, &fields, &[opaque]))
}

#[track_caller]
fn measured(file: &[u8], references: &[Option<Vec<u8>>]) -> (Vec<JpxDeparture>, Outcome) {
    let (departures, outcome) = measure(file, references, None);
    (departures, outcome.unwrap())
}

#[track_caller]
fn failed(file: &[u8], references: &[Option<Vec<u8>>]) -> String {
    measure(file, references, None).1.unwrap_err()
}

fn errors_of(outcome: &Outcome) -> Vec<(usize, usize, usize, u64, f64, f64)> {
    let Outcome::Measured { errors, .. } = outcome else {
        panic!("{outcome:?}");
    };
    errors
        .iter()
        .map(|one| {
            (
                one.picture,
                one.reference,
                one.channel,
                one.samples,
                one.peak_error,
                one.mean_squared_error,
            )
        })
        .collect()
}

#[test]
fn measures_each_layer_against_every_like_reference() {
    let file = three_layers();
    // Point 1 of green is 3 off, and point 2 is 5 off.
    let changed = |at, sample| match at {
        4 => sample + 3,
        7 => sample - 5,
        _ => sample,
    };
    let references = [
        reference(0, changed),
        reference(1, |_, sample| sample),
        None,
    ];
    let (departures, outcome) = measured(&file, &references);
    assert!(departures.is_empty());
    // The samples of the two layers are 60 apart, but for the two that were
    // changed, which are 57 and 65 apart.
    let crossed = (4.0 * 3600.0 + 57.0 * 57.0 + 65.0 * 65.0) / 6.0;
    assert_eq!(
        errors_of(&outcome),
        [
            (0, 0, 0, 6, 0.0, 0.0),
            (0, 0, 1, 6, 5.0, 34.0 / 6.0),
            (0, 0, 2, 6, 0.0, 0.0),
            (0, 1, 0, 6, 60.0, 3600.0),
            (0, 1, 1, 6, 60.0, 3600.0),
            (0, 1, 2, 6, 60.0, 3600.0),
            (1, 0, 0, 6, 60.0, 3600.0),
            (1, 0, 1, 6, 65.0, crossed),
            (1, 0, 2, 6, 60.0, 3600.0),
            (1, 1, 0, 6, 0.0, 0.0),
            (1, 1, 1, 6, 0.0, 0.0),
            (1, 1, 2, 6, 0.0, 0.0),
        ]
    );
    let lines = records(&outcome);
    assert_eq!(
        [&lines[2], &lines[3], &lines[5], &lines[6]],
        [
            "picture=2 codestream=2 width=3 height=2 components=1 bits_per_sample=8 signed=false pixel_format=integer colour_space=greyscale source=rendered-layer",
            "reference=0 width=3 height=2 sample_format=unsigned-integer bits_per_sample=8 extra_channel=constant-opaque embedded_icc_profile=true",
            "errors_of=0 against=0 channel=0 samples=6 peak_error=0e0 mean_squared_error=0e0",
            "errors_of=0 against=0 channel=1 samples=6 peak_error=5e0 mean_squared_error=5.666666666666667e0",
        ]
    );
}

/// Three half-float components with the default layer header that `change`
/// leaves.
fn half_floats(planes: [Vec<u8>; 3], change: impl Fn(&mut JpxLayerHeader<'static>)) -> Vec<u8> {
    let mut contents = JpxContents::new(
        vec![codestream(16, true, &planes)],
        JpxColorSpecification::enumerated(16),
    );
    let format = JpxChannelFormat::FloatingPoint { mantissa_bits: 10 };
    let formats = (0..3).map(|channel| JpxPixelFormat::new(channel, format));
    contents.default_layer_header.pixel_formats = Some(formats.collect());
    change(&mut contents.default_layer_header);
    write_jpx(&contents).unwrap()
}

/// Half floats are measured as numbers, above the nominal range and below it.
#[test]
fn widens_half_floats_and_clips_none() {
    // 0.5, 1, -2, 12.25, the least number, and 65504, the greatest.
    let bits: [u16; 6] = [0x3800, 0x3c00, 0xc000, 0x4a20, 0x0001, 0x7bff];
    let numbers = [0.5, 1.0, -2.0, 12.25, 2_f64.powi(-24), 65504.0];
    assert_eq!(bits.map(|bits| half(bits).unwrap()), numbers);
    assert!(half(0x7c00).is_err() && half(0xfe00).is_err());

    let plane: Vec<u8> = bits.iter().flat_map(|bits| bits.to_le_bytes()).collect();
    let file = half_floats([plane.clone(), plane.clone(), plane], |_| {});
    let expected = |off: f32| {
        let samples = numbers.iter().flat_map(|number| [number + 0.0; 3]);
        let bytes = samples.enumerate().flat_map(|(at, number)| {
            let error = if at == 3 * 3 + 2 { off } else { 0.0 };
            (number as f32 + error).to_le_bytes()
        });
        Some(tiff(
            false,
            &fields(SIZE, 2, 3, (32, 3)),
            &[bytes.collect()],
        ))
    };
    let (departures, outcome) = measured(&file, &[expected(0.25)]);
    assert!(departures.is_empty());
    assert_eq!(
        errors_of(&outcome),
        [
            (0, 0, 0, 6, 0.0, 0.0),
            (0, 0, 1, 6, 0.0, 0.0),
            (0, 0, 2, 6, 0.25, 0.0625 / 6.0),
        ]
    );
    let lines = records(&outcome);
    assert!(lines[0].ends_with(
        "signed=true pixel_format=half-float colour_space=srgb source=codestream-samples"
    ));
    // A reference of integers is of another kind.
    let error = failed(&file, &[reference(0, |_, sample| sample)]);
    assert!(error.contains("kind of sample"), "{error}");
}

/// What would make the samples other than the colours in order, or rendered
/// from a specification that is not the one reported, is an error.
#[test]
fn refuses_what_would_be_measured_as_another_thing() {
    // 1, 2 and 4, each in one component, and a reference in that order.
    let planes = [0x3c00_u16, 0x4000, 0x4400].map(|bits| bits.to_le_bytes().repeat(6));
    let numbers = [1_f32, 2.0, 4.0].map(f32::to_le_bytes).concat().repeat(6);
    let expected = [Some(tiff(false, &fields(SIZE, 2, 3, (32, 3)), &[numbers]))];
    let defined = |colours: [u16; 3]| {
        half_floats(planes.clone(), |header| {
            let definitions = [0, 1, 2].map(|channel| {
                JpxChannelDefinition::new(channel, 0, colours[usize::from(channel)])
            });
            header.channel_definitions = Some(definitions.to_vec());
        })
    };
    let (_, outcome) = measured(&defined([1, 2, 3]), &expected);
    let exact = [0, 1, 2].map(|channel| (0, 0, channel, 6, 0.0, 0.0));
    assert_eq!(errors_of(&outcome), exact);
    let error = failed(&defined([3, 2, 1]), &expected);
    assert!(error.contains("not its colours in order"), "{error}");

    let mixed = half_floats(planes.clone(), |header| {
        header.pixel_formats.as_mut().unwrap()[1].format = JpxChannelFormat::Integer;
    });
    assert!(failed(&mixed, &expected).contains("half floats alone"));

    // A second specification, which has the higher precedence or not.
    for precedence in [-1, 1] {
        let error = failed(
            &half_floats(planes.clone(), |header| {
                let mut other = JpxColorSpecification::new(JpxColorMethod::Parameterized {
                    primaries: 1,
                    transfer: 8,
                    matrix: 0,
                    full_range: true,
                });
                other.precedence = precedence;
                header.color_specifications =
                    Some(vec![JpxColorSpecification::enumerated(16), other]);
            }),
            &expected,
        );
        assert!(error.contains("one colour specification"), "{error}");
    }

    let colours = [0, 1, 2].map(|channel| colour(0, channel));
    let mut contents = JpxContents::new(
        vec![codestream(8, false, &colours)],
        JpxColorSpecification::enumerated(16),
    );
    let components = [2, 1, 0].map(JpxChannelSource::Component);
    contents.default_codestream_header.component_mapping = Some(components.to_vec());
    let error = failed(&write_jpx(&contents).unwrap(), &[None]);
    assert!(error.contains("not its colours"), "{error}");
}

#[test]
fn says_which_rules_a_file_breaks() {
    let mut file = three_layers();
    // The minor version, after the boxes' headers and the brand.
    file[12 + 8 + 7] = 0;
    let (departures, outcome) = measured(&file, &[None, None, None]);
    assert_eq!(departures[0].rule, JpxRule::MinorVersion);
    let broken = ["departure=MinorVersion clause=M.8 offset=12 leaves_doubt=false"];
    assert_eq!(broken_rules(&departures), broken);
    assert_eq!(records(&outcome).len(), 3);
    // An error after the file is read keeps them.
    let (departures, outcome) = measure(&file, &[None], None);
    assert_eq!(broken_rules(&departures), broken);
    assert!(outcome.is_err());
}

#[test]
fn tells_a_refusal_from_a_failure() {
    let file = three_layers();
    for count in [1, 2, 4] {
        let error = failed(&file, &vec![None; count]);
        assert!(error.contains("3 compositing layers"), "{error}");
    }
    failed(&file[..file.len() - 1], &[None, None, None]);
    let tall = tiff(false, &fields((2, 3), 3, 3, (8, 1)), &[vec![0; 18]]);
    let error = failed(&file, &[Some(tall.clone()), None, None]);
    assert!(error.contains("picture 0 and its reference"), "{error}");
    // The other picture has its reference, and this one has none like it.
    let grey = failed(&file, &[None, None, Some(tall)]);
    assert!(grey.contains("picture 2 and its reference"), "{grey}");

    // PhotoYCC is read and not rendered, but is no colour of these files.
    let planes = [0, 1, 2].map(|channel| colour(0, channel));
    let of = |space| {
        let mut contents = JpxContents::new(
            vec![codestream(8, false, &planes)],
            JpxColorSpecification::enumerated(space),
        );
        let mut header = JpxCodestreamHeader::default();
        let format = Some(JpxSampleFormat::new(8, false));
        header.image = Some(JpxImageHeader::new(SIZE.0, SIZE.1, 3, format));
        contents.codestream_headers = vec![header];
        write_jpx(&contents).unwrap()
    };
    measured(&of(16), &[None]);
    assert!(failed(&of(9), &[None]).contains("sRGB"));
    // A raw codestream is refused by the codec.
    let (departures, outcome) = measured(&[0xff, 0x4f, 0xff, 0x51], &[None]);
    assert!(departures.is_empty());
    assert!(matches!(outcome, Outcome::Refused(..)), "{outcome:?}");
    assert!(records(&outcome).is_empty());
}

#[test]
fn takes_threads_then_the_input_and_a_reference_for_each_layer() {
    let parse = |arguments: &[&str]| {
        parse_arguments(arguments.iter().map(OsString::from).collect::<Vec<_>>())
    };
    assert_eq!(
        parse(&["--max-threads", "4", "in", "a", "-"]),
        Ok(Arguments {
            max_threads: Some(4),
            input: "in".into(),
            references: vec![Some("a".into()), None],
        })
    );
    let many = [&["in"][..], &["-"; MAX_PICTURES + 1]].concat();
    for refused in [
        &[][..],
        &["in"],
        &["--max-threads"],
        &["--max-threads", "0", "in", "a"],
        &["--max-threads", "4", "in"],
        &many,
    ] {
        assert!(parse(refused).is_err(), "{refused:?}");
    }
}
