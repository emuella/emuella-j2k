#![no_main]

use emuella_j2k_core::{
    ColorCodePoints, DecodeMode, DecodeOptions, FileChannelAssociation, FileChannelDefinition,
    FileChannelKind, FileChannelSource, FileColor, FileFormat, FileImageHeader, FileMetadata,
    FileMetadataLimits, FileMetadataPlace, FilePalette, FileWriteOptions, GeneralEncodeBlockCoder,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeMarkers, GeneralEncodeOptions, GridResolution, ImageData, InspectOptions,
    J2kError, ResolutionInfo, SampleFormat, decode, encode_general, encode_general_file_into,
    inspect, read_file_metadata, wrap_codestream,
};
use libfuzzer_sys::fuzz_target;

/// The bytes that choose the image and its file, and zeros after them.
struct Choices<'a>(&'a [u8]);

impl<'a> Choices<'a> {
    fn byte(&mut self) -> u8 {
        self.0.split_off_first().copied().unwrap_or(0)
    }

    /// A number below `end`.
    fn below(&mut self, end: u8) -> u8 {
        self.byte() % end
    }

    /// One time in `count`, and not where the choices have run out.
    fn one_in(&mut self, count: u8) -> bool {
        self.below(count) == count - 1
    }

    fn word(&mut self) -> u16 {
        u16::from_be_bytes([self.byte(), self.byte()])
    }

    /// Fewer than `end` bytes.
    fn bytes(&mut self, end: u8) -> &'a [u8] {
        let count = usize::from(self.below(end)).min(self.0.len());
        self.0.split_off(..count).unwrap_or(&[])
    }

    fn format(&mut self, most_bits: u8) -> SampleFormat {
        let mut format = SampleFormat::U8;
        format.bits_per_sample = 1 + self.below(most_bits);
        format.signed = self.one_in(8);
        format
    }

    /// One axis of a resolution. A zero is refused.
    fn axis(&mut self) -> (u16, u16, i8) {
        let mut number = || match self.word() {
            0 if !self.one_in(16) => 1,
            number => number,
        };
        let fraction = (number(), number());
        (fraction.0, fraction.1, self.byte().cast_signed())
    }

    fn grid(&mut self) -> Option<GridResolution> {
        (!self.one_in(2)).then(|| GridResolution::new(self.axis(), self.axis()))
    }

    /// Definitions of `count` channels, sound but for a chance change.
    fn definitions(&mut self, count: u16, colours: u16) -> Vec<FileChannelDefinition> {
        // The colours start at a channel of choice and go round.
        let first = u16::from(self.byte()) % count;
        let mut definitions: Vec<_> = (0..count)
            .map(|index| {
                let channel = (first + index) % count;
                if index < colours {
                    return FileChannelDefinition::color(channel, index + 1);
                }
                match self.below(4) {
                    0 if index == colours => FileChannelDefinition::opacity(channel),
                    kind => FileChannelDefinition::new(
                        channel,
                        [
                            FileChannelKind::Unspecified,
                            FileChannelKind::ApplicationDefined,
                            FileChannelKind::Unspecified,
                            FileChannelKind::PremultipliedOpacity,
                        ][usize::from(kind)],
                        FileChannelAssociation::None,
                    ),
                }
            })
            .collect();
        for _ in 0..self.below(4) {
            let definition = FileChannelDefinition::new(
                u16::from(self.below(8)),
                [
                    FileChannelKind::Color,
                    FileChannelKind::Opacity,
                    FileChannelKind::PremultipliedOpacity,
                    FileChannelKind::ApplicationDefined,
                    FileChannelKind::Unspecified,
                ][usize::from(self.below(5))],
                match self.below(6) {
                    0 => FileChannelAssociation::Image,
                    1 => FileChannelAssociation::None,
                    colour => FileChannelAssociation::Color(u16::from(colour) - 1),
                },
            );
            let at = usize::from(self.byte()) % (definitions.len() + 1);
            if at == definitions.len() {
                definitions.push(definition);
            } else {
                definitions[at] = definition;
            }
        }
        definitions
    }
}

/// A profile of a curve, or three and a matrix, that is sound but for its
/// description, which holds `noise`.
fn profile(colours: usize, noise: &[u8]) -> Vec<u8> {
    let mut tags = vec![
        (*b"desc", [b"desc\0\0\0\0", noise].concat()),
        (*b"cprt", b"text\0\0\0\0\0\0\0\0".to_vec()),
        (
            *b"wtpt",
            [&b"XYZ \0\0\0\0"[..], &[0, 1, 0, 0].repeat(3)].concat(),
        ),
    ];
    let curve = b"curv\0\0\0\0\0\0\0\0".to_vec();
    if colours == 1 {
        tags.push((*b"kTRC", curve));
    } else {
        for each in *b"rgb" {
            tags.push(([each, b'T', b'R', b'C'], curve.clone()));
            tags.push(([each, b'X', b'Y', b'Z'], tags[2].1.clone()));
        }
    }
    let mut bytes = vec![0; 128];
    bytes[8] = 2;
    bytes[12..16].copy_from_slice(b"mntr");
    bytes[16..20].copy_from_slice(if colours == 1 { b"GRAY" } else { b"RGB " });
    bytes[20..24].copy_from_slice(b"XYZ ");
    bytes[36..40].copy_from_slice(b"acsp");
    bytes.extend((tags.len() as u32).to_be_bytes());
    let mut offset = bytes.len() + 12 * tags.len();
    for (signature, element) in &mut tags {
        element.resize(element.len().next_multiple_of(4), 0);
        bytes.extend(*signature);
        bytes.extend((offset as u32).to_be_bytes());
        bytes.extend((element.len() as u32).to_be_bytes());
        offset += element.len();
    }
    bytes.extend(tags.into_iter().flat_map(|(_, element)| element));
    let size = bytes.len() as u32;
    bytes[..4].copy_from_slice(&size.to_be_bytes());
    bytes
}

/// A box as the file must have it.
fn boxed(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = contents.len() as u32 + 8;
    [&length.to_be_bytes(), &kind[..], contents].concat()
}

/// `BPC` or an entry of the bits per component or palette box.
fn depth(format: SampleFormat) -> u8 {
    (format.bits_per_sample - 1) | (u8::from(format.signed) << 7)
}

/// The boxes before the codestream box that ISO/IEC 15444-1 Annex I and ISO/IEC
/// 15444-15 Annex D give for these options, whatever the writer thinks of
/// them.
fn expected(size: (u32, u32), formats: &[SampleFormat], options: &FileWriteOptions<'_>) -> Vec<u8> {
    let brand = match options.format {
        FileFormat::Jph => b"jph ",
        _ => b"jp2 ",
    };
    let uniform = formats.iter().all(|format| *format == formats[0]);
    let property = |each: &FileMetadata<'_>| matches!(each, FileMetadata::IntellectualProperty(_));
    let ihdr = [
        &size.1.to_be_bytes()[..],
        &size.0.to_be_bytes(),
        &(formats.len() as u16).to_be_bytes(),
        &[
            if uniform { depth(formats[0]) } else { 255 },
            7,
            u8::from(options.color == FileColor::Unspecified),
            u8::from(options.metadata.iter().any(property)),
        ],
    ];
    let mut header = boxed(b"ihdr", &ihdr.concat());
    if !uniform {
        let depths: Vec<u8> = formats.iter().copied().map(depth).collect();
        header.extend(boxed(b"bpcc", &depths));
    }
    let colr = match options.color {
        FileColor::Srgb => [&[1, 0, 0][..], &16_u32.to_be_bytes()].concat(),
        FileColor::Grayscale => [&[1, 0, 0][..], &17_u32.to_be_bytes()].concat(),
        FileColor::Sycc => [&[1, 0, 0][..], &18_u32.to_be_bytes()].concat(),
        FileColor::RestrictedIccProfile(profile) => [&[2, 0, 0], profile].concat(),
        FileColor::AnyIccProfile(profile) => [&[3, 0, 0], profile].concat(),
        FileColor::CodePoints(points) => {
            let values = [points.primaries, points.transfer, points.matrix];
            let mut colr = vec![5, 0, 0];
            colr.extend(values.iter().flat_map(|value| value.to_be_bytes()));
            colr.push(if points.full_range { 128 } else { 0 });
            colr
        }
        _ => Vec::new(),
    };
    if !colr.is_empty() {
        header.extend(boxed(b"colr", &colr));
    }
    if let Some(palette) = &options.palette {
        let count = palette.columns.len();
        let mut pclr = ((palette.values.len() / count) as u16)
            .to_be_bytes()
            .to_vec();
        pclr.push(count as u8);
        pclr.extend(palette.columns.iter().copied().map(depth));
        for (at, value) in palette.values.iter().enumerate() {
            let bits = u32::from(palette.columns[at % count].bits_per_sample);
            // Two's complement in the bits of the column, in whole bytes.
            let stored = value.rem_euclid(1 << bits).to_be_bytes();
            pclr.extend(&stored[8 - bits.div_ceil(8) as usize..]);
        }
        header.extend(boxed(b"pclr", &pclr));
        let mut cmap = Vec::new();
        for source in palette.mapping {
            let (component, rest) = match *source {
                FileChannelSource::Palette { component, column } => (component, [1, column]),
                FileChannelSource::Component(component) => (component, [0, 0]),
                _ => unreachable!("a source is one of two"),
            };
            cmap.extend(component.to_be_bytes());
            cmap.extend(rest);
        }
        header.extend(boxed(b"cmap", &cmap));
    }
    if !options.channels.is_empty() {
        let mut cdef = (options.channels.len() as u16).to_be_bytes().to_vec();
        for definition in options.channels {
            let kind = match definition.kind {
                FileChannelKind::Color => 0,
                FileChannelKind::Opacity => 1,
                FileChannelKind::PremultipliedOpacity => 2,
                FileChannelKind::ApplicationDefined => 3,
                _ => 0xffff,
            };
            let association = match definition.association {
                FileChannelAssociation::Image => 0,
                FileChannelAssociation::Color(colour) => colour,
                _ => 0xffff,
            };
            cdef.extend(
                [definition.channel, kind, association]
                    .map(u16::to_be_bytes)
                    .concat(),
            );
        }
        header.extend(boxed(b"cdef", &cdef));
    }
    if let Some(resolution) = &options.resolution {
        let mut res = Vec::new();
        for (kind, grid) in [
            (b"resc", resolution.capture),
            (b"resd", resolution.default_display),
        ] {
            let Some(grid) = grid else { continue };
            let numbers = [
                grid.vertical_numerator,
                grid.vertical_denominator,
                grid.horizontal_numerator,
                grid.horizontal_denominator,
            ];
            let exponents = [grid.vertical_exponent, grid.horizontal_exponent];
            let contents = [
                &numbers.map(u16::to_be_bytes).concat()[..],
                &exponents.map(i8::cast_unsigned),
            ];
            res.extend(boxed(kind, &contents.concat()));
        }
        header.extend(boxed(b"res ", &res));
    }
    let mut file = [
        boxed(b"jP  ", b"\r\n\x87\n"),
        boxed(b"ftyp", &[&brand[..], &[0; 4], brand].concat()),
        boxed(b"jp2h", &header),
    ]
    .concat();
    for each in options.metadata {
        file.extend(match *each {
            FileMetadata::Xml(data) => boxed(b"xml ", data),
            FileMetadata::IntellectualProperty(data) => boxed(b"jp2i", data),
            FileMetadata::Uuid { id, data } => boxed(b"uuid", &[&id, data].concat()),
            FileMetadata::UuidInfo { ids, url } => {
                let count = (ids.len() as u16).to_be_bytes();
                let list = boxed(b"ulst", &[&count, &ids.concat()[..]].concat());
                let url = boxed(b"url ", &[&[0; 4], url.as_bytes(), &[0]].concat());
                boxed(b"uinf", &[list, url].concat())
            }
            _ => unreachable!("metadata is one of four kinds"),
        });
    }
    file
}

/// Whether ISO/IEC 23091-2:2025 keeps one of the values for later use (8.1
/// to 8.3).
fn reserved(points: ColorCodePoints) -> bool {
    !matches!(points.primaries, 1 | 2 | 4..=12 | 22)
        || !matches!(points.transfer, 1 | 2 | 4..=18)
        || !matches!(points.matrix, 0..=2 | 4..=17)
}

// JP2 and JPH files round a small image, with every box that the writer
// writes. The input chooses the image and the options, which are sound more
// often than not. The writer may refuse options, but only as a contradiction,
// and not for what is plainly sound. A file that it writes must have the boxes
// that a second, separate account of the text gives, and be read back as
// written. The file is then damaged and read again.
fuzz_target!(|data: &[u8]| {
    let mut choices = Choices(data);
    let format = [FileFormat::Jp2, FileFormat::Jph][usize::from(choices.below(2))];
    let kind = choices.below(9);
    let colours = match kind {
        0 | 3 | 5 => 1,
        7 => 0,
        _ => 3_u16,
    };
    let noise = choices.bytes(16);
    let icc = profile(usize::from(colours), noise);
    let color = match kind {
        0 => FileColor::Grayscale,
        1 => FileColor::Srgb,
        2 => FileColor::Sycc,
        3 | 4 => FileColor::RestrictedIccProfile(&icc),
        5 | 6 => FileColor::AnyIccProfile(&icc),
        8 => FileColor::CodePoints(ColorCodePoints::new(
            choices.below(24).into(),
            choices.below(20).into(),
            choices.below(20).into(),
            choices.one_in(2),
        )),
        _ => FileColor::Unspecified,
    };
    let palette = choices.one_in(3);
    let more = u16::from(choices.one_in(3)) * u16::from(1 + choices.below(3));
    let channels = colours + more;
    let count = if palette {
        1 + u16::from(choices.below(3))
    } else {
        channels.max(1)
    };
    let shared = choices.format(16);
    let alike = !choices.one_in(3);
    let formats: Vec<_> = (0..count)
        .map(|_| if alike { shared } else { choices.format(16) })
        .collect();

    // Two to nine entries of up to four columns, each in range but for a
    // chance one.
    let columns: Vec<_> = (0..1 + choices.below(4))
        .map(|_| choices.format(38))
        .collect();
    let mut values = Vec::new();
    for _ in 0..2 + choices.below(8) {
        for column in &columns {
            let value = i64::from(choices.word()) * 0x10001;
            let value = value.rem_euclid(1 << column.bits_per_sample);
            let half = 1 << (column.bits_per_sample - 1);
            values.push(if column.signed { value - half } else { value });
        }
    }
    if choices.one_in(16) {
        values.push(1 << 40);
    }
    let mapping: Vec<_> = (0..channels.max(1))
        .map(|_| {
            let component = u16::from(choices.byte()) % (count + u16::from(choices.one_in(32)));
            if choices.one_in(4) {
                FileChannelSource::Component(component)
            } else {
                let columns = columns.len() as u8 + u8::from(choices.one_in(32));
                FileChannelSource::Palette {
                    component,
                    column: choices.below(columns),
                }
            }
        })
        .collect();
    let definitions = if more > 0 || choices.one_in(4) {
        choices.definitions(channels.max(1), colours)
    } else {
        Vec::new()
    };
    let resolution = choices
        .one_in(2)
        .then(|| ResolutionInfo::new(choices.grid(), choices.grid()));

    let ids: Vec<[u8; 16]> = (0..choices.below(4))
        .map(|_| [(); 16].map(|()| choices.byte()))
        .collect();
    let mut url = String::from_utf8_lossy(choices.bytes(16)).into_owned();
    if !choices.one_in(8) {
        url.retain(|each| each.is_ascii() && each != '\0');
    }
    let metadata: Vec<_> = (0..choices.below(5))
        .map(|_| match choices.below(4) {
            0 => FileMetadata::Xml(choices.bytes(32)),
            1 => FileMetadata::Uuid {
                id: [(); 16].map(|()| choices.byte()),
                data: choices.bytes(32),
            },
            2 => FileMetadata::UuidInfo {
                ids: &ids[..usize::from(choices.byte()) % (ids.len() + 1)],
                url: &url,
            },
            _ => FileMetadata::IntellectualProperty(choices.bytes(32)),
        })
        .collect();

    let size = [(); 2].map(|()| 1 + u32::from(choices.below(9)));
    let transform = choices.one_in(4);
    let high_throughput = (format == FileFormat::Jph) != choices.one_in(32);
    let mut options = GeneralEncodeOptions::default().with_component_transform(transform);
    if high_throughput {
        options = options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Refinement,
        ));
    }
    let mut file = FileWriteOptions::new(format, color)
        .with_channels(&definitions)
        .with_metadata(&metadata);
    file.resolution = resolution;
    if palette {
        file.palette = Some(FilePalette::new(&columns, &values, &mapping));
    }
    let header = choices.one_in(2);
    let wrong = u32::from(choices.one_in(32));
    if header {
        file.header = Some(FileImageHeader::new(size[0], size[1] + wrong, &formats));
    }

    // The samples, in the form that the decoder returns.
    let damage = [(); 2].map(|()| (usize::from(choices.word()), choices.byte()));
    let mut noise = choices.0.iter().copied().cycle();
    let planes: Vec<Vec<u8>> = formats
        .iter()
        .map(|format| {
            let bytes = usize::from(format.bits_per_sample.div_ceil(8));
            let mut plane = Vec::new();
            for _ in 0..size[0] * size[1] {
                let word = [(); 2].map(|()| noise.next().unwrap_or(0x5a));
                let unused = 16 - u32::from(format.bits_per_sample);
                let value = u16::from_le_bytes(word) << unused;
                let value = if format.signed {
                    (value.cast_signed() >> unused).cast_unsigned()
                } else {
                    value >> unused
                };
                plane.extend(&value.to_le_bytes()[..bytes]);
            }
            plane
        })
        .collect();
    let components: Vec<_> = formats
        .iter()
        .zip(&planes)
        .map(|(format, plane)| {
            let stride = size[0] as usize * usize::from(format.bits_per_sample.div_ceil(8));
            GeneralEncodeComponent::new(format.bits_per_sample, format.signed, plane, stride)
        })
        .collect();
    let image = GeneralEncodeImage::new(size[0], size[1], &components);
    let codestream = match encode_general(&image, &options) {
        Ok(codestream) => codestream,
        // The transform needs three components alike.
        Err(J2kError::InvalidParameter { .. }) if transform => return,
        Err(error) => panic!("a small image is not encoded: {error}"),
    };

    let wrapped = wrap_codestream(&codestream, &file);
    let mut appended = b"held".to_vec();
    let encoded = encode_general_file_into(
        &image,
        &mut appended,
        &options,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        &file,
    );
    assert_eq!(encoded.as_ref().err(), wrapped.as_ref().err());
    assert_eq!(appended[..4], *b"held");
    let mut wrapped = match wrapped {
        Ok(wrapped) => wrapped,
        Err(J2kError::InvalidParameter { parameter, message }) => {
            assert_eq!(appended.len(), 4);
            let plain = !palette
                && definitions.is_empty()
                && !transform
                && more == 0
                && wrong == 0
                && high_throughput == (format == FileFormat::Jph)
                && (format == FileFormat::Jph || !matches!(kind, 5..))
                && !matches!(color, FileColor::CodePoints(points) if reserved(points))
                && formats.iter().all(|format| !format.signed);
            let sound = match parameter {
                "metadata" => url.bytes().all(|byte| (1..0x80).contains(&byte)),
                "resolution" => false,
                "header" => wrong == 0,
                _ => plain,
            };
            assert!(!sound, "{parameter}: {message}: {file:?}");
            return;
        }
        Err(error) => panic!("options are refused as {error}"),
    };
    assert_eq!(appended[4..], wrapped);

    let before = expected((size[0], size[1]), &formats, &file);
    let whole = [before, boxed(b"jp2c", &codestream)].concat();
    assert!(wrapped == whole, "{file:?}\n{wrapped:?}\n{whole:?}");

    let native = DecodeOptions::default().with_mode(DecodeMode::Components);
    let decoded = decode(&wrapped, &native).expect("the components decode");
    assert!(decoded.data == ImageData::Planes(planes));
    let info = inspect(&wrapped, &InspectOptions::default()).expect("the file is inspected");
    let container = info.container.expect("a file is a container");
    assert_eq!(container.resolution, resolution);
    let limits = FileMetadataLimits::default();
    let read = read_file_metadata(&wrapped, &limits).expect("the metadata is read");
    assert!(
        read.iter()
            .all(|each| each.place == FileMetadataPlace::File)
    );
    assert!(read.iter().map(|each| &each.metadata).eq(&metadata));

    let boxes = wrapped.len() - codestream.len();
    for (at, value) in damage {
        wrapped[at % boxes] ^= value;
    }
    let damaged = emuella_j2k_container::parse(&wrapped);
    let _ = inspect(&wrapped, &InspectOptions::default());
    if read_file_metadata(&wrapped, &limits).is_ok() {
        assert!(damaged.is_ok());
    }
});
