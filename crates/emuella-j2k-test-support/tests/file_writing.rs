//! JP2 and JPH files as the facade writes them. The expected boxes are worked
//! by hand from ISO/IEC 15444-1 Annex I and ISO/IEC 15444-15 Annex D; the
//! round trips go through the facade's reader.

use emuella_j2k::{
    ColorCodePoints, ColorModel, DecodeMode, DecodeOptions, FileColor, FileFormat, FileImageHeader,
    FileWriteOptions, GeneralEncodeBlockCoder, GeneralEncodeCoding, GeneralEncodeComponent,
    GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, IccRenderingIntent, ImageData, J2kError,
    SampleFormat, UnsupportedFeature, decode, encode_general, encode_general_file,
    encode_general_file_into, encode_general_with, inspect_color_code_points, wrap_codestream,
    wrap_codestream_into,
};

#[path = "file_writing/channels.rs"]
mod channels;
#[path = "file_writing/ht_quantisation.rs"]
mod ht_quantisation;
#[path = "file_writing/icc_profiles.rs"]
mod icc_profiles;
#[path = "file_writing/metadata.rs"]
mod metadata;

/// The boxes of a JP2 file up to its JP2 header: the signature box, then a
/// file type box of brand `jp2 `, minor version 0 and that brand alone.
const JP2_START: &[u8] = b"\0\0\0\x0cjP  \r\n\x87\n\0\0\0\x14ftypjp2 \0\0\0\0jp2 ";
/// The same for a JPH file.
const JPH_START: &[u8] = b"\0\0\0\x0cjP  \r\n\x87\n\0\0\0\x14ftypjph \0\0\0\0jph ";

const HT: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);

/// One component's samples and shape.
struct Channel {
    bits: u8,
    signed: bool,
    separation: (u8, u8),
    samples: Vec<u8>,
}

/// An image of `width` by `height` reference grid points at the origin.
struct Picture {
    width: u32,
    height: u32,
    channels: Vec<Channel>,
}

impl Picture {
    /// Unsigned channels of these precisions, filled with a slope.
    fn new(width: u32, height: u32, bits: &[u8]) -> Self {
        let mut picture = Self {
            width,
            height,
            channels: Vec::new(),
        };
        for (index, &bits) in bits.iter().enumerate() {
            picture.channels.push(Channel {
                bits,
                signed: false,
                separation: (1, 1),
                samples: Vec::new(),
            });
            picture.fill(index);
        }
        picture
    }

    /// Fill a channel with a slope that covers its shape.
    fn fill(&mut self, index: usize) {
        let channel = &mut self.channels[index];
        let columns = self.width.div_ceil(channel.separation.0.into());
        let rows = self.height.div_ceil(channel.separation.1.into());
        let mask = (1_u32 << (channel.bits - u8::from(channel.signed))) - 1;
        let bytes = usize::from(channel.bits.div_ceil(8));
        channel.samples = (0..rows * columns)
            .flat_map(|sample| {
                let value = (sample * 37 + index as u32 * 11) & mask;
                value.to_le_bytes()[..bytes].to_vec()
            })
            .collect();
    }

    fn components(&self) -> Vec<GeneralEncodeComponent<'_>> {
        self.channels
            .iter()
            .map(|channel| {
                let columns = self.width.div_ceil(channel.separation.0.into()) as usize;
                let stride = columns * usize::from(channel.bits.div_ceil(8));
                GeneralEncodeComponent::new(channel.bits, channel.signed, &channel.samples, stride)
                    .with_separation(channel.separation.0, channel.separation.1)
            })
            .collect()
    }

    fn codestream(&self, options: &GeneralEncodeOptions) -> Vec<u8> {
        let components = self.components();
        encode_general(
            &GeneralEncodeImage::new(self.width, self.height, &components),
            options,
        )
        .unwrap()
    }

    /// The file that encoding straight to one writes.
    fn file(
        &self,
        options: &GeneralEncodeOptions,
        file: &FileWriteOptions<'_>,
    ) -> Result<Vec<u8>, J2kError> {
        let components = self.components();
        encode_general_file(
            &GeneralEncodeImage::new(self.width, self.height, &components),
            options,
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            file,
        )
    }

    fn samples(&self) -> Vec<Vec<u8>> {
        self.channels
            .iter()
            .map(|channel| channel.samples.clone())
            .collect()
    }
}

fn classic() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default()
}

fn high_throughput() -> GeneralEncodeOptions {
    classic().with_block_coder(HT)
}

fn planes(data: ImageData) -> Vec<Vec<u8>> {
    match data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planes are the default"),
    }
}

/// A box of fewer than 2^32 bytes.
fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let mut bytes = (contents.len() as u32 + 8).to_be_bytes().to_vec();
    bytes.extend(kind);
    bytes.extend(contents);
    bytes
}

/// Write `picture` both ways and require `start`, a JP2 header box of
/// `header`, and the codestream alone in the last box.
#[track_caller]
fn writes(
    picture: &Picture,
    options: &GeneralEncodeOptions,
    file: &FileWriteOptions<'_>,
    start: &[u8],
    header: &[u8],
) -> Vec<u8> {
    let codestream = picture.codestream(options);
    let expected = [start, &boxed(b"jp2h", header), &boxed(b"jp2c", &codestream)].concat();
    let wrapped = wrap_codestream(&codestream, file).unwrap();
    assert_eq!(wrapped, expected);
    assert_eq!(picture.file(options, file).unwrap(), expected);
    // The codestream's own components are kept as they were coded.
    let native = decode(
        &wrapped,
        &DecodeOptions::default().with_mode(DecodeMode::Components),
    )
    .unwrap();
    assert_eq!(planes(native.data), picture.samples());
    wrapped
}

/// What `picture` renders as.
fn rendered(file: &[u8], options: &DecodeOptions) -> (ColorModel, Vec<Vec<u8>>) {
    let image = decode(file, options).unwrap();
    (image.info.color_model, planes(image.data))
}

/// A whole small file, byte by byte but for the codestream itself.
#[test]
fn a_greyscale_jp2_file_is_these_boxes() {
    let picture = Picture::new(5, 3, &[8]);
    let codestream = picture.codestream(&classic());
    let file = writes(
        &picture,
        &classic(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale),
        JP2_START,
        // HEIGHT 3, WIDTH 5, NC 1, BPC 7 for eight unsigned bits, C 7, UnkC 0
        // and IPR 0; then METH 1, PREC 0, APPROX 0 and EnumCS 17.
        b"\0\0\0\x16ihdr\0\0\0\x03\0\0\0\x05\0\x01\x07\x07\0\0\
          \0\0\0\x0fcolr\x01\0\0\0\0\0\x11",
    );
    // 12 bytes of signature, 20 of file type, 8 + 22 + 15 of header and 8 of
    // the codestream box's own header.
    assert_eq!(file.len(), 85 + codestream.len());
    assert_eq!(file[32..36], [0, 0, 0, 45]);
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Grayscale, picture.samples())
    );
}

/// The header's size is that of the reference grid, not of its components.
#[test]
fn colours_and_sizes_are_written_as_annex_i_codes_them() {
    let rgb = Picture::new(300, 2, &[12, 12, 12]);
    let file = writes(
        &rgb,
        &classic().with_component_transform(true),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb),
        JP2_START,
        // WIDTH 300 and twelve bits, coded 11; EnumCS 16.
        b"\0\0\0\x16ihdr\0\0\0\x02\0\0\x01\x2c\0\x03\x0b\x07\0\0\
          \0\0\0\x0fcolr\x01\0\0\0\0\0\x10",
    );
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgb, rgb.samples())
    );

    let mut ycc = Picture::new(5, 3, &[8, 8, 8]);
    for index in [1, 2] {
        ycc.channels[index].separation = (2, 2);
        ycc.fill(index);
        // Neutral chroma, for which red, green and blue are all Y.
        ycc.channels[index].samples.fill(128);
    }
    let file = writes(
        &ycc,
        &classic(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Sycc),
        JP2_START,
        b"\0\0\0\x16ihdr\0\0\0\x03\0\0\0\x05\0\x03\x07\x07\0\0\
          \0\0\0\x0fcolr\x01\0\0\0\0\0\x12",
    );
    let luma = ycc.channels[0].samples.clone();
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgb, vec![luma.clone(), luma.clone(), luma])
    );
}

/// Components of different depths, whose BPC is 255 and whose depths are in a
/// bits per component box between the image header and the colour.
#[test]
fn unequal_depths_take_a_bits_per_component_box() {
    let picture = Picture::new(4, 4, &[5, 6, 16]);
    let file = writes(
        &picture,
        &classic(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb),
        JP2_START,
        b"\0\0\0\x16ihdr\0\0\0\x04\0\0\0\x04\0\x03\xff\x07\0\0\
          \0\0\0\x0bbpcc\x04\x05\x0f\
          \0\0\0\x0fcolr\x01\0\0\0\0\0\x10",
    );
    assert_eq!(rendered(&file, &DecodeOptions::default()).1.len(), 3);
}

/// The image area is what the header gives, wherever it is on the grid.
#[test]
fn the_header_measures_from_the_image_offset() {
    let samples = [1, 2, 3, 4, 5, 6];
    let component = GeneralEncodeComponent::new(8, false, &samples, 3);
    let image = GeneralEncodeImage::new(3, 2, std::slice::from_ref(&component)).with_origin(7, 9);
    let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    let codestream = encode_general(&image, &classic()).unwrap();
    let file = encode_general_file(
        &image,
        &classic(),
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        &options,
    )
    .unwrap();
    assert_eq!(file[48..56], [0, 0, 0, 2, 0, 0, 0, 3]);
    assert_eq!(wrap_codestream(&codestream, &options).unwrap(), file);
}

#[test]
fn a_jph_file_has_its_own_brand() {
    let picture = Picture::new(5, 3, &[8, 8, 8]);
    let file = writes(
        &picture,
        &high_throughput().with_component_transform(true),
        &FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb),
        JPH_START,
        b"\0\0\0\x16ihdr\0\0\0\x03\0\0\0\x05\0\x03\x07\x07\0\0\
          \0\0\0\x0fcolr\x01\0\0\0\0\0\x10",
    );
    assert_eq!(
        rendered(&file, &DecodeOptions::default()),
        (ColorModel::Rgb, picture.samples())
    );
}

/// `Psot` zero in the last tile-part, which then runs to the end of the
/// codestream (ISO/IEC 15444-1 A.4.2), is as good as its length.
#[test]
fn an_open_ended_last_tile_part_is_wrapped() {
    for (options, format) in [
        (classic(), FileFormat::Jp2),
        (high_throughput(), FileFormat::Jph),
    ] {
        let picture = Picture::new(9, 7, &[8]);
        let mut codestream = picture.codestream(&options);
        let sot = codestream
            .windows(4)
            .position(|bytes| bytes == [0xff, 0x90, 0, 10])
            .unwrap();
        codestream[sot + 6..sot + 10].fill(0);
        let options = FileWriteOptions::new(format, FileColor::Grayscale);
        let file = wrap_codestream(&codestream, &options).unwrap();
        assert!(file.ends_with(&codestream));
        assert_eq!(
            rendered(&file, &DecodeOptions::default()),
            (ColorModel::Grayscale, picture.samples())
        );

        for longer in [&[0][..], &[0xff, 0xd9]] {
            let error = wrap_codestream(&[&codestream, longer].concat(), &options).unwrap_err();
            assert!(matches!(error, J2kError::InvalidInput { .. }), "{error:?}");
        }
    }
}

/// An ICC s15Fixed16Number (ICC.1:2010 4.6).
fn s15_fixed16(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

/// An ICC tag element: its type signature, four reserved bytes, then `body`.
fn element(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&signature[..], &[0; 4], body].concat()
}

/// A curveType with no entries, which is the identity (ICC.1:2010 10.5).
fn identity() -> Vec<u8> {
    element(b"curv", &[0; 4])
}

fn xyz(value: [f64; 3]) -> Vec<u8> {
    element(b"XYZ ", &value.map(s15_fixed16).concat())
}

type Tag = (&'static [u8; 4], Vec<u8>);

/// The tags that every profile holds (ICC.1:2010 8.2), with stand-in text.
fn common_tags() -> Vec<Tag> {
    vec![
        (b"desc", element(b"desc", &[0; 8])),
        (b"cprt", element(b"text", b"none")),
        (b"wtpt", xyz([0.9642, 1.0, 0.8249])),
    ]
}

fn grey_tags() -> Vec<Tag> {
    [common_tags(), vec![(b"kTRC", identity())]].concat()
}

fn rgb_tags() -> Vec<Tag> {
    [
        common_tags(),
        vec![
            (b"rXYZ", xyz([0.4361, 0.2225, 0.0139])),
            (b"gXYZ", xyz([0.3851, 0.7169, 0.0971])),
            (b"bXYZ", xyz([0.1431, 0.0606, 0.7141])),
            (b"rTRC", identity()),
            (b"gTRC", identity()),
            (b"bTRC", identity()),
        ],
    ]
    .concat()
}

/// A synthetic version 4.3 profile (ICC.1:2010 7.1 to 7.3) with a connection
/// space of XYZ.
fn profile(class: &[u8; 4], space: &[u8; 4], tags: &[Tag]) -> Vec<u8> {
    let table_end = 132 + 12 * tags.len();
    let mut table = Vec::new();
    let mut elements = Vec::new();
    for (signature, element) in tags {
        table.extend(**signature);
        table.extend(((table_end + elements.len()) as u32).to_be_bytes());
        table.extend((element.len() as u32).to_be_bytes());
        elements.extend(element);
        elements.resize(elements.len().next_multiple_of(4), 0);
    }
    let mut header = vec![0; 128];
    header[..4].copy_from_slice(&((table_end + elements.len()) as u32).to_be_bytes());
    header[8..10].copy_from_slice(&[4, 0x30]);
    header[12..16].copy_from_slice(class);
    header[16..20].copy_from_slice(space);
    header[20..24].copy_from_slice(b"XYZ ");
    header[36..40].copy_from_slice(b"acsp");
    header[68..80].copy_from_slice(&[0.9642, 1.0, 0.8249].map(s15_fixed16).concat());
    [
        header,
        (tags.len() as u32).to_be_bytes().to_vec(),
        table,
        elements,
    ]
    .concat()
}

/// A colour specification box that holds a profile by `method`, after the
/// image header `ihdr`.
fn icc_header(ihdr: &[u8], method: u8, profile: &[u8]) -> Vec<u8> {
    [ihdr, &boxed(b"colr", &[&[method, 0, 0], profile].concat())].concat()
}

#[test]
fn a_restricted_profile_is_written_whole() {
    let grey = profile(b"scnr", b"GRAY", &grey_tags());
    let mut picture = Picture::new(2, 1, &[8]);
    picture.channels[0].samples = vec![0, 255];
    let file = writes(
        &picture,
        &classic(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::RestrictedIccProfile(&grey)),
        JP2_START,
        &icc_header(
            b"\0\0\0\x16ihdr\0\0\0\x01\0\0\0\x02\0\x01\x07\x07\0\0",
            2,
            &grey,
        ),
    );
    // The profile's curve is the identity, so its ends are black and white.
    assert_eq!(
        rendered(&file, &DecodeOptions::default()).1[0],
        picture.channels[0].samples
    );

    // The same method in a JPH file, a component transform with it, and major
    // version 2.
    let mut rgb = profile(b"mntr", b"RGB ", &rgb_tags());
    rgb[8] = 2;
    let mut picture = Picture::new(2, 1, &[8, 8, 8]);
    for channel in &mut picture.channels {
        channel.samples = vec![0, 255];
    }
    for (options, format, start) in [
        (classic(), FileFormat::Jp2, JP2_START),
        (high_throughput(), FileFormat::Jph, JPH_START),
    ] {
        let file = writes(
            &picture,
            &options.with_component_transform(true),
            &FileWriteOptions::new(format, FileColor::RestrictedIccProfile(&rgb)),
            start,
            &icc_header(
                b"\0\0\0\x16ihdr\0\0\0\x01\0\0\0\x02\0\x03\x07\x07\0\0",
                2,
                &rgb,
            ),
        );
        assert_eq!(
            rendered(&file, &DecodeOptions::default()),
            (ColorModel::Rgb, picture.samples())
        );
    }
}

#[test]
fn a_jph_file_takes_any_input_profile() {
    let ihdr = b"\0\0\0\x16ihdr\0\0\0\x01\0\0\0\x02\0\x03\x07\x07\0\0";
    let rgb = profile(b"mntr", b"RGB ", &rgb_tags());
    let mut picture = Picture::new(2, 1, &[8, 8, 8]);
    for channel in &mut picture.channels {
        channel.samples = vec![0, 255];
    }
    let file = writes(
        &picture,
        &high_throughput(),
        &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&rgb)),
        JPH_START,
        &icc_header(ihdr, 3, &rgb),
    );
    let intent = IccRenderingIntent::MediaRelativeColorimetric;
    assert_eq!(
        rendered(
            &file,
            &DecodeOptions::default().with_any_icc_profile(Some(intent))
        ),
        (ColorModel::Rgb, picture.samples())
    );

    // An output profile of one ink, whose curve is enough.
    let grey = profile(b"prtr", b"GRAY", &grey_tags());
    Picture::new(2, 1, &[8])
        .file(
            &high_throughput(),
            &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&grey)),
        )
        .unwrap();

    // Four and eleven inks with a table, and a Lab connection space.
    let tables = [common_tags(), vec![(b"A2B0", element(b"mft2", &[0; 40]))]].concat();
    for (space, channels) in [(b"CMYK", 4), (b"BCLR", 11)] {
        let mut inks = profile(b"prtr", space, &tables);
        inks[20..24].copy_from_slice(b"Lab ");
        let picture = Picture::new(2, 1, &vec![8; channels]);
        let mut ihdr = *ihdr;
        ihdr[17] = channels as u8;
        writes(
            &picture,
            &high_throughput(),
            &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&inks)),
            JPH_START,
            &icc_header(&ihdr, 3, &inks),
        );
    }
}

/// ISO/IEC 15444-15:2019 D.4.3: method 5, then three numbers of two bytes and
/// the range flag in the first bit of a byte.
#[test]
fn a_jph_file_takes_colour_code_points() {
    let ihdr = b"\0\0\0\x16ihdr\0\0\0\x03\0\0\0\x05\0\x03\x07\x07\0\0";
    let picture = Picture::new(5, 3, &[8, 8, 8]);
    let jph = |points| FileWriteOptions::new(FileFormat::Jph, FileColor::CodePoints(points));
    for (points, colr) in [
        (
            ColorCodePoints::new(1, 13, 0, true),
            b"\x05\0\0\0\x01\0\x0d\0\0\x80",
        ),
        (
            ColorCodePoints::new(9, 16, 9, false),
            b"\x05\0\0\0\x09\0\x10\0\x09\0",
        ),
        // The text gives these a meaning, if only that they are not known.
        (
            ColorCodePoints::new(2, 2, 2, false),
            b"\x05\0\0\0\x02\0\x02\0\x02\0",
        ),
    ] {
        let header = [&ihdr[..], &boxed(b"colr", colr)].concat();
        let file = writes(
            &picture,
            &high_throughput(),
            &jph(points),
            JPH_START,
            &header,
        );
        assert_eq!(inspect_color_code_points(&file).unwrap(), Some(points));
        if points.matrix == 0 {
            // They are those of sRGB, which rendering leaves alone.
            assert_eq!(
                rendered(&file, &DecodeOptions::default()),
                (ColorModel::Rgb, picture.samples())
            );
        }
    }
    // A reserved value of each.
    for [primaries, transfer, matrix] in [[3, 13, 0], [1, 19, 0], [1, 13, 18], [257, 13, 0]] {
        let points = ColorCodePoints::new(primaries, transfer, matrix, true);
        refuses(
            &picture,
            &high_throughput(),
            &jph(points),
            ("color", "reserves"),
        );
    }
    let points = FileColor::CodePoints(ColorCodePoints::new(1, 13, 0, true));
    refuses(
        &picture,
        &classic(),
        &FileWriteOptions::new(FileFormat::Jp2, points),
        ("color", "only a JPH file"),
    );
    // Of the matrices, only that of 0 leaves red, green and blue.
    let transformed = high_throughput().with_component_transform(true);
    picture
        .file(&transformed, &jph(ColorCodePoints::new(1, 13, 0, true)))
        .unwrap();
    refuses(
        &picture,
        &transformed,
        &jph(ColorCodePoints::new(1, 13, 1, true)),
        ("color", "component transform"),
    );
    refuses(
        &Picture::new(5, 3, &[8]),
        &high_throughput(),
        &jph(ColorCodePoints::new(1, 13, 0, true)),
        ("color", "more channels"),
    );
}

/// Require both writers to refuse `picture` with the error that `expected`
/// names, leaving what the output held.
#[track_caller]
fn refuses(
    picture: &Picture,
    options: &GeneralEncodeOptions,
    file: &FileWriteOptions<'_>,
    expected: (&str, &str),
) {
    let codestream = picture.codestream(options);
    let components = picture.components();
    let mut wrapped = b"before".to_vec();
    let mut encoded = b"before".to_vec();
    let errors = [
        wrap_codestream_into(&codestream, &mut wrapped, file).unwrap_err(),
        encode_general_file_into(
            &GeneralEncodeImage::new(picture.width, picture.height, &components),
            &mut encoded,
            options,
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            file,
        )
        .unwrap_err(),
    ];
    assert_eq!(
        (&wrapped[..], &encoded[..]),
        (&b"before"[..], &b"before"[..])
    );
    for error in errors {
        let (parameter, text) = match &error {
            J2kError::InvalidParameter { parameter, message } => (*parameter, *message),
            error => panic!("{error:?}"),
        };
        assert_eq!(parameter, expected.0, "{text}");
        assert!(text.contains(expected.1), "{text}");
    }
}

#[test]
fn a_format_holds_its_own_kind_of_codestream() {
    let picture = Picture::new(5, 3, &[8, 8, 8]);
    let jp2 = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);
    let jph = FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb);
    refuses(
        &picture,
        &high_throughput(),
        &jp2,
        ("format", "write a JPH file"),
    );
    refuses(&picture, &classic(), &jph, ("format", "write a JP2 file"));

    // One HT component among classic ones makes the codestream HTJ2K.
    let coding = GeneralEncodeCoding::default().with_block_coder(HT);
    let mut components = picture.components();
    components[1] = components[1].with_coding(&coding);
    let image = GeneralEncodeImage::new(5, 3, &components);
    let write = |file| {
        encode_general_file(
            &image,
            &classic(),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            &file,
        )
    };
    assert!(matches!(
        write(jp2),
        Err(J2kError::InvalidParameter {
            parameter: "format",
            ..
        })
    ));
    let codestream = encode_general(&image, &classic()).unwrap();
    assert_eq!(
        write(jph).unwrap(),
        wrap_codestream(&codestream, &jph).unwrap()
    );

    // So do components that mix the two kinds of code-block.
    let picture = Picture::new(80, 72, &[8, 8, 8]);
    let mixed = classic().with_block_coder(GeneralEncodeBlockCoder::Mixed(
        GeneralEncodeHtPasses::Refinement,
    ));
    refuses(&picture, &mixed, &jp2, ("format", "write a JPH file"));
    let file = picture.file(&mixed, &jph).unwrap();
    let (_, samples) = rendered(&file, &DecodeOptions::default());
    assert_eq!(samples, picture.samples());
}

#[test]
fn a_header_that_contradicts_the_codestream_is_refused() {
    let format = |bits_per_sample, signed| SampleFormat {
        bits_per_sample,
        signed,
        byte_order: None,
    };
    let picture = Picture::new(5, 3, &[8, 12, 8]);
    let color = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);
    let agreed = [format(8, false), format(12, false), format(8, false)];
    let options = color.with_header(FileImageHeader::new(5, 3, &agreed));
    assert_eq!(
        picture.file(&classic(), &options),
        picture.file(&classic(), &color)
    );
    picture.file(&classic(), &options).unwrap();
    for (width, height, components) in [
        (4, 3, &agreed[..]),
        (3, 5, &agreed),
        (5, 3, &agreed[..2]),
        (5, 3, &[agreed.as_slice(), &agreed].concat()),
        (5, 3, &[agreed[0], format(11, false), agreed[2]]),
        (5, 3, &[agreed[0], agreed[1], format(8, true)]),
    ] {
        refuses(
            &picture,
            &classic(),
            &color.with_header(FileImageHeader::new(width, height, components)),
            ("header", "contradicts"),
        );
    }
}

#[test]
fn a_colour_that_contradicts_the_codestream_is_refused() {
    let grey = Picture::new(5, 3, &[8]);
    let rgb = Picture::new(5, 3, &[8, 8, 8]);
    let four = Picture::new(5, 3, &[8, 8, 8, 8]);
    let jp2 = |color| FileWriteOptions::new(FileFormat::Jp2, color);
    let grey_profile = profile(b"mntr", b"GRAY", &grey_tags());
    let rgb_profile = profile(b"mntr", b"RGB ", &rgb_tags());
    for color in [
        FileColor::Srgb,
        FileColor::Sycc,
        FileColor::RestrictedIccProfile(&rgb_profile),
    ] {
        refuses(&grey, &classic(), &jp2(color), ("color", "more channels"));
        refuses(
            &four,
            &classic(),
            &jp2(color),
            ("channels", "channel definition"),
        );
    }
    for color in [
        FileColor::Grayscale,
        FileColor::RestrictedIccProfile(&grey_profile),
    ] {
        refuses(
            &rgb,
            &classic(),
            &jp2(color),
            ("channels", "channel definition"),
        );
    }
    // A component transform is for red, green and blue.
    refuses(
        &rgb,
        &classic().with_component_transform(true),
        &jp2(FileColor::Sycc),
        ("color", "component transform"),
    );
    // Neither the enumerated colours nor ICC describe signed samples.
    let mut signed = Picture::new(5, 3, &[8, 8, 8]);
    signed.channels[1].signed = true;
    signed.fill(1);
    for color in [
        FileColor::Srgb,
        FileColor::Sycc,
        FileColor::RestrictedIccProfile(&rgb_profile),
    ] {
        refuses(&signed, &classic(), &jp2(color), ("color", "unsigned"));
    }
    // The any-profile method is of JPH files alone.
    refuses(
        &rgb,
        &classic(),
        &jp2(FileColor::AnyIccProfile(&rgb_profile)),
        ("color", "restricted method only"),
    );
}

/// A change to a profile, and what the refusal then names.
type Spoiled = (Vec<u8>, &'static str);

fn with(mut profile: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    profile[at..at + bytes.len()].copy_from_slice(bytes);
    profile
}

/// Faults that neither method admits, in a display profile of RGB data.
fn unsound_profiles() -> Vec<Spoiled> {
    let good = profile(b"mntr", b"RGB ", &rgb_tags());
    let mut cases = vec![
        (Vec::new(), "shorter than its header"),
        (good[..131].to_vec(), "shorter than its header"),
        (good[..good.len() - 1].to_vec(), "size field"),
        ([&good[..], &[0]].concat(), "size field"),
        (with(good.clone(), 36, b"ACSP"), "acsp"),
        (with(good.clone(), 8, &[3]), "major version"),
        (with(good.clone(), 8, &[5]), "major version"),
        (with(good.clone(), 12, b"none"), "class"),
        (with(good.clone(), 20, b"Luv "), "neither XYZ nor Lab"),
        // The tag count, then the first tag's offset and length.
        (with(good.clone(), 128, &[0xff; 4]), "tag"),
        (with(good.clone(), 136, &[0; 4]), "tag"),
        (with(good.clone(), 136, &[0, 0, 1, 1]), "tag"),
        (with(good.clone(), 140, &[0xff; 4]), "tag"),
    ];
    for (missing, name) in [(0, "`desc`"), (1, "`cprt`"), (2, "`wtpt`")] {
        let mut tags = rgb_tags();
        tags.remove(missing);
        cases.push((profile(b"mntr", b"RGB ", &tags), name));
        let repeated = [rgb_tags(), vec![rgb_tags()[missing].clone()]].concat();
        cases.push((profile(b"mntr", b"RGB ", &repeated), name));
    }
    cases
}

/// The matrix model serves any three components, but for a display profile of
/// major version 2. The reader needs the option only for METH 3.
#[test]
fn matrix_profiles_need_not_be_of_rgb_data() {
    let mut picture = Picture::new(2, 1, &[8, 8, 8]);
    for channel in &mut picture.channels {
        channel.samples = vec![0, 255];
    }
    let intent = IccRenderingIntent::MediaRelativeColorimetric;
    let options = DecodeOptions::default().with_any_icc_profile(Some(intent));
    for (class, version) in [(b"scnr", 2), (b"scnr", 4), (b"mntr", 4)] {
        for space in [b"YCbr", b"CMY ", b"HSV ", b"3CLR"] {
            let profile = with(profile(class, space, &rgb_tags()), 8, &[version]);
            let restricted = FileColor::RestrictedIccProfile(&profile);
            for (encoding, format, color) in [
                (classic(), FileFormat::Jp2, restricted),
                (high_throughput(), FileFormat::Jph, restricted),
                (
                    high_throughput(),
                    FileFormat::Jph,
                    FileColor::AnyIccProfile(&profile),
                ),
            ] {
                let encoding = encoding.with_component_transform(false);
                let file = FileWriteOptions::new(format, color);
                let written = picture.file(&encoding, &file).unwrap();
                let default = DecodeOptions::default();
                if matches!(color, FileColor::RestrictedIccProfile(_)) {
                    assert_eq!(
                        rendered(&written, &default),
                        (ColorModel::Rgb, picture.samples())
                    );
                } else {
                    assert!(matches!(
                        decode(&written, &default),
                        Err(J2kError::Unsupported { .. })
                    ));
                }
                // The ends of the identity curves are black and white.
                assert_eq!(
                    rendered(&written, &options),
                    (ColorModel::Rgb, picture.samples())
                );
                // Only red, green and blue take a component transform.
                refuses(
                    &picture,
                    &encoding.with_component_transform(true),
                    &file,
                    ("color", "component transform"),
                );
            }
        }
    }
}

#[test]
fn the_restricted_method_refuses_other_profiles_by_name() {
    let picture = Picture::new(5, 3, &[8, 8, 8]);
    let mut cases = unsound_profiles();
    for (class, name) in [
        (b"prtr", "output class"),
        (b"link", "DeviceLink class"),
        (b"spac", "ColorSpace class"),
        (b"abst", "Abstract class"),
        (b"nmcl", "NamedColor class"),
    ] {
        cases.push((profile(class, b"RGB ", &rgb_tags()), name));
    }
    let good = profile(b"mntr", b"RGB ", &rgb_tags());
    cases.push((with(good.clone(), 20, b"Lab "), "must be XYZ"));
    for space in [b"CMYK", b"2CLR", b"FCLR"] {
        cases.push((with(good.clone(), 16, space), "one or three channels"));
    }
    cases.push((with(good.clone(), 16, b"rgb "), "data colour space"));
    let version_2 = with(good.clone(), 8, &[2]);
    cases.push((with(version_2, 16, b"YCbr"), "for RGB data only"));
    for (index, name) in ["`rXYZ`", "`gXYZ`", "`bXYZ`", "`rTRC`", "`gTRC`", "`bTRC`"]
        .into_iter()
        .enumerate()
    {
        let mut tags = rgb_tags();
        tags.remove(3 + index);
        cases.push((profile(b"mntr", b"RGB ", &tags), name));
    }
    for signature in [
        b"A2B0", b"A2B1", b"A2B2", b"D2B0", b"D2B1", b"D2B2", b"D2B3",
    ] {
        let tags = [rgb_tags(), vec![(signature, element(b"mAB ", &[0; 24]))]].concat();
        cases.push((profile(b"mntr", b"RGB ", &tags), "overrides"));
    }
    // Three entries that are not there, a type that is not a curve, function
    // 5, and function 3 with one parameter of its five.
    for curve in [
        element(b"curv", &[0, 0, 0, 3]),
        element(b"mft2", &[0; 40]),
        element(b"para", &[0, 5, 0, 0]),
        element(b"para", &[0, 3, 0, 0, 0, 1, 0, 0]),
        b"cur".to_vec(),
    ] {
        let mut tags = rgb_tags();
        tags[7].1 = curve;
        cases.push((profile(b"mntr", b"RGB ", &tags), "tone reproduction curve"));
    }
    for colourant in [
        element(b"XYZ ", &[0; 8]),
        element(b"curv", &[0; 12]),
        Vec::new(),
    ] {
        let mut tags = rgb_tags();
        tags[4].1 = colourant;
        cases.push((profile(b"mntr", b"RGB ", &tags), "XYZType"));
    }
    // Version 2 has no parametric curves.
    let mut tags = rgb_tags();
    tags[8].1 = element(b"para", &[0, 0, 0, 0, 0, 1, 0, 0]);
    let parametric = profile(b"mntr", b"RGB ", &tags);
    cases.push((
        with(parametric, 8, &[2]),
        "major version 2 has no parametric",
    ));
    for (profile, name) in cases {
        for (options, format) in [
            (classic(), FileFormat::Jp2),
            (high_throughput(), FileFormat::Jph),
        ] {
            let color = FileColor::RestrictedIccProfile(&profile);
            refuses(
                &picture,
                &options,
                &FileWriteOptions::new(format, color),
                ("color", name),
            );
        }
    }

    let mut tags = grey_tags();
    tags.pop();
    let curveless = profile(b"scnr", b"GRAY", &tags);
    refuses(
        &Picture::new(5, 3, &[8]),
        &classic(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::RestrictedIccProfile(&curveless)),
        ("color", "`kTRC`"),
    );
}

/// Every parametric function with its count of parameters (ICC.1:2010 Table
/// 65), and a curve of entries.
#[test]
fn the_restricted_method_admits_every_curve_type() {
    let picture = Picture::new(5, 3, &[8]);
    let mut curves = vec![element(b"curv", &[0, 0, 0, 2, 0, 0, 0xff, 0xff])];
    for (function, parameters) in [1, 3, 4, 5, 7].into_iter().enumerate() {
        let body = [vec![0, function as u8, 0, 0], vec![0; 4 * parameters]].concat();
        curves.push(element(b"para", &body));
    }
    for curve in curves {
        let mut tags = grey_tags();
        tags[3].1 = curve;
        let profile = profile(b"mntr", b"GRAY", &tags);
        let color = FileColor::RestrictedIccProfile(&profile);
        picture
            .file(&classic(), &FileWriteOptions::new(FileFormat::Jp2, color))
            .unwrap();
    }
    // Version 2 does not define `D2B0`, which there overrides nothing.
    let tags = [grey_tags(), vec![(b"D2B0", element(b"mpet", &[0; 8]))]].concat();
    let version_2 = with(profile(b"mntr", b"GRAY", &tags), 8, &[2]);
    let color = FileColor::RestrictedIccProfile(&version_2);
    picture
        .file(&classic(), &FileWriteOptions::new(FileFormat::Jp2, color))
        .unwrap();
}

#[test]
fn the_any_method_refuses_what_is_not_an_input_profile() {
    let picture = Picture::new(5, 3, &[8, 8, 8]);
    let mut cases = unsound_profiles();
    for class in [b"link", b"abst", b"nmcl"] {
        cases.push((
            profile(class, b"RGB ", &rgb_tags()),
            "DeviceLink, Abstract or NamedColor",
        ));
    }
    let good = profile(b"mntr", b"RGB ", &rgb_tags());
    for space in [b"rgb ", b"1CLR", b"GCLR"] {
        cases.push((with(good.clone(), 16, space), "data colour space"));
    }
    for index in 3..9 {
        let mut tags = rgb_tags();
        tags.remove(index);
        cases.push((profile(b"mntr", b"RGB ", &tags), "lacks or repeats"));
    }
    // The curves and matrix are a transform of three components in input and
    // display profiles only, and to XYZ.
    cases.push((with(good.clone(), 20, b"Lab "), "no `A2B0`"));
    cases.push((with(good.clone(), 12, b"prtr"), "no `A2B0`"));
    cases.push((with(good.clone(), 12, b"spac"), "no `A2B0`"));
    cases.push((with(good.clone(), 16, b"CMYK"), "no `A2B0`"));
    let grey = profile(b"spac", b"GRAY", &grey_tags());
    cases.push((grey, "without an `A2B0`"));
    // In version 2, that of a display is for RGB, and no curve is parametric.
    let version_2 = with(good, 8, &[2]);
    cases.push((with(version_2, 16, b"YCbr"), "for RGB data only"));
    let mut tags = rgb_tags();
    tags[8].1 = element(b"para", &[0, 0, 0, 0, 0, 1, 0, 0]);
    let parametric = profile(b"mntr", b"RGB ", &tags);
    cases.push((
        with(parametric, 8, &[2]),
        "major version 2 has no parametric",
    ));
    let mut tags = rgb_tags();
    tags[7].1 = element(b"curv", &[0, 0, 0, 3]);
    cases.push((profile(b"mntr", b"RGB ", &tags), "tone reproduction curve"));
    for (profile, name) in cases {
        refuses(
            &picture,
            &high_throughput(),
            &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&profile)),
            ("color", name),
        );
    }

    // A component transform and data that is not red, green and blue.
    let tags = [common_tags(), vec![(b"A2B0", element(b"mft2", &[0; 40]))]].concat();
    let ycc = profile(b"scnr", b"YCbr", &tags);
    refuses(
        &picture,
        &high_throughput().with_component_transform(true),
        &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&ycc)),
        ("color", "component transform"),
    );
}

/// Neither writer panics on a profile, whatever byte of it is wrong, and
/// neither keeps part of a file.
#[test]
fn a_damaged_profile_is_admitted_or_refused_whole() {
    let codestreams = [classic(), high_throughput()]
        .map(|options| Picture::new(5, 3, &[8, 8, 8]).codestream(&options));
    let good = profile(b"mntr", b"RGB ", &rgb_tags());
    let mut output = Vec::new();
    for at in 0..good.len() {
        for value in [0, 1, 0x7f, 0xff] {
            let profile = with(good.clone(), at, &[value]);
            for (codestream, format, color) in [
                (
                    &codestreams[0],
                    FileFormat::Jp2,
                    FileColor::RestrictedIccProfile(&profile),
                ),
                (
                    &codestreams[1],
                    FileFormat::Jph,
                    FileColor::AnyIccProfile(&profile),
                ),
            ] {
                output.clear();
                let options = FileWriteOptions::new(format, color);
                match wrap_codestream_into(codestream, &mut output, &options) {
                    Ok(()) => assert!(output.ends_with(codestream)),
                    Err(_) => assert!(output.is_empty()),
                }
            }
        }
    }
}

#[test]
fn an_incomplete_or_damaged_codestream_is_refused() {
    for (options, format) in [
        (classic(), FileFormat::Jp2),
        (high_throughput(), FileFormat::Jph),
    ] {
        let codestream = Picture::new(9, 7, &[8]).codestream(&options);
        let file = FileWriteOptions::new(format, FileColor::Grayscale);
        let mut output = b"before".to_vec();
        for length in 0..codestream.len() {
            wrap_codestream_into(&codestream[..length], &mut output, &file).unwrap_err();
            assert_eq!(output, b"before");
        }
        for longer in [&[0][..], &[0xff, 0xd9]] {
            let error = wrap_codestream(&[&codestream, longer].concat(), &file).unwrap_err();
            assert!(matches!(error, J2kError::InvalidInput { .. }), "{error:?}");
        }
        // Whatever byte is wrong, the reader finds the header of what is
        // written to agree with the codestream.
        for at in 0..codestream.len() {
            for value in [0, 1, 0x7f, 0xff] {
                let mut damaged = codestream.clone();
                damaged[at] = value;
                if let Ok(written) = wrap_codestream(&damaged, &file) {
                    emuella_j2k::inspect(&written, &emuella_j2k::InspectOptions::default())
                        .unwrap_or_else(|error| panic!("byte {at} as {value}: {error:?}"));
                }
            }
        }
        // A file is not a codestream.
        let wrapped = wrap_codestream(&codestream, &file).unwrap();
        wrap_codestream(&wrapped, &file).unwrap_err();
    }
}

/// Rsiz and CAP that ask for more than Parts 1 and 15.
#[test]
fn other_capabilities_are_refused() {
    let codestream = Picture::new(5, 3, &[8]).codestream(&classic());
    // SOC, then the SIZ marker, its length and Rsiz.
    assert_eq!(codestream[2..4], [0xff, 0x51]);
    let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    for rsiz in [0x80, 0x90, 0xc0, 0x10, 0x20, 0x40] {
        wrap_codestream(&with(codestream.clone(), 6, &[rsiz]), &options).unwrap_err();
    }
    // Pcap of an HTJ2K codestream names capability 15 alone; name the third
    // as well, with a value for it before that of the 15th.
    let codestream_15 = Picture::new(5, 3, &[8]).codestream(&high_throughput());
    let cap = codestream_15
        .windows(8)
        .position(|bytes| bytes == [0xff, 0x50, 0, 8, 0, 2, 0, 0])
        .unwrap();
    let mut both = with(codestream_15, cap + 3, &[10, 0x20]);
    both.splice(cap + 8..cap + 8, [0, 0]);
    emuella_j2k::inspect(&both, &emuella_j2k::InspectOptions::default()).unwrap();
    assert!(matches!(
        wrap_codestream(
            &both,
            &FileWriteOptions::new(FileFormat::Jph, FileColor::Grayscale)
        ),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::MarkerSegment,
            ..
        })
    ));
    // Profiles of Part 1 are named below those bits.
    let profile_1 = with(codestream, 6, &[0, 2]);
    assert!(
        wrap_codestream(&profile_1, &options)
            .unwrap()
            .ends_with(&profile_1)
    );
}

/// The output already there stays, before a file and after a failure late in
/// the encode, and its spare capacity is enough.
#[test]
fn files_are_appended_to_the_callers_storage() {
    let picture = Picture::new(64, 48, &[8]);
    let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    let expected = picture.file(&classic(), &options).unwrap();
    let codestream = picture.codestream(&classic());
    let components = picture.components();
    let image = GeneralEncodeImage::new(64, 48, &components);
    let encode = |output: &mut Vec<u8>, limit: usize| {
        let control = GeneralEncodeControl::default().with_max_output_bytes(limit as u64);
        let markers = GeneralEncodeMarkers::default();
        encode_general_file_into(&image, output, &classic(), &markers, &control, &options)
    };

    let mut output = b"before".to_vec();
    // The limit is of the codestream, not of the file.
    encode(&mut output, codestream.len()).unwrap();
    assert_eq!(output, [b"before", &expected[..]].concat());
    wrap_codestream_into(&codestream, &mut output, &options).unwrap();
    assert_eq!(output, [b"before", &expected[..], &expected].concat());

    output.truncate(6);
    let storage = output.as_ptr();
    encode(&mut output, codestream.len()).unwrap();
    assert_eq!(output.as_ptr(), storage);

    let mut output = b"before".to_vec();
    for limit in [0, 1, codestream.len() - 1] {
        assert!(matches!(
            encode(&mut output, limit),
            Err(J2kError::LimitExceeded { .. })
        ));
        assert_eq!(output, b"before");
    }
}

/// Images that no header could describe are refused, not encoded.
#[test]
fn an_image_without_a_header_is_refused() {
    let samples = [0; 4];
    let component = GeneralEncodeComponent::new(8, false, &samples, 2);
    let deep = GeneralEncodeComponent::new(39, false, &samples, 2);
    let none = GeneralEncodeComponent::new(0, false, &samples, 2);
    let many = vec![component; 16_385];
    let options = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    for image in [
        GeneralEncodeImage::new(0, 2, &[component]),
        GeneralEncodeImage::new(2, 0, &[component]),
        GeneralEncodeImage::new(2, 2, &[]),
        GeneralEncodeImage::new(2, 2, &many),
        GeneralEncodeImage::new(2, 2, &[deep]),
        GeneralEncodeImage::new(2, 2, &[none]),
    ] {
        let error = encode_general_file(
            &image,
            &classic(),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            &options,
        )
        .unwrap_err();
        assert!(
            matches!(error, J2kError::InvalidParameter { .. }),
            "{error:?}"
        );
    }
}

/// A file has the layers of its codestream, by passes and by size, and every
/// prefix of them decodes from it.
#[test]
fn quality_layers_reach_the_file() {
    let picture = Picture::new(64, 48, &[8]);
    let components = picture.components();
    let image = GeneralEncodeImage::new(64, 48, &components);
    let options = classic();
    let control = GeneralEncodeControl::default();
    let writing = FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale);
    let plain = encode_general(&image, &options).unwrap();
    for (layers, count) in [
        (GeneralEncodeLayers::Passes(&[3, 9, 255]), 3),
        (GeneralEncodeLayers::Passes(&[2, 5]), 2),
        (GeneralEncodeLayers::Bytes(&[300, 700, 1200, u64::MAX]), 4),
        (GeneralEncodeLayers::MillibitsPerSample(&[800, 2000]), 2),
    ] {
        let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
        let codestream = encode_general_with(&image, &options, &markers, &control).unwrap();
        assert_ne!(codestream, plain);
        let file = encode_general_file(&image, &options, &markers, &control, &writing).unwrap();
        assert!(file.ends_with(&codestream));
        assert_eq!(file, wrap_codestream(&codestream, &writing).unwrap());
        let mut last = None;
        for layers in 1..=count {
            let request = DecodeOptions::default()
                .with_mode(DecodeMode::Components)
                .with_max_quality_layers(Some(layers));
            let decoded = decode(&file, &request).unwrap();
            assert_eq!(decoded, decode(&codestream, &request).unwrap());
            assert_ne!(last.as_ref(), Some(&decoded), "{layers}");
            last = Some(decoded);
        }
    }
}
