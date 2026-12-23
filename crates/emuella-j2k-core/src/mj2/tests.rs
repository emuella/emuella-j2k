//! Files built by hand from codestreams that the encoder makes. What a JP2 file
//! of the same codestream and header decodes to is the expected picture, and
//! where two fields make a frame, the samples that were encoded are.

use super::*;
use alloc::vec;

pub(super) fn bx(kind: &[u8; 4], contents: &[&[u8]]) -> Vec<u8> {
    let contents = contents.concat();
    let len = contents.len() as u32 + 8;
    [&len.to_be_bytes()[..], kind, &contents].concat()
}

/// A box with a version and flags of zero, or of a table of numbers.
pub(super) fn full(kind: &[u8; 4], numbers: &[u32]) -> Vec<u8> {
    bx(kind, &[&[0; 4], &words(numbers)])
}

pub(super) fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

pub(super) fn halves(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

/// A film: one video track of `samples` and one audio track of `audio`.
#[derive(Clone)]
struct Film {
    width: u16,
    height: u16,
    depth: u16,
    resolutions: [u32; 2],
    /// The contents of the JP2 Header box.
    header: Vec<u8>,
    /// Boxes of the sample entry after that one.
    boxes: Vec<u8>,
    samples: Vec<Vec<u8>>,
    /// Entries of an edit list.
    edits: Vec<[u32; 3]>,
    disabled: bool,
}

const PER_INCH_72: u32 = 72 << 16;
const AUDIO: &[u8] = &[0, 1, 0xff, 0xfe, 0x7f, 0xff, 0x80, 0];

impl Film {
    fn build(&self) -> Vec<u8> {
        const ONE: u32 = 0x1_0000;
        const MATRIX: [u32; 9] = [ONE, 0, 0, 0, ONE, 0, 0, 0, 0x4000_0000];
        let count = self.samples.len() as u32;
        let start = [
            bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0a]]),
            bx(b"ftyp", &[b"mjp2", &[0; 4], b"mjp2"]),
        ]
        .concat();
        let pictures = self.samples.concat();
        let first = start.len() as u32 + 8;

        let entry = bx(
            b"mjp2",
            &[
                &[0; 6],
                &halves(&[1]),
                &[0; 16],
                &halves(&[self.width, self.height]),
                &words(&self.resolutions),
                &[0; 4],
                &halves(&[1]),
                &[0; 32],
                &halves(&[self.depth, 0xffff]),
                &bx(b"jp2h", &[&self.header]),
                &self.boxes,
            ],
        );
        let sound = bx(
            b"twos",
            &[
                &[0; 6],
                &halves(&[1]),
                &[0; 8],
                &halves(&[1, 16, 0, 0]),
                &words(&[48_000 << 16]),
                &full(b"srat", &[96_000]),
            ],
        );
        let sizes: Vec<_> = self
            .samples
            .iter()
            .map(|sample| sample.len() as u32)
            .collect();
        let track = |id: u32,
                     handler: &[u8; 4],
                     header: Vec<u8>,
                     entry: &[u8],
                     timescale: u32,
                     tables: [Vec<u8>; 4]| {
            let mut tkhd = full(b"tkhd", &[0, 0, id, 0, 0, 0, 0, 0, 0]);
            tkhd.extend(words(&MATRIX));
            tkhd.extend(words(&[640 << 16, 480 << 16]));
            let len = tkhd.len() as u32;
            tkhd[..4].copy_from_slice(&len.to_be_bytes());
            tkhd[11] = if self.disabled { 2 } else { 3 };
            let mut edits = vec![self.edits.len() as u32];
            edits.extend(self.edits.concat());
            let edts = if self.edits.is_empty() {
                Vec::new()
            } else {
                bx(b"edts", &[&full(b"elst", &edits)])
            };
            let mut url = full(b"url ", &[]);
            url[11] = 1;
            let dinf = bx(b"dinf", &[&bx(b"dref", &[&[0; 4], &words(&[1]), &url])]);
            let stsd = bx(b"stsd", &[&[0; 4], &words(&[1]), entry]);
            let stbl = bx(b"stbl", &[&stsd, &tables.concat()]);
            let minf = bx(b"minf", &[&header, &dinf, &stbl]);
            let hdlr = bx(b"hdlr", &[&[0; 8], handler, &[0; 13]]);
            let mdhd = full(b"mdhd", &[0, 0, timescale, 0, 0]);
            bx(
                b"trak",
                &[&tkhd, &edts, &bx(b"mdia", &[&mdhd, &hdlr, &minf])],
            )
        };
        let video = track(
            1,
            b"vide",
            full(b"vmhd", &[0, 0]),
            &entry,
            30_000,
            [
                full(b"stts", &[1, count, 1001]),
                full(b"stsz", &[&[0, count], &sizes[..]].concat()),
                full(b"stsc", &[1, 1, count, 1]),
                full(b"stco", &[1, first]),
            ],
        );
        let audio = track(
            2,
            b"soun",
            full(b"smhd", &[0]),
            &sound,
            96_000,
            [
                full(b"stts", &[1, 4, 1]),
                full(b"stsz", &[2, 4]),
                full(b"stsc", &[1, 1, 4, 1]),
                full(b"stco", &[1, first + pictures.len() as u32]),
            ],
        );
        let mvhd = full(
            b"mvhd",
            &[
                &[0, 0, 600, 0, ONE, 0x0100_0000, 0, 0],
                &MATRIX[..],
                &[0; 6],
                &[3],
            ]
            .concat(),
        );
        [
            start,
            bx(b"mdat", &[&pictures, AUDIO]),
            bx(b"moov", &[&mvhd, &video, &audio]),
        ]
        .concat()
    }

    fn frame<T>(&self, check: impl FnOnce(Mj2Frame<'_, '_>) -> T) -> T {
        let file = self.build();
        let movie = Mj2Movie::read(&file).unwrap();
        let frame = movie.tracks[0].frame(0).unwrap().unwrap();
        check(frame)
    }

    fn decode(&self, picture: Mj2Picture, options: &DecodeOptions) -> Result<Image> {
        self.frame(|frame| frame.decode(picture, options))
    }
}

/// The contents of the first box of `kind` in `boxes`.
fn contents<'a>(mut boxes: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
    loop {
        let len = u32::from_be_bytes(boxes[..4].try_into().unwrap()) as usize;
        let len = if len == 0 { boxes.len() } else { len };
        if &boxes[4..8] == kind {
            return &boxes[8..len];
        }
        boxes = &boxes[len..];
    }
}

/// Components of one 8-bit sample a byte, each with its distance down and
/// across between samples.
#[derive(Clone)]
pub(super) struct Picture {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) planes: Vec<(u8, u8, Vec<u8>)>,
}

impl Picture {
    /// Samples that differ from line to line, from column to column and from
    /// component to component, below `modulus`.
    pub(super) fn new(width: u32, height: u32, separations: &[(u8, u8)], modulus: u32) -> Self {
        let planes = separations
            .iter()
            .zip(0..)
            .map(|(&(across, down), component)| {
                let (columns, rows) = (width.div_ceil(across.into()), height.div_ceil(down.into()));
                let samples = (0..rows)
                    .flat_map(|y| {
                        (0..columns).map(move |x| y * 37 + x * 11 + component * 53 + x * y)
                    })
                    .map(|value| (value % modulus) as u8)
                    .collect();
                (across, down, samples)
            });
        Self {
            width,
            height,
            planes: planes.collect(),
        }
    }

    /// Every other line of each plane, from `first`, and the height that the
    /// field then has.
    pub(super) fn field(&self, first: usize) -> Self {
        let planes = self.planes.iter().map(|(across, down, samples)| {
            let columns = self.width.div_ceil((*across).into()) as usize;
            let lines = samples.chunks_exact(columns).skip(first).step_by(2);
            (*across, *down, lines.flatten().copied().collect())
        });
        Self {
            width: self.width,
            height: (self.height + 1 - first as u32) / 2,
            planes: planes.collect(),
        }
    }

    /// A field whose luma is every other line of this picture, and whose chroma
    /// is made for its own height.
    fn field_with_own_chroma(&self, first: usize) -> Self {
        let mut field = self.field(first);
        let separations: Vec<_> = self.planes.iter().map(|plane| (plane.0, plane.1)).collect();
        let made = Self::new(field.width, field.height, &separations, 256 - first as u32);
        field.planes[1..].clone_from_slice(&made.planes[1..]);
        field
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        self.encode_with(
            &GeneralEncodeOptions::default().with_decomposition_levels(1),
            0,
        )
    }

    pub(super) fn encode_with(&self, options: &GeneralEncodeOptions, top: u32) -> Vec<u8> {
        let components: Vec<_> = self
            .planes
            .iter()
            .map(|(across, down, samples)| {
                let columns = self.width.div_ceil((*across).into()) as usize;
                GeneralEncodeComponent::new(8, false, samples, columns)
                    .with_separation(*across, *down)
            })
            .collect();
        let image =
            GeneralEncodeImage::new(self.width, self.height, &components).with_origin(0, top);
        encode_general(&image, options).unwrap()
    }

    pub(super) fn still(&self, options: &FileWriteOptions<'_>) -> Vec<u8> {
        wrap_codestream(&self.encode(), options).unwrap()
    }

    /// A film of one frame that has this picture whole.
    fn film(&self, depth: u16, options: &FileWriteOptions<'_>) -> Film {
        let still = self.still(options);
        Film {
            width: self.width as u16,
            height: self.height as u16,
            depth,
            resolutions: [PER_INCH_72; 2],
            header: contents(&still, b"jp2h").to_vec(),
            boxes: Vec::new(),
            samples: vec![bx(b"jp2c", &[contents(&still, b"jp2c")])],
            edits: Vec::new(),
            disabled: false,
        }
    }

    /// A film of one frame that has two fields of this picture, in the order
    /// that `order` states.
    fn film_of_fields(&self, depth: u16, order: u8, options: &FileWriteOptions<'_>) -> Film {
        let [top, bottom] = [0, 1].map(|first| bx(b"jp2c", &[&self.field(first).encode()]));
        let sample = if order == 6 {
            [bottom, top]
        } else {
            [top, bottom]
        };
        Film {
            boxes: bx(b"fiel", &[&[2, order]]),
            samples: vec![sample.concat()],
            ..self.film(depth, options)
        }
    }
}

const COLOUR: u16 = 0x18;
const ALPHA: u16 = 0x20;
const GREYSCALE: u16 = 0x28;
pub(super) const ONE_GRID: [(u8, u8); 4] = [(1, 1); 4];
pub(super) const HALF_CHROMA: [(u8, u8); 3] = [(1, 1), (2, 2), (2, 2)];
const ORDERS: [u8; 2] = [1, 6];

pub(super) fn jp2(color: FileColor<'_>) -> FileWriteOptions<'_> {
    FileWriteOptions::new(FileFormat::Jp2, color)
}

pub(super) fn components() -> DecodeOptions {
    DecodeOptions::default().with_mode(DecodeMode::Components)
}

fn region(x: u32, y: u32, width: u32, height: u32) -> Region {
    Region {
        x,
        y,
        width,
        height,
    }
}

pub(super) fn planes(image: &Image) -> &[Vec<u8>] {
    let ImageData::Planes(planes) = &image.data else {
        panic!("not planar");
    };
    planes
}

fn assert_unsupported<T: core::fmt::Debug>(result: Result<T>, says: &str) {
    match result {
        Err(J2kError::Unsupported { detail, .. }) => assert!(detail.contains(says), "{detail}"),
        other => panic!("{says}: {other:?}"),
    }
}

fn assert_invalid<T: core::fmt::Debug>(result: Result<T>, says: &str) {
    match result {
        Err(J2kError::InvalidInput { offset, message }) => {
            assert!(message.contains(says), "{message}");
            assert_eq!(offset, None);
        }
        other => panic!("{says}: {other:?}"),
    }
}

/// The colours, palettes, channels and opacity of the JP2 writer, with the
/// depth of each.
pub(super) fn with_each_presentation(
    mut check: impl FnMut(&str, u16, &Picture, &FileWriteOptions<'_>),
) {
    let grey = Picture::new(21, 13, &ONE_GRID[..1], 256);
    let colour = Picture::new(21, 13, &ONE_GRID[..3], 256);
    let four = Picture::new(21, 13, &ONE_GRID, 256);
    let chroma = Picture::new(21, 13, &HALF_CHROMA, 256);
    check("greyscale", GREYSCALE, &grey, &jp2(FileColor::Grayscale));
    check("sRGB", COLOUR, &colour, &jp2(FileColor::Srgb));
    check("sYCC", COLOUR, &colour, &jp2(FileColor::Sycc));
    check("sYCC 4:2:0", COLOUR, &chroma, &jp2(FileColor::Sycc));

    let reversed = [(0, 3), (1, 2), (2, 1)]
        .map(|(channel, color)| FileChannelDefinition::color(channel, color));
    let options = jp2(FileColor::Srgb).with_channels(&reversed);
    check("blue first", COLOUR, &colour, &options);

    let opacity = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 3),
        FileChannelDefinition::opacity(3),
    ];
    let options = jp2(FileColor::Srgb).with_channels(&opacity);
    check("opacity", ALPHA, &four, &options);

    let indices = Picture::new(21, 13, &ONE_GRID[..1], 3);
    let mapping = [0, 1, 2].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    let columns = [SampleFormat::new(8, false).unwrap(); 3];
    let values = [10, 20, 30, 40, 50, 60, 70, 80, 90];
    let options = jp2(FileColor::Srgb).with_palette(FilePalette::new(&columns, &values, &mapping));
    check("palette", COLOUR, &indices, &options);
}

#[test]
fn a_frame_is_what_a_jp2_file_of_it_is() {
    with_each_presentation(|name, depth, picture, options| {
        let still = picture.still(options);
        let film = picture.film(depth, options);
        for options in [
            DecodeOptions::default(),
            components(),
            DecodeOptions::default().with_target_layout(ComponentLayout::Interleaved),
        ] {
            let expected = decode(&still, &options);
            let found = film.decode(Mj2Picture::Frame, &options);
            assert_eq!(found, expected, "{name}");
        }
        assert!(decode(&still, &DecodeOptions::default()).is_ok(), "{name}");

        let part = PartialDecodeOptions::default().with_region(Some(region(3, 2, 9, 7)));
        let reduced = PartialDecodeOptions::default()
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
        for options in [part, reduced] {
            film.frame(|frame| {
                let expected = decode_partial(&still, &options).unwrap();
                let found = frame.decode_partial(Mj2Picture::Frame, &options);
                assert_eq!(found.unwrap(), expected, "{name}");
            });
        }
    });
}

/// The samples of `region` in `image`, by indexing each.
fn cut(image: &Image, region: Region) -> Vec<Vec<u8>> {
    let columns = image.info.width as usize;
    planes(image)
        .iter()
        .map(|plane| {
            let mut samples = Vec::new();
            for y in region.y..region.y + region.height {
                for x in region.x..region.x + region.width {
                    samples.push(plane[y as usize * columns + x as usize]);
                }
            }
            samples
        })
        .collect()
}

#[test]
fn a_rendered_part_is_that_part_of_the_rendered_picture() {
    with_each_presentation(|name, depth, picture, options| {
        let whole_film = picture.film(depth, options);
        let fields = picture.film_of_fields(depth, 1, options);
        for film in [&whole_film, &fields] {
            let whole = film
                .decode(Mj2Picture::Frame, &DecodeOptions::default())
                .unwrap();
            for region in [
                region(0, 0, 21, 13),
                region(3, 1, 9, 7),
                region(20, 12, 1, 1),
                region(4, 5, 2, 1),
            ] {
                let options = PartialDecodeOptions::default().with_region(Some(region));
                let part = film
                    .frame(|frame| frame.decode_rendered_partial(Mj2Picture::Frame, &options))
                    .unwrap();
                assert_eq!(planes(&part), cut(&whole, region), "{name} {region:?}");
                assert_eq!(
                    (part.info.width, part.info.height),
                    (region.width, region.height)
                );
                assert_eq!(part.info.color_model, whole.info.color_model);
                for channel in &part.component_info {
                    assert_eq!((channel.x_origin, channel.y_origin), (region.x, region.y));
                    assert_eq!(
                        (channel.width, channel.height),
                        (region.width, region.height)
                    );
                }
                let pixels = options.with_target_layout(ComponentLayout::Interleaved);
                let pixels = film
                    .frame(|frame| frame.decode_rendered_partial(Mj2Picture::Frame, &pixels))
                    .unwrap();
                let ImageData::Interleaved(pixels) = pixels.data else {
                    panic!("not interleaved");
                };
                let planes = planes(&part);
                for (index, sample) in pixels.iter().enumerate() {
                    assert_eq!(*sample, planes[index % planes.len()][index / planes.len()]);
                }
            }
        }
        let tile = PartialDecodeOptions::default().with_tile(Some(TileSelection {
            tile_x: 0,
            tile_y: 0,
        }));
        fields.frame(|frame| {
            let part = frame.decode_rendered_partial(Mj2Picture::FirstField, &tile);
            assert_eq!(
                part,
                frame.decode(Mj2Picture::FirstField, &DecodeOptions::default())
            );
            assert_unsupported(
                frame.decode_rendered_partial(Mj2Picture::Frame, &tile),
                "own tiles",
            );
        });
        whole_film.frame(|frame| {
            let rendered = frame
                .decode(Mj2Picture::Frame, &DecodeOptions::default())
                .unwrap();
            assert_eq!(
                frame.decode_rendered_partial(Mj2Picture::Frame, &tile),
                Ok(rendered)
            );
            // Two samples each way are the least of a reduced image that show
            // an offset, a wrong extent or a missing line.
            let reduced = PartialDecodeOptions::default()
                .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
            let half = frame
                .decode_rendered_partial(Mj2Picture::Frame, &reduced)
                .unwrap();
            assert_eq!((half.info.width, half.info.height), (11, 7), "{name}");
            let part = frame
                .decode_rendered_partial(
                    Mj2Picture::Frame,
                    &reduced.with_region(Some(region(5, 4, 4, 4))),
                )
                .unwrap();
            assert_eq!(planes(&part), cut(&half, region(3, 2, 2, 2)), "{name}");
            let codestream = PartialDecodeOptions::default()
                .with_region(Some(region(0, 0, 4, 4)))
                .with_component_domain(ComponentDomain::Codestream);
            assert_unsupported(
                frame.decode_rendered_partial(Mj2Picture::Frame, &codestream),
                "codestream-domain",
            );
            for outside in [region(20, 0, 2, 1), region(0, 0, 0, 1), region(0, 13, 1, 1)] {
                let options = PartialDecodeOptions::default().with_region(Some(outside));
                let result = frame.decode_rendered_partial(Mj2Picture::Frame, &options);
                assert!(
                    matches!(
                        result,
                        Err(J2kError::InvalidParameter {
                            parameter: "region",
                            ..
                        })
                    ),
                    "{name}: {result:?}"
                );
            }
        });
    });
}

#[test]
fn a_field_is_what_a_jp2_file_of_it_is() {
    with_each_presentation(|name, depth, picture, options| {
        let [top, bottom] = [0, 1].map(|first| picture.field(first).still(options));
        for order in ORDERS {
            let film = picture.film_of_fields(depth, order, options);
            let (first, second) = if order == 1 {
                (&top, &bottom)
            } else {
                (&bottom, &top)
            };
            for (picture, still) in [
                (Mj2Picture::TopField, &top),
                (Mj2Picture::BottomField, &bottom),
                (Mj2Picture::FirstField, first),
                (Mj2Picture::SecondField, second),
            ] {
                for options in [DecodeOptions::default(), components()] {
                    let expected = decode(still, &options).unwrap();
                    let found = film.decode(picture, &options).unwrap();
                    assert_eq!(found, expected, "{name} {picture:?}");
                }
                let options = PartialDecodeOptions::default().with_region(Some(region(2, 1, 8, 4)));
                film.frame(|frame| {
                    assert_eq!(
                        frame.decode_partial(picture, &options).unwrap(),
                        decode_partial(still, &options).unwrap(),
                        "{name} {picture:?}"
                    );
                });
            }
        }
    });
}

/// Every line of a frame returns to its place, for an odd and an even number of
/// them and either order of the fields.
#[test]
fn two_fields_make_the_frame_that_was_split() {
    for height in [2, 3, 12, 13] {
        for (count, color, depth) in [
            (1, FileColor::Grayscale, GREYSCALE),
            (3, FileColor::Srgb, COLOUR),
        ] {
            let picture = Picture::new(9, height, &ONE_GRID[..count], 256);
            let still = picture.still(&jp2(color));
            for order in ORDERS {
                let film = picture.film_of_fields(depth, order, &jp2(color));
                for options in [
                    DecodeOptions::default(),
                    components(),
                    components().with_target_layout(ComponentLayout::Interleaved),
                ] {
                    let found = film.decode(Mj2Picture::Frame, &options).unwrap();
                    assert_eq!(found, decode(&still, &options).unwrap(), "{height} {order}");
                }
                let found = film.decode(Mj2Picture::Frame, &components()).unwrap();
                let encoded: Vec<_> = picture.planes.iter().map(|plane| plane.2.clone()).collect();
                assert_eq!(planes(&found), encoded);
            }
        }
    }
}

/// Every region of a small frame is that part of what was encoded.
#[test]
fn a_part_of_two_fields_is_that_part_of_the_frame() {
    let picture = Picture::new(3, 7, &ONE_GRID[..1], 256);
    let film = picture.film_of_fields(GREYSCALE, 6, &jp2(FileColor::Grayscale));
    let whole = film.decode(Mj2Picture::Frame, &components()).unwrap();
    film.frame(|frame| {
        for y in 0..7 {
            for height in 1..=7 - y {
                let region = region(1, y, 2, height);
                let options = PartialDecodeOptions::default().with_region(Some(region));
                let part = frame.decode_partial(Mj2Picture::Frame, &options).unwrap();
                assert_eq!(planes(&part), cut(&whole, region), "{region:?}");
                assert_eq!((part.info.width, part.info.height), (2, height));
                let [component] = &part.component_info[..] else {
                    panic!("not one component");
                };
                assert_eq!((component.x_origin, component.y_origin), (1, y));
                assert_eq!((component.width, component.height), (2, height));
            }
        }
        for outside in [
            region(0, 6, 1, 2),
            region(3, 0, 1, 1),
            region(0, u32::MAX, 1, 2),
        ] {
            let options = PartialDecodeOptions::default().with_region(Some(outside));
            let result = frame.decode_partial(Mj2Picture::Frame, &options);
            assert!(
                matches!(
                    result,
                    Err(J2kError::InvalidParameter {
                        parameter: "region",
                        ..
                    })
                ),
                "{result:?}"
            );
        }
    });
}

/// Each field has lines of chroma of its own, so four luma lines share two
/// that are not next to each other in the scene.
#[test]
fn halved_components_are_put_together_line_by_line() {
    // Fields of 4 and 3 lines have 2 lines of chroma each.
    let top = Picture::new(4, 4, &HALF_CHROMA, 256);
    let mut bottom = Picture::new(4, 3, &HALF_CHROMA, 256);
    for (_, _, samples) in &mut bottom.planes {
        samples.iter_mut().for_each(|sample| *sample ^= 0x55);
    }
    let options = jp2(FileColor::Sycc);
    let mut film = Picture::new(4, 7, &HALF_CHROMA, 256).film(COLOUR, &options);
    film.boxes = bx(b"fiel", &[&[2, 1]]);
    film.samples = vec![
        [
            bx(b"jp2c", &[&top.encode()]),
            bx(b"jp2c", &[&bottom.encode()]),
        ]
        .concat(),
    ];
    let found = film.decode(Mj2Picture::Frame, &components()).unwrap();
    let line = |picture: &Picture, plane: usize, columns: usize, line: usize| {
        picture.planes[plane].2[line * columns..(line + 1) * columns].to_vec()
    };
    let luma: Vec<_> = (0..7)
        .flat_map(|y| line([&top, &bottom][y % 2], 0, 4, y / 2))
        .collect();
    assert_eq!(planes(&found)[0], luma);
    for plane in [1, 2] {
        let chroma: Vec<_> = (0..4)
            .flat_map(|y| line([&top, &bottom][y % 2], plane, 2, y / 2))
            .collect();
        assert_eq!(planes(&found)[plane], chroma);
        let info = &found.component_info[plane];
        assert_eq!((info.width, info.height, info.y_origin), (2, 4, 0));
    }

    // Lines 2 to 5 are lines 1 and 2 of each field, whose chroma has one line
    // in that part of the grid: the second, which is 2 and 3 of the frame.
    let options = PartialDecodeOptions::default().with_region(Some(region(0, 2, 4, 4)));
    let part = film
        .frame(|frame| frame.decode_partial(Mj2Picture::Frame, &options))
        .unwrap();
    assert_eq!(planes(&part)[0], luma[8..24]);
    assert_eq!(planes(&part)[1][..], planes(&found)[1][4..8]);
    assert_eq!(part.component_info[1].y_origin, 2);

    // Rendered, each line has the colour of its own field.
    let rendered = film
        .decode(Mj2Picture::Frame, &DecodeOptions::default())
        .unwrap();
    let [top, bottom] = [&top, &bottom].map(|field| {
        decode(
            &field.still(&jp2(FileColor::Sycc)),
            &DecodeOptions::default(),
        )
        .unwrap()
    });
    for (plane, samples) in planes(&rendered).iter().enumerate() {
        for (y, line) in samples.as_chunks::<4>().0.iter().enumerate() {
            let field = planes([&top, &bottom][y % 2]);
            assert_eq!(*line, field[plane][y / 2 * 4..(y / 2 + 1) * 4]);
        }
    }
}

#[test]
fn a_lower_resolution_of_a_frame_has_that_of_each_field() {
    let picture = Picture::new(8, 10, &ONE_GRID[..1], 256);
    let options = jp2(FileColor::Grayscale);
    let film = picture.film_of_fields(GREYSCALE, 1, &options);
    let half = PartialDecodeOptions::default()
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let found = film
        .frame(|frame| frame.decode_partial(Mj2Picture::Frame, &half))
        .unwrap();
    // Five lines of a field are three at half the resolution.
    let fields =
        [0, 1].map(|first| decode_partial(&picture.field(first).still(&options), &half).unwrap());
    assert_eq!((found.info.width, found.info.height), (4, 6));
    for (y, line) in planes(&found)[0].as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(*line, planes(&fields[y % 2])[0][y / 2 * 4..(y / 2 + 1) * 4]);
    }
}

/// The same with more than one tile and with high-throughput blocks, whose
/// parts are decoded in other ways.
#[test]
fn a_part_of_two_fields_is_that_part_however_it_is_coded() {
    let picture = Picture::new(45, 53, &HALF_CHROMA, 256);
    let levels = GeneralEncodeOptions::default().with_decomposition_levels(2);
    let blocks = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::default());
    for options in [
        levels.with_tile_size(16, 16),
        levels.with_block_coder(blocks),
    ] {
        let mut film = picture.film_of_fields(COLOUR, 6, &jp2(FileColor::Sycc));
        film.samples = vec![
            [1, 0]
                .map(|first| {
                    let field = picture.field_with_own_chroma(first);
                    bx(b"jp2c", &[&field.encode_with(&options, 0)])
                })
                .concat(),
        ];
        film.frame(|frame| {
            let whole = frame.decode(Mj2Picture::Frame, &components()).unwrap();
            for region in [
                region(0, 0, 45, 53),
                region(13, 17, 20, 9),
                region(30, 30, 15, 23),
                region(6, 11, 3, 5),
            ] {
                let options = PartialDecodeOptions::default().with_region(Some(region));
                let part = frame.decode_partial(Mj2Picture::Frame, &options).unwrap();
                for (index, info) in part.component_info.iter().enumerate() {
                    let columns = whole.component_info[index].width as usize;
                    let plane = &planes(&whole)[index];
                    let (left, wide) = (info.x_origin as usize, info.width as usize);
                    let expected: Vec<_> = plane
                        .chunks_exact(columns)
                        .skip(info.y_origin as usize)
                        .take(info.height as usize)
                        .flat_map(|line| line[left..left + wide].iter().copied())
                        .collect();
                    assert_eq!(planes(&part)[index], expected, "{region:?} {index}");
                }
                assert_eq!(part.component_info[0].y_origin, region.y);
                assert_eq!(part.component_info[0].height, region.height);
            }
            let luma = &picture.planes[0].2;
            assert_eq!(&planes(&whole)[0], luma);
        });
    }
}

#[test]
fn fields_without_an_order_are_not_put_together() {
    for height in [12, 13] {
        let picture = Picture::new(5, height, &ONE_GRID[..1], 256);
        let options = jp2(FileColor::Grayscale);
        let mut film = picture.film_of_fields(GREYSCALE, 0, &options);
        for (which, first) in [(Mj2Picture::FirstField, 0), (Mj2Picture::SecondField, 1)] {
            let expected = decode(&picture.field(first).still(&options), &components()).unwrap();
            assert_eq!(film.decode(which, &components()).unwrap(), expected);
        }
        for which in [
            Mj2Picture::Frame,
            Mj2Picture::TopField,
            Mj2Picture::BottomField,
        ] {
            assert_unsupported(film.decode(which, &components()), "first line");
        }
        // A codestream of the whole frame is no field of it.
        let whole = bx(b"jp2c", &[&picture.encode()]);
        film.samples = vec![[whole.clone(), whole].concat()];
        assert_invalid(film.decode(Mj2Picture::FirstField, &components()), "");
    }
}

#[test]
fn a_frame_that_is_coded_whole_has_no_fields() {
    let picture = Picture::new(5, 4, &ONE_GRID[..1], 256);
    let film = picture.film(GREYSCALE, &jp2(FileColor::Grayscale));
    for which in [
        Mj2Picture::FirstField,
        Mj2Picture::SecondField,
        Mj2Picture::TopField,
        Mj2Picture::BottomField,
    ] {
        assert!(matches!(
            film.decode(which, &DecodeOptions::default()),
            Err(J2kError::InvalidParameter {
                parameter: "picture",
                ..
            })
        ));
    }
}

#[test]
fn fields_that_do_not_fit_together_are_errors() {
    let picture = Picture::new(6, 5, &ONE_GRID[..1], 256);
    let options = jp2(FileColor::Grayscale);
    let good = picture.film_of_fields(GREYSCALE, 1, &options);

    // The top field has three lines and the bottom two.
    let mut film = good.clone();
    let [top, bottom] = [0, 1].map(|first| bx(b"jp2c", &[&picture.field(first).encode()]));
    film.samples = vec![[bottom.clone(), top.clone()].concat()];
    for which in [
        Mj2Picture::Frame,
        Mj2Picture::TopField,
        Mj2Picture::BottomField,
    ] {
        assert_invalid(film.decode(which, &components()), "height");
    }

    let wide = Picture::new(7, 2, &ONE_GRID[..1], 256);
    film.samples = vec![[top.clone(), bx(b"jp2c", &[&wide.encode()])].concat()];
    assert_invalid(film.decode(Mj2Picture::Frame, &components()), "width");
    assert!(film.decode(Mj2Picture::TopField, &components()).is_ok());

    // Rows of the reference grid before the first line of a field.
    let moved = picture
        .field(1)
        .encode_with(&GeneralEncodeOptions::default(), 2);
    film.samples = vec![[top.clone(), bx(b"jp2c", &[&moved])].concat()];
    assert_unsupported(
        film.decode(Mj2Picture::Frame, &components()),
        "reference grid",
    );
    assert!(film.decode(Mj2Picture::BottomField, &components()).is_ok());

    // Two separations of one component each, on one grid.
    let sparse = Picture::new(6, 2, &[(2, 1)], 256);
    film.samples = vec![[top, bx(b"jp2c", &[&sparse.encode()])].concat()];
    assert_unsupported(film.decode(Mj2Picture::Frame, &components()), "differ");

    good.frame(|frame| {
        let tile = TileSelection {
            tile_x: 0,
            tile_y: 0,
        };
        let options = PartialDecodeOptions::default().with_tile(Some(tile));
        assert_unsupported(frame.decode_partial(Mj2Picture::Frame, &options), "tile");
        assert_eq!(
            planes(
                &frame
                    .decode_partial(Mj2Picture::TopField, &options)
                    .unwrap()
            )[0],
            picture.field(0).planes[0].2
        );
    });

    // One line cannot be two fields.
    let line = Picture::new(6, 1, &ONE_GRID[..1], 256);
    let mut film = line.film(GREYSCALE, &options);
    film.boxes = bx(b"fiel", &[&[2, 1]]);
    film.samples = vec![film.samples[0].repeat(2)];
    assert_invalid(film.decode(Mj2Picture::Frame, &components()), "one line");
}

#[test]
fn a_limit_is_for_the_whole_frame() {
    // Fields of 7 and 6 lines of 10, so 70 and 60 samples.
    let picture = Picture::new(10, 13, &ONE_GRID[..1], 256);
    let film = picture.film_of_fields(GREYSCALE, 1, &jp2(FileColor::Grayscale));
    let limited = |maximum| {
        let limits = DecodeLimits::default().with_max_output_samples(maximum);
        [DecodeMode::Components, DecodeMode::Rendered].map(|mode| {
            let options = DecodeOptions::default().with_mode(mode).with_limits(limits);
            film.decode(Mj2Picture::Frame, &options)
        })
    };
    assert!(limited(130).iter().all(Result::is_ok));
    for (maximum, requested) in [(129, 130), (70, 130), (69, 70), (1, 70)] {
        for result in limited(maximum) {
            assert_eq!(
                result.unwrap_err(),
                J2kError::LimitExceeded {
                    limit: "max_output_samples",
                    requested,
                    maximum,
                }
            );
        }
    }
    assert!(limited(0).iter().all(Result::is_err));

    let part = PartialDecodeOptions::default()
        .with_region(Some(region(0, 3, 10, 4)))
        .with_limits(DecodeLimits::default().with_max_output_samples(40));
    film.frame(|frame| {
        assert!(frame.decode_partial(Mj2Picture::Frame, &part).is_ok());
        let less = part.with_limits(DecodeLimits::default().with_max_output_samples(39));
        assert!(matches!(
            frame.decode_partial(Mj2Picture::Frame, &less),
            Err(J2kError::LimitExceeded {
                requested: 40,
                maximum: 39,
                ..
            })
        ));
    });
}

#[test]
fn a_prefix_starts_every_codestream() {
    let picture = Picture::new(12, 9, &ONE_GRID[..1], 256);
    let options = jp2(FileColor::Grayscale);
    let whole = decode(&picture.still(&options), &components()).unwrap();
    let [top, bottom] = [0, 1].map(|first| picture.field(first).encode());
    // The marker that starts a codestream, and that of the next segment, are
    // the same in every one.
    let shared = 4;
    assert_eq!(top[..shared], bottom[..shared]);
    let mut film = picture.film_of_fields(GREYSCALE, 1, &options);
    film.boxes.extend(bx(b"jp2x", &[&top[..shared]]));
    film.samples = vec![
        [
            bx(b"jp2c", &[&top[shared..]]),
            bx(b"jp2c", &[&bottom[shared..]]),
        ]
        .concat(),
    ];
    assert_eq!(
        film.decode(Mj2Picture::Frame, &components()).unwrap(),
        whole
    );
}

/// A header box may have its length in eight bytes.
#[test]
fn a_long_image_header_box_is_found() {
    let picture = Picture::new(6, 5, &ONE_GRID[..1], 256);
    let mut film = picture.film_of_fields(GREYSCALE, 1, &jp2(FileColor::Grayscale));
    // 14 bytes of fields after a header of 16.
    let header = [
        &words(&[1])[..],
        b"ihdr",
        &30u64.to_be_bytes(),
        &film.header[8..],
    ]
    .concat();
    film.header = header;
    assert_eq!(
        planes(&film.decode(Mj2Picture::Frame, &components()).unwrap())[0],
        picture.planes[0].2
    );
}

#[test]
fn a_depth_that_contradicts_the_header_is_an_error() {
    with_each_presentation(|name, depth, picture, options| {
        for other in [COLOUR, ALPHA, GREYSCALE, 0, 0xffff] {
            let film = picture.film(other, options);
            let result = film.decode(Mj2Picture::Frame, &components());
            if other == depth {
                assert!(result.is_ok(), "{name}");
            } else {
                assert_invalid(result, "depth");
            }
        }
    });

    // Three channels of which the last multiplied the others, and a colour
    // space that is not known here.
    let picture = Picture::new(4, 4, &ONE_GRID[..2], 256);
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::new(
            1,
            FileChannelKind::PremultipliedOpacity,
            FileChannelAssociation::Image,
        ),
    ];
    let options = jp2(FileColor::Grayscale).with_channels(&channels);
    assert!(
        picture
            .film(ALPHA, &options)
            .decode(Mj2Picture::Frame, &components())
            .is_ok()
    );
    let result = picture
        .film(GREYSCALE, &options)
        .decode(Mj2Picture::Frame, &components());
    assert_invalid(result, "depth");

    let picture = Picture::new(4, 4, &ONE_GRID[..3], 256);
    let mut film = picture.film(COLOUR, &jp2(FileColor::Srgb));
    let end = film.header.len();
    assert_eq!(film.header[end - 4..], [0, 0, 0, 16]);
    film.header[end - 1] = 12;
    for (depth, agrees) in [(COLOUR, true), (GREYSCALE, true), (ALPHA, false)] {
        film.depth = depth;
        let result = film.decode(Mj2Picture::Frame, &components());
        assert_eq!(result.is_ok(), agrees, "{result:?}");
    }
}

#[test]
fn a_profile_says_whether_its_colours_are_grey() {
    // Only the colour space of the profile, at byte 16, is of interest here.
    for (space, count, color, right, wrong) in [
        (b"GRAY", 1, FileColor::Grayscale, GREYSCALE, COLOUR),
        (b"RGB ", 3, FileColor::Srgb, COLOUR, GREYSCALE),
    ] {
        let mut profile = vec![0; 132];
        profile[16..20].copy_from_slice(space);
        let picture = Picture::new(4, 4, &ONE_GRID[..count], 256);
        let mut film = picture.film(right, &jp2(color));
        let ihdr = bx(b"ihdr", &[contents(&film.header, b"ihdr")]);
        film.header = [ihdr, bx(b"colr", &[&[2, 0, 0], &profile])].concat();
        assert!(film.decode(Mj2Picture::Frame, &components()).is_ok());
        film.depth = wrong;
        assert_invalid(film.decode(Mj2Picture::Frame, &components()), "depth");
    }
}

/// 300 pixels per inch are 11 811.02 per metre, which a header can state as
/// 11 811, and 1181.1 as 11 811 / 10.
#[test]
fn a_resolution_that_contradicts_the_header_is_an_error() {
    let grid = GridResolution::new;
    let film = |separations: &[(u8, u8)], resolution, resolutions| {
        let picture = Picture::new(8, 8, separations, 256);
        let options = jp2(FileColor::Sycc).with_resolution(resolution);
        let mut film = picture.film(COLOUR, &options);
        film.resolutions = resolutions;
        film.decode(Mj2Picture::Frame, &components())
    };
    let whole = &ONE_GRID[..3];
    let at_300 = grid((11_811, 1, 0), (11_811, 1, 0));
    let at_30_across = grid((11_811, 1, 0), (11_811, 10, 0));
    let at_72 = grid((7200, 254, 2), (7200, 254, 2));
    let huge = grid((1, 1, 127), (1, 1, 127));
    let tiny = grid((1, 1, -128), (1, 1, -128));
    let captured = |capture| ResolutionInfo::new(Some(capture), None);
    let dpi = |across: u32, down: u32| [across << 16, down << 16];

    for (resolution, resolutions, agrees) in [
        (captured(at_300), dpi(300, 300), true),
        (ResolutionInfo::new(None, Some(at_300)), dpi(300, 300), true),
        (captured(at_300), dpi(301, 300), false),
        (captured(at_300), dpi(300, 299), false),
        (captured(at_30_across), dpi(30, 300), true),
        (captured(at_30_across), dpi(300, 30), false),
        // Either of the two will do, but not one axis of each.
        (
            ResolutionInfo::new(Some(at_300), Some(at_72)),
            dpi(72, 72),
            true,
        ),
        (
            ResolutionInfo::new(Some(at_300), Some(at_72)),
            dpi(300, 300),
            true,
        ),
        (
            ResolutionInfo::new(Some(at_300), Some(at_72)),
            dpi(300, 72),
            false,
        ),
        // What the entry cannot hold is not compared, and less than its least
        // step is nothing.
        (captured(huge), dpi(72, 72), true),
        (captured(tiny), [0, 1], true),
        (captured(tiny), [2, 1], false),
    ] {
        let result = film(whole, resolution, resolutions);
        if agrees {
            assert!(result.is_ok(), "{resolution:?} {resolutions:?}: {result:?}");
        } else {
            assert_invalid(result, "resolution");
        }
    }
    // The first component has every point of the grid.
    assert!(film(&HALF_CHROMA, captured(at_300), dpi(300, 300)).is_ok());
    // Here no component has more than every second across.
    let sparse = [(2, 1); 3];
    assert!(film(&sparse, captured(at_300), dpi(150, 300)).is_ok());
    assert_invalid(film(&sparse, captured(at_300), dpi(300, 300)), "resolution");
}

#[test]
fn what_a_player_does_changes_no_picture() {
    let picture = Picture::new(10, 6, &ONE_GRID[..1], 256);
    let options = jp2(FileColor::Grayscale);
    let mut film = picture.film(GREYSCALE, &options);
    let expected = film
        .decode(Mj2Picture::Frame, &DecodeOptions::default())
        .unwrap();
    film.disabled = true;
    film.boxes = [
        bx(b"pasp", &[&words(&[10, 11])]),
        bx(b"clap", &[&words(&[4, 1, 2, 1, 0, 1, 0, 1])]),
    ]
    .concat();
    let found = film
        .decode(Mj2Picture::Frame, &DecodeOptions::default())
        .unwrap();
    assert_eq!(found, expected);

    let file = film.build();
    let movie = Mj2Movie::read(&file).unwrap();
    assert!(!movie.tracks[0].enabled);
    let Mj2Media::Video { descriptions, .. } = &movie.tracks[0].media else {
        panic!("not a video track");
    };
    let Mj2VideoDescription::MotionJpeg2000(description) = &descriptions[0] else {
        panic!("not Motion JPEG 2000");
    };
    assert_eq!((description.width, description.height), (10, 6));
    assert_eq!(description.jp2_header, film.header);
    let shape = description.pixel_aspect_ratio.unwrap();
    assert_eq!((shape.horizontal_spacing, shape.vertical_spacing), (10, 11));
    assert!(description.clean_aperture.is_some());
}

#[test]
fn a_time_leads_to_a_frame_and_to_sound() {
    let pictures = [0, 1, 2].map(|seed| {
        let mut picture = Picture::new(4, 4, &ONE_GRID[..1], 256);
        picture.planes[0].2[0] = seed;
        picture
    });
    let mut film = pictures[0].film(GREYSCALE, &jp2(FileColor::Grayscale));
    film.samples = pictures
        .iter()
        .map(|picture| bx(b"jp2c", &[&picture.encode()]))
        .collect();
    // Nothing for a tenth of a second, and then the media from its start.
    film.edits = vec![[60, u32::MAX, 0x1_0000], [600, 0, 0x1_0000]];
    let file = film.build();
    let movie = Mj2Movie::read(&file).unwrap();
    assert_eq!((movie.timescale, movie.tracks.len()), (600, 2));
    assert_eq!(movie.compatible_brands, [*b"mjp2"]);
    let track = movie.track(1).unwrap();
    assert_eq!(track.sample_count(), Some(3));
    assert_eq!(track.sample_duration(), Some(3003));
    assert_eq!(track.sample_at(59, 600).unwrap(), None);
    // A quarter of a second is 0.15 into the media, which is 4500 of its units
    // and past the end.
    assert_eq!(track.sample_at(1, 4).unwrap(), None);
    // 0.14 of a second is 0.04 into it, 1200 units, and frames last 1001.
    let shown = track.sample_at(14, 100).unwrap().unwrap();
    assert_eq!(
        (shown.edit, shown.media_time, shown.sample.index),
        (Some(1), 1200, 1)
    );
    assert!(matches!(
        track.sample_at(0, 0),
        Err(J2kError::InvalidParameter {
            parameter: "timescale",
            ..
        })
    ));

    let frame = track.frame(shown.sample.index).unwrap().unwrap();
    assert_eq!(frame.sample, shown.sample);
    let image = frame.decode(Mj2Picture::Frame, &components()).unwrap();
    assert_eq!(planes(&image)[0], pictures[1].planes[0].2);
    let frames: Vec<_> = track.frames_from(1).unwrap().map(Result::unwrap).collect();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1].sample.index, 2);
    assert!(track.frame(3).unwrap().is_none());

    let sound = movie.track(2).unwrap();
    let Mj2Media::Audio { descriptions, .. } = &sound.media else {
        panic!("not an audio track");
    };
    let [Mj2AudioDescription::TwosComplement(pcm)] = descriptions[..] else {
        panic!("not two's complement");
    };
    assert_eq!((pcm.channels, pcm.bits_per_sample), (1, 16));
    assert_eq!(
        (pcm.sample_rate, pcm.sampling_rate),
        (48_000 << 16, Some(96_000))
    );
    let bytes: Vec<_> = sound
        .samples_from(0)
        .unwrap()
        .map(|sample| sample.data)
        .collect();
    assert_eq!(bytes, AUDIO.as_chunks::<2>().0);
    assert_eq!(sound.sample(3).unwrap().unwrap().data, [0x80, 0]);
    // Two units of the sound after its edit starts.
    let shown = sound.sample_at(9602, 96_000).unwrap().unwrap();
    assert_eq!(shown.sample.data, [0x7f, 0xff]);
    assert_unsupported(sound.frame(0), "");
}

/// A codestream that is cut short or changed fails or decodes, as the JP2 file
/// of it does, and never otherwise.
#[test]
fn damaged_pictures_fail_as_a_jp2_file_does() {
    let picture = Picture::new(6, 6, &ONE_GRID[..1], 256);
    let options = jp2(FileColor::Grayscale);
    let film = picture.film(GREYSCALE, &options);
    let codestream = film.samples[0][8..].to_vec();
    let still = |codestream: &[u8]| {
        let start = [
            bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0a]]),
            bx(b"ftyp", &[b"jp2 ", &[0; 4], b"jp2 "]),
            bx(b"jp2h", &[&film.header]),
        ];
        [&start.concat()[..], &bx(b"jp2c", &[codestream])].concat()
    };
    let check = |codestream: &[u8]| {
        let mut film = film.clone();
        film.samples = vec![bx(b"jp2c", &[codestream])];
        let found = film.decode(Mj2Picture::Frame, &components());
        let expected = decode(&still(codestream), &components());
        match (&found, &expected) {
            (Ok(found), Ok(expected)) => assert_eq!(found, expected),
            (Err(J2kError::InvalidInput { offset, .. }), Err(_)) => assert_eq!(*offset, None),
            (Err(_), Err(_)) => {}
            _ => panic!("{found:?} is not {expected:?}"),
        }
        found.is_ok()
    };
    assert!(check(&codestream));
    for end in 0..codestream.len() - 2 {
        assert!(!check(&codestream[..end]), "{end}");
    }
    for index in 0..codestream.len() {
        for value in [0, 1, 0x7f, 0xff] {
            let mut damaged = codestream.clone();
            damaged[index] = value;
            check(&damaged);
        }
    }

    // The same of fields, for which there is no other file.
    let film = picture.film_of_fields(GREYSCALE, 6, &options);
    for index in 0..film.samples[0].len() {
        for value in [0, 1, 0xff] {
            let mut film = film.clone();
            film.samples[0][index] = value;
            let file = film.build();
            let movie = Mj2Movie::read(&file).unwrap();
            if let Ok(Some(frame)) = movie.tracks[0].frame(0) {
                let _ = frame.decode(Mj2Picture::Frame, &DecodeOptions::default());
            }
        }
    }
}

/// A JP2 Header box is of Part 1, and a codestream that uses an extension of
/// Part 2 is refused behind it. So is each picture that has one, by the same
/// error, though the codestream alone decodes.
#[test]
fn a_picture_that_uses_part_2_is_refused_as_a_jp2_file_is() {
    use codestream::general_part1_fixture::{SyntheticSpec, encode, synthetic_component};
    use codestream::part2_fixture::{
        NonLinearity, Offsets, dco, nlt, with_dc_offsets, with_point_transforms,
    };
    let picture = Picture::new(21, 13, &ONE_GRID[..1], 256);
    let options = jp2(FileColor::Grayscale);
    for high_throughput in [false, true] {
        let field = |height| {
            let mut spec = SyntheticSpec::new(21, height);
            spec.code_block_style = if high_throughput { 0x40 } else { 0 };
            encode(&spec, &[synthetic_component(8, false, 21, height, 5)])
        };
        type Extend = fn(&[u8]) -> Vec<u8>;
        let extensions: [Extend; 2] = [
            |plain| with_dc_offsets(plain, &[dco(Offsets::I16(&[3]))], &[]),
            |plain| {
                with_point_transforms(
                    plain,
                    &[nlt(None, (8, false), NonLinearity::SignMagnitude)],
                    &[],
                )
            },
        ];
        for extend in extensions {
            let [whole, top, bottom] = [13, 7, 6].map(field);
            let extended = extend(&whole);
            decode(&extended, &DecodeOptions::default()).unwrap();
            let boxed = |codestream: &[u8]| bx(b"jp2c", &[codestream]);

            let plain = picture.film(GREYSCALE, &options);
            let film = Film {
                samples: vec![boxed(&extended)],
                ..plain.clone()
            };
            let still = [
                bx(b"jP  ", &[&[0x0d, 0x0a, 0x87, 0x0a]]),
                bx(b"ftyp", &[b"jp2 ", &[0; 4], b"jp2 "]),
                bx(b"jp2h", &[&film.header]),
                boxed(&extended),
            ]
            .concat();
            for options in [DecodeOptions::default(), components()] {
                let refused = |result: Result<Image>| match result {
                    Err(J2kError::Unsupported { feature, detail }) => (feature, detail),
                    other => panic!("not refused: {other:?}"),
                };
                let expected = refused(decode(&still, &options));
                assert!(expected.1.contains("15444-2"), "{}", expected.1);
                let found = film.decode(Mj2Picture::Frame, &options);
                assert_eq!(refused(found), expected);

                // One of two fields that has it is refused, and the other not.
                let film = Film {
                    boxes: bx(b"fiel", &[&[2, 1]]),
                    samples: vec![[boxed(&top), boxed(&extend(&bottom))].concat()],
                    ..plain.clone()
                };
                film.decode(Mj2Picture::TopField, &options).unwrap();
                for picture in [Mj2Picture::BottomField, Mj2Picture::Frame] {
                    assert_eq!(refused(film.decode(picture, &options)), expected);
                }
            }

            let mut file = Vec::new();
            let mut writer = Mj2Writer::new(&mut file, &Mj2WriteOptions::new(600)).unwrap();
            let video = Mj2VideoOptions::new(600, FileColor::Grayscale);
            let track = writer.add_video_track(&video).unwrap();
            let written = writer.write_frame(&mut file, track, &[&extended], 25);
            assert!(matches!(written, Err(J2kError::Unsupported { .. })));
        }
    }
}

#[test]
fn a_file_that_is_not_a_film_is_an_error() {
    assert!(matches!(
        Mj2Movie::read(&[]),
        Err(J2kError::TruncatedInput { .. } | J2kError::InvalidInput { .. })
    ));
    let picture = Picture::new(4, 4, &ONE_GRID[..1], 256);
    let still = picture.still(&jp2(FileColor::Grayscale));
    assert!(Mj2Movie::read(&still).is_err());
    let file = picture.film(GREYSCALE, &jp2(FileColor::Grayscale)).build();
    for end in 0..file.len() {
        assert!(Mj2Movie::read(&file[..end]).is_err(), "{end}");
    }
}
