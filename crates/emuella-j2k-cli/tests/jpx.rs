//! `info` and `decode` of JPX files, on the files that the tests of the other
//! adapters read.

#[allow(dead_code)]
mod common;

use common::{fail, folder, grey_profile, names, program, succeed};
use emuella_j2k_core::{
    ComponentLayout, DecodeMode, DecodeOptions, IccRenderingIntent, Image, ImageData, J2kError,
    JpxCodestreamSource, JpxColorMethod, JpxColorSpecification, JpxComposition, JpxContents,
    JpxFile, JpxFrameLimits, JpxInstruction, JpxInstructionSet, JpxLimits, SampleEndian,
    compose_jpx_thread, decode, decode_jpx_layer, read_jpx, read_jpx_codestream, write_jpx,
};
use std::fs;
use std::path::Path;
use std::process::Output;

mod capi {
    use emuella_j2k_core as emuella_j2k;
    include!("../../emuella-j2k-capi/tests/native/jpx_fixtures.rs");
}

/// Put every file in `folder`.
fn fixtures(folder: &Path) -> Vec<capi::JpxFixture> {
    let fixtures = capi::jpx_fixtures(&grey_profile());
    for fixture in &fixtures {
        write(folder, fixture.name, &fixture.bytes);
    }
    fixtures
}

fn write(folder: &Path, name: &str, bytes: &[u8]) {
    fs::write(folder.join(format!("{name}.jpx")), bytes).unwrap();
}

fn named(name: &str) -> Vec<u8> {
    let mut fixtures = capi::jpx_fixtures(&grey_profile()).into_iter();
    fixtures.find(|one| one.name == name).unwrap().bytes
}

fn read(bytes: &[u8]) -> JpxFile<'_> {
    read_jpx(bytes, &JpxLimits::default()).unwrap()
}

fn rendered() -> DecodeOptions {
    DecodeOptions::default()
        .with_mode(DecodeMode::Rendered)
        .with_target_layout(ComponentLayout::Planar)
}

/// The PGX files that hold `image`.
fn pgx(image: Image) -> Vec<Vec<u8>> {
    let components = image.component_info;
    let ImageData::Planes(planes) = image.data else {
        panic!("planes were asked for");
    };
    let planes = planes.into_iter().enumerate().map(|(index, mut plane)| {
        let format = components[index].sample_format;
        let (width, height) = (components[index].width, components[index].height);
        assert!(!format.signed);
        if format.byte_order == Some(SampleEndian::Little) {
            for sample in plane.as_chunks_mut::<2>().0 {
                sample.swap(0, 1);
            }
        }
        let header = format!("PG ML +{} {width} {height}\n", format.bits_per_sample);
        [header.into_bytes(), plane].concat()
    });
    planes.collect()
}

/// The names that `decode` gives to `count` files.
fn numbered(name: &str, count: usize) -> Vec<String> {
    if count == 1 {
        return vec![format!("{name}.pgx")];
    }
    (0..count)
        .map(|index| format!("{name}_{index}.pgx"))
        .collect()
}

/// Every PGX file in `folder` by its name, which are then removed.
fn taken(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for name in names(folder) {
        if name.ends_with(".pgx") {
            files.push((name.clone(), fs::read(folder.join(&name)).unwrap()));
            fs::remove_file(folder.join(name)).unwrap();
        }
    }
    files
}

/// One line for each rule that `file` breaks, and nothing else.
fn assert_warnings(errors: &str, file: &JpxFile<'_>, line: &str) {
    let lines = errors.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), file.departures().len(), "{line}: {errors}");
    for (line, departure) in lines.iter().zip(file.departures()) {
        let words = [
            "emuella-j2k: warning: ",
            departure.rule.clause(),
            &departure.rule.to_string(),
            &format!("at byte {}", departure.offset),
        ];
        assert!(words.iter().all(|&word| line.contains(word)), "{line}");
        assert_eq!(line.contains("in doubt"), departure.doubt.is_some());
    }
}

/// Run `line`, and compare what it writes to `name` with the library's answer.
fn compare(
    folder: &Path,
    file: &JpxFile<'_>,
    line: &str,
    name: &str,
    expected: Result<Image, J2kError>,
) {
    let output = program(folder, line);
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.stdout.is_empty(), "{line}");
    let written = taken(folder);
    match expected {
        Ok(image) => {
            assert!(output.status.success(), "{line}: {errors}");
            assert_warnings(&errors, file, line);
            let expected = pgx(image);
            let names = numbered(name, expected.len());
            let expected = names.into_iter().zip(expected).collect::<Vec<_>>();
            assert!(written == expected, "{line}");
        }
        Err(error) => {
            assert_eq!(output.status.code(), Some(2), "{line}");
            assert_eq!(written, [], "{line}");
            let (warnings, last) = match errors.trim_end().rsplit_once('\n') {
                Some((warnings, last)) => (warnings, last),
                None => ("", errors.trim_end()),
            };
            assert_warnings(warnings, file, line);
            assert!(last.starts_with("emuella-j2k: cannot decode "), "{last}");
            assert!(last.contains(&error.to_string()), "{line}: {last}");
        }
    }
}

#[test]
fn every_codestream_is_decoded_as_the_library_decodes_it() {
    let folder = folder("jpx-codestreams");
    let mut decoded = 0;
    for fixture in fixtures(&folder) {
        let name = fixture.name;
        let file = read(&fixture.bytes);
        for index in 0..=file.codestreams.len() {
            let line = format!("decode {name}.jpx a.pgx --codestream {index}");
            let expected =
                read_jpx_codestream(&file, index).and_then(|stream| decode(&stream, &rendered()));
            decoded += usize::from(expected.is_ok());
            compare(&folder, &file, &line, "a", expected);
        }
    }
    assert!(decoded > 30, "{decoded}");
}

#[test]
fn every_layer_is_rendered_as_the_library_renders_it() {
    let folder = folder("jpx-layers");
    let mut decoded = 0;
    for fixture in fixtures(&folder) {
        let name = fixture.name;
        let file = read(&fixture.bytes);
        for index in 0..=file.layer_count() {
            let line = format!("decode {name}.jpx a.pgx --layer {index}");
            let expected = decode_jpx_layer(&file, index, &rendered());
            decoded += usize::from(expected.is_ok());
            compare(&folder, &file, &line, "a", expected);
        }
    }
    assert!(decoded > 30, "{decoded}");
}

#[test]
fn every_picture_is_composed_as_the_library_composes_it() {
    let folder = folder("jpx-frames");
    let (mut composed, mut refused) = (0, 0);
    for fixture in fixtures(&folder) {
        let name = fixture.name;
        let file = read(&fixture.bytes);
        for thread in 0..=file.presentation_threads() + 1 {
            let limits = JpxFrameLimits::default();
            let line = format!("decode {name}.jpx a.pgx --thread {thread} --frame");
            let frames = match compose_jpx_thread(&file, thread, &rendered(), &limits) {
                Ok(frames) => frames.collect::<Vec<_>>(),
                Err(error) => {
                    for frame in ["0", "all"] {
                        let line = format!("{line} {frame}");
                        compare(&folder, &file, &line, "a", Err(error.clone()));
                    }
                    continue;
                }
            };
            let count = frames.len();
            let mut expected = Vec::new();
            let mut refusal = None;
            for (index, frame) in frames.into_iter().enumerate() {
                let frame = match frame {
                    Ok(frame) => frame.image,
                    Err(error) => {
                        let line = format!("{line} {index}");
                        compare(&folder, &file, &line, "a", Err(error.clone()));
                        refusal = Some(error);
                        break;
                    }
                };
                let files = pgx(frame.clone());
                assert_eq!(files.len(), 4);
                expected.extend(numbered(&format!("a_{index}"), 4).into_iter().zip(files));
                compare(&folder, &file, &format!("{line} {index}"), "a", Ok(frame));
            }
            if let Some(error) = refusal {
                // The pictures before it are taken away.
                compare(&folder, &file, &format!("{line} all"), "a", Err(error));
                refused += 1;
                continue;
            }
            let output = program(&folder, &format!("{line} all"));
            assert!(output.status.success(), "{line}");
            assert_warnings(&String::from_utf8(output.stderr).unwrap(), &file, &line);
            expected.sort();
            assert!(taken(&folder) == expected, "{line}");
            let output = program(&folder, &format!("{line} {count}"));
            assert_eq!(output.status.code(), Some(2), "{line}");
            let error = String::from_utf8(output.stderr).unwrap();
            assert!(error.contains(&format!("has {count} pictures")), "{error}");
            composed += count;
        }
    }
    assert!(composed > 10 && refused > 0, "{composed}, {refused}");
}

/// Thread 0 is the one that `--frame` takes without `--thread`.
#[test]
fn pictures_are_written_as_rgba() {
    let folder = folder("jpx-rgba");
    fixtures(&folder);
    succeed(&folder, "decode presented.jpx a.png --frame 1");
    succeed(&folder, "decode presented.jpx b.png --frame 1 --thread 0");
    succeed(&folder, "decode presented.jpx c.png --frame all");
    let picture = fs::read(folder.join("a.png")).unwrap();
    assert_eq!(picture, fs::read(folder.join("b.png")).unwrap());
    assert_eq!(picture, fs::read(folder.join("c_1.png")).unwrap());
    let reader = png::Decoder::new(std::io::Cursor::new(picture));
    let reader = reader.read_info().unwrap();
    let info = reader.info();
    assert_eq!((info.width, info.height), (6, 4));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert!(info.srgb.is_some());
}

#[test]
fn a_codestream_is_decoded_in_part_as_a_raw_one_is() {
    let folder = folder("jpx-part");
    let bytes = named("described");
    write(&folder, "in", &bytes);
    let stream = read_jpx_codestream(&read(&bytes), 2).unwrap().into_owned();
    fs::write(folder.join("raw.j2k"), stream).unwrap();
    for options in [
        "--components all",
        "--components 1",
        "--components all --region 1,0,2,2",
        "--components all --reduce 1",
        "--components 1 --tile 0,0 --layers 1",
    ] {
        succeed(&folder, &format!("decode raw.j2k a.pgx {options}"));
        let expected = taken(&folder);
        succeed(
            &folder,
            &format!("decode in.jpx a.pgx --codestream 2 {options}"),
        );
        assert!(
            !expected.is_empty() && taken(&folder) == expected,
            "{options}"
        );
    }
}

#[test]
fn any_icc_profile_of_a_layer_is_rendered_when_an_intent_is_given() {
    let folder = folder("jpx-icc");
    let described = named("described");
    write(&folder, "described", &described);
    let stream = read_jpx_codestream(&read(&described), 1).unwrap();
    let profile = JpxColorMethod::AnyIcc(grey_profile().into());
    let bytes = write_jpx(&JpxContents::new(
        vec![JpxCodestreamSource::new(stream)],
        JpxColorSpecification::new(profile),
    ))
    .unwrap();
    write(&folder, "in", &bytes);
    let error = fail(&folder, "decode in.jpx a.pgx --layer 0");
    assert!(error.contains("--icc-intent renders"), "{error}");
    // A layer that is refused for another reason has no such advice.
    let error = fail(&folder, "decode described.jpx a.pgx --layer 5");
    assert!(!error.contains("--icc-intent"), "{error}");
    let options =
        rendered().with_any_icc_profile(Some(IccRenderingIntent::MediaRelativeColorimetric));
    for (name, bytes, layer) in [("in", &bytes, 0), ("described", &described, 2)] {
        let file = read(bytes);
        let expected = decode_jpx_layer(&file, layer, &options);
        assert!(expected.is_ok());
        let line = format!("decode {name}.jpx a.pgx --layer {layer} --icc-intent relative");
        compare(&folder, &file, &line, "a", expected);
    }
}

#[test]
fn info_describes_a_jpx_file_in_text_and_json() {
    let folder = folder("jpx-info");
    fixtures(&folder);
    for (name, json, text) in [
        (
            "described",
            include_str!("jpx/described.json"),
            include_str!("jpx/described.txt"),
        ),
        (
            "presented",
            include_str!("jpx/presented.json"),
            include_str!("jpx/presented.txt"),
        ),
        (
            "elsewhere",
            include_str!("jpx/elsewhere.json"),
            include_str!("jpx/elsewhere.txt"),
        ),
    ] {
        let line = format!("info --jpx {name}.jpx");
        assert_eq!(succeed(&folder, &line), text, "{line}");
        let line = format!("info --jpx --json {name}.jpx");
        assert_eq!(succeed(&folder, &line), json, "{line}");
    }
}

#[test]
fn broken_rules_are_told_on_standard_error() {
    let folder = folder("jpx-departures");
    for fixture in fixtures(&folder) {
        let file = read(&fixture.bytes);
        for option in ["", " --json"] {
            let line = format!("info --jpx{option} {}.jpx", fixture.name);
            let output = program(&folder, &line);
            assert!(output.status.success(), "{line}");
            assert_warnings(&String::from_utf8(output.stderr).unwrap(), &file, &line);
            let description = String::from_utf8(output.stdout).unwrap();
            for departure in file.departures() {
                let offset = format!("\"offset\": {}", departure.offset);
                assert!(option.is_empty() || description.contains(&offset), "{line}");
            }
        }
    }
}

/// The readers of the other formats leave a JPX file alone, and say which
/// options take it. One that a reader of JP2 can read is read as JP2.
#[test]
fn a_jpx_file_is_read_as_one_when_that_is_asked_for() {
    let folder = folder("jpx-asked");
    fixtures(&folder);
    let error = fail(&folder, "info still.jpx");
    assert!(error.contains("; --jpx describes a JPX file"), "{error}");
    let error = fail(&folder, "decode still.jpx a.png");
    assert!(
        error.contains("; --codestream, --layer or --frame decodes a JPX file"),
        "{error}"
    );
    let text = succeed(&folder, "info jp2_too.jpx");
    assert!(text.contains("JP2"), "{text}");
    succeed(&folder, "decode jp2_too.jpx a.pgx");
    let as_jp2 = taken(&folder);
    succeed(&folder, "decode jp2_too.jpx a.pgx --layer 0");
    assert!(taken(&folder) == as_jp2);
    // What is in no format has no such advice.
    fs::write(folder.join("noise"), "noise").unwrap();
    for line in ["info noise", "decode noise a.png"] {
        assert!(!fail(&folder, line).contains("JPX"), "{line}");
    }
    for line in ["info --jpx noise", "decode noise a.png --layer 0"] {
        fail(&folder, line);
    }
}

#[test]
fn a_file_of_more_boxes_than_the_limit_is_refused() {
    let folder = folder("jpx-limit");
    fixtures(&folder);
    for line in [
        "info --jpx --max-boxes 4 presented.jpx",
        "decode presented.jpx a.png --max-boxes 4 --layer 0",
    ] {
        let error = fail(&folder, line);
        assert!(error.contains("box"), "{error}");
    }
    succeed(&folder, "info --jpx --max-boxes 1000 presented.jpx");
    let error = fail(
        &folder,
        "decode presented.jpx a.png --layer 0 --max-output-samples 5",
    );
    assert!(error.contains("sample"), "{error}");
    let error = fail(&folder, "info --max-boxes 4 presented.jpx");
    assert!(error.contains("--max-boxes needs --jpx"), "{error}");
    assert_eq!(
        names(&folder)
            .iter()
            .filter(|name| name.ends_with("png"))
            .count(),
        0
    );
}

/// Codestreams that say nothing of their own have the defaults of the file, so
/// each has as many components as the default does.
#[test]
fn a_description_does_not_outgrow_the_program() {
    let folder = folder("jpx-amplified");
    // Of the file of one codestream, make one of many without any contents.
    let mut bytes = named("still");
    let components = 16_384_u16;
    let ihdr = bytes.windows(4).position(|one| one == b"ihdr").unwrap();
    bytes[ihdr + 12..ihdr + 14].copy_from_slice(&components.to_be_bytes());
    for _ in 0..100 {
        bytes.extend([&8_u32.to_be_bytes()[..], b"jp2c"].concat());
    }
    write(&folder, "in", &bytes);
    assert_eq!(read(&bytes).codestreams.len(), 101);
    let error = fail(&folder, "info --jpx in.jpx");
    assert!(error.contains("more than 1048576 items"), "{error}");
}

/// Write `in.jpx`, a presentation that goes on for ever.
fn write_endless(folder: &Path) {
    let source = named("described");
    let stream = read_jpx_codestream(&read(&source), 6).unwrap();
    let mut contents = JpxContents::new(
        vec![JpxCodestreamSource::new(stream)],
        JpxColorSpecification::enumerated(16),
    );
    let instruction = JpxInstruction::default()
        .with_life(Some(1))
        .with_next_use(1);
    let set = JpxInstructionSet::new(&[instruction]).unwrap();
    let set = set.with_repeats(None).with_tick(1);
    contents.composition = Some(JpxComposition::new(1, 1, vec![set]));
    write(folder, "in", &write_jpx(&contents).unwrap());
}

#[test]
fn a_picture_of_an_endless_presentation_can_be_had() {
    let folder = folder("jpx-endless-one");
    write_endless(&folder);
    succeed(&folder, "decode in.jpx a.png --frame 70000");
    assert_eq!(names(&folder), ["a.png", "in.jpx"]);
}

/// Storing so many files takes minutes, so their names are links to a device.
/// This is for Unix alone, where every user may make links: on Windows that
/// takes a right.
#[cfg(unix)]
#[test]
fn an_endless_presentation_is_not_written_for_ever() {
    let folder = folder("jpx-endless");
    write_endless(&folder);
    let links = folder.join("links");
    fs::create_dir(&links).unwrap();
    for index in 0..=1 << 16 {
        let link = links.join(format!("a_{index}.png"));
        std::os::unix::fs::symlink("/dev/null", link).unwrap();
    }
    let error = fail(&folder, "decode in.jpx links/a.png --frame all --force");
    assert!(error.contains("more than 65536 pictures"), "{error}");
    assert_eq!(names(&links).len(), (1 << 16) + 1);
    assert_eq!(names(&folder), ["in.jpx", "links"]);
    fs::remove_dir_all(links).unwrap();
}

#[test]
fn pictures_replace_no_file_without_being_told_to() {
    let folder = folder("jpx-replace");
    fixtures(&folder);
    fs::write(folder.join("a_1.png"), "mine").unwrap();
    let error = fail(&folder, "decode presented.jpx a.png --frame all");
    assert!(error.contains("a_1.png exists; --force"), "{error}");
    // The first picture was written before that, and is taken away.
    let kept = |folder: &Path| {
        let names = names(folder).into_iter();
        names
            .filter(|name| !name.ends_with(".jpx"))
            .collect::<Vec<_>>()
    };
    assert_eq!(kept(&folder), ["a_1.png"]);
    assert_eq!(fs::read(folder.join("a_1.png")).unwrap(), b"mine");
    succeed(&folder, "decode presented.jpx a.png --frame all --force");
    assert!(kept(&folder).len() > 2);
    assert_ne!(fs::read(folder.join("a_1.png")).unwrap(), b"mine");
}

/// A file that is cut short or changed is described, decoded or refused, and
/// leaves no picture when it is refused.
#[test]
fn a_damaged_file_is_read_or_refused() {
    let folder = folder("jpx-damaged");
    let check = |output: Output, line: &str, what: &str| {
        let errors = String::from_utf8_lossy(&output.stderr);
        let code = output.status.code();
        assert!(matches!(code, Some(0 | 2)), "{what}: {line}: {errors}");
        assert!(!errors.contains("panicked"), "{what}: {line}: {errors}");
        assert_eq!(
            taken(&folder).is_empty(),
            !line.starts_with("decode") || code == Some(2)
        );
    };
    for name in ["described", "presented"] {
        let bytes = named(name);
        let cut = (0..bytes.len())
            .step_by(97)
            .map(|end| (format!("{name} cut at {end}"), bytes[..end].to_vec()));
        let changed = (0..bytes.len()).step_by(41).map(|at| {
            let mut changed = bytes.clone();
            changed[at] ^= 0xFF;
            (format!("{name} changed at {at}"), changed)
        });
        for (what, bytes) in cut.chain(changed) {
            write(&folder, "in", &bytes);
            for line in [
                "info --jpx --json in.jpx",
                "info --jpx in.jpx",
                "decode in.jpx a.pgx --codestream 0 --components all",
                "decode in.jpx a.pgx --layer 1",
                "decode in.jpx a.pgx --frame all",
            ] {
                check(program(&folder, line), line, &what);
            }
        }
    }
}
