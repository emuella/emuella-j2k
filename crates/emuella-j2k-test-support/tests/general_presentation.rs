//! Synthetic vectors for the general JP2 presentation: palette, component
//! mapping and channel definitions (ISO/IEC 15444-1:2024 I.5.3.4 to I.5.3.6,
//! retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`, PDF pages
//! 172 to 178) applied to codestreams only the general Part 1 path decodes.
//!
//! Codestreams come from the project's lossless synthetic encoder, so every
//! expected sample is computed here from the encoder's input samples and the
//! authored palette, independently of the decoder.
use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_part1_fixture::{
    SyntheticComponent, SyntheticSpec, encode, synthetic_component,
    synthetic_component_around_centre,
};
use emuella_j2k_core::*;
use emuella_j2k_test_support::native_planes::jp2_box;

const W: u32 = 13;
const H: u32 = 7;

/// Two quality layers in PCRL order with SOP and EPH markers, which no
/// profile-scoped route accepts.
fn spec() -> SyntheticSpec {
    let mut spec = SyntheticSpec::new(W, H);
    spec.layers = 2;
    spec.progression = ProgressionOrder::Pcrl;
    spec.sop = true;
    spec.eph = true;
    spec
}

fn component(bits: u8, signed: bool, seed: u32) -> SyntheticComponent {
    synthetic_component(bits, signed, W, H, seed)
}

/// A JP2 file with `extra` boxes after the first colour specification.
fn jp2(
    codestream: &[u8],
    components: &[&SyntheticComponent],
    colour: u32,
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let depth = |component: &SyntheticComponent| {
        (component.bits_per_sample - 1) | (u8::from(component.signed) << 7)
    };
    let uniform = components.iter().all(|c| depth(c) == depth(components[0]));
    let mut ihdr = Vec::new();
    ihdr.extend(H.to_be_bytes());
    ihdr.extend(W.to_be_bytes());
    ihdr.extend((components.len() as u16).to_be_bytes());
    ihdr.extend([if uniform { depth(components[0]) } else { 255 }, 7, 0, 0]);
    let mut header = jp2_box(*b"ihdr", &ihdr);
    if !uniform {
        let depths = components.iter().map(|c| depth(c)).collect::<Vec<_>>();
        header.extend(jp2_box(*b"bpcc", &depths));
    }
    let mut colr = vec![1, 0, 0];
    colr.extend(colour.to_be_bytes());
    header.extend(jp2_box(*b"colr", &colr));
    header.extend(extra.concat());
    let mut bytes = jp2_box(*b"jP  ", &[13, 10, 135, 10]);
    bytes.extend(jp2_box(*b"ftyp", b"jp2 \0\0\0\0jp2 "));
    bytes.extend(jp2_box(*b"jp2h", &header));
    bytes.extend(jp2_box(*b"jp2c", codestream));
    bytes
}

/// A palette whose columns have the given (precision, signed) and whose
/// values are `columns[c][entry]`, each stored big-endian in whole bytes.
fn pclr(precisions: &[(u8, bool)], columns: &[Vec<i64>]) -> Vec<u8> {
    let entries = columns[0].len();
    let mut bytes = (entries as u16).to_be_bytes().to_vec();
    bytes.push(precisions.len() as u8);
    bytes.extend(
        precisions
            .iter()
            .map(|&(bits, signed)| (bits - 1) | (u8::from(signed) << 7)),
    );
    for entry in 0..entries {
        for (&(bits, _), column) in precisions.iter().zip(columns) {
            let width = usize::from(bits).div_ceil(8);
            let stored = (column[entry] as u64) & ((1_u64 << bits) - 1);
            bytes.extend(&stored.to_be_bytes()[8 - width..]);
        }
    }
    jp2_box(*b"pclr", &bytes)
}

/// Component mapping entries as (component, palette column), `None` for a
/// directly used component.
fn cmap(entries: &[(u16, Option<u8>)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(source, column) in entries {
        bytes.extend(source.to_be_bytes());
        bytes.extend(match column {
            Some(column) => [1, column],
            None => [0, 0],
        });
    }
    jp2_box(*b"cmap", &bytes)
}

/// Channel definitions as (channel, type, association).
fn cdef(entries: &[(u16, u16, u16)]) -> Vec<u8> {
    let mut bytes = (entries.len() as u16).to_be_bytes().to_vec();
    for &(channel, kind, association) in entries {
        bytes.extend(channel.to_be_bytes());
        bytes.extend(kind.to_be_bytes());
        bytes.extend(association.to_be_bytes());
    }
    jp2_box(*b"cdef", &bytes)
}

/// Deterministic values spanning a column of `bits` precision.
fn column(entries: usize, bits: u8, signed: bool, seed: u64) -> Vec<i64> {
    let range = 1_i64 << bits;
    (0..entries as u64)
        .map(|entry| {
            let value =
                (entry.wrapping_mul(2_654_435_761).wrapping_add(seed * 977) % range as u64) as i64;
            if signed { value - range / 2 } else { value }
        })
        .collect()
}

fn format(bits: u8, signed: bool) -> SampleFormat {
    SampleFormat::with_byte_order(bits, signed, (bits > 8).then_some(SampleEndian::Little)).unwrap()
}

/// One expected output plane: samples stored little-endian, sign-extended to
/// whole bytes.
struct Plane {
    format: SampleFormat,
    bytes: Vec<u8>,
}

fn plane(bits: u8, signed: bool, values: impl IntoIterator<Item = i64>) -> Plane {
    let width = usize::from(bits).div_ceil(8);
    Plane {
        format: format(bits, signed),
        bytes: values
            .into_iter()
            .flat_map(|value| value.to_le_bytes()[..width].to_vec())
            .collect(),
    }
}

fn direct(component: &SyntheticComponent) -> Plane {
    plane(
        component.bits_per_sample,
        component.signed,
        component.samples.iter().copied(),
    )
}

fn through(index: &SyntheticComponent, bits: u8, signed: bool, table: &[i64]) -> Plane {
    plane(
        bits,
        signed,
        index.samples.iter().map(|i| table[*i as usize]),
    )
}

fn interleave(planes: &[Plane]) -> Vec<u8> {
    let bytes = planes[0].format.bytes_per_sample();
    let pixels = (W * H) as usize;
    (0..pixels)
        .flat_map(|pixel| {
            planes
                .iter()
                .flat_map(move |plane| plane.bytes[pixel * bytes..(pixel + 1) * bytes].to_vec())
        })
        .collect()
}

fn options(layout: ComponentLayout) -> DecodeOptions {
    DecodeOptions::default().with_target_layout(layout)
}

/// The input renders through the general Part 1 path as `model` with the
/// expected planes, in both layouts when the formats agree, and its shape
/// and caller-owned output agree with the owned image.
#[track_caller]
fn renders(input: &[u8], model: ColorModel, expected: &[Plane]) {
    let uniform = expected
        .iter()
        .all(|plane| plane.format == expected[0].format);
    assert_eq!(
        inspect(input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Supported
    );
    let (image, route) = decode_with_route(input, &options(ComponentLayout::Planar)).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    assert_eq!(
        (
            image.info.width,
            image.info.height,
            image.info.components,
            image.info.color_model
        ),
        (W, H, expected.len() as u16, model)
    );
    assert_eq!(
        image
            .component_info
            .iter()
            .map(|info| info.sample_format)
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|plane| plane.format)
            .collect::<Vec<_>>()
    );
    let ImageData::Planes(planes) = &image.data else {
        panic!("planar output expected")
    };
    for (index, (actual, plane)) in planes.iter().zip(expected).enumerate() {
        assert_eq!(actual, &plane.bytes, "channel {index}");
    }
    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
        let options = options(layout);
        if layout == ComponentLayout::Interleaved && !uniform {
            for error in [
                decode(input, &options).unwrap_err(),
                decode_shape(input, &options).unwrap_err(),
            ] {
                assert!(matches!(
                    error,
                    J2kError::Unsupported {
                        feature: UnsupportedFeature::ComponentLayout,
                        ..
                    }
                ));
            }
            continue;
        }
        let shape = decode_shape(input, &options).unwrap();
        assert_eq!(
            (
                shape.width,
                shape.height,
                shape.output_components,
                shape.sample_format,
                shape.layout,
                shape.color_model,
                shape.mode
            ),
            (
                W,
                H,
                expected.len() as u16,
                expected[0].format,
                layout,
                model,
                DecodeMode::Rendered
            )
        );
        if layout == ComponentLayout::Interleaved {
            let image = decode(input, &options).unwrap();
            assert_eq!(image.data, ImageData::Interleaved(interleave(expected)));
        }
    }
    caller(input, model, expected);
}

/// Caller-owned output is written for one sample format across the
/// channels and refused, before mutation, otherwise.
#[track_caller]
fn caller(input: &[u8], model: ColorModel, expected: &[Plane]) {
    let uniform = expected
        .iter()
        .all(|plane| plane.format == expected[0].format);
    let (width, height) = (W as usize, H as usize);
    let count = expected.len() as u16;
    let check = |result: Result<()>| {
        if uniform {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    ..
                })
            ));
        }
    };

    // Planar targets, each in its channel's own format.
    let mut buffers = expected
        .iter()
        .map(|plane| vec![0x6d; (width * plane.format.bytes_per_sample() + 3) * height])
        .collect::<Vec<_>>();
    {
        let mut views = buffers
            .iter_mut()
            .zip(expected)
            .map(|(buffer, plane)| {
                let stride = width * plane.format.bytes_per_sample() + 3;
                PlaneMut::new(buffer, W, H, stride, plane.format).unwrap()
            })
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            W,
            H,
            count,
            expected[0].format,
            model,
            ComponentLayout::Planar,
        )
        .unwrap();
        check(decode_into(
            input,
            &mut ImageViewMut::Planar {
                info: &info,
                planes: &mut views,
            },
            &options(ComponentLayout::Planar),
        ));
    }
    for (buffer, plane) in buffers.iter().zip(expected) {
        let row = width * plane.format.bytes_per_sample();
        for y in 0..height {
            let line = &buffer[y * (row + 3)..(y + 1) * (row + 3)];
            if uniform {
                assert_eq!(&line[..row], &plane.bytes[y * row..(y + 1) * row]);
            } else {
                assert!(line[..row].iter().all(|byte| *byte == 0x6d));
            }
            assert!(line[row..].iter().all(|byte| *byte == 0x6d));
        }
    }
    if !uniform {
        return;
    }

    let bytes = expected[0].format.bytes_per_sample();
    let row = width * bytes * expected.len();
    let stride = row + 5;
    let mut buffer = vec![0x6d; stride * height];
    let info = ImageInfo::new(
        W,
        H,
        count,
        expected[0].format,
        model,
        ComponentLayout::Interleaved,
    )
    .unwrap();
    decode_into(
        input,
        &mut ImageViewMut::Interleaved {
            info: &info,
            samples: &mut buffer,
            stride_bytes: stride,
        },
        &options(ComponentLayout::Interleaved),
    )
    .unwrap();
    let packed = interleave(expected);
    for y in 0..height {
        assert_eq!(
            &buffer[y * stride..y * stride + row],
            &packed[y * row..(y + 1) * row]
        );
        assert!(
            buffer[y * stride + row..(y + 1) * stride]
                .iter()
                .all(|byte| *byte == 0x6d)
        );
    }
}

#[track_caller]
fn refused(input: &[u8], feature: UnsupportedFeature) {
    let error = decode(input, &DecodeOptions::default()).unwrap_err();
    assert!(
        matches!(&error, J2kError::Unsupported { feature: actual, .. } if *actual == feature),
        "{error:?}"
    );
}

#[test]
fn palette_columns_of_every_width_render_as_stored() {
    // An 8-bit index selects among 256 entries (I.5.3.4); each column's
    // values are big-endian in whole bytes and render in their own
    // precision. The container admits signed palette columns only for
    // auxiliary channels under the enumerated colourspaces, so each case's
    // signed fifth column is admitted and left out of the rendered image.
    let index = component(8, false, 1);
    let codestream = encode(&spec(), core::slice::from_ref(&index));
    for (seed, precisions) in [
        [(1, false), (7, false), (8, false), (7, false), (7, true)],
        [(9, false), (16, false), (17, false), (9, false), (9, true)],
        [
            (24, false),
            (31, false),
            (32, false),
            (32, false),
            (32, true),
        ],
        [(12, false), (2, false), (5, false), (17, false), (17, true)],
    ]
    .into_iter()
    .enumerate()
    {
        let columns = precisions
            .iter()
            .enumerate()
            .map(|(c, &(bits, signed))| column(256, bits, signed, (seed * 3 + c) as u64))
            .collect::<Vec<_>>();
        let mapping = cmap(&[
            (0, Some(0)),
            (0, Some(1)),
            (0, Some(2)),
            (0, Some(3)),
            (0, Some(4)),
        ]);
        let definitions = cdef(&[(0, 0, 1), (1, 0, 2), (2, 0, 3), (3, 1, 0), (4, 65535, 0)]);
        let input = jp2(
            &codestream,
            &[&index],
            16,
            &[pclr(&precisions, &columns), mapping, definitions],
        );
        let expected = precisions
            .iter()
            .zip(&columns)
            .take(4)
            .map(|(&(bits, signed), table)| through(&index, bits, signed, table))
            .collect::<Vec<_>>();
        renders(&input, ColorModel::Rgba, &expected);
    }

    // A single greyscale column, five decomposition levels.
    let mut deep = spec();
    deep.decomposition_levels = 5;
    let codestream = encode(&deep, core::slice::from_ref(&index));
    let table = column(256, 12, false, 41);
    let input = jp2(
        &codestream,
        &[&index],
        17,
        &[
            pclr(&[(12, false)], core::slice::from_ref(&table)),
            cmap(&[(0, Some(0))]),
        ],
    );
    renders(
        &input,
        ColorModel::Grayscale,
        &[through(&index, 12, false, &table)],
    );
}

#[test]
fn palette_columns_above_32_bits_are_refused() {
    let index = component(4, false, 2);
    let codestream = encode(&spec(), core::slice::from_ref(&index));
    for bits in [33, 38] {
        let table = column(16, bits, false, 3);
        let input = jp2(
            &codestream,
            &[&index],
            17,
            &[
                pclr(&[(bits, false)], core::slice::from_ref(&table)),
                cmap(&[(0, Some(0))]),
            ],
        );
        assert!(matches!(
            inspect(&input, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported { .. }
        ));
        refused(&input, UnsupportedFeature::ContainerBox);
        assert!(decode_shape(&input, &DecodeOptions::default()).is_err());
    }
}

#[test]
fn mapped_and_defined_channels_render_in_colour_order() {
    // Components: a 4-bit palette index, a 5-bit colour and a 12-bit
    // opacity. Channels mix direct and palette mappings; the definitions
    // reorder them into colours 1 to 3 and whole-image opacity (I.5.3.5,
    // I.5.3.6).
    let index = component(4, false, 3);
    let colour = component(5, false, 4);
    let opacity = component(12, false, 5);
    let components = [index.clone(), colour.clone(), opacity.clone()];
    let codestream = encode(&spec(), &components);
    let precisions = [(10, false), (6, false)];
    let columns = [column(16, 10, false, 6), column(16, 6, false, 7)];
    let mapping = cmap(&[(1, None), (0, Some(1)), (2, None), (0, Some(0))]);
    for (kind, model) in [(1, ColorModel::Rgba), (2, ColorModel::RgbaPremultiplied)] {
        let input = jp2(
            &codestream,
            &[&index, &colour, &opacity],
            16,
            &[
                pclr(&precisions, &columns),
                mapping.clone(),
                cdef(&[(0, 0, 3), (1, 0, 1), (2, kind, 0), (3, 0, 2)]),
            ],
        );
        renders(
            &input,
            model,
            &[
                through(&index, 6, false, &columns[1]),
                through(&index, 10, false, &columns[0]),
                direct(&colour),
                direct(&opacity),
            ],
        );
    }

    // Unmapped components are channels in order; an auxiliary channel of
    // unspecified type is left out.
    let input = jp2(
        &codestream,
        &[&index, &colour, &opacity],
        17,
        &[cdef(&[(0, 65535, 0), (1, 0, 1), (2, 65535, 65535)])],
    );
    renders(&input, ColorModel::Grayscale, &[direct(&colour)]);

    // One opacity channel associated with every colour is the whole-image
    // opacity; per-colour opacity that differs between colours is refused.
    let four = [
        component(8, false, 8),
        component(8, false, 9),
        component(8, false, 10),
        component(3, false, 11),
        component(17, true, 12),
        component(5, false, 13),
    ];
    let codestream = encode(&spec(), &four);
    let refs = four.iter().collect::<Vec<_>>();
    let shared = jp2(
        &codestream,
        &refs,
        16,
        &[cdef(&[
            (0, 0, 1),
            (1, 0, 2),
            (2, 0, 3),
            (3, 1, 1),
            (3, 1, 2),
            (3, 1, 3),
            (4, 65535, 0),
            (5, 65535, 65535),
        ])],
    );
    renders(
        &shared,
        ColorModel::Rgba,
        &[
            direct(&four[0]),
            direct(&four[1]),
            direct(&four[2]),
            direct(&four[3]),
        ],
    );
    let differing = jp2(
        &codestream,
        &refs,
        16,
        &[cdef(&[
            (0, 0, 1),
            (1, 0, 2),
            (2, 0, 3),
            (3, 1, 1),
            (4, 65535, 0),
            (5, 1, 2),
            (5, 1, 3),
        ])],
    );
    refused(&differing, UnsupportedFeature::ContainerBox);
}

#[test]
fn greyscale_opacity_repeats_grey_into_each_colour() {
    let grey = component(16, false, 13);
    let alpha = component(16, false, 14);
    let codestream = encode(&spec(), &[grey.clone(), alpha.clone()]);
    let input = jp2(
        &codestream,
        &[&grey, &alpha],
        17,
        &[cdef(&[(0, 0, 1), (1, 1, 0)])],
    );
    renders(
        &input,
        ColorModel::Rgba,
        &[direct(&grey), direct(&grey), direct(&grey), direct(&alpha)],
    );
}

#[test]
fn raw_codestreams_render_greyscale_or_rgb_at_native_formats() {
    for style in [0, 0x40] {
        let mut coding = spec();
        coding.code_block_style = style;
        let grey = component(17, true, 15);
        renders(
            &encode(&coding, core::slice::from_ref(&grey)),
            ColorModel::Grayscale,
            &[direct(&grey)],
        );
        let rgb = [
            component(16, true, 16),
            component(16, true, 17),
            component(16, true, 18),
        ];
        renders(
            &encode(&coding, &rgb),
            ColorModel::Rgb,
            &[direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])],
        );
        let wide = synthetic_component_around_centre(32, false, 16, W, H, 19);
        renders(
            &encode(&coding, core::slice::from_ref(&wide)),
            ColorModel::Grayscale,
            &[direct(&wide)],
        );
        let pair = [component(8, false, 20), component(8, false, 21)];
        refused(&encode(&coding, &pair), UnsupportedFeature::ColorModel);
    }
}

#[test]
fn subsampled_rendered_channels_are_refused() {
    let mut coding = spec();
    coding.sampling = vec![(1, 1), (2, 1), (1, 1)];
    let components = (0..3)
        .map(|index| {
            let (width, height) = coding.component_dimensions(index);
            synthetic_component(8, false, width, height, 22 + index as u32)
        })
        .collect::<Vec<_>>();
    let codestream = encode(&coding, &components);
    refused(&codestream, UnsupportedFeature::ComponentLayout);
    let refs = components.iter().collect::<Vec<_>>();
    refused(
        &jp2(&codestream, &refs, 16, &[]),
        UnsupportedFeature::ComponentLayout,
    );
}

#[test]
fn rendered_output_limits_count_every_channel() {
    let grey = component(16, false, 25);
    let alpha = component(16, false, 26);
    let codestream = encode(&spec(), &[grey.clone(), alpha.clone()]);
    let input = jp2(
        &codestream,
        &[&grey, &alpha],
        17,
        &[cdef(&[(0, 0, 1), (1, 1, 0)])],
    );
    let samples = u64::from(W * H) * 4;
    let limited = |maximum| {
        DecodeOptions::default()
            .with_limits(DecodeLimits::default().with_max_output_samples(maximum))
    };
    decode(&input, &limited(samples)).unwrap();
    for error in [
        decode(&input, &limited(samples - 1)).unwrap_err(),
        decode_shape(&input, &limited(samples - 1)).unwrap_err(),
    ] {
        assert!(matches!(error, J2kError::LimitExceeded { requested, .. } if requested == samples));
    }
}

#[test]
fn palette_indices_outside_the_table_fail_closed() {
    // 200 entries for an 8-bit index whose samples reach 255: the rendered
    // value of a larger index is not defined, so the decode is refused and
    // caller-owned output is left untouched.
    let index = component(8, false, 27);
    assert!(index.samples.iter().any(|value| *value >= 200));
    let codestream = encode(&spec(), core::slice::from_ref(&index));
    let table = column(200, 8, false, 28);
    let input = jp2(
        &codestream,
        &[&index],
        17,
        &[
            pclr(&[(8, false)], core::slice::from_ref(&table)),
            cmap(&[(0, Some(0))]),
        ],
    );
    refused(&input, UnsupportedFeature::ContainerBox);
    let mut buffer = vec![0x6d; (W * H) as usize];
    let info = ImageInfo::new(
        W,
        H,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        ComponentLayout::Planar,
    )
    .unwrap();
    let mut views = [PlaneMut::new(&mut buffer, W, H, W as usize, SampleFormat::U8).unwrap()];
    assert!(
        decode_into(
            &input,
            &mut ImageViewMut::Planar {
                info: &info,
                planes: &mut views
            },
            &DecodeOptions::default()
        )
        .is_err()
    );
    assert!(buffer.iter().all(|byte| *byte == 0x6d));
}

#[test]
fn damaged_general_inputs_fail_closed() {
    let index = component(4, false, 29);
    let colour = component(12, false, 30);
    let codestream = encode(&spec(), &[index.clone(), colour.clone()]);
    let table = column(16, 9, false, 31);
    let input = jp2(
        &codestream,
        &[&index, &colour],
        16,
        &[
            pclr(&[(9, false)], core::slice::from_ref(&table)),
            cmap(&[(0, Some(0)), (1, None), (0, Some(0))]),
        ],
    );
    renders(
        &input,
        ColorModel::Rgb,
        &[
            through(&index, 9, false, &table),
            direct(&colour),
            through(&index, 9, false, &table),
        ],
    );
    // Every truncation of the file, and of the raw codestream, is refused.
    for length in (0..input.len())
        .step_by(7)
        .chain(input.len() - 8..input.len())
    {
        assert!(
            decode(&input[..length], &DecodeOptions::default()).is_err(),
            "file length {length}"
        );
    }
    let raw = encode(&spec(), &[colour.clone(), colour.clone(), colour.clone()]);
    for length in (0..raw.len() - 2)
        .step_by(5)
        .chain(raw.len() - 8..raw.len() - 2)
    {
        assert!(
            decode(&raw[..length], &DecodeOptions::default()).is_err(),
            "codestream length {length}"
        );
    }
}

#[test]
fn signed_enumerated_colour_is_refused() {
    // Enumerated sRGB and greyscale carry unsigned values only (I.5.3.3,
    // Table I.10): signed components used directly have no rendering, while
    // the same raw codestream renders its signed samples as stored.
    let rgb = [
        component(16, true, 32),
        component(16, true, 33),
        component(16, true, 34),
    ];
    let codestream = encode(&spec(), &rgb);
    let input = jp2(&codestream, &rgb.iter().collect::<Vec<_>>(), 16, &[]);
    assert!(matches!(
        inspect(&input, &InspectOptions::default()).unwrap().support,
        SupportStatus::Unsupported { .. }
    ));
    refused(&input, UnsupportedFeature::ColorModel);
    renders(
        &codestream,
        ColorModel::Rgb,
        &[direct(&rgb[0]), direct(&rgb[1]), direct(&rgb[2])],
    );
}
