// Motion JPEG 2000 files for the tests of the command line and of the
// WebAssembly package. The facade writes them, from samples that this makes,
// and a few have codes changed afterwards that its writer does not make.
// Included where `emuella_j2k` names the facade.

use emuella_j2k::{
    FileChannelDefinition, FileChannelSource, FileColor, FilePalette, GeneralEncodeBlockCoder,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeMarkers, GeneralEncodeOptions, Mj2AudioEncoding, Mj2AudioOptions,
    Mj2CleanAperture, Mj2Edit, Mj2EditContent, Mj2FieldCoding, Mj2FieldOrder, Mj2GraphicsMode,
    Mj2Matrix, Mj2OriginalFieldOrder, Mj2OriginalFormat, Mj2PixelAspectRatio, Mj2TrackOptions,
    Mj2VideoOptions, Mj2WriteOptions, Mj2Writer, SampleFormat,
};

pub struct MovieFixture {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// The size of every frame.
pub const FRAME: (u32, u32) = (24, 18);

/// Samples of a component of a frame, which differ from one frame and one
/// component to the next, and in both directions.
pub fn frame_samples(frame: usize, component: usize, (width, height): (u32, u32)) -> Vec<u8> {
    let of = |x: u32, y: u32| (x * 7 + y * 5 + x * y % 11) as usize + frame * 40 + component * 70;
    (0..height)
        .flat_map(|y| (0..width).map(move |x| of(x, y) as u8))
        .collect()
}

/// Two bytes of each channel for each of `count` samples.
pub fn sound(count: usize) -> Vec<u8> {
    (0..count * 2)
        .map(|index| (index * 29 % 256) as u8)
        .collect()
}

/// Add frame `frame` of `planes`, each with its separation.
fn add_frame(
    writer: &mut Mj2Writer<'_>,
    file: &mut Vec<u8>,
    track: u32,
    planes: &[(Vec<u8>, u8)],
    options: &GeneralEncodeOptions,
    duration: u32,
) {
    let components = planes
        .iter()
        .map(|(samples, separation)| {
            let width = FRAME.0.div_ceil((*separation).into()) as usize;
            GeneralEncodeComponent::new(8, false, samples, width)
                .with_separation(*separation, *separation)
        })
        .collect::<Vec<_>>();
    let image = GeneralEncodeImage::new(FRAME.0, FRAME.1, &components);
    let markers = GeneralEncodeMarkers::default();
    let control = GeneralEncodeControl::default();
    writer
        .encode_frame(file, track, &image, options, &markers, &control, duration)
        .unwrap();
}

fn whole(frame: usize, components: usize) -> Vec<(Vec<u8>, u8)> {
    (0..components)
        .map(|component| (frame_samples(frame, component, FRAME), 1))
        .collect()
}

fn one_track(video: &Mj2VideoOptions<'_>, frames: &[Vec<(Vec<u8>, u8)>]) -> Vec<u8> {
    one_coded_track(video, frames, &GeneralEncodeOptions::default())
}

fn one_coded_track(
    video: &Mj2VideoOptions<'_>,
    frames: &[Vec<(Vec<u8>, u8)>],
    options: &GeneralEncodeOptions,
) -> Vec<u8> {
    let mut file = Vec::new();
    let mut writer = Mj2Writer::new(&mut file, &Mj2WriteOptions::new(video.timescale)).unwrap();
    let track = writer.add_video_track(video).unwrap();
    for frame in frames {
        add_frame(&mut writer, &mut file, track, frame, options, 1);
    }
    writer.finish(&mut file).unwrap();
    file
}

/// Three frames in colour of unequal durations, sound of both kinds, and an
/// edit list of every kind of edit.
fn film() -> Vec<u8> {
    let mut file = Vec::new();
    let options = Mj2WriteOptions::new(600).with_creation_time(3_000_000_000);
    let mut writer = Mj2Writer::new(&mut file, &options).unwrap();
    let video = Mj2VideoOptions::new(24_000, FileColor::Srgb);
    let video = writer.add_video_track(&video).unwrap();
    let spoken = Mj2TrackOptions::new().with_language(*b"eng");
    let mono = Mj2AudioOptions::new(Mj2AudioEncoding::TwosComplement, 1, 16, 8_000)
        .with_track(spoken.with_alternate_group(1));
    let mono = writer.add_audio_track(&mono).unwrap();
    let stereo = Mj2AudioOptions::new(Mj2AudioEncoding::OffsetBinary, 2, 8, 11_025)
        .with_balance(-128)
        .with_volume(0x80)
        .with_track(spoken.with_enabled(false).with_alternate_group(1));
    let stereo = writer.add_audio_track(&stereo).unwrap();
    let (mut mono_sound, stereo_sound) = (sound(1000), sound(700));
    for (frame, duration) in [1001, 1001, 2002].into_iter().enumerate() {
        let planes = whole(frame, 3);
        add_frame(
            &mut writer,
            &mut file,
            video,
            &planes,
            &GeneralEncodeOptions::default(),
            duration,
        );
        let rest = mono_sound.split_off(mono_sound.len().min(800));
        writer.write_audio(&mut file, mono, &mono_sound).unwrap();
        mono_sound = rest;
    }
    writer
        .write_audio(&mut file, stereo, &stereo_sound)
        .unwrap();
    writer
        .set_edits(
            video,
            &[
                Mj2Edit::new(60, Mj2EditContent::Empty),
                Mj2Edit::new(50, Mj2EditContent::Media(1001)),
                Mj2Edit::new(300, Mj2EditContent::Dwell(500)),
            ],
        )
        .unwrap();
    writer.finish(&mut file).unwrap();
    file
}

/// Two fields for each frame, with everything that a sample entry says.
fn fields() -> Vec<u8> {
    let mut turned = Mj2Matrix::IDENTITY;
    (turned.a, turned.b) = (0, 0x1_0000);
    (turned.c, turned.d) = (-0x1_0000, 0);
    turned.tx = 18 << 16;
    let options = Mj2VideoOptions::new(25, FileColor::Grayscale)
        .with_fields(Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst))
        .with_original_format(Mj2OriginalFormat::TwoFields(
            Mj2OriginalFieldOrder::TopLater,
        ))
        .with_graphics_mode(Mj2GraphicsMode::Transparent, [1, 2, 0xffff])
        .with_pixel_aspect_ratio(Mj2PixelAspectRatio::new(12, 11))
        .with_clean_aperture(Mj2CleanAperture::new([[20, 1], [31, 2]], [(-1, 2), (3, 4)]))
        .with_display_size(48 << 16, 0x12_8000)
        .with_matrix(turned)
        .with_layer(-3)
        .with_track(Mj2TrackOptions::new().with_in_movie(false));
    one_track(&options, &[whole(0, 1), whole(1, 1)])
}

/// Indices into four colours with an opacity.
fn palette() -> Vec<u8> {
    let columns = vec![SampleFormat::new(8, false).unwrap(); 4];
    let values = [
        [250, 10, 20, 255],
        [30, 240, 40, 200],
        [50, 60, 230, 100],
        [90, 80, 70, 0],
    ]
    .concat();
    let mapping = [0, 1, 2, 3].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 3),
        FileChannelDefinition::opacity(3),
    ];
    let options = Mj2VideoOptions::new(10, FileColor::Srgb)
        .with_palette(FilePalette::new(&columns, &values, &mapping))
        .with_channels(&channels);
    let frames = [0, 1].map(|frame| {
        let indices = frame_samples(frame, 0, FRAME).into_iter();
        vec![(indices.map(|sample| sample % 4).collect(), 1)]
    });
    one_track(&options, &frames)
}

/// A luminance and two chrominances of a quarter of its samples, of high
/// throughput.
fn chroma() -> Vec<u8> {
    let half = (FRAME.0 / 2, FRAME.1 / 2);
    let frames = [0, 1].map(|frame| {
        vec![
            (frame_samples(frame, 0, FRAME), 1),
            (frame_samples(frame, 1, half), 2),
            (frame_samples(frame, 2, half), 2),
        ]
    });
    let high = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);
    one_coded_track(
        &Mj2VideoOptions::new(30_000, FileColor::Sycc),
        &frames,
        &GeneralEncodeOptions::default().with_block_coder(high),
    )
}

/// `bytes` with every `from` as `to`, of which there must be one or more.
fn changed(mut bytes: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut found = false;
    for at in 0..=bytes.len() - from.len() {
        if bytes[at..].starts_with(from) {
            bytes[at..at + to.len()].copy_from_slice(to);
            found = true;
        }
    }
    assert!(found);
    bytes
}

/// The files. `profile` is a greyscale ICC profile of the restricted kind,
/// except that `any-profile` says it is of another.
pub fn movie_fixtures(profile: &[u8]) -> Vec<MovieFixture> {
    let restricted = one_track(
        &Mj2VideoOptions::new(5, FileColor::RestrictedIccProfile(profile)),
        &[whole(0, 1)],
    );
    let film = film();
    // The box type and the method, precedence and approximation.
    let any = changed(restricted.clone(), b"colr\x02\0\0", b"colr\x03\0\0");
    let unread = changed(film.clone(), b"twos", b"alaw");
    let unread = changed(unread, b"soun", b"hint");
    let files = [
        ("film", film),
        ("fields", fields()),
        ("palette", palette()),
        ("chroma", chroma()),
        ("profile", restricted),
        ("any-profile", any),
        ("unread", unread),
    ];
    files
        .into_iter()
        .map(|(name, bytes)| MovieFixture { name, bytes })
        .collect()
}
