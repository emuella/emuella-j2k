#![no_main]

use emuella_j2k_core::{
    DecodeMode, DecodeOptions, FileChannelDefinition, FileChannelSource, FileColor, FilePalette,
    GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeQuantization,
    GeneralEncodeStep, J2kError, Mj2AudioDescription, Mj2AudioEncoding, Mj2AudioOptions,
    Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder, Mj2Media, Mj2Movie,
    Mj2Picture, Mj2VideoDescription, Mj2VideoOptions, Mj2WriteOptions, Mj2Writer, SampleFormat,
    decode, encode_general,
};
use libfuzzer_sys::fuzz_target;

#[path = "support/mj2.rs"]
mod mj2;

/// The bytes that choose the file, and zeros after them.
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

    /// A number that is as often small as large, and not zero.
    fn number(&mut self) -> u32 {
        let word = u32::from_be_bytes([(); 4].map(|()| self.byte()));
        (word >> self.below(32)).max(1)
    }

    /// Any number at all, of any size.
    fn fraction(&mut self) -> [u32; 2] {
        [(); 2]
            .map(|()| self.number() & i32::MAX as u32)
            .map(|part| part.max(1))
    }

    fn coding(&mut self, colours: bool) -> GeneralEncodeOptions {
        let passes = [
            GeneralEncodeHtPasses::Cleanup,
            GeneralEncodeHtPasses::Refinement,
        ][usize::from(self.below(2))];
        GeneralEncodeOptions::default()
            .with_decomposition_levels(self.below(4))
            .with_code_block_exponents(2 + self.below(4), 2 + self.below(4))
            .with_component_transform(colours && self.one_in(3))
            .with_block_coder(match self.below(3) {
                0 => GeneralEncodeBlockCoder::Classic,
                1 => GeneralEncodeBlockCoder::HighThroughput(passes),
                _ => GeneralEncodeBlockCoder::Mixed(passes),
            })
    }
}

/// A track's choices, which its options borrow, and what was written to it.
struct Track<'a> {
    kind: Kind,
    /// The duration of every sample.
    durations: Vec<u32>,
    edits: Vec<Mj2Edit>,
    /// The frames, or the audio in one piece.
    frames: Vec<Frame>,
    audio: Vec<u8>,
    options: Option<Mj2VideoOptions<'a>>,
}

#[derive(Clone, Copy)]
enum Kind {
    Video(Video),
    Audio(Mj2AudioOptions),
}

#[derive(Clone, Copy)]
struct Video {
    presentation: Presentation,
    fields: Mj2FieldCoding,
    width: u32,
    height: u32,
    bits: u8,
}

#[derive(Clone, Copy, PartialEq)]
enum Presentation {
    Grey,
    Colour,
    Luma,
    HalfAcross,
    HalfBoth,
    Opacity,
    Palette,
}

impl Presentation {
    /// How far apart the samples of each component are, across and down.
    fn separations(self) -> &'static [(u8, u8)] {
        match self {
            Self::Grey | Self::Palette => &[(1, 1)],
            Self::Colour | Self::Luma => &[(1, 1); 3],
            Self::HalfAcross => &[(1, 1), (2, 1), (2, 1)],
            Self::HalfBoth => &[(1, 1), (2, 2), (2, 2)],
            Self::Opacity => &[(1, 1); 4],
        }
    }
}

struct Frame {
    /// Each component's samples, native and whole.
    planes: Vec<Vec<u8>>,
    /// The codestreams of the frame or its fields, encoded apart from it.
    codestreams: Vec<Vec<u8>>,
    lossless: bool,
}

const PALETTE_ENTRIES: usize = 4;
/// Entries of four columns, one of them for opacity, in 10 bits.
const PALETTE: [i64; 4 * PALETTE_ENTRIES] = [
    1, 1000, 512, 0, 7, 93, 1023, 1023, 401, 402, 403, 700, 0, 0, 0, 5,
];
const FROM_PALETTE: [FileChannelSource; 4] = {
    const fn column(column: u8) -> FileChannelSource {
        FileChannelSource::Palette {
            component: 0,
            column,
        }
    }
    [column(0), column(1), column(2), column(3)]
};
const WITH_OPACITY: [FileChannelDefinition; 4] = [
    FileChannelDefinition::color(0, 1),
    FileChannelDefinition::color(1, 2),
    FileChannelDefinition::color(2, 3),
    FileChannelDefinition::opacity(3),
];

/// The samples that a frame has on the lines `first`, `first + step` and so on
/// of each component.
fn lines(video: &Video, planes: &[Vec<u8>], first: usize, step: usize) -> Vec<Vec<u8>> {
    planes
        .iter()
        .zip(video.presentation.separations())
        .map(|(plane, (across, _))| {
            let line = stride(video, *across);
            let lines = plane.chunks_exact(line).skip(first).step_by(step);
            lines.flatten().copied().collect()
        })
        .collect()
}

fn stride(video: &Video, across: u8) -> usize {
    (video.width.div_ceil(across.into()) * u32::from(video.bits.div_ceil(8))) as usize
}

/// Hands a frame or a field to an encoder.
fn encode<T>(
    video: &Video,
    planes: &[Vec<u8>],
    height: u32,
    step: Option<GeneralEncodeStep>,
    encode: impl FnOnce(&GeneralEncodeImage<'_>) -> Result<T, J2kError>,
) -> Result<T, J2kError> {
    let components: Vec<_> = planes
        .iter()
        .zip(video.presentation.separations())
        .map(|(plane, (across, down))| {
            let component =
                GeneralEncodeComponent::new(video.bits, false, plane, stride(video, *across))
                    .with_separation(*across, *down);
            match step {
                Some(step) => {
                    component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step))
                }
                None => component,
            }
        })
        .collect();
    encode(&GeneralEncodeImage::new(video.width, height, &components))
}

impl Track<'_> {
    /// Adds one frame, whole or as fields that are divided here, by one of the
    /// two ways that the writer has.
    fn add_frame(
        &mut self,
        video: &Video,
        choices: &mut Choices<'_>,
        writer: &mut Mj2Writer<'_>,
        file: &mut Vec<u8>,
        number: u32,
    ) {
        let highest = if video.presentation == Presentation::Palette {
            PALETTE_ENTRIES as u32 - 1
        } else {
            (1 << video.bits) - 1
        };
        let mut state = choices.number();
        let planes: Vec<Vec<u8>> = video
            .presentation
            .separations()
            .iter()
            .map(|(across, down)| {
                let bytes = usize::from(video.bits.div_ceil(8));
                let count =
                    video.width.div_ceil((*across).into()) * video.height.div_ceil((*down).into());
                let mut plane = Vec::new();
                for _ in 0..count {
                    state = state.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
                    let sample = (state >> 16) % (highest + 1);
                    plane.extend_from_slice(&sample.to_le_bytes()[..bytes]);
                }
                plane
            })
            .collect();
        let coding = choices.coding(matches!(
            video.presentation,
            Presentation::Colour | Presentation::Opacity
        ));
        // A palette's entries have no neighbours that would do as well.
        let step = (video.presentation != Presentation::Palette && choices.one_in(3))
            .then(|| GeneralEncodeStep::new(video.bits + choices.below(4), 77))
            .and_then(Result::ok);
        let duration = if choices.one_in(4) {
            choices.number()
        } else {
            self.durations.last().copied().unwrap_or(1001)
        };

        // The fields in the order in which they are stored.
        let half = video.height / 2;
        let parts = match video.fields {
            Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst) => {
                vec![(1, 2, half), (0, 2, video.height - half)]
            }
            Mj2FieldCoding::TwoFields(_) => vec![(0, 2, video.height - half), (1, 2, half)],
            _ => vec![(0, 1, video.height)],
        };
        let codestreams: Result<Vec<_>, _> = parts
            .iter()
            .map(|(first, step_by, height)| {
                let part = lines(video, &planes, *first, *step_by);
                encode(video, &part, *height, step, |image| {
                    encode_general(image, &coding)
                })
            })
            .collect();
        let before = file.len();
        let known = video.fields != Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown);
        let result = if known && choices.one_in(2) {
            encode(video, &planes, video.height, step, |image| {
                writer.encode_frame(
                    file,
                    number,
                    image,
                    &coding,
                    &GeneralEncodeMarkers::default(),
                    &GeneralEncodeControl::default(),
                    duration,
                )
            })
        } else {
            match &codestreams {
                Ok(codestreams) => {
                    let codestreams: Vec<_> = codestreams.iter().map(Vec::as_slice).collect();
                    writer.write_frame(file, number, &codestreams, duration)
                }
                Err(_) => return,
            }
        };
        if let Err(error) = result {
            // The step may not suit the sub-bands, fields need a line each, and
            // chroma in half of the lines not every height.
            let chroma = video.presentation == Presentation::HalfBoth;
            assert!(
                codestreams.is_err() || parts.len() == 2 && (half == 0 || chroma),
                "a sound frame is refused: {error}"
            );
            assert_eq!(file.len(), before);
            return;
        }
        self.durations.push(duration);
        self.frames.push(Frame {
            planes,
            codestreams: codestreams.expect("what the writer encodes"),
            lossless: step.is_none(),
        });
    }

    fn add_audio(
        &mut self,
        options: &Mj2AudioOptions,
        choices: &mut Choices<'_>,
        writer: &mut Mj2Writer<'_>,
        file: &mut Vec<u8>,
        number: u32,
    ) {
        let count = 1 + usize::from(choices.below(20));
        let bytes = usize::from(options.channels * (options.bits_per_sample / 8));
        let samples: Vec<_> = (0..count * bytes).map(|_| choices.byte()).collect();
        writer
            .write_audio(file, number, &samples)
            .expect("whole samples of audio");
        self.durations.extend((0..count).map(|_| 1));
        self.audio.extend(samples);
    }

    /// Whether there is media, and it ends before the last time that a movie of
    /// this timescale can state.
    fn can_be_written(&self, movie_timescale: u32) -> bool {
        let media: u64 = self.durations.iter().map(|each| u64::from(*each)).sum();
        let timescale = match (&self.kind, &self.options) {
            (Kind::Audio(options), _) => options.sample_rate,
            (Kind::Video(_), Some(options)) => options.timescale,
            (Kind::Video(_), None) => panic!("a track of frames"),
        };
        let units = u128::from(media) * u128::from(movie_timescale);
        media > 0 && units.div_ceil(timescale.into()) < u64::MAX.into()
    }

    /// Edits that the writer may refuse.
    fn choose_edits(&mut self, choices: &mut Choices<'_>) {
        let media: u64 = self.durations.iter().map(|each| u64::from(*each)).sum();
        for _ in 0..choices.below(4) {
            let start = u64::from(choices.number()) % media.max(1);
            self.edits.push(Mj2Edit::new(
                u64::from(choices.number()),
                match choices.below(4) {
                    0 => Mj2EditContent::Empty,
                    1 => Mj2EditContent::Dwell(start),
                    _ => Mj2EditContent::Media(start),
                },
            ));
        }
    }

    /// Compares what is read of a track with what was written.
    fn check(&self, movie: &Mj2Movie<'_>, number: u32) {
        let track = movie.track(number).expect("a track that was written");
        assert_eq!(track.edits, self.edits);
        assert_eq!(track.sample_count(), Some(self.durations.len() as u32));
        let samples: Vec<_> = track.samples_from(0).expect("samples").collect();
        assert_eq!(samples.len(), self.durations.len());
        for (sample, duration) in samples.iter().zip(&self.durations) {
            assert_eq!(sample.duration, *duration);
            assert_eq!(sample.composition_time, sample.decode_time);
        }
        match (&self.kind, &track.media) {
            (Kind::Audio(options), Mj2Media::Audio { descriptions, .. }) => {
                let stored: Vec<_> = samples.iter().flat_map(|sample| sample.data).collect();
                assert!(stored.into_iter().eq(&self.audio));
                assert_eq!(track.timescale, options.sample_rate);
                let description = match (&descriptions[..], options.encoding) {
                    (
                        [Mj2AudioDescription::OffsetBinary(description)],
                        Mj2AudioEncoding::OffsetBinary,
                    )
                    | (
                        [Mj2AudioDescription::TwosComplement(description)],
                        Mj2AudioEncoding::TwosComplement,
                    ) => description,
                    other => panic!("not the encoding that was written: {other:?}"),
                };
                assert_eq!(description.channels, options.channels);
                assert_eq!(description.bits_per_sample, options.bits_per_sample);
            }
            (Kind::Video(video), Mj2Media::Video { descriptions, .. }) => {
                let [Mj2VideoDescription::MotionJpeg2000(description)] = &descriptions[..] else {
                    panic!("one description of frames is written");
                };
                assert_eq!(description.fields, video.fields);
                let options = self.options.as_ref().expect("a track of frames");
                assert_eq!(description.clean_aperture, options.clean_aperture);
                for (index, written) in (0..).zip(&self.frames) {
                    let frame = track.frame(index).expect("a frame").expect("one of them");
                    written.check(video, &frame);
                }
            }
            _ => panic!("the other kind of track"),
        }
    }
}

impl Frame {
    fn check(&self, video: &Video, frame: &emuella_j2k_core::Mj2Frame<'_, '_>) {
        let stored = [Some(frame.first), frame.second];
        let stored: Vec<_> = stored
            .into_iter()
            .flatten()
            .map(|codestream| [codestream.prefix, codestream.body].concat())
            .collect();
        assert!(stored == self.codestreams, "other codestreams");

        let options = DecodeOptions::default().with_mode(DecodeMode::Components);
        let alone: Vec<_> = self
            .codestreams
            .iter()
            .map(|codestream| decode(codestream, &options).expect("an encoded field"))
            .collect();
        let expected = match (&alone[..], video.fields) {
            ([first, second], Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst)) => {
                mj2::in_turn(second, first)
            }
            ([first, second], Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst)) => {
                mj2::in_turn(first, second)
            }
            ([first, second], _) => {
                for (picture, expected) in [
                    (Mj2Picture::FirstField, first),
                    (Mj2Picture::SecondField, second),
                ] {
                    let field = frame.decode(picture, &options).expect("a stored field");
                    assert!(mj2::planes(&field) == mj2::planes(expected));
                }
                assert!(frame.decode(Mj2Picture::Frame, &options).is_err());
                return;
            }
            ([whole], _) => mj2::planes(whole).to_vec(),
            _ => panic!("a frame has one codestream or two"),
        };
        for mode in [DecodeMode::Components, DecodeMode::Rendered] {
            let options = DecodeOptions::default().with_mode(mode);
            let picture = frame.decode(Mj2Picture::Frame, &options);
            let picture = picture.expect("a frame that was written");
            assert_eq!(
                (picture.info.width, picture.info.height),
                (video.width, video.height)
            );
            if mode == DecodeMode::Components {
                assert!(mj2::planes(&picture) == expected);
                assert!(!self.lossless || expected == self.planes);
            }
        }
    }
}

// Files of up to four tracks, in which the calls that add media come in any
// order. The input chooses the tracks, the size, depth, colour and fields of
// their frames, the coding and duration of each, the audio and the edits.
// Everything that is written must be read back: the times, the bytes of the
// audio, the codestreams, which are encoded a second time field by field, and
// the pictures. The writer may refuse edits, and must then finish without them.
// The file is then damaged and read again.
fuzz_target!(|data: &[u8]| {
    let mut choices = Choices(data);
    let columns = [SampleFormat {
        bits_per_sample: 10,
        signed: false,
        byte_order: Some(emuella_j2k_core::SampleEndian::Little),
    }; 4];
    let mut file = Vec::new();
    let movie_options = Mj2WriteOptions::new(choices.number());
    let mut writer = Mj2Writer::new(&mut file, &movie_options).expect("a timescale above zero");
    let mut tracks: Vec<Track<'_>> = Vec::new();
    for index in 0..1 + choices.below(4) {
        if index > 0 && choices.one_in(2) {
            let encoding = [
                Mj2AudioEncoding::OffsetBinary,
                Mj2AudioEncoding::TwosComplement,
            ][usize::from(choices.below(2))];
            let bits = 8 * (1 + u16::from(choices.below(2)));
            let rate = choices.number().clamp(1, 65535);
            let options =
                Mj2AudioOptions::new(encoding, 1 + u16::from(choices.below(3)), bits, rate);
            let number = writer.add_audio_track(&options).expect("a track of audio");
            assert_eq!(number, u32::from(index) + 1);
            tracks.push(Track {
                kind: Kind::Audio(options),
                durations: Vec::new(),
                edits: Vec::new(),
                frames: Vec::new(),
                audio: Vec::new(),
                options: None,
            });
            continue;
        }
        let presentation = [
            Presentation::Grey,
            Presentation::Colour,
            Presentation::Luma,
            Presentation::HalfAcross,
            Presentation::HalfBoth,
            Presentation::Opacity,
            Presentation::Palette,
        ][usize::from(choices.below(7))];
        let video = Video {
            presentation,
            fields: [
                Mj2FieldCoding::Whole,
                Mj2FieldCoding::TwoFields(Mj2FieldOrder::TopFirst),
                Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst),
                Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown),
            ][usize::from(choices.below(4))],
            width: 1 + u32::from(choices.below(20)),
            height: 1 + u32::from(choices.below(20)),
            bits: if presentation == Presentation::Palette {
                8
            } else {
                1 + choices.below(16)
            },
        };
        let color = match presentation {
            Presentation::Grey => FileColor::Grayscale,
            Presentation::Luma | Presentation::HalfAcross | Presentation::HalfBoth => {
                FileColor::Sycc
            }
            _ => FileColor::Srgb,
        };
        let mut options = Mj2VideoOptions::new(choices.number(), color).with_fields(video.fields);
        if matches!(presentation, Presentation::Opacity | Presentation::Palette) {
            options = options.with_channels(&WITH_OPACITY);
        }
        if presentation == Presentation::Palette {
            options = options.with_palette(FilePalette::new(&columns, &PALETTE, &FROM_PALETTE));
        }
        if choices.one_in(4) {
            let offset = [(); 2].map(|()| {
                let [numerator, denominator] = choices.fraction();
                (numerator.cast_signed() - (1 << 30), denominator)
            });
            let size = [choices.fraction(), choices.fraction()];
            options = options.with_clean_aperture(Mj2CleanAperture::new(size, offset));
        }
        let number = writer.add_video_track(&options).expect("a track of frames");
        assert_eq!(number, u32::from(index) + 1);
        tracks.push(Track {
            kind: Kind::Video(video),
            durations: Vec::new(),
            edits: Vec::new(),
            frames: Vec::new(),
            audio: Vec::new(),
            options: Some(options),
        });
    }

    // Media for each track, and then for any of them.
    let count = tracks.len();
    let more = usize::from(choices.below(8));
    for turn in 0..count + more {
        let index = if turn < count {
            turn
        } else {
            usize::from(choices.byte()) % count
        };
        let (track, number) = (&mut tracks[index], index as u32 + 1);
        match track.kind {
            Kind::Video(video) => {
                track.add_frame(&video, &mut choices, &mut writer, &mut file, number);
            }
            Kind::Audio(options) => {
                track.add_audio(&options, &mut choices, &mut writer, &mut file, number);
            }
        }
    }
    for (track, number) in tracks.iter_mut().zip(1..) {
        track.choose_edits(&mut choices);
        writer
            .set_edits(number, &track.edits)
            .expect("a track of this file");
    }

    let before = file.len();
    if let Err(error) = writer.finish(&mut file) {
        assert_eq!(file.len(), before);
        for (track, number) in tracks.iter_mut().zip(1..) {
            track.edits.clear();
            writer.set_edits(number, &[]).expect("a track of this file");
        }
        let mut all = tracks.iter();
        if !all.all(|track| track.can_be_written(movie_options.timescale)) {
            assert!(writer.finish(&mut file).is_err());
            return;
        }
        assert!(matches!(
            error,
            J2kError::InvalidParameter {
                parameter: "edits",
                ..
            }
        ));
        writer
            .finish(&mut file)
            .expect("a file without edits, which are what was refused");
    }

    let movie = Mj2Movie::read(&file).expect("a written file is read");
    assert_eq!(movie.timescale, movie_options.timescale);
    assert_eq!(movie.tracks.len(), tracks.len());
    for (track, number) in tracks.iter().zip(1..) {
        track.check(&movie, number);
    }
    mj2::walk(&file);

    // Half of the damage is to the movie box, which is far shorter than the
    // media but says where and what it is.
    for _ in 0..1 + choices.below(4) {
        let start = if choices.one_in(2) { before } else { 0 };
        let at = start + choices.number() as usize % (file.len() - start);
        file[at] = choices.byte();
    }
    if choices.one_in(4) {
        file.truncate(choices.number() as usize % file.len());
    }
    mj2::walk(&file);
});
