//! `info` and `decode` of Motion JPEG 2000 files, and `encode` to them, as a
//! user runs them, against what the library says and writes.

#[allow(dead_code)]
mod common;

use common::{
    HEIGHT, HT, WIDTH, components, fail, folder, grey_profile, interleaved, names, pixmap, plane,
    planes, program, succeed, unlike,
};
use emuella_j2k_core::{
    ComponentLayout, DecodeMode, DecodeOptions, FileChannelDefinition, FileColor,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeMarkers,
    GeneralEncodeOptions, IccRenderingIntent, Image, ImageData, J2kError, Mj2FieldCoding,
    Mj2FieldOrder, Mj2Media, Mj2Movie, Mj2Picture, Mj2VideoOptions, Mj2WriteOptions, Mj2Writer,
    PartialDecodeOptions, Region, ResolutionLevel, encode_general_with,
};
use std::fs;
use std::path::Path;

#[allow(dead_code)]
mod movies {
    use emuella_j2k_core as emuella_j2k;
    include!("../../emuella-j2k-test-support/examples/support/movies.rs");
}

#[allow(dead_code)]
mod shared {
    use emuella_j2k_core as emuella_j2k;
    include!("../../emuella-j2k-capi/tests/native/mj2_fixtures.rs");
}

/// Put every file in `folder`.
fn fixtures(folder: &Path) -> Vec<movies::MovieFixture> {
    let fixtures = movies::movie_fixtures(&grey_profile());
    for fixture in &fixtures {
        fs::write(folder.join(format!("{}.mj2", fixture.name)), &fixture.bytes).unwrap();
    }
    fixtures
}

fn named(name: &str) -> Vec<u8> {
    let mut fixtures = movies::movie_fixtures(&grey_profile()).into_iter();
    fixtures.find(|one| one.name == name).unwrap().bytes
}

fn rendered() -> DecodeOptions {
    DecodeOptions::default()
        .with_mode(DecodeMode::Rendered)
        .with_target_layout(ComponentLayout::Planar)
}

fn stored() -> PartialDecodeOptions {
    PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar)
}

/// The names and contents of the PGX files that hold `image`, whose samples
/// are of 8 bits.
fn pgx(image: Image, output: &str) -> Vec<(String, Vec<u8>)> {
    let ImageData::Planes(planes) = image.data else {
        panic!("planes were asked for");
    };
    let count = planes.len();
    let planes = planes.into_iter().zip(&image.component_info).enumerate();
    planes
        .map(|(index, (samples, info))| {
            let header = format!("PG ML +8 {} {}\n", info.width, info.height);
            let name = if count == 1 {
                format!("{output}.pgx")
            } else {
                format!("{output}_{index}.pgx")
            };
            (name, [header.as_bytes(), &samples].concat())
        })
        .collect()
}

/// Take the files that a run wrote out of `folder`.
fn taken(folder: &Path, extension: &str) -> Vec<(String, Vec<u8>)> {
    let names = names(folder).into_iter();
    names
        .filter(|name| name.ends_with(extension))
        .map(|name| {
            let bytes = fs::read(folder.join(&name)).unwrap();
            fs::remove_file(folder.join(&name)).unwrap();
            (name, bytes)
        })
        .collect()
}

/// Run `line`, which writes `output` as PGX files, and compare them with the
/// library's `answer`, or its message with the library's refusal.
fn compare(folder: &Path, line: &str, output: &str, answer: Result<Image, J2kError>) {
    match answer {
        Ok(image) => {
            succeed(folder, line);
            assert!(taken(folder, ".pgx") == pgx(image, output), "{line}");
        }
        Err(error) => {
            let message = fail(folder, line);
            assert!(message.contains(&error.to_string()), "{line}: {message}");
            assert_eq!(taken(folder, ".pgx"), []);
        }
    }
}

const PICTURES: [(&str, Mj2Picture); 5] = [
    ("", Mj2Picture::Frame),
    (" --field first", Mj2Picture::FirstField),
    (" --field second", Mj2Picture::SecondField),
    (" --field top", Mj2Picture::TopField),
    (" --field bottom", Mj2Picture::BottomField),
];

#[test]
fn frames_are_decoded_as_the_library_decodes_them() {
    let folder = folder("mj2-frames");
    let window = stored()
        .with_region(Some(Region {
            x: 3,
            y: 2,
            width: 9,
            height: 6,
        }))
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let mut compared = 0;
    let own = fixtures(&folder).into_iter();
    // Those that the C interface and the Python binding are compared over too.
    let shared = shared::mj2_fixtures(&grey_profile()).into_iter();
    let shared = shared.map(|fixture| {
        let name = format!("shared-{}", fixture.name);
        fs::write(folder.join(format!("{name}.mj2")), &fixture.bytes).unwrap();
        (name, fixture.bytes)
    });
    let mut refused = 0;
    for (name, bytes) in own
        .map(|fixture| (fixture.name.to_owned(), fixture.bytes))
        .chain(shared)
    {
        let movie = match Mj2Movie::read(&bytes) {
            Ok(movie) => movie,
            Err(error) => {
                let message = fail(&folder, &format!("info --mj2 {name}.mj2"));
                assert!(message.contains(&error.to_string()), "{name}: {message}");
                refused += 1;
                continue;
            }
        };
        for track in &movie.tracks {
            if !matches!(track.media, Mj2Media::Video { .. }) {
                continue;
            }
            for index in 0..track.sample_count().unwrap() {
                let frame = match track.frame(index) {
                    Ok(frame) => frame.unwrap(),
                    Err(error) => {
                        let line = format!("decode --frame {index} {name}.mj2 out.pgx");
                        compare(&folder, &line, "out", Err(error));
                        refused += 1;
                        continue;
                    }
                };
                for (field, picture) in PICTURES {
                    let line = format!(
                        "decode --track {} --frame {index}{field} {name}.mj2 out.pgx",
                        track.id
                    );
                    compare(&folder, &line, "out", frame.decode(picture, &rendered()));
                    let of = format!("{line} --components all");
                    compare(
                        &folder,
                        &of,
                        "out",
                        frame.decode_partial(picture, &stored()),
                    );
                    let part = " --region 3,2,9,6 --reduce 1";
                    let of = format!("{line}{part}");
                    let answer = frame.decode_rendered_partial(picture, &window);
                    compare(&folder, &of, "out", answer);
                    let of = format!("{line}{part} --components all");
                    compare(&folder, &of, "out", frame.decode_partial(picture, &window));
                    compared += 4;
                }
            }
        }
    }
    assert_eq!((compared, refused), (4 * 5 * (14 + 21), 7));
}

/// Sample for sample, so that the library is not the only judge.
#[test]
fn a_frame_and_its_fields_have_the_samples_that_were_encoded() {
    let folder = folder("mj2-samples");
    fixtures(&folder);
    succeed(&folder, "decode --track 1 --frame 2 film.mj2 film.ppm");
    let color = [0, 1, 2].map(|component| movies::frame_samples(2, component, movies::FRAME));
    let (width, height) = movies::FRAME;
    assert_eq!(
        pixmap(&folder.join("film.ppm"), "P6", width, height),
        interleaved(&color)
    );
    let grey = movies::frame_samples(1, 0, movies::FRAME);
    let lines = |first: usize| {
        let lines = grey.chunks(width as usize).skip(first).step_by(2);
        lines.flatten().copied().collect::<Vec<_>>()
    };
    for (field, samples, height) in [
        ("", grey.clone(), height),
        ("--field top", lines(0), height / 2),
        ("--field bottom", lines(1), height / 2),
        ("--field first", lines(1), height / 2),
        ("--field second", lines(0), height / 2),
    ] {
        let line = format!("decode --force --track 1 --frame 1 {field} fields.mj2 field.pgm");
        succeed(&folder, &line);
        let field = pixmap(&folder.join("field.pgm"), "P5", width, height);
        assert_eq!(field, samples, "{line}");
    }
}

#[test]
fn a_time_gives_the_frame_that_the_movie_shows() {
    let folder = folder("mj2-times");
    let film = fixtures(&folder).remove(0).bytes;
    let movie = Mj2Movie::read(&film).unwrap();
    // Nothing for a tenth of a second, then frame 1 for a twelfth, of which
    // it has half, then frame 0 for half a second.
    let mut shown = Vec::new();
    for hundredths in (0..75).step_by(3) {
        let line = format!("decode --track 1 --time 0.{hundredths:02} film.mj2 out.pgx");
        let presented = movie.tracks[0].sample_at(hundredths, 100).unwrap();
        match presented {
            None => {
                let message = fail(&folder, &line);
                assert!(message.contains("shows nothing at that time"), "{message}");
                shown.push(None);
            }
            Some(presented) => {
                let index = presented.sample.index;
                let frame = movie.tracks[0].frame(index).unwrap().unwrap();
                let image = frame.decode(Mj2Picture::Frame, &rendered());
                compare(&folder, &line, "out", image);
                shown.push(Some(index));
            }
        }
    }
    shown.dedup();
    assert_eq!(shown, [None, Some(1), Some(2), Some(0), None]);
    // The end of the empty edit, exactly and one part of 24000 before it.
    fail(
        &folder,
        "decode --track 1 --time 2399/24000 film.mj2 out.pgx",
    );
    succeed(
        &folder,
        "decode --track 1 --time 2400/24000 film.mj2 out.pgx",
    );
    let message = fail(&folder, "decode --track 2 --time 0 film.mj2 again.pgx");
    assert!(message.contains("cannot decode film.mj2"), "{message}");
    assert!(!names(&folder).contains(&"again_0.pgx".to_owned()));
}

#[test]
fn only_the_start_of_the_last_frame_without_a_duration_is_certain() {
    let folder = folder("mj2-no-end");
    let fixtures = shared::mj2_fixtures(&grey_profile());
    let file = fixtures.iter().find(|file| file.name == "no_end").unwrap();
    fs::write(folder.join("film.mj2"), &file.bytes).unwrap();
    let movie = Mj2Movie::read(&file.bytes).unwrap();
    let track = &movie.tracks[0];
    let shown = track.sample_at(4004, 60_000).unwrap().unwrap();
    assert_eq!((shown.media_time, shown.sample.index), (2002, 2));
    succeed(
        &folder,
        "decode --track 1 --time 4004/60000 film.mj2 last.pgm",
    );
    for time in [4005, 4006] {
        let error = track.sample_at(time, 60_000).unwrap_err();
        assert!(matches!(error, J2kError::Unsupported { .. }));
        let line = format!("decode --track 1 --time {time}/60000 film.mj2 later.pgm");
        assert!(fail(&folder, &line).contains(&error.to_string()));
        assert!(!folder.join("later.pgm").exists());
    }
}

#[test]
fn every_frame_is_written_or_none() {
    let folder = folder("mj2-all");
    let film = fixtures(&folder).remove(0).bytes;
    let movie = Mj2Movie::read(&film).unwrap();
    succeed(&folder, "decode --track 1 --frame all film.mj2 out.pgx");
    let mut expected = Vec::new();
    for (index, frame) in movie.tracks[0].frames_from(0).unwrap().enumerate() {
        let image = frame.unwrap().decode(Mj2Picture::Frame, &rendered());
        expected.extend(pgx(image.unwrap(), &format!("out_{index}")));
    }
    assert!(taken(&folder, ".pgx") == expected);

    // A name that is taken, and a frame that is damaged: the last.
    fs::write(folder.join("x_2.png"), "mine").unwrap();
    let message = fail(&folder, "decode --track 1 --frame all film.mj2 x.png");
    assert!(message.contains("x_2.png"), "{message}");
    assert_eq!(
        taken(&folder, ".png"),
        [("x_2.png".to_owned(), b"mine".to_vec())]
    );
    let last = movie.tracks[0].sample(2).unwrap().unwrap();
    let mut damaged = film.clone();
    damaged[last.offset as usize + 10] ^= 0xff;
    fs::write(folder.join("damaged.mj2"), damaged).unwrap();
    let before = names(&folder);
    let message = fail(&folder, "decode --track 1 --frame all damaged.mj2 x.png");
    assert!(message.contains("frame 2: "), "{message}");
    assert_eq!(names(&folder), before);
}

/// The samples of audio are written as they are in the file.
#[test]
fn sound_is_written_as_it_is_stored() {
    let folder = folder("mj2-sound");
    fixtures(&folder);
    for (track, count) in [(2, 1000), (3, 700)] {
        let line = format!("decode --track {track} film.mj2 sound.pcm");
        succeed(&folder, &line);
        let sound = fs::read(folder.join("sound.pcm")).unwrap();
        assert_eq!(sound, movies::sound(count));
        let message = fail(&folder, &line);
        assert!(message.contains("sound.pcm"), "{message}");
        succeed(&folder, &format!("{line} --force"));
        fs::remove_file(folder.join("sound.pcm")).unwrap();
    }
    for (line, says) in [
        ("decode --track 1 film.mj2 x", "--frame or --time takes one"),
        ("decode --track 9 film.mj2 x", "no track 9, only 1, 2, 3"),
        (
            "decode --track 2 unread.mj2 x",
            "tracks of this kind are not read",
        ),
        (
            "decode --track 2 --frame 0 film.mj2 x.png",
            "are not pictures",
        ),
        ("decode --track 2 film.mj2 film.mj2 --force", "is the input"),
    ] {
        let message = fail(&folder, line);
        assert!(message.contains(says), "{line}: {message}");
    }
    assert_eq!(names(&folder).len(), 7);
}

/// A small file can say that its samples are the same bytes again and again.
#[test]
fn sound_of_overlapping_samples_is_not_written_for_ever() {
    let folder = folder("mj2-overlap");
    let mut file = named("film");
    let movie = Mj2Movie::read(&file).unwrap();
    let second = movie.tracks[1].samples_from(400).unwrap().next().unwrap();
    let first = movie.tracks[1].sample(0).unwrap().unwrap();
    let (first, second) = (first.offset as u32, second.offset as u32);
    // The two chunks of the track, both at the place of the first one.
    let offsets = [first.to_be_bytes(), second.to_be_bytes()].concat();
    let at = file.windows(8).position(|bytes| bytes == offsets).unwrap();
    file[at + 4..at + 8].copy_from_slice(&first.to_be_bytes());
    fs::write(folder.join("same.mj2"), &file).unwrap();
    succeed(&folder, "decode --track 2 same.mj2 same.pcm");
    assert_eq!(fs::read(folder.join("same.pcm")).unwrap().len(), 2000);

    // As many samples of one chunk as the table can count, which are said to
    // be at one place with no bytes between them.
    let (bytes, size) = overlapping(&file);
    assert!(size > bytes.len() as u64);
    fs::write(folder.join("long.mj2"), &bytes).unwrap();
    let message = fail(&folder, "decode --track 2 long.mj2 long.pcm");
    assert!(message.contains("lie over one another"), "{message}");
    assert!(!folder.join("long.pcm").exists());
}

/// A film of a track of sound with many chunks that are all at one place, and
/// how many bytes its samples have together.
fn overlapping(film: &[u8]) -> (Vec<u8>, u64) {
    let mut out = Vec::new();
    let mut writer = Mj2Writer::new(&mut out, &Mj2WriteOptions::new(1)).unwrap();
    let video = Mj2VideoOptions::new(1, FileColor::Srgb);
    let video = writer.add_video_track(&video).unwrap();
    let movie = Mj2Movie::read(film).unwrap();
    let frame = movie.tracks[0].sample(0).unwrap().unwrap();
    writer
        .write_frame(&mut out, video, &[&frame.data[8..]], 1)
        .unwrap();
    let audio = emuella_j2k_core::Mj2AudioOptions::new(
        emuella_j2k_core::Mj2AudioEncoding::TwosComplement,
        1,
        8,
        8_000,
    );
    let audio = writer.add_audio_track(&audio).unwrap();
    // A long chunk, and then short ones that can be moved to its start.
    writer.write_audio(&mut out, audio, &[1; 4000]).unwrap();
    for _ in 0..64 {
        writer.write_audio(&mut out, audio, &[2; 4000]).unwrap();
    }
    writer.finish(&mut out).unwrap();
    // Leave out all but the first of the media of the sound, whose chunks are
    // then all at its place. The boxes after it move up by as many bytes.
    let movie = Mj2Movie::read(&out).unwrap();
    let first = movie.tracks[1].sample(0).unwrap().unwrap().offset;
    let offsets = movie.tracks[1]
        .samples_from(0)
        .unwrap()
        .map(|one| one.offset);
    let mut offsets = offsets.collect::<Vec<_>>();
    offsets.retain(|offset| (offset - first).is_multiple_of(4008));
    offsets.dedup();
    let table = offsets.iter().flat_map(|one| (*one as u32).to_be_bytes());
    let table = table.collect::<Vec<_>>();
    let at = out
        .windows(table.len())
        .position(|bytes| bytes == table)
        .unwrap();
    let mut bytes = out.clone();
    for chunk in bytes[at..at + table.len()].as_chunks_mut::<4>().0 {
        chunk.copy_from_slice(&(first as u32).to_be_bytes());
    }
    let cut = first as usize + 4000;
    bytes.drain(cut..cut + 64 * 4008);
    (bytes, 65 * 4000)
}

fn golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/movies")
        .join(name);
    if std::env::var_os("EMUELLA_UPDATE_EXPECTED").is_some() {
        fs::write(&path, actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap();
    assert_eq!(actual, expected, "{name}");
}

#[test]
fn info_describes_a_movie_in_text_and_json() {
    let folder = folder("mj2-info");
    let mut text = String::new();
    let mut json = String::new();
    for fixture in fixtures(&folder) {
        // The size of the codestreams is the encoder's own affair.
        let bytes = fixture.bytes.len().to_string();
        let of = |line: &str| {
            let line = format!("info --mj2 {line} {}.mj2", fixture.name);
            let told = succeed(&folder, &line);
            assert_eq!(told.matches(&bytes).count(), 1, "{line}");
            told.replace(&bytes, "SIZE")
        };
        text += &format!("{}\n{}\n", fixture.name, of(""));
        if ["film", "fields", "unread"].contains(&fixture.name) {
            json += &of("--json");
        }
    }
    golden("described.txt", &text);
    golden("described.json", &json);
    // One track alone has the same lines and members.
    let whole = succeed(&folder, "info --mj2 --json film.mj2");
    for track in 1..=3 {
        let one = succeed(
            &folder,
            &format!("info --mj2 --track {track} --json film.mj2"),
        );
        let one = one.trim_end().replace('\n', "\n    ");
        assert!(whole.contains(&one), "{one}");
        let one = succeed(&folder, &format!("info --mj2 film.mj2 --track {track}"));
        assert!(one.starts_with(&format!("Track {track} ")), "{one}");
        assert!(succeed(&folder, "info --mj2 film.mj2").contains(&one));
    }
    for (line, says) in [
        ("info --mj2 --track 4 film.mj2", "no track 4, only 1, 2, 3"),
        ("info --track 1 film.mj2", "--track needs --mj2"),
        ("info --jpx --mj2 film.mj2", "do not go together"),
    ] {
        let message = fail(&folder, line);
        assert!(message.contains(says), "{line}: {message}");
    }
}

/// Another reader leaves a movie alone, and says which option takes it.
#[test]
fn advice_on_movies_is_given_where_it_helps() {
    let folder = folder("mj2-advice");
    fixtures(&folder);
    let decodes = "; --track decodes a Motion JPEG 2000 file";
    for (line, advice) in [
        ("info film.mj2", "; --mj2 describes a Motion JPEG 2000 file"),
        ("decode film.mj2 x.png", decodes),
        ("decode --frame 0 film.mj2 x.png", decodes),
        (
            "decode --track 1 --frame 0 any-profile.mj2 x.png",
            "; --icc-intent renders through the file's ICC profile",
        ),
        (
            "decode --track 1 --frame 0 --reduce 1 any-profile.mj2 x.png",
            "; --icc-intent renders through the file's ICC profile",
        ),
    ] {
        let message = fail(&folder, line);
        assert!(message.trim_end().ends_with(advice), "{line}: {message}");
    }
    let file = named("any-profile");
    let movie = Mj2Movie::read(&file).unwrap();
    let frame = movie.tracks[0].frame(0).unwrap().unwrap();
    let options = rendered().with_any_icc_profile(Some(IccRenderingIntent::Saturation));
    let line = "decode --track 1 --frame 0 --icc-intent saturation any-profile.mj2 out.pgx";
    compare(
        &folder,
        line,
        "out",
        frame.decode(Mj2Picture::Frame, &options),
    );
    let cut = &file[..file.len() - 1];
    fs::write(folder.join("cut.mj2"), cut).unwrap();
    let message = fail(&folder, "decode cut.mj2 x.png");
    assert!(!message.contains("--track"), "{message}");
    let message = fail(&folder, "decode --track 1 --frame 1 any-profile.mj2 x.png");
    assert!(
        message.contains("track 1 has 1 frame, counted from 0"),
        "{message}"
    );
}

/// Files that are cut short or have a byte changed are read as the library
/// reads them, or refused, and never leave a part of an output.
#[test]
fn a_damaged_file_is_read_or_refused() {
    let folder = folder("mj2-damaged");
    let film = named("film");
    let start = film.windows(4).position(|bytes| bytes == b"moov").unwrap() - 4;
    let mut cases = Vec::new();
    for part in 0..12 {
        cases.push(film[..film.len() * part / 12].to_vec());
    }
    // A linear congruential sequence chooses bytes of the movie box.
    let mut state = 0x1234_5678_u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize
    };
    for _ in 0..48 {
        let mut bytes = film.clone();
        bytes[start + next() % (film.len() - start)] ^= (1 + next() % 255) as u8;
        cases.push(bytes);
    }
    let mut read = 0;
    for bytes in cases {
        fs::write(folder.join("x.mj2"), &bytes).unwrap();
        let movie = Mj2Movie::read(&bytes);
        let output = program(&folder, "info --mj2 --json x.mj2");
        assert_eq!(output.status.success(), movie.is_ok());
        read += usize::from(movie.is_ok());
        let track = movie.as_ref().ok().and_then(|movie| movie.track(1));
        let frame = track.and_then(|track| track.frame(1).ok().flatten());
        let image = frame.map(|frame| frame.decode(Mj2Picture::Frame, &rendered()));
        let output = program(&folder, "decode --track 1 --frame 1 x.mj2 out.pgx");
        let written = taken(&folder, ".pgx");
        match image {
            Some(Ok(image)) => {
                assert!(output.status.success());
                assert!(written == pgx(image, "out"));
            }
            _ => {
                assert_eq!(output.status.code(), Some(2));
                assert_eq!(written, []);
            }
        }
        let output = program(&folder, "decode --track 2 x.mj2 out.pcm");
        assert!(output.status.success() || output.status.code() == Some(2));
        assert_eq!(
            taken(&folder, ".pcm").len(),
            usize::from(output.status.success())
        );
    }
    assert!(read > 5, "{read}");
}

// Writing.

fn pnm(magic: &str, samples: &[u8]) -> Vec<u8> {
    let header = format!("{magic}\n{WIDTH} {HEIGHT}\n255\n");
    [header.as_bytes(), samples].concat()
}

fn shifted(by: u8) -> [Vec<u8>; 3] {
    planes().map(|plane| plane.iter().map(|sample| sample.wrapping_add(by)).collect())
}

/// A folder with three pictures in colours, a grey one and a codestream.
fn with_pictures(name: &str) -> std::path::PathBuf {
    let folder = folder(name);
    let write = |name: &str, bytes: Vec<u8>| fs::write(folder.join(name), bytes).unwrap();
    for (name, by) in [("a.ppm", 0), ("b.ppm", 9), ("c.ppm", 77)] {
        write(name, pnm("P6", &interleaved(&shifted(by))));
    }
    write("grey.pgm", pnm("P5", &plane(3)));
    write("grey.icc", grey_profile());
    write("c.j2c", codestream(&shifted(77), &color_options()));
    folder
}

fn color_options() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_component_transform(true)
}

fn codestream(planes: &[Vec<u8>], options: &GeneralEncodeOptions) -> Vec<u8> {
    let components = components(planes);
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    encode_general_with(
        &image,
        options,
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
    )
    .unwrap()
}

/// What the library writes of frames that last for `duration` each.
fn movie(
    (timescale, duration): (u32, u32),
    video: &Mj2VideoOptions<'_>,
    frames: &[Vec<Vec<u8>>],
    options: &GeneralEncodeOptions,
) -> Vec<u8> {
    let mut file = Vec::new();
    let mut writer = Mj2Writer::new(&mut file, &Mj2WriteOptions::new(timescale)).unwrap();
    let track = writer.add_video_track(video).unwrap();
    for planes in frames {
        let components = components(planes);
        let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
        writer
            .encode_frame(
                &mut file,
                track,
                &image,
                options,
                &GeneralEncodeMarkers::default(),
                &GeneralEncodeControl::default(),
                duration,
            )
            .unwrap();
    }
    writer.finish(&mut file).unwrap();
    file
}

#[test]
fn pictures_make_the_movie_that_the_library_makes() {
    let folder = with_pictures("mj2-writing");
    let frames = [0, 9, 77].map(|by| shifted(by).to_vec());
    let grey = [vec![plane(3)]];
    let srgb = Mj2VideoOptions::new(24_000, FileColor::Srgb);
    let color = color_options();
    let plain = GeneralEncodeOptions::default();
    let profile = grey_profile();
    let swapped = [(0, 3), (1, 2), (2, 1)]
        .map(|(channel, color)| FileChannelDefinition::color(channel, color));
    for (line, expected) in [
        (
            "a.ppm b.ppm c.ppm x.mj2 --frame-rate 24000/1001",
            movie((24_000, 1001), &srgb, &frames, &color),
        ),
        (
            "a.ppm b.ppm x --format mj2 --frame-rate 25 --coder high-throughput",
            movie(
                (25, 1),
                &Mj2VideoOptions::new(25, FileColor::Srgb),
                &frames[..2],
                &color.with_block_coder(HT),
            ),
        ),
        (
            "a.ppm x.mjp2 --frame-rate 25 --fields bottom-first",
            movie(
                (25, 1),
                &Mj2VideoOptions::new(25, FileColor::Srgb)
                    .with_fields(Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst)),
                &frames[..1],
                &color,
            ),
        ),
        (
            "grey.pgm x.mj2 --frame-rate 1 --icc-profile grey.icc",
            movie(
                (1, 1),
                &Mj2VideoOptions::new(1, FileColor::RestrictedIccProfile(&profile)),
                &grey,
                &plain,
            ),
        ),
        (
            "a.ppm x.mj2 --frame-rate 1 --channels 0=color:3,1=color:2,2=color:1 --levels 2",
            movie(
                (1, 1),
                &Mj2VideoOptions::new(1, FileColor::Srgb).with_channels(&swapped),
                &frames[..1],
                &plain.with_decomposition_levels(2),
            ),
        ),
    ] {
        succeed(&folder, &format!("encode {line}"));
        let name = names(&folder)
            .into_iter()
            .find(|name| name.starts_with('x'));
        let path = folder.join(name.unwrap());
        assert!(fs::read(&path).unwrap() == expected, "{line}");
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn a_frame_may_have_components_that_are_not_alike() {
    let folder = with_pictures("mj2-writing-unlike");
    let codestream = unlike();
    fs::write(folder.join("unlike.j2k"), &codestream).unwrap();
    succeed(
        &folder,
        "encode unlike.j2k unlike.j2k x.mj2 --frame-rate 10 --color srgb",
    );
    let mut expected = Vec::new();
    let mut writer = Mj2Writer::new(&mut expected, &Mj2WriteOptions::new(10)).unwrap();
    let video = Mj2VideoOptions::new(10, FileColor::Srgb);
    let track = writer.add_video_track(&video).unwrap();
    for _ in 0..2 {
        writer
            .write_frame(&mut expected, track, &[&codestream], 1)
            .unwrap();
    }
    writer.finish(&mut expected).unwrap();
    assert!(fs::read(folder.join("x.mj2")).unwrap() == expected);
}

/// The program's own reading of what it wrote.
#[test]
fn a_movie_gives_its_pictures_back() {
    let folder = with_pictures("mj2-round-trip");
    succeed(
        &folder,
        "encode a.ppm b.ppm c.j2c film.mj2 --color srgb --frame-rate 10",
    );
    succeed(&folder, "decode --track 1 --frame all film.mj2 out.ppm");
    succeed(&folder, "decode --track 1 --time 0.25 film.mj2 last.ppm");
    let same = |one: &str, other: &str| {
        let [one, other] = [one, other].map(|name| fs::read(folder.join(name)).unwrap());
        one == other
    };
    assert!(same("a.ppm", "out_0.ppm"));
    assert!(same("b.ppm", "out_1.ppm"));
    assert!(same("c.ppm", "out_2.ppm"));
    assert!(same("c.ppm", "last.ppm"));
    // The codestream is there byte for byte.
    let film = fs::read(folder.join("film.mj2")).unwrap();
    let kept = fs::read(folder.join("c.j2c")).unwrap();
    assert!(film.windows(kept.len()).any(|bytes| bytes == kept));
    // A movie of codestreams alone, one of which has two frames.
    succeed(
        &folder,
        "encode c.j2c c.j2c kept.mj2 --color srgb --frame-rate 1",
    );
    let kept = fs::read(folder.join("kept.mj2")).unwrap();
    assert_eq!(
        Mj2Movie::read(&kept).unwrap().tracks[0].sample_count(),
        Some(2)
    );
}

/// The rate of a movie is also the rate of a profile that its frames keep to.
#[test]
fn a_profile_takes_the_rate_of_the_movie() {
    let folder = folder("mj2-profile");
    let (width, height) = (2048_usize, 8_usize);
    let samples = (0..width * height * 3).flat_map(|at| (at as u16 % 4096).to_be_bytes());
    let header = format!("P6\n{width} {height}\n4095\n");
    let picture = [header.into_bytes(), samples.collect()].concat();
    fs::write(folder.join("frame.ppm"), picture).unwrap();
    let coding = "--profile cinema2k --bytes all --step 0.0625 --code-block 32x32 \
         --precincts 128x128,256x256,256x256,256x256,256x256,256x256 --progression cprl \
         --tile-parts component --tlm --color srgb";
    succeed(
        &folder,
        &format!("encode {coding} --frame-rate 24 frame.ppm film.mj2"),
    );
    let film = fs::read(folder.join("film.mj2")).unwrap();
    // The profile that the codestream states.
    let start = film
        .windows(4)
        .position(|bytes| bytes == [0xff, 0x4f, 0xff, 0x51])
        .unwrap();
    assert_eq!(film[start + 6..start + 8], [0, 3]);
    // At a million frames a second each has a few bytes.
    let message = fail(
        &folder,
        &format!("encode {coding} --frame-rate 1000000 frame.ppm x.mj2"),
    );
    assert!(message.contains("cannot add frame.ppm"), "{message}");
    assert_eq!(names(&folder), ["film.mj2", "frame.ppm"]);
}

#[test]
fn what_makes_no_movie_is_refused_and_leaves_none() {
    let folder = with_pictures("mj2-writing-refused");
    fs::write(
        folder.join("cut.ppm"),
        &fs::read(folder.join("b.ppm")).unwrap()[..200],
    )
    .unwrap();
    fs::write(folder.join("mine.mj2"), "mine").unwrap();
    let small = [b"P6\n4 4\n255\n".as_slice(), &[7; 48]].concat();
    fs::write(folder.join("small.ppm"), small).unwrap();
    let grey = [GeneralEncodeComponent::new(8, false, &[5; 16], 4)];
    let one = GeneralEncodeImage::new(4, 4, &grey);
    let one = emuella_j2k_core::encode_general(&one, &GeneralEncodeOptions::default()).unwrap();
    fs::write(folder.join("one.j2c"), one).unwrap();
    let before = names(&folder);
    let rate = "--frame-rate 10";
    for (line, says) in [
        ("a.ppm x.mj2".to_owned(), "needs a --frame-rate"),
        (
            format!("a.ppm grey.pgm x.mj2 {rate}"),
            "not those of the first frame",
        ),
        (
            format!("a.ppm small.ppm x.mj2 {rate}"),
            "cannot add small.ppm",
        ),
        (format!("a.ppm cut.ppm x.mj2 {rate}"), "cannot read cut.ppm"),
        (format!("a.ppm none.ppm x.mj2 {rate}"), "none.ppm"),
        (format!("c.j2c x.mj2 {rate}"), "choose a --color"),
        (
            format!("a.ppm one.j2c x.mj2 {rate} --color srgb"),
            "cannot add one.j2c",
        ),
        (
            format!("c.j2c c.j2c x.mj2 {rate} --color srgb --step 1"),
            "no option can say how to encode it",
        ),
        (
            format!("c.j2c x.mj2 {rate} --color srgb --fields top-first"),
            "cannot add c.j2c",
        ),
        (format!("a.ppm x.mj2 {rate} --color any-icc"), "any-icc"),
        (format!("a.ppm x.mj2 {rate} --color unspecified"), "color"),
        (
            format!("a.ppm x.mj2 {rate} --xml a.ppm"),
            "--xml is not for",
        ),
        (format!("a.ppm x.mj2 {rate} --repeat 2"), "is for JPX files"),
        (
            format!("a.ppm x.mj2 {rate} --max-output-bytes 100"),
            "cannot add a.ppm",
        ),
        (
            format!("a.ppm x.mj2 {rate} --max-input-samples 100"),
            "cannot read a.ppm",
        ),
        (format!("a.ppm mine.mj2 {rate}"), "mine.mj2"),
        (
            format!("a.ppm small.ppm mine.mj2 {rate} --force"),
            "cannot add small.ppm",
        ),
        (
            format!("a.ppm b.ppm {rate} --format mj2 --force b.ppm"),
            "b.ppm is the input",
        ),
        (format!("a.ppm x.jp2 {rate}"), "--frame-rate is for"),
    ] {
        let message = fail(&folder, &format!("encode {line}"));
        assert!(message.contains(says), "{line}: {message}");
        assert_eq!(names(&folder), before, "{line}");
    }
    assert_eq!(fs::read(folder.join("mine.mj2")).unwrap(), b"mine");
    succeed(&folder, &format!("encode a.ppm mine.mj2 {rate} --force"));
    assert!(Mj2Movie::read(&fs::read(folder.join("mine.mj2")).unwrap()).is_ok());
    // Standard output takes a movie as it is made. Linux has a name for it in
    // every process, which Windows does not.
    #[cfg(target_os = "linux")]
    {
        let output = program(
            &folder,
            &format!("encode a.ppm /dev/stdout --format mj2 --force {rate}"),
        );
        assert!(output.status.success());
        assert!(output.stdout == fs::read(folder.join("mine.mj2")).unwrap());
    }
}
