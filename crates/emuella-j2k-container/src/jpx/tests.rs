//! Files made by hand, box by box.

use super::*;
use alloc::vec;

mod extensions;

/// A box of the given type.
fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let mut one = (contents.len() as u32 + 8).to_be_bytes().to_vec();
    one.extend_from_slice(kind);
    one.extend_from_slice(contents);
    one
}

fn superbox(kind: &[u8; 4], children: &[Vec<u8>]) -> Vec<u8> {
    boxed(kind, &children.concat())
}

fn signature() -> Vec<u8> {
    boxed(b"jP  ", &[0x0d, 0x0a, 0x87, 0x0a])
}

fn ftyp(brands: &[&[u8; 4]]) -> Vec<u8> {
    let mut contents = b"jpx \0\0\0\x01".to_vec();
    brands
        .iter()
        .for_each(|brand| contents.extend_from_slice(*brand));
    boxed(b"ftyp", &contents)
}

/// A Reader Requirements box that lists `features`, each with the same bit.
fn rreq(features: &[u16]) -> Vec<u8> {
    let mut contents = vec![1, 0x80, 0x80];
    contents.extend_from_slice(&(features.len() as u16).to_be_bytes());
    for feature in features {
        contents.extend_from_slice(&feature.to_be_bytes());
        contents.push(0x80);
    }
    contents.extend_from_slice(&[0, 0]);
    boxed(b"rreq", &contents)
}

fn ihdr(width: u8, height: u8, components: u8, depth: u8) -> Vec<u8> {
    boxed(
        b"ihdr",
        &[
            0, 0, 0, height, 0, 0, 0, width, 0, components, depth, 7, 0, 0,
        ],
    )
}

fn enumerated(space: u8) -> Vec<u8> {
    boxed(b"colr", &[1, 0, 1, 0, 0, 0, space])
}

/// The start of a codestream of this size, and `fill` after it. Only decoding
/// would look further.
fn stream(width: u8, height: u8, components: u8, fill: &[u8]) -> Vec<u8> {
    let mut one = vec![0xff, 0x4f, 0xff, 0x51, 0, 41, 0, 0];
    one.extend_from_slice(&[0, 0, 0, width, 0, 0, 0, height]);
    one.extend_from_slice(&[0; 8]);
    one.extend_from_slice(&[0, 0, 0, width, 0, 0, 0, height]);
    one.extend_from_slice(&[0; 8]);
    one.extend_from_slice(&[0, components, 7, 1, 1]);
    one.extend_from_slice(fill);
    one
}

fn fragment_list(fragments: &[(usize, usize, u16)]) -> Vec<u8> {
    let mut contents = (fragments.len() as u16).to_be_bytes().to_vec();
    for &(offset, length, reference) in fragments {
        contents.extend_from_slice(&(offset as u64).to_be_bytes());
        contents.extend_from_slice(&(length as u32).to_be_bytes());
        contents.extend_from_slice(&reference.to_be_bytes());
    }
    boxed(b"flst", &contents)
}

fn ftbl(fragments: &[(usize, usize, u16)]) -> Vec<u8> {
    boxed(b"ftbl", &fragment_list(fragments))
}

fn cref(kind: &[u8; 4], fragments: &[(usize, usize, u16)]) -> Vec<u8> {
    boxed(b"cref", &[kind.to_vec(), fragment_list(fragments)].concat())
}

/// The boxes before any others of a file of the `jpx ` brand.
fn start(features: &[u16]) -> Vec<u8> {
    [signature(), ftyp(&[b"jpx "]), rreq(features)].concat()
}

fn grey_header() -> Vec<u8> {
    superbox(b"jp2h", &[ihdr(4, 3, 1, 7), enumerated(17)])
}

fn file(features: &[u16], rest: &[Vec<u8>]) -> Vec<u8> {
    [start(features), rest.concat()].concat()
}

fn read(input: &[u8]) -> Result<JpxFile<'_>> {
    read_jpx(input, &JpxLimits::default())
}

fn refusal<T: fmt::Debug>(result: Result<T>) -> String {
    match result.unwrap_err() {
        JpxError::Container(ContainerError::InvalidBox { message, .. }) => {
            format!("invalid: {message}")
        }
        JpxError::Container(ContainerError::Unsupported { message, .. }) => {
            format!("unsupported: {message}")
        }
        error => format!("{error:?}"),
    }
}

#[track_caller]
fn refused(input: &[u8], expected: &str) {
    let refusal = refusal(read(input));
    assert!(refusal.contains(expected), "{refusal}");
}

const GREY: JpxSampleFormat = JpxSampleFormat {
    bits_per_sample: 8,
    signed: false,
};

#[test]
fn describes_a_file_of_two_codestreams_that_share_a_header() {
    let input = file(
        &[2],
        &[
            grey_header(),
            boxed(b"jp2c", &stream(4, 3, 1, b"first")),
            boxed(b"jp2c", &stream(4, 3, 1, b"second")),
        ],
    );
    let file = read(&input).unwrap();
    assert_eq!(
        (&file.brand, file.minor_version, &file.compatible_brands[..]),
        (b"jpx ", 1, &[*b"jpx "][..])
    );
    assert_eq!(
        file.requirements,
        JpxRequirements {
            fully_understand: 0x80,
            display: 0x80,
            standard: vec![JpxRequirement {
                feature: 2,
                mask: 0x80
            }],
            vendor: vec![],
        }
    );
    assert_eq!((file.codestreams.len(), file.top_level_codestreams), (2, 2));
    assert_eq!(file.layers, 2);
    assert!(file.codestream_headers.is_empty() && file.layer_headers.is_empty());
    assert!(file.departures().is_empty() && file.metadata.is_empty());
    for index in 0..2 {
        assert_eq!(file.image_header(index).unwrap().width, 4);
        assert_eq!(file.component_format(index, 0), Some(GREY));
        assert_eq!(file.component_format(index, 1), None);
        assert_eq!(file.layer_codestreams(index), [index]);
        assert_eq!(file.color_specifications(index).len(), 1);
    }
    assert_eq!(file.image_header(2), None);
    assert_eq!(file.layer_codestreams(2), []);
    assert_eq!(file.color_specifications(2), []);
    let second = read_codestream(&file, 1).unwrap();
    assert!(matches!(second, Cow::Borrowed(_)));
    assert!(second.ends_with(b"second"));
    assert!(refusal(read_codestream(&file, 2)).contains("no codestream 2 among the 2"));
}

#[test]
fn a_header_replaces_and_adds_to_the_defaults() {
    // Codestream 0 has only the defaults. Codestream 1 has its own image and
    // component formats, and maps its components to channels in another order.
    let input = file(
        &[],
        &[
            superbox(
                b"jp2h",
                &[
                    ihdr(4, 3, 1, 7),
                    enumerated(17),
                    boxed(b"cdef", &[0, 1, 0, 0, 0, 0, 0, 1]),
                    boxed(b"pxfm", &[0, 1, 0, 0, 0, 0]),
                ],
            ),
            boxed(b"jpch", &[]),
            boxed(b"jplh", &[]),
            superbox(
                b"jpch",
                &[
                    ihdr(2, 2, 3, 255),
                    boxed(b"bpcc", &[4, 0x85, 37]),
                    boxed(b"cmap", &[0, 2, 0, 0, 0, 1, 0, 0]),
                ],
            ),
            superbox(
                b"jplh",
                &[
                    superbox(b"cgrp", &[enumerated(16), boxed(b"colr", &[9, 0, 0])]),
                    boxed(b"opct", &[1]),
                    boxed(b"pxfm", &[0, 2, 0, 0, 0x30, 4, 0, 1, 0x40, 10]),
                ],
            ),
            boxed(b"jp2c", &stream(4, 3, 1, &[])),
            boxed(b"jp2c", &stream(2, 2, 3, &[])),
        ],
    );
    let file = read(&input).unwrap();
    assert_eq!(file.component_mapping(0), None);
    assert_eq!(
        file.component_mapping(1).unwrap(),
        [
            JpxChannelSource::Component(2),
            JpxChannelSource::Component(1)
        ]
    );
    let formats: Vec<_> = (0..4).map(|one| file.component_format(1, one)).collect();
    let format = |bits_per_sample, signed| {
        Some(JpxSampleFormat {
            bits_per_sample,
            signed,
        })
    };
    assert_eq!(
        formats,
        [format(5, false), format(6, true), format(38, false), None]
    );
    assert_eq!(
        file.channel_definitions(0).unwrap(),
        [JpxChannelDefinition {
            channel: 0,
            kind: 0,
            association: 1
        }]
    );
    // An Opacity box puts the default definitions aside.
    assert_eq!(file.channel_definitions(1), None);
    assert_eq!(file.opacity(1), Some(&JpxOpacity::PremultipliedLastChannel));
    assert_eq!(file.opacity(0), None);
    let space = |index: usize| match &file.color_specifications(index)[0].method {
        JpxColorMethod::Enumerated { space, .. } => *space,
        method => panic!("{method:?}"),
    };
    assert_eq!((space(0), space(1)), (17, 16));
    // The colr box of an unlisted method is ignored.
    assert_eq!(file.color_specifications(1).len(), 1);
    assert_eq!(
        file.pixel_formats(0).unwrap()[0].format,
        JpxChannelFormat::Integer
    );
    let formats: Vec<_> = file
        .pixel_formats(1)
        .unwrap()
        .iter()
        .map(|one| (one.channel, one.format))
        .collect();
    assert_eq!(
        formats,
        [
            (0, JpxChannelFormat::FixedPoint { fraction_bits: 4 }),
            (1, JpxChannelFormat::FloatingPoint { mantissa_bits: 10 })
        ]
    );
    assert_eq!(read_codestream(&file, 1).unwrap().len(), 45);
}

#[test]
fn component_formats_go_with_the_image_header() {
    let formats = |default: &[Vec<u8>], own: &[Vec<u8>]| {
        let mut header = default.to_vec();
        header.push(enumerated(16));
        let input = file(
            &[],
            &[
                superbox(b"jp2h", &header),
                superbox(b"jpch", own),
                boxed(b"jp2c", &stream(4, 3, 2, &[])),
            ],
        );
        let file = read(&input).map_err(|error| refusal::<()>(Err(error)))?;
        let bits = |one| file.component_format(0, one).unwrap().bits_per_sample;
        Ok::<_, String>((bits(0), bits(1)))
    };
    let same = ihdr(4, 3, 2, 7);
    let differ = ihdr(4, 3, 2, 255);
    let list = |one, two| boxed(b"bpcc", &[one, two]);
    // Components that are the same can have the box, which then agrees.
    assert_eq!(formats(&[same.clone(), list(7, 7)], &[]), Ok((8, 8)));
    assert_eq!(
        formats(core::slice::from_ref(&same), &[list(7, 7)]),
        Ok((8, 8))
    );
    assert!(formats(core::slice::from_ref(&same), &[list(7, 6)]).is_err());
    // A codestream's own list replaces the default one, and the default one
    // is not of its own header.
    let both = [differ.clone(), list(3, 4)];
    assert_eq!(formats(&both, &[]), Ok((4, 5)));
    assert_eq!(formats(&both, &[list(5, 6)]), Ok((6, 7)));
    assert_eq!(formats(&both, &[same]), Ok((8, 8)));
    for refused in [
        formats(&both, core::slice::from_ref(&differ)),
        formats(&[differ], &[list(5, 6)]),
    ] {
        assert!(refused.unwrap_err().contains("no bpcc box beside it"));
    }
}

/// A file whose first codestream needs no jpch box, and that has `header` as
/// the contents of that box.
fn with_codestream_header(header: &[Vec<u8>]) -> Vec<u8> {
    file(
        &[],
        &[
            grey_header(),
            superbox(b"jpch", header),
            boxed(b"jp2c", &stream(4, 3, 1, &[])),
        ],
    )
}

fn with_layer_header(header: &[Vec<u8>]) -> Vec<u8> {
    file(
        &[],
        &[
            grey_header(),
            superbox(b"jplh", header),
            boxed(b"jp2c", &stream(4, 3, 1, &[])),
        ],
    )
}

#[test]
fn a_header_that_contradicts_itself_is_refused() {
    let palette = boxed(b"pclr", &[0, 2, 1, 7, 10, 20]);
    let mapped = |component, column| boxed(b"cmap", &[0, component, 1, column]);
    let input = with_codestream_header(&[palette.clone(), mapped(0, 0)]);
    let file = read(&input).unwrap();
    let found = file.palette(0).unwrap();
    assert_eq!(
        (found.entries, &found.columns[..], &found.values[..]),
        (2, &[GREY][..], &[10, 20][..])
    );
    assert_eq!(
        file.component_mapping(0).unwrap(),
        [JpxChannelSource::Palette {
            component: 0,
            column: 0
        }]
    );
    let varying = ihdr(4, 3, 1, 255);
    for (header, expected) in [
        (vec![palette.clone()], "a pclr box has no cmap box"),
        (vec![mapped(0, 0)], "a cmap box uses a component"),
        (vec![palette.clone(), mapped(0, 1)], "a cmap box uses"),
        (vec![palette.clone(), mapped(1, 0)], "a cmap box uses"),
        (
            vec![palette.clone(), palette, mapped(0, 0)],
            "a second pclr",
        ),
        (vec![boxed(b"cmap", &[0, 0, 0, 1])], "reserved values"),
        (vec![boxed(b"cmap", &[0, 0, 0])], "length of the cmap"),
        (vec![boxed(b"cmap", &[])], "length of the cmap"),
        (vec![boxed(b"bpcc", &[6])], "a bpcc box does not agree"),
        (vec![boxed(b"bpcc", &[7, 7])], "a bpcc box does not agree"),
        (vec![varying.clone()], "has no bpcc box beside it"),
        (
            vec![varying.clone(), boxed(b"bpcc", &[7, 7])],
            "a bpcc box does not agree",
        ),
        (
            vec![varying, boxed(b"bpcc", &[38])],
            "precision is reserved",
        ),
        (vec![ihdr(4, 3, 1, 38)], "BPC field"),
        (vec![ihdr(0, 3, 1, 7)], "non-zero"),
        (vec![ihdr(4, 3, 0, 7)], "non-zero"),
        (vec![boxed(b"ihdr", &[0; 13])], "14 bytes"),
        (vec![enumerated(17)], "a colr box cannot be"),
        (
            vec![boxed(b"cdef", &[0, 1, 0, 0, 0, 0, 0, 1])],
            "a cdef box",
        ),
        (vec![boxed(b"jp2c", &[])], "a jp2c box cannot be"),
        (vec![boxed(b"nlst", &[0; 4])], "a nlst box cannot be"),
    ] {
        refused(&with_codestream_header(&header), expected);
    }
    for (at, value, expected) in [
        (8, 0x40, "16384"),
        (11, 13, "C field"),
        (12, 2, "UnkC"),
        (13, 2, "UnkC"),
    ] {
        let mut header = ihdr(4, 3, 1, 7);
        header[8 + at] = value;
        refused(&with_codestream_header(&[header]), expected);
    }
}

#[test]
fn reads_each_way_to_name_a_colourspace() {
    let id = [7; 16];
    let vendor = [&[4, 0, 2][..], &id, b"own"].concat();
    let input = with_layer_header(&[superbox(
        b"cgrp",
        &[
            boxed(
                b"colr",
                &[[1, 0xfe, 4].to_vec(), vec![0, 0, 0, 14], vec![5; 28]].concat(),
            ),
            boxed(b"colr", &[2, 0, 1, 1, 2, 3]),
            boxed(b"colr", &[3, 3, 1, 4, 5]),
            boxed(b"colr", &[3, 2, 1, 6]),
            boxed(b"colr", &vendor),
            boxed(b"colr", &[5, 0, 1, 0, 9, 1, 16, 0, 2, 0x81]),
            boxed(b"colr", &[5, 0, 1, 0, 9, 1, 16, 0, 2, 0x7f]),
        ],
    )]);
    let file = read(&input).unwrap();
    let parameterized = |full_range| JpxColorMethod::Parameterized {
        primaries: 9,
        transfer: 272,
        matrix: 2,
        full_range,
    };
    let found: Vec<_> = file
        .color_specifications(0)
        .iter()
        .map(|one| (one.method.clone(), one.precedence, one.approximation))
        .collect();
    assert_eq!(
        found,
        [
            (
                JpxColorMethod::Enumerated {
                    space: 14,
                    parameters: vec![5; 28].into()
                },
                -2,
                4
            ),
            (JpxColorMethod::RestrictedIcc(vec![1, 2, 3].into()), 0, 1),
            (JpxColorMethod::AnyIcc(vec![4, 5].into()), 3, 1),
            (JpxColorMethod::AnyIcc(vec![6].into()), 2, 1),
            (
                JpxColorMethod::Vendor {
                    id,
                    parameters: b"own".to_vec().into()
                },
                0,
                2
            ),
            (parameterized(true), 0, 1),
            (parameterized(false), 0, 1),
        ]
    );
    for (contents, expected) in [
        (&[1, 0, 1, 0, 0, 0, 16, 0][..], "parameters"),
        (&[1, 0, 1, 0, 0, 0, 19, 0, 0, 0, 0], "parameters"),
        (&[1, 0, 1, 0, 0, 0], "shorter than its fields"),
        (&[1, 0], "shorter than its fields"),
        (&[1, 0, 0, 0, 0, 0, 16], "APPROX"),
        (&[1, 0, 5, 0, 0, 0, 16], "APPROX"),
        (&[2, 0, 1], "absent profile"),
        (&[3, 0, 1], "absent profile"),
        (&[4, 0, 1, 0], "shorter than its fields"),
        (&[5, 0, 1, 0, 1, 0, 1, 0, 1], "code points"),
        (&[5, 0, 1, 0, 1, 0, 1, 0, 1, 0, 0], "code points"),
    ] {
        let group = superbox(b"cgrp", &[boxed(b"colr", contents)]);
        refused(&with_layer_header(&[group]), expected);
    }
    // Only the brand of JPX files limits the field.
    for approximation in [0, 5] {
        let color = boxed(b"colr", &[1, 0, approximation, 0, 0, 0, 16]);
        let mut input = with_layer_header(&[superbox(b"cgrp", &[color])]);
        input[20..24].copy_from_slice(b"jp2 ");
        let found = read(&input).unwrap();
        assert_eq!(
            found.color_specifications(0)[0].approximation,
            approximation
        );
    }
    // What follows a number that no table lists is kept.
    let input = with_layer_header(&[superbox(
        b"cgrp",
        &[boxed(b"colr", &[1, 0, 1, 0, 0, 1, 0, 9])],
    )]);
    assert_eq!(
        read(&input).unwrap().color_specifications(0)[0].method,
        JpxColorMethod::Enumerated {
            space: 256,
            parameters: vec![9].into()
        }
    );
    for repeated in [enumerated(16), boxed(b"colr", &[2, 0, 1, 1])] {
        let group = superbox(b"cgrp", &[repeated.clone(), repeated.clone()]);
        refused(&with_layer_header(&[group]), "two colr boxes of one method");
        let header = superbox(b"jp2h", &[ihdr(4, 3, 1, 7), repeated.clone(), repeated]);
        let codestream = boxed(b"jp2c", &stream(4, 3, 1, &[]));
        refused(&self::file(&[], &[header, codestream]), "two colr boxes");
    }
}

#[test]
fn a_layer_header_that_contradicts_itself_is_refused() {
    let key = |contents: &[u8]| vec![boxed(b"opct", contents)];
    let input = with_layer_header(&key(&[2, 2, 0, 9, 7]));
    assert_eq!(
        read(&input).unwrap().opacity(0),
        Some(&JpxOpacity::ChromaKey {
            channels: 2,
            values: vec![0, 9, 7].into()
        })
    );
    let definition = boxed(b"cdef", &[0, 1, 0, 0, 0, 0, 0, 1]);
    let group = superbox(b"cgrp", &[enumerated(17)]);
    for (header, expected) in [
        (
            vec![boxed(b"opct", &[0]), definition.clone()],
            "both an opct and a cdef",
        ),
        (key(&[]), "shorter than its fields"),
        (key(&[0, 1, 0]), "more than its type"),
        (key(&[1, 0]), "more than its type"),
        (key(&[2]), "shorter than its fields"),
        (key(&[2, 0]), "length of the opct"),
        (key(&[2, 2, 0]), "length of the opct"),
        (key(&[2, 1, 0, 0, 0, 0, 0, 0]), "length of the opct"),
        (key(&[3]), "reserved type"),
        (vec![definition.clone(), definition], "a second cdef"),
        (vec![group.clone(), group], "a second cgrp"),
        (vec![boxed(b"cdef", &[0, 0])], "length of the cdef"),
        (
            vec![boxed(b"cdef", &[0, 2, 0, 0, 0, 0, 0, 1])],
            "length of the cdef",
        ),
        (
            vec![boxed(b"cdef", &[0, 1, 0, 0, 0, 3, 0, 1])],
            "reserved channel type",
        ),
        (vec![boxed(b"cdef", &[0])], "shorter than its fields"),
        (vec![boxed(b"pxfm", &[0, 1, 0, 0, 0, 1])], "reserved format"),
        (
            vec![boxed(b"pxfm", &[0, 1, 0, 0, 0x50, 0])],
            "reserved format",
        ),
        (
            vec![boxed(b"pxfm", &[0, 2, 0, 0, 0, 0])],
            "length of the pxfm",
        ),
        (vec![boxed(b"pxfm", &[0, 0])], "length of the pxfm"),
        (vec![boxed(b"creg", &[0, 1, 0, 1])], "length of the creg"),
        (
            vec![boxed(b"creg", &[0, 1, 0, 1, 0, 0, 1, 1, 1, 0])],
            "offset is not below",
        ),
        (
            vec![boxed(b"creg", &[0, 1, 0, 1, 0, 0, 1, 1, 0, 1])],
            "offset is not below",
        ),
        (
            vec![boxed(b"creg", &[0, 0, 0, 1, 0, 0, 1, 1, 0, 0])],
            "offset is not below",
        ),
        (
            vec![boxed(b"creg", &[0, 1, 0, 1, 0, 1, 1, 1, 0, 0])],
            "names a codestream",
        ),
        (vec![boxed(b"creg", &[0, 1])], "shorter than its fields"),
        (vec![boxed(b"res ", &[])], "resolution"),
        (vec![boxed(b"res ", &[1; 5])], "Truncated"),
        (
            vec![superbox(b"res ", &[boxed(b"resd", &[1; 9])])],
            "is not 10 bytes",
        ),
        (
            vec![superbox(b"res ", &[boxed(b"resd", &[0; 10])])],
            "must be non-zero",
        ),
        (
            vec![superbox(b"res ", &vec![boxed(b"resd", &[1; 10]); 2])],
            "cannot repeat",
        ),
        (
            vec![superbox(b"res ", &vec![boxed(b"resd", &[1; 10]); 9])],
            "bounded size",
        ),
        (
            vec![superbox(b"res ", &[enumerated(17)])],
            "a colr box cannot be",
        ),
        (
            vec![superbox(b"cgrp", &[ihdr(4, 3, 1, 7)])],
            "a ihdr box cannot be",
        ),
        (vec![enumerated(17)], "a colr box cannot be"),
        (vec![ihdr(4, 3, 1, 7)], "a ihdr box cannot be"),
    ] {
        refused(&with_layer_header(&header), expected);
    }
    for kind in [b"opct", b"creg", b"cgrp"] {
        let header = superbox(
            b"jp2h",
            &[ihdr(4, 3, 1, 7), enumerated(17), boxed(kind, &[0])],
        );
        let codestream = boxed(b"jp2c", &stream(4, 3, 1, &[]));
        refused(
            &file(&[], &[header, codestream]),
            "box cannot be where this one is",
        );
    }
}

#[test]
fn registration_orders_layers_by_their_headers() {
    let registered = |grid: u8, codestreams: &[[u8; 6]]| {
        let contents = [&[0, grid, 0, grid][..], &codestreams.concat()].concat();
        superbox(b"jplh", &[boxed(b"creg", &contents)])
    };
    let codestreams = || (0..3).map(|_| boxed(b"jp2c", &stream(4, 3, 1, &[])));
    let mut boxes = vec![
        grey_header(),
        registered(2, &[[0, 2, 2, 4, 1, 0], [0, 0, 2, 2, 0, 0]]),
        registered(1, &[[0, 1, 1, 1, 0, 0]]),
    ];
    boxes.extend(codestreams());
    let input = file(&[21], &boxes);
    let read_back = read(&input).unwrap();
    assert_eq!(read_back.layers, 2);
    assert_eq!(read_back.layer_codestreams(0), [2, 0]);
    assert_eq!(read_back.layer_codestreams(1), [1]);
    let registration = read_back.registration(0).unwrap();
    assert_eq!(registration.grid, (2, 2));
    assert_eq!(
        registration.codestreams[0],
        JpxRegisteredCodestream {
            codestream: 2,
            resolution: (2, 4),
            offset: (1, 0)
        }
    );
    // Every layer is registered, or none is.
    boxes[2] = boxed(b"jplh", &[]);
    refused(&file(&[], &boxes), "no creg box where another has one");
    // Without registration each codestream is a layer, with or without a
    // header, and no header is without a codestream.
    boxes[1] = boxed(b"jplh", &[]);
    assert_eq!(read(&file(&[], &boxes)).unwrap().layers, 3);
    boxes.extend([boxed(b"jplh", &[]), boxed(b"jplh", &[])]);
    refused(&file(&[], &boxes), "more jplh boxes than codestreams");
}

#[test]
fn numbers_codestreams_through_every_kind_of_box() {
    let info = |count: u8| boxed(b"j2ci", &[0, 0, 0, count, 0, 0, 0, 0]);
    let own = |fill: &[u8]| boxed(b"jp2c", &stream(4, 3, 1, fill));
    let split = stream(4, 3, 1, b"b");
    let head = file(&[13], &[grey_header(), boxed(b"mdat", &split)]);
    let at = head.len() - split.len();
    let table = ftbl(&[(at, 20, 0), (at + 20, split.len() - 20, 0)]);
    let nested = superbox(b"j2cx", &[info(2), table.clone(), own(b"e")]);
    let rest = [
        own(b"a"),
        table.clone(),
        superbox(b"j2cx", &[info(1), own(b"c"), boxed(b"free", b"x")]),
        superbox(b"j2cx", &[info(3), nested, own(b"f"), boxed(b"mdat", b"x")]),
    ];
    let input = [head.clone(), rest.concat()].concat();
    let found = read(&input).unwrap();
    assert_eq!(
        (found.codestreams.len(), found.top_level_codestreams),
        (6, 2)
    );
    let last: Vec<_> = (0..6)
        .map(|index| *read_codestream(&found, index).unwrap().last().unwrap())
        .collect();
    assert_eq!(last, b"abcbef");
    // Fragments that follow one another are borrowed.
    assert!(matches!(read_codestream(&found, 1), Ok(Cow::Borrowed(_))));

    let with = |boxes: &[Vec<u8>]| [head.clone(), boxes.concat()].concat();
    for (boxes, expected) in [
        (
            vec![superbox(b"j2cx", &[info(1), own(b"")])],
            "no codestream outside",
        ),
        (
            vec![own(b""), superbox(b"j2cx", &[info(2), own(b"")])],
            "j2ci box counts",
        ),
        (
            vec![own(b""), superbox(b"j2cx", &[own(b"")])],
            "does not begin with a j2ci",
        ),
        (
            vec![own(b""), superbox(b"j2cx", &[])],
            "does not begin with a j2ci",
        ),
        (
            vec![own(b""), superbox(b"j2cx", &[info(1), own(b"")]), own(b"")],
            "after a j2cx",
        ),
        (
            vec![
                own(b""),
                superbox(b"j2cx", &[info(1), boxed(b"free", b""), own(b"")]),
            ],
            "after an mdat or free",
        ),
        (
            vec![
                own(b""),
                superbox(b"j2cx", &[info(1), own(b""), grey_header()]),
            ],
            "a jp2h box cannot be",
        ),
        (vec![own(b""), info(0)], "a j2ci box cannot be"),
        (vec![], "no codestream outside"),
    ] {
        refused(&with(&boxes), expected);
    }
    let mut deep = own(b"");
    for _ in 0..=boxes_in_file::MAX_DEPTH {
        deep = superbox(b"j2cx", &[info(1), deep]);
    }
    refused(
        &with(&[own(b""), deep]),
        "superboxes are inside one another",
    );
}

#[test]
fn joins_fragments_within_the_limits() {
    let whole = stream(4, 3, 1, b"tail of the codestream");
    let (head, tail) = whole.split_at(30);
    let before = file(&[14], &[grey_header()]);
    let build = |list: &dyn Fn(usize, usize) -> Vec<(usize, usize, u16)>| {
        let boxes = [before.clone(), boxed(b"mdat", tail), boxed(b"mdat", head)].concat();
        let first = before.len() + 8;
        let table = ftbl(&list(first + tail.len() + 8, first));
        [boxes, table].concat()
    };
    let input = build(&|head_at, tail_at| {
        vec![(head_at, 30, 0), (99, 0, 0), (tail_at, whole.len() - 30, 0)]
    });
    let found = read(&input).unwrap();
    assert!(found.departures().is_empty());
    let JpxCodestream::Fragmented(fragments) = &found.codestreams[0] else {
        panic!("a contiguous codestream");
    };
    assert_eq!(fragments.len(), 3);
    assert_eq!(read_codestream(&found, 0).unwrap(), whole);
    let limits = JpxLimits::default().with_max_bytes(whole.len() as u64 - 1);
    let limited = read_jpx(&input, &limits).unwrap();
    assert_eq!(
        read_codestream(&limited, 0).unwrap_err(),
        JpxError::LimitExceeded {
            limit: "max_bytes",
            requested: whole.len() as u64,
            maximum: whole.len() as u64 - 1
        }
    );
    // The limit is for all the codestreams that are read together.
    let twice = JpxLimits::default().with_max_bytes(2 * whole.len() as u64);
    let found = read_jpx(&input, &twice).unwrap();
    assert_eq!(
        read_codestreams(&found, &[0, 0]).unwrap().concat(),
        [&whole[..], &whole].concat()
    );
    assert!(matches!(
        read_codestreams(&found, &[0, 0, 0]),
        Err(JpxError::LimitExceeded {
            limit: "max_bytes",
            ..
        })
    ));
    assert!(refusal(read_codestreams(&found, &[0, 1])).contains("no codestream 1"));

    // Overlapping fragments make no more than the limit either.
    let input = build(&|_, _| vec![(12, 60, 0); 60_000]);
    let limits = JpxLimits::default().with_max_bytes(1 << 20);
    let found = read_jpx(&input, &limits).unwrap();
    assert!(matches!(
        read_codestream(&found, 0),
        Err(JpxError::LimitExceeded {
            requested: 3_600_000,
            ..
        })
    ));

    let truncated = |offset: usize, length: usize| {
        let input = build(&|_, _| vec![(offset, length, 0)]);
        let refusal = refusal(read(&input));
        assert!(
            refusal.contains("Truncated"),
            "{offset} {length}: {refusal}"
        );
    };
    truncated(usize::MAX, 0);
    truncated(usize::MAX, u32::MAX as usize);
    truncated(100_000, 1);
    truncated(12, u32::MAX as usize);
    refused(&build(&|_, _| vec![(11, 4, 0)]), "before byte 12");
    refused(
        &build(&|_, _| vec![(12, 4, 0); 65_536]),
        "does not fit its number",
    );
    let none = file(&[13], &[grey_header(), ftbl(&[])]);
    assert!(refusal(read_codestream(&read(&none).unwrap(), 0)).contains("no whole header"));

    for (table, expected) in [
        (boxed(b"ftbl", &[]), "no flst box"),
        (boxed(b"ftbl", &[1; 7]), "Truncated"),
        (
            superbox(b"ftbl", &[boxed(b"flst", &[0])]),
            "shorter than its count",
        ),
        (superbox(b"ftbl", &[boxed(b"free", &[0, 0])]), "no flst box"),
        (
            superbox(b"ftbl", &vec![boxed(b"flst", &[0, 0]); 2]),
            "a second flst box",
        ),
        (
            superbox(b"ftbl", &[boxed(b"flst", &[0, 0]), grey_header()]),
            "a jp2h box cannot be",
        ),
        (
            boxed(b"ftbl", &[0, 0, 0, 0, b'f', b'l', b's', b't', 0, 0]),
            "without a length",
        ),
    ] {
        refused(&[before.clone(), table].concat(), expected);
    }
}

/// The boxes of Part 1 and Part 2 that can be anywhere, those to ignore, and
/// ones that no text has, in each superbox whose own boxes are few.
#[test]
fn other_boxes_can_be_inside_any_superbox() {
    let whole = stream(4, 3, 1, b"tail");
    let others = |label: &[u8]| {
        [
            boxed(b"free", &[1, 2, 3]),
            boxed(b"xml ", label),
            boxed(b"what", &[4]),
        ]
        .concat()
    };
    let around = |kind: &[u8; 4], label: &[u8], inside: &[Vec<u8>]| {
        let mut boxes = vec![others(label)];
        for one in inside {
            boxes.extend([one.clone(), boxed(b"free", b""), boxed(b"new ", b"")]);
        }
        superbox(kind, &boxes)
    };
    let grid = |kind| boxed(kind, &[0, 9, 0, 1, 0, 8, 0, 1, 0, 0]);
    let resolution = |label| around(b"res ", label, &[grid(b"resc"), grid(b"resd")]);
    let list = |at: usize| fragment_list(&[(at, whole.len(), 0)]);
    let default = superbox(
        b"jp2h",
        &[ihdr(4, 3, 1, 7), enumerated(17), resolution(b"default")],
    );
    let mut input = file(
        &[13],
        &[
            default,
            superbox(
                b"jplh",
                &[
                    around(b"cgrp", b"colour", &[enumerated(17)]),
                    resolution(b"layer"),
                ],
            ),
        ],
    );
    let at = input.len() + 8;
    input.extend(boxed(b"mdat", &whole));
    input.extend(boxed(b"jp2c", &whole));
    input.extend(around(b"ftbl", b"table", &[list(at)]));
    let nested = [
        boxed(b"j2ci", &[0, 0, 0, 1, 0, 0, 0, 0]),
        around(b"ftbl", b"nested", &[list(at)]),
        boxed(b"xml ", b"many"),
        boxed(b"free", b""),
    ];
    input.extend(superbox(b"j2cx", &nested));

    let found = read(&input).unwrap();
    assert!(found.departures().is_empty());
    assert_eq!(found.codestreams.len(), 3);
    for index in 0..3 {
        assert_eq!(read_codestream(&found, index).unwrap(), whole);
    }
    for header in [&found.default_layer_header, &found.layer_headers[0]] {
        let grids = header.resolution.as_ref().unwrap();
        for grid in [grids.capture.unwrap(), grids.default_display.unwrap()] {
            assert_eq!((grid.vertical_numerator, grid.horizontal_numerator), (9, 8));
        }
    }
    assert_eq!(found.color_specifications(0).len(), 1);
    let listed: Vec<_> = found
        .metadata
        .iter()
        .map(|one| (one.place, one.contents.clone()))
        .collect();
    let expected: [(_, &[u8]); 6] = [
        (JpxMetadataPlace::Jp2Header, b"default"),
        (JpxMetadataPlace::LayerHeader(0), b"colour"),
        (JpxMetadataPlace::LayerHeader(0), b"layer"),
        (JpxMetadataPlace::FragmentTable(1), b"table"),
        (JpxMetadataPlace::FragmentTable(2), b"nested"),
        (JpxMetadataPlace::MultipleCodestreams, b"many"),
    ];
    assert_eq!(
        listed,
        expected.map(|(place, text)| (place, JpxMetadata::Contents(Cow::Borrowed(text))))
    );
}

#[test]
fn refuses_what_is_in_another_file_by_name() {
    let url = |text: &[u8]| boxed(b"url ", &[&[0; 4], text].concat());
    let references =
        |count: u8, urls: &[Vec<u8>]| boxed(b"dtbl", &[vec![0, count], urls.concat()].concat());
    let own = boxed(b"jp2c", &stream(4, 3, 1, &[]));
    let input = file(
        &[15],
        &[
            references(2, &[url(b"other.jpx\0"), url(b"\0")]),
            grey_header(),
            own.clone(),
            ftbl(&[(usize::MAX, 1 << 31, 1)]),
        ],
    );
    let found = read(&input).unwrap();
    assert_eq!(found.data_references, ["other.jpx", ""]);
    assert!(found.departures().is_empty());
    assert!(read_codestream(&found, 0).is_ok());
    assert_eq!(
        refusal(read_codestream(&found, 1)),
        "unsupported: codestream 1 has a fragment in another file"
    );
    let header = superbox(b"jpch", &[cref(b"ihdr", &[(12, 14, 1)])]);
    refused(
        &file(&[], &[grey_header(), header, own.clone()]),
        "unsupported: the cref box refers to a ihdr box in another file",
    );
    for (table, expected) in [
        (references(1, &[]), "url boxes that it counts"),
        (references(0, &[url(b"\0")]), "url boxes that it counts"),
        (references(1, &[url(b"no end")]), "NUL"),
        (
            references(1, &[boxed(b"xml ", b"")]),
            "a xml box cannot be in a dtbl",
        ),
        (boxed(b"dtbl", &[0]), "shorter than its fields"),
        (
            [references(0, &[]), references(0, &[])].concat(),
            "a second dtbl",
        ),
    ] {
        refused(&file(&[], &[table, grey_header(), own.clone()]), expected);
    }
}

/// A file with `contents` in an mdat box, and then what `rest` makes with the
/// position of those bytes.
fn with_data(contents: &[u8], rest: impl Fn(usize) -> Vec<Vec<u8>>) -> Vec<u8> {
    let mut input = file(&[], &[grey_header(), boxed(b"mdat", contents)]);
    let at = input.len() - contents.len();
    input.extend(rest(at).concat());
    input.extend(boxed(b"jp2c", &stream(4, 3, 1, &[])));
    input
}

#[test]
fn a_cross_reference_is_as_the_box_that_it_stands_for() {
    // The contents of an ihdr box in two pieces, the second one first, and
    // those of an asoc and a cgrp box.
    let header = &ihdr(4, 3, 1, 9)[8..];
    let associated = [
        boxed(b"lbl ", "caf\u{e9}".as_bytes()),
        boxed(b"xml ", b"<a/>"),
    ]
    .concat();
    let colors = enumerated(16);
    let data = [&header[10..], &header[..10], &associated, &colors].concat();
    let split = associated.len() - 2;
    let input = with_data(&data, |at| {
        vec![
            superbox(
                b"jpch",
                &[
                    cref(b"ihdr", &[(at + 4, 10, 0), (at, 4, 0)]),
                    cref(b"asoc", &[(at + 14, associated.len(), 0)]),
                    cref(
                        b"asoc",
                        &[
                            (at + 14, split, 0),
                            (at + 14 + split, 1, 0),
                            (at + 15 + split, 1, 0),
                        ],
                    ),
                ],
            ),
            superbox(
                b"jplh",
                &[cref(
                    b"cgrp",
                    &[(at + 14 + associated.len(), colors.len(), 0)],
                )],
            ),
        ]
    });
    let found = read(&input).unwrap();
    assert!(found.departures().is_empty());
    assert_eq!(found.component_format(0, 0).unwrap().bits_per_sample, 10);
    assert!(matches!(
        found.color_specifications(0)[0].method,
        JpxColorMethod::Enumerated { space: 16, .. }
    ));
    let kinds: Vec<_> = found
        .metadata
        .iter()
        .map(|one| (&one.box_type, one.parent))
        .collect();
    assert_eq!(
        kinds,
        [
            (b"asoc", None),
            (b"lbl ", Some(0)),
            (b"xml ", Some(0)),
            (b"asoc", None),
            (b"lbl ", Some(3)),
            (b"xml ", Some(3))
        ]
    );
    assert_eq!(
        found.metadata[1].contents,
        JpxMetadata::Label("caf\u{e9}".into())
    );

    let one = |kind: &'static [u8; 4], fragments: &'static [(usize, usize)]| {
        move |at: usize| {
            let list: Vec<_> = fragments
                .iter()
                .map(|&(from, len)| (at + from, len, 0))
                .collect();
            vec![superbox(b"jpch", &[cref(kind, &list)])]
        }
    };
    refused(&with_data(b"", one(b"cref", &[])), "refers to another cref");
    refused(
        &with_data(&[0; 14], one(b"jp2c", &[(0, 14)])),
        "a jp2c box cannot be",
    );
    refused(
        &with_data(&[0; 8], one(b"asoc", &[(0, 8)])),
        "without a length",
    );
    refused(
        &with_data(&[0; 9], one(b"asoc", &[(0, 4), (5, 4)])),
        "without a length",
    );
    // An error in joined bytes is reported where the reference is.
    let input = with_data(&[0; 15], one(b"ihdr", &[(0, 7), (8, 7)]));
    let reference = input.windows(4).position(|one| one == b"cref").unwrap() - 4;
    assert!(matches!(
        read(&input),
        Err(JpxError::Container(ContainerError::InvalidBox { offset: Some(at), .. }))
            if at == reference
    ));
    for place in [b"jp2h", b"grp "] {
        let boxes = [superbox(place, &[cref(b"xml ", &[])])];
        let result = read(&with_data(b"", |_| boxes.to_vec())).map(|_| ());
        assert_eq!(result.is_ok(), place == b"grp ", "{result:?}");
    }
    refused(
        &with_data(b"", |_| vec![cref(b"xml ", &[])]),
        "a cref box cannot be",
    );
}

#[test]
fn metadata_keeps_its_place_and_what_it_is_associated_with() {
    let id = [3; 16];
    let numbers = boxed(b"nlst", &[0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 1, 0]);
    let inner = superbox(
        b"asoc",
        &[
            boxed(b"xml ", b"<b/>"),
            boxed(b"uuid", &[&id[..], b"data"].concat()),
        ],
    );
    let input = file(
        &[],
        &[
            boxed(b"jp2i", b"rights"),
            superbox(
                b"jp2h",
                &[
                    ihdr(4, 3, 1, 7),
                    boxed(b"what", b"?"),
                    enumerated(17),
                    boxed(b"xml ", b"<a/>"),
                ],
            ),
            superbox(b"jpch", &[boxed(b"lbl ", b"stream"), boxed(b"roid", &[0])]),
            superbox(b"jplh", &[boxed(b"lbl ", b"layer")]),
            superbox(
                b"asoc",
                &[numbers, superbox(b"grp ", &[inner, boxed(b"what", b"?")])],
            ),
            boxed(b"bfil", &id),
            boxed(b"xmld", b"<!-- -->"),
            boxed(b"jp2c", &stream(4, 3, 1, &[])),
        ],
    );
    let found = read(&input).unwrap();
    let contents = |bytes: &'static [u8]| JpxMetadata::Contents(bytes.into());
    let expected = [
        (JpxMetadataPlace::File, None, b"jp2i", contents(b"rights")),
        (
            JpxMetadataPlace::Jp2Header,
            None,
            b"xml ",
            contents(b"<a/>"),
        ),
        (
            JpxMetadataPlace::CodestreamHeader(0),
            None,
            b"lbl ",
            JpxMetadata::Label("stream".into()),
        ),
        (
            JpxMetadataPlace::CodestreamHeader(0),
            None,
            b"roid",
            contents(&[0]),
        ),
        (
            JpxMetadataPlace::LayerHeader(0),
            None,
            b"lbl ",
            JpxMetadata::Label("layer".into()),
        ),
        (
            JpxMetadataPlace::File,
            None,
            b"asoc",
            JpxMetadata::Association,
        ),
        (
            JpxMetadataPlace::File,
            Some(5),
            b"nlst",
            JpxMetadata::NumberList(vec![
                JpxEntity::RenderedResult,
                JpxEntity::Codestream(0),
                JpxEntity::Layer(256),
            ]),
        ),
        (JpxMetadataPlace::File, Some(5), b"grp ", JpxMetadata::Group),
        (
            JpxMetadataPlace::File,
            Some(7),
            b"asoc",
            JpxMetadata::Association,
        ),
        (JpxMetadataPlace::File, Some(8), b"xml ", contents(b"<b/>")),
        (
            JpxMetadataPlace::File,
            Some(8),
            b"uuid",
            JpxMetadata::Identified {
                id,
                data: b"data".to_vec().into(),
            },
        ),
        (
            JpxMetadataPlace::File,
            None,
            b"bfil",
            JpxMetadata::Identified {
                id,
                data: vec![].into(),
            },
        ),
        (JpxMetadataPlace::File, None, b"xmld", contents(b"<!-- -->")),
    ]
    .map(|(place, parent, box_type, contents)| JpxMetadataBox {
        place,
        parent,
        box_type: *box_type,
        contents,
    });
    assert_eq!(found.metadata, expected);
    assert!(
        found.metadata.iter().all(|one| !matches!(
            &one.contents,
            JpxMetadata::Contents(Cow::Owned(_))
                | JpxMetadata::Identified {
                    data: Cow::Owned(_),
                    ..
                }
        )),
        "a payload that is whole in the file is borrowed"
    );

    let associated = |one: Vec<u8>| superbox(b"asoc", &[boxed(b"xml ", b""), one]);
    for (one, expected) in [
        (superbox(b"asoc", &[boxed(b"xml ", b"")]), "fewer than two"),
        (
            superbox(b"asoc", &[boxed(b"grp ", b""), boxed(b"xml ", b"")]),
            "the first of an asoc",
        ),
        (
            superbox(b"asoc", &[cref(b"grp ", &[]), boxed(b"xml ", b"")]),
            "a grp box cannot be the first of an asoc",
        ),
        (associated(boxed(b"nlst", &[0, 0, 0, 1])), "reserved number"),
        (associated(boxed(b"nlst", &[3, 0, 0, 1])), "reserved number"),
        (associated(boxed(b"nlst", &[0, 0, 0])), "length of an nlst"),
        (associated(boxed(b"nlst", &[])), "length of an nlst"),
        (associated(boxed(b"jpch", &[])), "a jpch box cannot be"),
        (associated(boxed(b"jp2c", &[])), "a jp2c box cannot be"),
        (boxed(b"nlst", &[0; 4]), "a nlst box cannot be"),
        (boxed(b"lbl ", b"a/b"), "UTF-8"),
        (boxed(b"lbl ", b"a\n"), "UTF-8"),
        (boxed(b"lbl ", &[0xc2, 0x85]), "UTF-8"),
        (boxed(b"lbl ", &[0xff]), "UTF-8"),
        (boxed(b"uuid", &[0; 15]), "shorter than its fields"),
    ] {
        refused(&with_data(b"", |_| vec![one.clone()]), expected);
    }
    let mut deep = boxed(b"xml ", b"");
    for _ in 0..=boxes_in_file::MAX_DEPTH {
        deep = superbox(b"grp ", &[deep]);
    }
    refused(
        &with_data(b"", |_| vec![deep.clone()]),
        "superboxes are inside one another",
    );
}

/// The options of a picture of 6 by 5.
fn copt(repeats: u8) -> Vec<u8> {
    boxed(b"copt", &[0, 0, 0, 5, 0, 0, 0, 6, repeats])
}

fn inst(head: &[u8; 8], instructions: &[u32]) -> Vec<u8> {
    let fields = instructions.iter().flat_map(|field| field.to_be_bytes());
    let fields = fields.collect::<Vec<_>>();
    boxed(b"inst", &[&head[..], &fields].concat())
}

fn composed(children: &[Vec<u8>]) -> Vec<u8> {
    let own = boxed(b"jp2c", &stream(4, 3, 1, &[]));
    file(&[], &[grey_header(), superbox(b"comp", children), own])
}

/// M.11.10.1 and M.11.10.2: every field, and the values that stand for more
/// than a number.
#[test]
fn reads_the_instructions_of_a_composition() {
    let all = inst(
        &[0, 0x6b, 1, 2, 0, 0, 3, 232],
        &[
            [1, 2, 3, 4, 0x8000_0005, 6, 7, 8, 9, 10, 0x14],
            [0, 0, 0, 0, 0x7fff_ffff, 0x7fff_ffff, 0, 0, 0, 0, 0],
        ]
        .concat(),
    );
    let input = composed(&[
        copt(3),
        all,
        boxed(b"free", b"copt"),
        boxed(b"abcd", b"unknown"),
        inst(&[0, 0, 0xff, 0xff, 0, 0, 0, 9], &[]),
    ]);
    let found = read(&input).unwrap();
    assert!(found.departures().is_empty());
    let composition = found.composition.unwrap();
    assert_eq!((composition.width, composition.height), (6, 5));
    assert_eq!(composition.repeats, Some(3));
    let [set, none] = &composition.instruction_sets[..] else {
        panic!("two sets");
    };
    assert_eq!((set.repeats, set.tick, set.len()), (Some(0x102), 1000, 2));
    let first = JpxInstruction {
        offset: (1, 2),
        size: Some((3, 4)),
        persist: true,
        life: Some(5),
        next_use: 6,
        crop: Some(JpxCrop {
            x: 7,
            y: 8,
            width: 9,
            height: 10,
        }),
        rotation: JpxRotation {
            quarter_turns: 3,
            flipped: true,
        },
    };
    let second = JpxInstruction {
        offset: (0, 0),
        size: Some((0, 0)),
        persist: false,
        life: None,
        next_use: 0x7fff_ffff,
        crop: Some(JpxCrop {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        }),
        rotation: JpxRotation::default(),
    };
    assert_eq!(set.instructions().collect::<Vec<_>>(), [first, second]);
    assert_eq!(
        (set.instruction(2), set.instruction(usize::MAX)),
        (None, None)
    );
    assert!(!set.is_empty() && none.is_empty());
    // Without LIFE there is nothing for a tick to count.
    assert_eq!((none.repeats, none.tick, none.len()), (None, 0, 0));
    assert_eq!(
        (none.instruction(0), none.instructions().count()),
        (None, 0)
    );
    let input = composed(&[copt(255), inst(&[0; 8], &[])]);
    assert_eq!(read(&input).unwrap().composition.unwrap().repeats, None);
}

/// Table M.38: a set has any of the parameters, in the order of Figure M.27.
#[test]
fn an_instruction_has_the_parameters_of_its_set_and_defaults() {
    let defaults = JpxInstruction {
        offset: (0, 0),
        size: None,
        persist: true,
        life: Some(0),
        next_use: 0,
        crop: None,
        rotation: JpxRotation::default(),
    };
    for groups in 1_u8..32 {
        let mut fields = Vec::new();
        let mut kind = 0;
        let mut expected = defaults;
        let mut take = |group: u8, bit: u8, count: u32| {
            (groups & group != 0).then(|| {
                kind |= bit;
                let first = fields.len() as u32 + 1;
                fields
                    .extend((first..first + count).map(|field| if bit == 64 { 3 } else { field }));
                first
            })
        };
        if let Some(at) = take(1, 1, 2) {
            expected.offset = (at, at + 1);
        }
        expected.size = take(2, 2, 2).map(|at| (at, at + 1));
        if let Some(at) = take(4, 8, 2) {
            (expected.persist, expected.life, expected.next_use) = (false, Some(at), at + 1);
        }
        expected.crop = take(8, 32, 4).map(|at| JpxCrop {
            x: at,
            y: at + 1,
            width: at + 2,
            height: at + 3,
        });
        if take(16, 64, 1).is_some() {
            expected.rotation.quarter_turns = 2;
        }
        let input = composed(&[copt(0), inst(&[0, kind, 0, 0, 0, 0, 0, 1], &fields)]);
        let composition = read(&input).unwrap().composition.unwrap();
        let set = &composition.instruction_sets[0];
        assert_eq!(set.instructions().collect::<Vec<_>>(), [expected], "{kind}");
    }
}

/// Table M.40bis.
#[test]
fn a_rotation_is_one_that_the_table_has() {
    let read = |field: u32| {
        let input = composed(&[copt(0), inst(&[0, 64, 0, 0, 0, 0, 0, 0], &[0, field])]);
        let composition = read(&input).map(|file| file.composition.unwrap());
        composition.map(|one| one.instruction_sets[0].instruction(1).unwrap().rotation)
    };
    let turned = |quarter_turns, flipped| JpxRotation {
        quarter_turns,
        flipped,
    };
    assert_eq!(read(0).unwrap(), turned(0, false));
    for turns in 0..4 {
        assert_eq!(read(1 + u32::from(turns)).unwrap(), turned(turns, false));
        assert_eq!(read(17 + u32::from(turns)).unwrap(), turned(turns, true));
    }
}

/// What the standard reserves is for the reader of the instructions to refuse.
/// The rest of the file does not depend on it.
#[test]
fn instructions_that_use_what_is_reserved_are_described() {
    let set = |kind: [u8; 2], fields: &[u32]| {
        let head = [kind[0], kind[1], 0, 3, 0, 0, 0, 1];
        let input = composed(&[copt(0), inst(&head, fields)]);
        let file = read(&input).unwrap();
        assert!(read_codestream(&file, 0).is_ok());
        let set = &file.composition.unwrap().instruction_sets[0];
        let count = set.instructions().count();
        (set.reserved(), set.len(), count, set.repeats, set.tick)
    };
    for field in [5, 8, 15, 16, 21, 32, 33, 0x101, 0x8000_0001, u32::MAX] {
        let (reserved, len, count, ..) = set([0, 64], &[1, field, 1]);
        assert!(reserved.unwrap().contains("a reserved rotation"));
        assert_eq!((len, count), (3, 1));
    }
    for (kind, fields) in [
        ([0, 4], &[][..]),
        ([0, 16], &[1]),
        ([0, 128 + 8], &[1, u32::MAX]),
        ([128, 1], &[1, 2]),
    ] {
        let (reserved, len, count, repeats, tick) = set(kind, fields);
        assert!(reserved.unwrap().contains("parameters that are reserved"));
        assert_eq!((len, count, repeats), (0, 0, Some(3)));
        assert_eq!(tick, u32::from(kind[1] & 8 != 0));
    }
    let (reserved, len, ..) = set([0, 64], &[1]);
    assert_eq!((reserved, len), (None, 1));
}

#[test]
fn a_composition_that_is_not_whole_is_refused() {
    let set = || inst(&[0; 8], &[]);
    let options = |contents: &[u8]| boxed(b"copt", contents);
    let one = |kind: [u8; 2], fields: &[u32]| {
        vec![copt(0), inst(&[kind[0], kind[1], 0, 0, 0, 0, 0, 1], fields)]
    };
    for (children, expected) in [
        (vec![], "invalid: the comp box does not have"),
        (vec![copt(0)], "invalid: the comp box does not have"),
        (vec![set(), copt(0)], "invalid: the comp box does not begin"),
        (
            vec![boxed(b"free", b""), copt(0), set()],
            "does not begin with",
        ),
        (vec![copt(0), set(), copt(0)], "invalid: a second copt box"),
        (vec![copt(0), set(), enumerated(17)], "in the comp box"),
        (vec![options(&[1; 8]), set()], "is not 9 bytes"),
        (vec![options(&[1; 10]), set()], "is not 9 bytes"),
        (
            vec![options(&[0, 0, 0, 0, 0, 0, 0, 1, 0]), set()],
            "no width",
        ),
        (
            vec![options(&[0, 0, 0, 1, 0, 0, 0, 0, 0]), set()],
            "no width",
        ),
        (
            vec![copt(0), boxed(b"inst", &[0; 7])],
            "shorter than its fields",
        ),
        (one([0, 0], &[1]), "invalid: the length of an inst box"),
        (
            one([0, 1], &[1, 2, 3]),
            "invalid: the length of an inst box",
        ),
        (
            one([0, 8], &[1, 0x8000_0000]),
            "invalid: an instruction of an inst box has a NEXT-USE",
        ),
        // The rotation before it is reserved.
        (
            one([0, 72], &[1, 0, 5, 1, 0x8000_0000, 1]),
            "invalid: an instruction of an inst box has a NEXT-USE",
        ),
    ] {
        refused(&composed(&children), expected);
    }
    // Elsewhere these boxes have no meaning.
    for misplaced in [copt(0), set()] {
        let own = boxed(b"jp2c", &stream(4, 3, 1, &[]));
        refused(&file(&[], &[grey_header(), misplaced, own]), "invalid");
    }
}

#[test]
fn a_file_without_its_required_boxes_is_refused() {
    let own = boxed(b"jp2c", &stream(4, 3, 1, &[]));
    let good = [grey_header(), own.clone()].concat();
    let with = |boxes: &[Vec<u8>]| [boxes.concat(), good.clone()].concat();
    refused(b"", "Truncated");
    refused(
        &with(&[ftyp(&[b"jpx "]), signature()]),
        "does not begin with",
    );
    refused(&with(&[boxed(b"jP  ", &[0; 4]), ftyp(&[b"jpx "])]), "magic");
    refused(
        &with(&[signature(), ftyp(&[b"jp2 "]), rreq(&[])]),
        "does not list the jpx brand",
    );
    refused(&with(&[signature(), ftyp(&[b"jpx "])]), "no rreq box");
    refused(&with(&[start(&[]), rreq(&[])]), "a second rreq box");
    refused(&with(&[start(&[]), grey_header()]), "a second jp2h box");
    refused(&with(&[start(&[]), signature()]), "a jP box cannot be");
    refused(&start(&[]), "no codestream");
    refused(&[start(&[]), own.clone()].concat(), "no ihdr box");
    let bare = superbox(b"jp2h", &[ihdr(4, 3, 1, 7)]);
    refused(&file(&[], &[bare, own.clone()]), "no colr box");
    let late = superbox(b"jp2h", &[enumerated(17), ihdr(4, 3, 1, 7)]);
    refused(
        &file(&[], &[late, own.clone()]),
        "not the first of the jp2h",
    );
    let header = boxed(b"jpch", &[]);
    refused(
        &file(&[], &[grey_header(), header, own.clone(), own]),
        "for each codestream",
    );

    let requirements =
        |contents: &[u8]| with(&[signature(), ftyp(&[b"jpx "]), boxed(b"rreq", contents)]);
    refused(&requirements(&[]), "shorter than its fields");
    refused(
        &requirements(&[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        "ML field",
    );
    refused(
        &requirements(&[1, 0, 0, 0, 1, 0, 0]),
        "shorter than its fields",
    );
    refused(
        &requirements(&[1, 0, 0, 0xff, 0xff, 0, 0]),
        "shorter than its fields",
    );
    refused(
        &requirements(&[1, 0, 0, 0, 0, 0xff, 0xff]),
        "shorter than its fields",
    );
    refused(
        &requirements(&[1, 0, 0, 0, 0, 0, 0, 0]),
        "longer than its fields",
    );
    let vendor = [
        &[2, 1, 2, 3, 4, 0, 1, 0, 5, 6, 7, 0, 1][..],
        &[9; 16],
        &[8, 9],
    ]
    .concat();
    assert_eq!(
        read(&requirements(&vendor)).unwrap().requirements,
        JpxRequirements {
            fully_understand: 0x102,
            display: 0x304,
            standard: vec![JpxRequirement {
                feature: 5,
                mask: 0x607
            }],
            vendor: vec![JpxVendorRequirement {
                id: [9; 16],
                mask: 0x809
            }],
        }
    );
}

/// The rules that `input` breaks, all of which leave its pictures certain, so
/// that it gives its first codestream: that of `stream(4, 3, 1, &[])`.
#[track_caller]
fn broken(input: &[u8]) -> Vec<JpxRule> {
    let file = read(input).unwrap();
    assert!(file.departures().iter().all(|one| one.doubt.is_none()));
    assert!(file.image_header(0).is_some());
    assert_eq!(read_codestream(&file, 0).unwrap(), stream(4, 3, 1, &[]));
    file.departures().iter().map(|one| one.rule).collect()
}

#[test]
fn a_rule_that_leaves_the_pictures_certain_is_reported() {
    let whole = stream(4, 3, 1, &[]);
    let own = boxed(b"jp2c", &whole);
    let rest = [grey_header(), own.clone()].concat();
    let mut minor = [start(&[]), rest.clone()].concat();
    let position = 12 + 8 + 7;
    assert_eq!(minor[position], 1);
    minor[position] = 0;
    assert_eq!(broken(&minor), [JpxRule::MinorVersion]);
    // M.8 is of files whose brand is `jpx `.
    minor[20..24].copy_from_slice(b"jp2 ");
    assert_eq!(broken(&minor), []);

    let free = boxed(b"free", b"");
    let late = [signature(), ftyp(&[b"jpx "]), free.clone(), rreq(&[]), rest].concat();
    assert_eq!(broken(&late), [JpxRule::RequirementsAfterFileType]);

    let fragmented = |brand: &'static [u8; 4], feature: &'static [u16], order: [usize; 2]| {
        let head = [
            signature(),
            ftyp(&[b"jpx ", brand]),
            rreq(feature),
            grey_header(),
        ]
        .concat();
        let at = head.len() + 8;
        // The halves are in the file in the order asked for.
        let halves = [&whole[..20], &whole[20..]];
        let data = order.map(|half| halves[half]).concat();
        let first = if order[0] == 0 {
            at
        } else {
            at + halves[1].len()
        };
        let second = if order[0] == 0 { at + 20 } else { at };
        let table = ftbl(&[(first, 20, 0), (second, whole.len() - 20, 0)]);
        [head, boxed(b"mdat", &data), table].concat()
    };
    assert_eq!(broken(&fragmented(b"jpx ", &[13], [0, 1])), []);
    assert_eq!(broken(&fragmented(b"jpx ", &[14], [1, 0])), []);
    assert_eq!(broken(&fragmented(b"jpxb", &[13], [0, 1])), []);
    for (feature, order) in [(&[14][..], [0, 1]), (&[13], [1, 0])] {
        assert_eq!(
            broken(&fragmented(b"jpx ", feature, order)),
            [JpxRule::FragmentsListed]
        );
    }
    for brand in [b"jpxb", b"jhxb"] {
        assert_eq!(
            broken(&fragmented(brand, &[14], [1, 0])),
            [JpxRule::BaselineFragmentOrder]
        );
    }

    for (kind, rules) in [
        (b"mdat", &[JpxRule::BaselineHeaderPosition][..]),
        (b"free", &[]),
    ] {
        for (brand, rules) in [(b"jpxb", rules), (b"jpx ", &[])] {
            let input = [
                signature(),
                ftyp(&[b"jpx ", brand]),
                rreq(&[]),
                boxed(kind, b""),
                grey_header(),
                own.clone(),
            ];
            assert_eq!(broken(&input.concat()), rules);
        }
    }

    let color = &enumerated(16)[8..];
    let grouped = with_data(color, |at| {
        let group = superbox(b"cgrp", &[cref(b"colr", &[(at, color.len(), 0)])]);
        vec![superbox(b"jplh", &[group])]
    });
    assert_eq!(broken(&grouped), [JpxRule::CrossReferencePlace]);
    let file = read(&grouped).unwrap();
    assert!(matches!(
        file.color_specifications(0)[0].method,
        JpxColorMethod::Enumerated { space: 16, .. }
    ));
    let at = file.departures()[0].offset as usize;
    assert_eq!(&grouped[at + 4..at + 8], b"cref");
}

/// M.11.4 (page 188) has no `cref` box in a `comp` box, and no text says that
/// what it refers to is of the composition. What a reader skips changes nothing.
#[test]
fn a_rule_that_leaves_a_picture_in_doubt_keeps_the_samples() {
    let options = copt(4);
    let set = inst(&[0; 8], &[]);
    let data = [&options[8..], &set[8..]].concat();
    let split = options.len() - 8;
    let file = |kinds: &[&[u8; 4]]| {
        with_data(&data, |at| {
            let boxes = kinds.iter().map(|kind| match *kind {
                b"copt" => cref(b"copt", &[(at, split, 0)]),
                b"inst" => cref(b"inst", &[(at + split, set.len() - 8, 0)]),
                b"OPTS" => options.clone(),
                b"INST" => set.clone(),
                kind => cref(kind, &[(at, 1, 0)]),
            });
            vec![superbox(b"comp", &boxes.collect::<Vec<_>>())]
        })
    };
    for skipped in [b"free", b"abcd"] {
        let input = file(&[b"OPTS", b"INST", skipped]);
        assert_eq!(broken(&input), [JpxRule::CrossReferencePlace]);
    }
    // The second has a first `cref` box that is no doubt.
    for (kinds, doubtful) in [
        (&[b"copt", b"INST"][..], 0),
        (&[b"OPTS", b"abcd", b"inst"], 1),
        (&[b"copt", b"inst"], 0),
    ] {
        let input = file(kinds);
        let file = read(&input).unwrap();
        let composition = file.composition.as_ref().unwrap();
        assert_eq!((composition.width, composition.repeats), (6, Some(4)));
        let places = input.windows(4).enumerate();
        let places = places.filter(|(_, kind)| kind == b"cref");
        let places = places.map(|(at, _)| at as u64 - 4).collect::<Vec<_>>();
        let expected = JpxDeparture {
            rule: JpxRule::CrossReferencePlace,
            offset: places[0],
            doubt: Some(places[doubtful]),
        };
        assert_eq!(file.departures(), [expected]);
        for refused in [
            admit_samples(&file).err(),
            read_codestream(&file, 0).err(),
            read_codestreams(&file, &[0]).err(),
        ] {
            let Some(JpxError::Container(ContainerError::Unsupported {
                offset, message, ..
            })) = refused
            else {
                panic!("{refused:?}");
            };
            assert_eq!(offset.map(|at| at as u64), expected.doubt);
            assert!(message.contains("M.11.4") && message.contains("in doubt"));
        }
    }
}

/// A box that is in pieces has no place of its own in the file. A rule that is
/// broken inside it is reported where the reference to it is.
#[test]
fn a_departure_in_pieces_has_a_position_in_the_file() {
    let color = &enumerated(16)[8..];
    let input = with_data(color, |at| {
        // A `cref` box to the colour, whose first bytes are apart from the rest.
        let inner = cref(b"colr", &[(at, color.len(), 0)]);
        let pieces = |from: usize| [(from + 8, 11, 0), (from + 27, inner.len() - 11, 0)];
        let from = at + color.len();
        let data = [&inner[..11], &[0; 8], &inner[11..]].concat();
        vec![
            boxed(b"mdat", &data),
            superbox(b"jplh", &[cref(b"cgrp", &pieces(from))]),
        ]
    });
    assert_eq!(broken(&input), [JpxRule::CrossReferencePlace]);
    let file = read(&input).unwrap();
    assert!(matches!(
        file.color_specifications(0)[0].method,
        JpxColorMethod::Enumerated { space: 16, .. }
    ));
    let header = input.windows(4).position(|kind| kind == b"jplh").unwrap() as u64;
    assert_eq!(file.departures()[0].offset, header + 4);
}

#[test]
fn a_codestream_that_is_not_the_one_described_is_refused() {
    let with = |header: Vec<u8>, codestream: &[u8]| {
        let header = superbox(b"jp2h", &[header, enumerated(17)]);
        let input = file(&[], &[header, boxed(b"jp2c", codestream)]);
        refusal(read_codestream(&read(&input).unwrap(), 0))
    };
    let mut other = ihdr(4, 3, 1, 7);
    other[8 + 11] = 11;
    assert!(with(other, &stream(4, 3, 1, &[])).contains("compression type 11"));
    let expected = "not of the size and components";
    assert!(with(ihdr(4, 4, 1, 7), &stream(4, 3, 1, &[])).contains(expected));
    assert!(with(ihdr(5, 3, 1, 7), &stream(4, 3, 1, &[])).contains(expected));
    assert!(with(ihdr(4, 3, 2, 7), &stream(4, 3, 1, &[])).contains(expected));
    let mut origin = stream(4, 3, 1, &[]);
    origin[19] = 5;
    assert!(with(ihdr(4, 3, 1, 7), &origin).contains(expected));
    assert!(with(ihdr(4, 3, 1, 7), b"").contains("no whole header"));
    assert!(with(ihdr(4, 3, 1, 7), &[0; 64]).contains("does not begin as"));
}

/// A file that has every kind of box that is read, and whose last box it needs.
fn rich() -> Vec<u8> {
    let header = &ihdr(2, 2, 1, 255)[8..];
    let group = superbox(b"cgrp", &[enumerated(16), boxed(b"colr", &[3, 1, 2, 9, 9])]);
    let tail = &stream(2, 2, 1, b"abc")[30..];
    let data = [&header[9..], &header[..9], &group[8..], tail].concat();
    let mut input = file(
        &[2, 14],
        &[
            boxed(
                b"dtbl",
                &[vec![0, 1], boxed(b"url ", b"\0\0\0\0a\0")].concat(),
            ),
            superbox(
                b"jp2h",
                &[
                    ihdr(4, 3, 1, 7),
                    enumerated(17),
                    boxed(b"pclr", &[0, 2, 1, 7, 10, 20]),
                    boxed(b"cmap", &[0, 0, 1, 0]),
                    superbox(b"res ", &[boxed(b"resd", &[0, 1, 0, 1, 0, 1, 0, 1, 0, 0])]),
                ],
            ),
            boxed(b"mdat", &data),
            boxed(b"jpch", &[]),
            superbox(
                b"comp",
                &[
                    copt(1),
                    inst(&[0, 1, 0, 0, 0, 0, 0, 0], &[1, 2]),
                    inst(
                        &[0, 0x6a, 0, 1, 0, 0, 0, 1],
                        &[4, 5, 6, 1, 0, 0, 1, 1, 0x13],
                    ),
                ],
            ),
        ],
    );
    let at = input
        .windows(data.len())
        .position(|one| one == data)
        .unwrap();
    let registered = |codestream| boxed(b"creg", &[0, 1, 0, 1, 0, codestream, 1, 1, 0, 0]);
    let first = stream(2, 2, 1, &[]);
    let boxes = [
        superbox(
            b"jpch",
            &[
                cref(b"ihdr", &[(at + 5, 9, 0), (at, 5, 0)]),
                boxed(b"bpcc", &[3]),
                boxed(b"lbl ", b"two"),
            ],
        ),
        boxed(b"jpch", &[]),
        superbox(
            b"jplh",
            &[
                cref(b"cgrp", &[(at + 14, group.len() - 8, 0)]),
                registered(0),
                boxed(b"opct", &[2, 1, 7]),
                boxed(b"pxfm", &[0, 1, 0, 0, 0x30, 1]),
            ],
        ),
        superbox(
            b"jplh",
            &[registered(1), boxed(b"cdef", &[0, 1, 0, 0, 0, 0, 0, 1])],
        ),
        superbox(
            b"asoc",
            &[
                boxed(b"nlst", &[1, 0, 0, 1]),
                superbox(b"grp ", &[boxed(b"uuid", &[1; 18])]),
            ],
        ),
        boxed(b"jp2c", &stream(4, 3, 1, b"one")),
        boxed(b"mdat", &first[..30]),
    ];
    input.extend(boxes.concat());
    let head = input.len() - 30;
    let tail = at + data.len() - tail.len();
    input.extend(ftbl(&[(head, 30, 0), (tail, first.len() + 3 - 30, 0)]));
    let info = boxed(b"j2ci", &[0, 0, 0, 1, 0, 0, 0, 0]);
    input.extend(superbox(
        b"j2cx",
        &[info, boxed(b"jp2c", &stream(4, 3, 1, b"end"))],
    ));
    input
}

/// Read everything that a file gives, for its panics.
fn exercise(input: &[u8]) -> bool {
    let limits = JpxLimits::default().with_max_bytes(1 << 20);
    let Ok(file) = read_jpx(input, &limits) else {
        return false;
    };
    for index in 0..file.codestreams.len().min(8) {
        let _ = read_codestream(&file, index);
        let _ = (file.component_format(index, 0), file.palette(index));
        let _ = file.component_mapping(index);
    }
    let groups = file.extensions.iter().flat_map(|one| &one.groups);
    let sets = groups.flat_map(|one| &one.instruction_sets);
    let composition = file.composition.iter();
    for set in composition
        .flat_map(|one| &one.instruction_sets)
        .chain(sets)
    {
        assert!(set.instructions().count() == set.len() || set.reserved().is_some());
    }
    for index in 0..file.metadata.len() {
        let _ = (file.entities(index, 0), file.entities(index, u32::MAX - 1));
    }
    let count = file.layer_count();
    for index in (0..count.min(8)).chain(count.checked_sub(1)) {
        let _ = (
            file.layer_codestreams(index),
            file.color_specifications(index),
        );
        let _ = (file.channel_definitions(index), file.pixel_formats(index));
        let _ = file.resolution(index);
    }
    true
}

#[test]
fn every_truncation_is_refused() {
    let input = rich();
    let file = read(&input).unwrap();
    assert!(file.departures().is_empty());
    assert_eq!((file.codestreams.len(), file.layers), (3, 2));
    assert!(file.resolution(1).unwrap().default_display.is_some());
    assert!(file.palette(1).is_some());
    let last: Vec<_> = (0..3)
        .map(|index| read_codestream(&file, index).unwrap()[45..].to_vec())
        .collect();
    assert_eq!(last, [b"one", b"abc", b"end"]);
    for length in 0..input.len() {
        assert!(!exercise(&input[..length]), "{length} bytes");
    }
}

#[test]
fn no_changed_byte_panics() {
    let input = rich();
    assert!(exercise(&input));
    let mut changed = input.clone();
    for at in 0..input.len() {
        for value in [
            0,
            1,
            0x7f,
            0x80,
            0xff,
            input[at] ^ 1,
            input[at].wrapping_add(8),
        ] {
            changed[at] = value;
            exercise(&changed);
        }
        changed[at] = input[at];
    }
}

#[test]
fn a_box_without_a_length_is_the_last_of_the_file() {
    let whole = stream(4, 3, 1, b"to the end");
    let open = |kind: &[u8; 4], contents: &[u8]| [&[0; 4], &kind[..], contents].concat();
    let input = file(&[], &[grey_header(), open(b"jp2c", &whole)]);
    assert_eq!(read_codestream(&read(&input).unwrap(), 0).unwrap(), whole);
    let own = boxed(b"jp2c", &whole);
    let info = boxed(b"j2ci", &[0, 0, 0, 1, 0, 0, 0, 0]);
    let nested = [info, open(b"jp2c", &whole)].concat();
    let input = file(&[], &[grey_header(), own.clone(), open(b"j2cx", &nested)]);
    assert_eq!(read_codestream(&read(&input).unwrap(), 1).unwrap(), whole);
    let input = file(&[], &[grey_header(), own, boxed(b"j2cx", &nested)]);
    refused(&input, "without a length");
    let head = file(&[13], &[grey_header(), boxed(b"mdat", &whole)]);
    let list = &fragment_list(&[(head.len() - whole.len(), whole.len(), 0)])[8..];
    let input = [head, open(b"ftbl", &open(b"flst", list))].concat();
    assert_eq!(read_codestream(&read(&input).unwrap(), 0).unwrap(), whole);
}

#[test]
fn the_limits_bound_what_references_repeat() {
    let limited = |input: &[u8], limits: JpxLimits| match read_jpx(input, &limits) {
        Err(JpxError::LimitExceeded { limit, .. }) => limit,
        other => panic!("{other:?}"),
    };
    let input = rich();
    let few = JpxLimits::default().with_max_boxes(20);
    assert_eq!(limited(&input, few), "max_boxes");
    let few = JpxLimits::default().with_max_bytes(16);
    assert_eq!(limited(&input, few), "max_bytes");

    // Each asoc box refers twice to the bytes of the next, so that the boxes
    // double at every step and nothing in the file is large.
    let mut levels = vec![[boxed(b"xml ", b""), boxed(b"xml ", b"")].concat()];
    let before = file(&[], &[grey_header()]).len();
    let mut data = levels[0].clone();
    let mut at = before + 8;
    for _ in 0..28 {
        let below = cref(b"asoc", &[(at, levels.last().unwrap().len(), 0)]);
        at = before + 8 + data.len();
        levels.push([below.clone(), below].concat());
        data.extend_from_slice(levels.last().unwrap());
    }
    let last = levels.last().unwrap().len();
    let input = with_data(&data, |_| {
        vec![superbox(b"jpch", &[cref(b"asoc", &[(at, last, 0)])])]
    });
    assert!(input.len() < 4096);
    assert_eq!(limited(&input, JpxLimits::default()), "max_boxes");

    // Many headers that refer to one large box are bounded by its size.
    let large = boxed(b"xml ", &vec![b' '; 1 << 16]);
    let input = with_data(&large, |at| {
        let one = cref(b"xml ", &[(at + 8, 1 << 15, 0), (at + 8, 1 << 15, 0)]);
        vec![superbox(b"jpch", &vec![one; 64])]
    });
    let small = JpxLimits::default().with_max_bytes(1 << 20);
    assert_eq!(limited(&input, small), "max_bytes");
    // And many headers with one large default, by the size of that.
    let mapping = boxed(b"cmap", &vec![0; 1 << 12]);
    let header = superbox(b"jp2h", &[ihdr(4, 3, 1, 7), enumerated(17), mapping]);
    let mut boxes = vec![header];
    boxes.extend(vec![boxed(b"jpch", &[]); 512]);
    boxes.extend(vec![boxed(b"jp2c", &[]); 512]);
    let small = JpxLimits::default().with_max_bytes(1 << 20);
    assert_eq!(limited(&file(&[], &boxes), small), "max_bytes");
}
