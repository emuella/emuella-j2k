//! Frames of two fields in every coding that a still picture has, and with more
//! than 8 bits. The writer divides the frame and makes the file. Here each field
//! is taken from the samples by hand and coded as a JP2 file, and the lines of
//! those two pictures in turn are the expected frame.

use super::tests::{components, jp2, planes};
use super::*;

const WIDTH: usize = 45;
const ORDERS: [(Mj2FieldOrder, [usize; 2]); 2] = [
    (Mj2FieldOrder::TopFirst, [0, 1]),
    (Mj2FieldOrder::BottomFirst, [1, 0]),
];

/// Components on one grid, of the same precision.
struct Scene {
    bits: u8,
    planes: Vec<Vec<i32>>,
}

impl Scene {
    /// Slopes with some noise on them and noise alone beside them, over the whole
    /// range of `bits`, or the numbers below `modulus` for a palette.
    fn new(count: i32, height: usize, bits: u8, modulus: i32) -> Self {
        let range = 1 << bits;
        let mut state = 0x2f6e_u32;
        let mut plane = |component: i32| {
            (0..(WIDTH * height) as i32)
                .map(|index| {
                    let (x, y) = (index % WIDTH as i32, index / WIDTH as i32);
                    state = state.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
                    let noise = (state >> 15) as i32 % if x < 30 { range >> 4 } else { range };
                    let slope = (x * 3 + y * (5 + component) + component * 40) * range / 512;
                    (slope + noise) % range % modulus
                })
                .collect()
        };
        Self {
            bits,
            planes: (0..count).map(&mut plane).collect(),
        }
    }

    fn height(&self) -> usize {
        self.planes[0].len() / WIDTH
    }

    fn field(&self, first: usize) -> Self {
        let lines = |plane: &Vec<i32>| {
            let (lines, _) = plane.as_chunks::<WIDTH>();
            let lines = lines.iter().skip(first).step_by(2);
            lines.flatten().copied().collect()
        };
        Self {
            planes: self.planes.iter().map(lines).collect(),
            ..*self
        }
    }

    fn native(&self) -> Vec<Vec<u8>> {
        let bytes = usize::from(self.bits.div_ceil(8));
        let native = |plane: &Vec<i32>| {
            let words = plane.iter().map(|sample| sample.to_le_bytes());
            words.flat_map(|word| word[..bytes].to_vec()).collect()
        };
        self.planes.iter().map(native).collect()
    }

    /// Hands the scene to an encoder, with a step where there is one.
    fn image<T>(
        &self,
        step: Option<GeneralEncodeStep>,
        encode: impl FnOnce(&GeneralEncodeImage<'_>) -> Result<T>,
    ) -> T {
        let native = self.native();
        let stride = WIDTH * usize::from(self.bits.div_ceil(8));
        let components: Vec<_> = native
            .iter()
            .map(|plane| {
                let component = GeneralEncodeComponent::new(self.bits, false, plane, stride);
                match step {
                    Some(step) => {
                        component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
                    }
                    None => component,
                }
            })
            .collect();
        let image = GeneralEncodeImage::new(WIDTH as u32, self.height() as u32, &components);
        encode(&image).unwrap()
    }
}

/// The lines of two fields in turn.
fn in_turn(top: &Image, bottom: &Image) -> Vec<Vec<u8>> {
    let lines = |plane: &Vec<u8>, image: &Image| {
        let bytes = plane.len() / image.info.height as usize;
        plane.chunks_exact(bytes).map(<[u8]>::to_vec).collect()
    };
    planes(top)
        .iter()
        .zip(planes(bottom))
        .map(|(above, below)| {
            let (above, below): (Vec<_>, Vec<_>) = (lines(above, top), lines(below, bottom));
            let mut frame = Vec::new();
            for (index, line) in above.iter().enumerate() {
                frame.extend_from_slice(line);
                frame.extend_from_slice(below.get(index).map_or(&[], Vec::as_slice));
            }
            frame
        })
        .collect()
}

/// Writes `scene` as a frame of two fields in each order, and compares what is
/// decoded with its fields as JP2 files.
fn check(
    name: &str,
    scene: &Scene,
    coding: &GeneralEncodeOptions,
    step: Option<GeneralEncodeStep>,
    presentation: &FileWriteOptions<'_>,
) {
    let codestreams = [0, 1].map(|first| {
        let field = scene.field(first);
        field.image(step, |image| encode_general(image, coding))
    });
    // A still picture with high-throughput blocks is in a JPH file, whose
    // header is the same.
    let mut still = *presentation;
    if !matches!(coding.block_coder, GeneralEncodeBlockCoder::Classic) {
        still.format = FileFormat::Jph;
    }
    let stills = [0, 1].map(|first| wrap_codestream(&codestreams[first], &still).unwrap());
    let decode_both =
        |options: &DecodeOptions| [0, 1].map(|field| decode(&stills[field], options).expect(name));

    for (order, stored) in ORDERS {
        let mut options = Mj2VideoOptions::new(90_000, presentation.color)
            .with_channels(presentation.channels)
            .with_fields(Mj2FieldCoding::TwoFields(order));
        if let Some(palette) = presentation.palette {
            options = options.with_palette(palette);
        }
        let mut file = Vec::new();
        let mut writer = Mj2Writer::new(&mut file, &Mj2WriteOptions::new(900)).unwrap();
        let track = writer.add_video_track(&options).unwrap();
        scene.image(step, |image| {
            writer.encode_frame(
                &mut file,
                track,
                image,
                coding,
                &GeneralEncodeMarkers::default(),
                &GeneralEncodeControl::default(),
                1700,
            )
        });
        writer.finish(&mut file).unwrap();

        let movie = Mj2Movie::read(&file).unwrap();
        let frame = movie.tracks[0].frame(0).unwrap().unwrap();
        for (stored, found) in stored.into_iter().zip([Some(frame.first), frame.second]) {
            let found = found.unwrap();
            let found = [found.prefix, found.body].concat();
            assert_eq!(found, codestreams[stored], "{name} {order:?}");
        }

        for options in [components(), DecodeOptions::default()] {
            let [top, bottom] = decode_both(&options);
            let found = frame.decode(Mj2Picture::Frame, &options).expect(name);
            assert_eq!(planes(&found), in_turn(&top, &bottom), "{name} {order:?}");
            assert_eq!(found.info.height as usize, scene.height(), "{name}");
            for (picture, still) in [
                (Mj2Picture::TopField, &top),
                (Mj2Picture::BottomField, &bottom),
            ] {
                let field = frame.decode(picture, &options).expect(name);
                assert_eq!(&field, still, "{name} {order:?} {picture:?}");
            }
        }
        compare(name, scene, &frame, step.is_some());
    }
}

/// Compares a decoded frame with the samples that were coded, which only
/// quantisation changes.
fn compare(name: &str, scene: &Scene, frame: &Mj2Frame<'_, '_>, quantised: bool) {
    let found = frame.decode(Mj2Picture::Frame, &components()).unwrap();
    if !quantised {
        assert_eq!(planes(&found), scene.native(), "{name}");
        return;
    }
    assert!(planes(&found) != scene.native(), "{name}");
    let bytes = usize::from(scene.bits.div_ceil(8));
    for (plane, samples) in planes(&found).iter().zip(&scene.planes) {
        for (found, sample) in plane.chunks_exact(bytes).zip(samples) {
            let mut word = [0; 4];
            word[..bytes].copy_from_slice(found);
            let found = i32::from_le_bytes(word);
            assert!((found - sample).abs() <= 4, "{name}: {found} for {sample}");
        }
    }
}

const CODERS: [(&str, GeneralEncodeBlockCoder); 5] = [
    ("classic", GeneralEncodeBlockCoder::Classic),
    (
        "HT cleanup",
        GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    ),
    (
        "HT refinement",
        GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
    ),
    (
        "mixed cleanup",
        GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
    ),
    (
        "mixed refinement",
        GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement),
    ),
];

/// Small blocks, whose arithmetic-coded ones take styles that make them larger,
/// so that neither kind is the shorter everywhere.
fn coding(coder: GeneralEncodeBlockCoder) -> GeneralEncodeOptions {
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(3, 3)
        .with_block_coder(coder);
    if matches!(coder, GeneralEncodeBlockCoder::HighThroughput(_)) {
        return options;
    }
    options.with_code_block_style(
        GeneralEncodeCodeBlockStyle::RESET_CONTEXTS
            .with(GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS),
    )
}

/// Steps from about a quarter of a unit, in the lowest sub-band, to one.
fn step_for(bits: u8) -> GeneralEncodeStep {
    GeneralEncodeStep::new(bits + 2, 300).unwrap()
}

#[test]
fn fields_in_each_coding_and_depth_make_the_frame() {
    for (bits, count, color) in [
        (8, 3, FileColor::Srgb),
        (10, 1, FileColor::Grayscale),
        (12, 3, FileColor::Srgb),
        (16, 1, FileColor::Grayscale),
    ] {
        let scene = Scene::new(count, 27, bits, i32::MAX);
        let mut top_fields = Vec::new();
        for (coder_name, coder) in CODERS {
            let coding = coding(coder).with_component_transform(count == 3);
            for step in [None, Some(step_for(bits))] {
                let name = format!("{coder_name}, {bits} bits, {step:?}");
                check(&name, &scene, &coding, step, &jp2(color));
            }
            let top = scene.field(0);
            top_fields.push(top.image(None, |image| encode_general(image, &coding)));
        }
        for (index, codestream) in top_fields.iter().enumerate() {
            assert!(
                !top_fields[..index].contains(codestream),
                "{} is not a coding of its own at {bits} bits",
                CODERS[index].0
            );
        }
        if bits == 8 {
            // A CAP segment takes 10 bytes. So mixed coding would be 10 more
            // than classic coding if it had classic blocks alone, and as long
            // as that of HT blocks if it had those alone.
            let [classic, ht, _, mixed, _] = [0, 1, 2, 3, 4].map(|coder| top_fields[coder].len());
            assert!(mixed < classic + 10 && mixed < ht);
        }
    }
}

/// Opacity that is coded with the colour, and a palette that has the opacity
/// among its columns.
#[test]
fn fields_with_opacity_and_a_deep_palette_make_the_frame() {
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 3),
        FileChannelDefinition::opacity(3),
    ];
    let deep = SampleFormat::with_byte_order(12, false, Some(SampleEndian::Little)).unwrap();
    let columns = [deep; 4];
    let values: Vec<i64> = (0..5 * 4).map(|index| 4095 - 201 * index).collect();
    let mapping = [0, 1, 2, 3].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    for (coder_name, coder) in CODERS {
        for (bits, step) in [(8, None), (10, None), (10, Some(step_for(10)))] {
            let scene = Scene::new(4, 14, bits, i32::MAX);
            let options = jp2(FileColor::Srgb).with_channels(&channels);
            let name = format!("{coder_name}, opacity, {bits} bits, {step:?}");
            check(&name, &scene, &coding(coder), step, &options);
        }
        let scene = Scene::new(1, 14, 8, 5);
        let options = jp2(FileColor::Srgb)
            .with_palette(FilePalette::new(&columns, &values, &mapping))
            .with_channels(&channels);
        let name = format!("{coder_name}, palette");
        check(&name, &scene, &coding(coder), None, &options);
    }
}

/// A clean aperture is for whoever shows the picture. One that is larger than
/// the frame, or lies partly outside it, has no rule against it in Part 12, so
/// it is written and read as it is and the frame does not change.
#[test]
fn a_clean_aperture_larger_than_the_frame_changes_no_picture() {
    let scene = Scene::new(1, 14, 8, i32::MAX);
    let film = |aperture: Option<Mj2CleanAperture>| {
        let mut options = Mj2VideoOptions::new(90_000, FileColor::Grayscale);
        if let Some(aperture) = aperture {
            options = options.with_clean_aperture(aperture);
        }
        let mut file = Vec::new();
        let mut writer = Mj2Writer::new(&mut file, &Mj2WriteOptions::new(900)).unwrap();
        let track = writer.add_video_track(&options).unwrap();
        let codestream = scene.image(None, |image| {
            encode_general(image, &coding(GeneralEncodeBlockCoder::Classic))
        });
        writer
            .write_frame(&mut file, track, &[&codestream], 1700)
            .unwrap();
        writer.finish(&mut file).unwrap();
        file
    };
    let read = |file: &[u8]| {
        let movie = Mj2Movie::read(file).unwrap();
        let Mj2Media::Video { descriptions, .. } = &movie.tracks[0].media else {
            panic!("not video");
        };
        let Mj2VideoDescription::MotionJpeg2000(description) = &descriptions[0] else {
            panic!("not Motion JPEG 2000");
        };
        let aperture = description.clean_aperture;
        let frame = movie.tracks[0].frame(0).unwrap().unwrap();
        let options = DecodeOptions::default();
        (aperture, frame.decode(Mj2Picture::Frame, &options).unwrap())
    };

    let (none, plain) = read(&film(None));
    assert_eq!(none, None);
    assert_eq!(planes(&plain), scene.native());
    let most = i32::MAX as u32;
    for aperture in [
        // Wider and higher than the frame of 45 by 14.
        Mj2CleanAperture::new([[91, 2], [29, 2]], [(0, 1), (0, 1)]),
        // As large as the frame, and far to the left and below.
        Mj2CleanAperture::new([[45, 1], [14, 1]], [(-400, 3), (77, 1)]),
        Mj2CleanAperture::new([[most, 1], [most, 1]], [(i32::MIN, 1), (i32::MAX, most)]),
    ] {
        assert_eq!(read(&film(Some(aperture))), (Some(aperture), plain.clone()));
    }
}
