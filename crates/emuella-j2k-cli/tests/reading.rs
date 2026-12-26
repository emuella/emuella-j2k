//! `info` and `decode` as a user runs them, on files that the codec writes.

mod common;

use common::{
    HEIGHT, HT, WIDTH, components, fail, folder, grey_profile, interleaved, names, pixmap, plane,
    planes, program, succeed,
};
use emuella_j2k_core::{
    ColorCodePoints, ComponentLayout, ComponentSelection, DecodeMode, DecodeOptions, FileColor,
    FileFormat, FileMetadata, FileWriteOptions, GeneralEncodeBlockCoder, GeneralEncodeComponent,
    GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GridResolution, IccRenderingIntent, Image, ImageData,
    PartialDecodeOptions, ProgressionOrder, Region, ResolutionInfo, ResolutionLevel, TileSelection,
    decode, decode_partial, decode_rendered_partial, encode_general, encode_general_file,
    encode_general_with,
};
#[cfg(unix)]
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::process::Command;

fn options() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_decomposition_levels(2)
}

fn file(planes: &[Vec<u8>], write: &FileWriteOptions<'_>) -> Vec<u8> {
    encode_general_file(
        &GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components(planes)),
        &options().with_block_coder(match write.format {
            FileFormat::Jph => HT,
            _ => GeneralEncodeBlockCoder::Classic,
        }),
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        write,
    )
    .unwrap()
}

fn srgb_file() -> Vec<u8> {
    file(
        &planes(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb),
    )
}

/// A codestream of three layers in tiles of 16 by 16.
fn layered_codestream() -> Vec<u8> {
    let planes = planes();
    encode_general_with(
        &GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components(&planes)),
        &options().with_tile_size(16, 16),
        &GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[7, 13, 255])),
        &GeneralEncodeControl::default(),
    )
    .unwrap()
}

fn planes_of(image: Image) -> Vec<Vec<u8>> {
    match image.data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(_) => panic!("planes were asked for"),
    }
}

fn png_samples(path: &Path) -> (png::ColorType, png::BitDepth, bool, Vec<u8>) {
    let file = std::io::BufReader::new(fs::File::open(path).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut samples = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut samples).unwrap();
    let info = reader.info();
    (
        info.color_type,
        info.bit_depth,
        info.srgb.is_some(),
        samples,
    )
}

/// Code points of a JPH file are rendered as sRGB, which the PNG file says.
#[test]
fn colour_code_points_are_rendered_as_srgb() {
    let folder = folder("code-points");
    let write = |name: &str, points| {
        let options = FileWriteOptions::new(FileFormat::Jph, FileColor::CodePoints(points));
        fs::write(folder.join(name), file(&planes(), &options)).unwrap();
    };
    write("in.jph", ColorCodePoints::new(1, 13, 0, true));
    assert_eq!(succeed(&folder, "decode in.jph a.png"), "");
    assert_eq!(
        png_samples(&folder.join("a.png")),
        (
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            true,
            interleaved(&planes())
        )
    );
    write("pq.jph", ColorCodePoints::new(9, 16, 9, false));
    let error = fail(&folder, "decode pq.jph b.png");
    assert!(error.contains("TransferCharacteristics 16"), "{error}");
    assert!(error.contains("--components all"), "{error}");
    // The components fit a PNG, but three of them cannot go in a PGM.
    succeed(&folder, "decode pq.jph b.png --components all");
    for options in [
        "b.pgm",
        "c.png --icc-intent perceptual",
        "c.png --max-output-samples 1",
    ] {
        let error = fail(&folder, &format!("decode pq.jph {options}"));
        assert!(!error.contains("--components all"), "{options}: {error}");
    }
}

#[test]
fn a_file_is_rendered_to_each_format() {
    let folder = folder("each-format");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    for line in ["in.jp2 a.ppm", "in.jp2 a.png", "in.jp2 a.pgx"] {
        assert_eq!(succeed(&folder, &format!("decode {line}")), "");
    }
    let expected = interleaved(&planes());
    assert_eq!(
        pixmap(&folder.join("a.ppm"), "P6", WIDTH as u32, HEIGHT as u32),
        expected
    );
    assert_eq!(
        png_samples(&folder.join("a.png")),
        (png::ColorType::Rgb, png::BitDepth::Eight, true, expected)
    );
    assert_eq!(
        names(&folder),
        ["a.png", "a.ppm", "a_0.pgx", "a_1.pgx", "a_2.pgx", "in.jp2"]
    );
    for (index, plane) in planes().iter().enumerate() {
        let written = fs::read(folder.join(format!("a_{index}.pgx"))).unwrap();
        let header = format!("PG ML +8 {WIDTH} {HEIGHT}\n");
        assert!(written == [header.as_bytes(), plane].concat(), "{index}");
    }
}

#[test]
fn components_regions_tiles_reductions_and_layers_reach_the_codec() {
    let folder = folder("selections");
    let codestream = layered_codestream();
    fs::write(folder.join("in.j2k"), &codestream).unwrap();
    let base = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Planar);
    let region = Region {
        x: 7,
        y: 3,
        width: 21,
        height: 13,
    };
    let half = ResolutionLevel::Reduced { discard_levels: 1 };
    let one = ComponentSelection::Indices(vec![1]);
    let tile = TileSelection {
        tile_x: 1,
        tile_y: 1,
    };
    let cases = [
        ("--components all", base.clone(), (40, 24)),
        (
            "--components 1",
            base.clone().with_components(one.clone()),
            (40, 24),
        ),
        (
            "--components all --region 7,3,21,13",
            base.clone().with_region(Some(region)),
            (21, 13),
        ),
        (
            "--components all --reduce 1",
            base.clone().with_resolution(half),
            (20, 12),
        ),
        (
            "--components 1 --tile 1,1 --layers 1",
            base.clone()
                .with_components(one)
                .with_tile(Some(tile))
                .with_max_quality_layers(Some(1)),
            (16, 8),
        ),
        (
            "--components all --region=7,3,21,13 --reduce=1 --layers=2",
            base.with_region(Some(region))
                .with_resolution(half)
                .with_max_quality_layers(Some(2)),
            (10, 6),
        ),
    ];
    let mut seen = Vec::new();
    for (index, (line, options, (width, height))) in cases.iter().enumerate() {
        let expected = planes_of(decode_partial(&codestream, options).unwrap());
        succeed(&folder, &format!("decode {line} in.j2k {index}.pnm"));
        let magic = if expected.len() == 1 { "P5" } else { "P6" };
        let written = pixmap(&folder.join(format!("{index}.pnm")), magic, *width, *height);
        assert_eq!(written, interleaved(&expected), "{line}");
        assert!(!seen.contains(&written), "{line} shows no difference");
        seen.push(written);
    }
}

#[test]
fn numbered_files_carry_the_components_own_numbers() {
    let folder = folder("numbers");
    fs::write(folder.join("in.j2k"), layered_codestream()).unwrap();
    succeed(&folder, "decode in.j2k a.pgx --components 2,0");
    succeed(&folder, "decode in.j2k b.pgx --components 2");
    assert_eq!(names(&folder), ["a_0.pgx", "a_2.pgx", "b.pgx", "in.j2k"]);
    assert_eq!(
        fs::read(folder.join("a_2.pgx")).unwrap(),
        fs::read(folder.join("b.pgx")).unwrap()
    );
    assert!(
        fs::read(folder.join("b.pgx"))
            .unwrap()
            .ends_with(&planes()[2])
    );
}

#[test]
fn any_icc_profile_is_rendered_when_an_intent_is_given() {
    let folder = folder("profile");
    let profile = grey_profile();
    let color = FileColor::AnyIccProfile(&profile);
    let input = file(&[plane(0)], &FileWriteOptions::new(FileFormat::Jph, color));
    fs::write(folder.join("in.jph"), &input).unwrap();
    let error = fail(&folder, "decode in.jph a.png");
    assert!(error.contains("--icc-intent renders"), "{error}");
    assert_eq!(names(&folder), ["in.jph"]);
    let text = succeed(&folder, "info in.jph");
    let decodes = "Decodes         rendered with --icc-intent, and as components\n";
    assert!(text.contains(decodes), "{text}");
    let json = succeed(&folder, "info --json in.jph");
    assert!(
        json.contains("\"rendered\": true,\n    \"rendered_error\": null,\n    \"needs_icc_intent\": true,\n    \"components\": true"),
        "{json}"
    );

    let rendered = |options: DecodeOptions| {
        let options = options
            .with_mode(DecodeMode::Rendered)
            .with_target_layout(ComponentLayout::Planar);
        interleaved(&planes_of(decode(&input, &options).unwrap()))
    };
    let relative = DecodeOptions::default()
        .with_any_icc_profile(Some(IccRenderingIntent::MediaRelativeColorimetric));
    for (line, options) in [
        ("--icc-intent relative", relative.clone()),
        (
            "--icc-intent relative --black-point-compensation",
            relative.with_icc_black_point_compensation(true),
        ),
    ] {
        succeed(&folder, &format!("decode --force in.jph a.png {line}"));
        assert_eq!(
            png_samples(&folder.join("a.png")),
            (
                png::ColorType::Rgb,
                png::BitDepth::Eight,
                true,
                rendered(options)
            )
        );
    }
    // So is a part of it.
    let error = fail(&folder, "decode in.jph b.png --region 2,3,8,4");
    assert!(error.contains("--icc-intent renders"), "{error}");
    // No option gives what the image does not have.
    for selection in ["--region 900,0,1,1", "--reduce 33"] {
        let error = fail(&folder, &format!("decode in.jph b.png {selection}"));
        assert!(!error.contains("--components"), "{error}");
        assert!(!error.contains("--icc-intent"), "{error}");
    }
    succeed(
        &folder,
        "decode in.jph b.ppm --region 2,3,8,4 --icc-intent relative",
    );
    let relative = DecodeOptions::default()
        .with_any_icc_profile(Some(IccRenderingIntent::MediaRelativeColorimetric));
    assert_eq!(
        pixmap(&folder.join("b.ppm"), "P6", 8, 4),
        part_of(&rendered(relative), 2, 3, 8, 4)
    );
    // The stored samples are not those of the rendering.
    succeed(&folder, "decode in.jph a.pgm --components all");
    assert_eq!(
        pixmap(&folder.join("a.pgm"), "P5", WIDTH as u32, HEIGHT as u32),
        plane(0)
    );
}

#[test]
fn an_icc_profile_is_listed_and_written_as_it_is() {
    let folder = folder("profile-bytes");
    let profile = grey_profile();
    let size = profile.len();
    for (name, format, color, method) in [
        (
            "a.jp2",
            FileFormat::Jp2,
            FileColor::RestrictedIccProfile(&profile),
            "restricted_icc",
        ),
        (
            "a.jph",
            FileFormat::Jph,
            FileColor::AnyIccProfile(&profile),
            "any_icc",
        ),
    ] {
        let input = file(&[plane(0)], &FileWriteOptions::new(format, color));
        fs::write(folder.join(name), &input).unwrap();
        let line = format!("ICC profile 0   {method}, {size} bytes\n");
        let text = succeed(&folder, &format!("info {name}"));
        assert!(text.contains(&line), "{text}");
        let json = succeed(&folder, &format!("info --json {name}"));
        let member = format!(
            "\"icc_profiles\": [\n    {{\n      \"specification\": 0,\n      \"method\": \"{method}\",\n      \"bytes\": {size}\n    }}\n  ],\n  \"icc_profiles_error\": null"
        );
        assert!(json.contains(&member), "{json}");
        succeed(
            &folder,
            &format!("decode {name} {name}.icc --icc-profile 0"),
        );
        assert_eq!(
            fs::read(folder.join(format!("{name}.icc"))).unwrap(),
            profile
        );
    }
    let error = fail(&folder, "decode a.jp2 a.jp2.icc --icc-profile 0");
    assert!(error.contains("--force"), "{error}");
    succeed(&folder, "decode a.jp2 a.jp2.icc --icc-profile 0 --force");

    // Nothing is written for a file without the profile that is asked for, or
    // for a damaged one.
    let color = FileColor::Srgb;
    let srgb = file(&[plane(0), plane(1), plane(2)], &{
        FileWriteOptions::new(FileFormat::Jp2, color)
    });
    fs::write(folder.join("srgb.jp2"), srgb).unwrap();
    let whole = fs::read(folder.join("a.jp2")).unwrap();
    let start = whole.windows(4).position(|kind| kind == b"colr").unwrap();
    fs::write(folder.join("cut.jp2"), &whole[..start + 100]).unwrap();
    let codestream = whole.windows(4).position(|kind| kind == b"jp2c").unwrap();
    fs::write(folder.join("raw.j2k"), &whole[codestream + 4..]).unwrap();
    let before = names(&folder);
    for (line, message) in [
        ("srgb.jp2 b.icc --icc-profile 0", "it has none"),
        (
            "a.jp2 b.icc --icc-profile 1",
            "box 1 holds none, and these do: 0",
        ),
        ("cut.jp2 b.icc --icc-profile 0", "truncated"),
        ("raw.j2k b.icc --icc-profile 0", "unsupported"),
    ] {
        let error = fail(&folder, &format!("decode {line}"));
        assert!(error.contains("cannot take the ICC profile of"), "{error}");
        assert!(error.contains(message), "{error}");
    }
    assert_eq!(names(&folder), before);
}

#[test]
fn no_file_is_replaced_without_being_told_to() {
    let folder = folder("overwriting");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    fs::write(folder.join("a.ppm"), "mine").unwrap();
    // One of three files is enough to write none.
    fs::write(folder.join("a_1.pgx"), "mine").unwrap();
    let before = names(&folder);
    for (output, exists) in [("a.ppm", "a.ppm"), ("a.pgx", "a_1.pgx")] {
        let error = fail(&folder, &format!("decode in.jp2 {output}"));
        assert_eq!(
            error,
            format!("emuella-j2k: {exists} exists; --force replaces it\n")
        );
        assert_eq!(fs::read(folder.join(exists)).unwrap(), b"mine");
    }
    assert_eq!(names(&folder), before);

    succeed(&folder, "decode in.jp2 a.ppm --force");
    succeed(&folder, "decode in.jp2 a.pgx --force");
    assert_eq!(
        pixmap(&folder.join("a.ppm"), "P6", WIDTH as u32, HEIGHT as u32),
        interleaved(&planes())
    );
    assert_ne!(fs::read(folder.join("a_1.pgx")).unwrap(), b"mine");

    // The input is never an output, by any name.
    fs::create_dir(folder.join("sub")).unwrap();
    let error = fail(&folder, "decode --force --format png in.jp2 sub/../in.jp2");
    assert!(error.contains("is the input"), "{error}");
    assert_eq!(fs::read(folder.join("in.jp2")).unwrap(), srgb_file());
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_nowhere_is_a_file_that_exists() {
    let folder = folder("links");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    std::os::unix::fs::symlink("elsewhere", folder.join("a.ppm")).unwrap();
    assert!(fail(&folder, "decode in.jp2 a.ppm").contains("exists"));
    assert!(!folder.join("elsewhere").exists());
}

#[cfg(unix)]
#[test]
fn replacing_a_file_changes_no_other_name_of_it() {
    let folder = folder("other-names");
    let input = srgb_file();
    let picture = interleaved(&planes());
    let written = |name: &str| pixmap(&folder.join(name), "P6", WIDTH as u32, HEIGHT as u32);
    fs::write(folder.join("in.jp2"), &input).unwrap();
    fs::hard_link(folder.join("in.jp2"), folder.join("a.ppm")).unwrap();
    fs::write(folder.join("mine"), "mine").unwrap();
    std::os::unix::fs::symlink("mine", folder.join("b.ppm")).unwrap();
    std::os::unix::fs::symlink("in.jp2", folder.join("c.ppm")).unwrap();
    for name in ["a.ppm", "b.ppm"] {
        succeed(&folder, &format!("decode --force in.jp2 {name}"));
        assert_eq!(written(name), picture);
    }
    assert!(fail(&folder, "decode --force in.jp2 c.ppm").contains("is the input"));
    assert_eq!(fs::read(folder.join("in.jp2")).unwrap(), input);
    assert_eq!(fs::read(folder.join("mine")).unwrap(), b"mine");
    assert_eq!(
        names(&folder),
        ["a.ppm", "b.ppm", "c.ppm", "in.jp2", "mine"]
    );
}

#[test]
fn a_failed_replacement_keeps_every_file() {
    let folder = folder("failed-replacement");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    fs::write(folder.join("a_0.pgx"), "mine").unwrap();
    // The last of three files cannot be written.
    fs::create_dir(folder.join("a_2.pgx")).unwrap();
    let error = fail(&folder, "decode --force in.jp2 a.pgx");
    assert!(error.contains("cannot write a_2.pgx"), "{error}");
    assert_eq!(fs::read(folder.join("a_0.pgx")).unwrap(), b"mine");
    assert_eq!(names(&folder), ["a_0.pgx", "a_2.pgx", "in.jp2"]);
}

/// Names do not depend on case, a backslash divides them and `NUL` is a device.
#[cfg(windows)]
#[test]
fn paths_are_those_of_windows() {
    let folder = folder("windows-paths");
    let input = srgb_file();
    fs::write(folder.join("in.jp2"), &input).unwrap();
    fs::create_dir(folder.join("sub")).unwrap();
    for name in ["IN.JP2", r"SUB\..\In.jp2", r".\in.jp2", "in.jp2."] {
        let line = format!("decode --format pnm in.jp2 {name}");
        assert!(fail(&folder, &line).contains("exists"), "{name}");
        let error = fail(&folder, &format!("{line} --force"));
        assert!(error.contains("is the input"), "{name}: {error}");
    }
    assert_eq!(fs::read(folder.join("in.jp2")).unwrap(), input);

    succeed(&folder, r"decode .\in.jp2 sub\a.ppm");
    succeed(&folder, r"decode IN.JP2 Sub\b.pgx");
    assert_eq!(
        pixmap(&folder.join("sub/a.ppm"), "P6", WIDTH as u32, HEIGHT as u32),
        interleaved(&planes())
    );
    let written = ["a.ppm", "b_0.pgx", "b_1.pgx", "b_2.pgx"];
    assert_eq!(names(&folder.join("sub")), written);

    for name in ["NUL", r"\\.\NUL"] {
        let line = format!("decode --format pnm in.jp2 {name}");
        assert!(fail(&folder, &line).contains("exists"), "{name}");
        assert!(succeed(&folder, &format!("{line} --force")).is_empty());
    }
    assert_eq!(names(&folder), ["in.jp2", "sub"]);
}

/// Windows refuses to replace a file that is marked as read-only, or that
/// another program keeps to itself.
#[cfg(windows)]
#[test]
fn a_file_that_windows_keeps_is_not_replaced() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = folder("windows-kept");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    for name in ["marked.ppm", "open.ppm", "shared.ppm"] {
        fs::write(folder.join(name), "mine").unwrap();
    }
    let marked = folder.join("marked.ppm");
    let mut permissions = fs::metadata(&marked).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&marked, permissions).unwrap();
    let open = |name: &str, share: u32| {
        let mut options = fs::OpenOptions::new();
        let file = options.read(true).share_mode(share).open(folder.join(name));
        file.unwrap()
    };
    // Others may read the one, and also write, rename and delete the other.
    let kept = open("open.ppm", 1);
    let shared = open("shared.ppm", 7);
    for name in ["marked.ppm", "open.ppm"] {
        let error = fail(&folder, &format!("decode --force in.jp2 {name}"));
        assert!(error.contains(&format!("cannot write {name}")), "{error}");
        assert_eq!(fs::read(folder.join(name)).unwrap(), b"mine");
    }
    succeed(&folder, "decode --force in.jp2 shared.ppm");
    drop((kept, shared));
    succeed(&folder, "decode --force in.jp2 open.ppm");
    for name in ["open.ppm", "shared.ppm"] {
        assert_eq!(
            pixmap(&folder.join(name), "P6", WIDTH as u32, HEIGHT as u32),
            interleaved(&planes())
        );
    }
    assert_eq!(
        names(&folder),
        ["in.jp2", "marked.ppm", "open.ppm", "shared.ppm"]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn output_that_cannot_be_written_is_an_error_and_a_device_is_kept() {
    let folder = folder("output-errors");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    for line in ["info in.jp2", "info --help", "decode --help", "--help"] {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
            .args(line.split_whitespace())
            .current_dir(&folder)
            .stdout(full)
            .output()
            .unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{line}: {errors}");
        assert!(
            errors.starts_with("emuella-j2k: cannot write to standard output"),
            "{line}: {errors}"
        );
    }
    let error = fail(&folder, "decode --force --format pnm in.jp2 /dev/full");
    assert!(error.contains("cannot write /dev/full"), "{error}");
    assert!(Path::new("/dev/full").exists());
    assert!(succeed(&folder, "decode --force --format pnm in.jp2 /dev/null").is_empty());
}

/// `--force` onto standard output reaches the file that the shell opened,
/// where its text stands, and puts no other in its place.
#[cfg(target_os = "linux")]
#[test]
fn a_picture_for_standard_output_goes_to_its_file() {
    use std::io::Write;
    let folder = folder("standard-output");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    std::os::unix::fs::symlink("/dev/stdout", folder.join("link.ppm")).unwrap();
    succeed(&folder, "decode in.jp2 a.ppm");
    let picture = fs::read(folder.join("a.ppm")).unwrap();
    for output in ["/dev/stdout", "link.ppm", "out"] {
        let path = folder.join("out");
        let mut out = fs::File::create(&path).unwrap();
        out.write_all(b"before").unwrap();
        let status = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
            .args(["decode", "--force", "--format", "pnm", "in.jp2", output])
            .current_dir(&folder)
            .stdout(out)
            .status()
            .unwrap();
        assert!(status.success(), "{output}");
        let written = fs::read(&path).unwrap();
        assert!(written == [b"before", &picture[..]].concat(), "{output}");
        assert_eq!(names(&folder), ["a.ppm", "in.jp2", "link.ppm", "out"]);
    }
    assert!(Path::new("/dev/stdout").is_symlink());
    assert!(folder.join("link.ppm").is_symlink());
}

#[cfg(unix)]
#[test]
fn a_replaced_file_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let folder = folder("modes");
    fs::write(folder.join("in.jp2"), srgb_file()).unwrap();
    for name in ["a_0.pgx", "a_1.pgx", "a_2.pgx"] {
        fs::write(folder.join(name), "mine").unwrap();
    }
    let modes = [0o600, 0o444, 0o666];
    for (index, mode) in modes.into_iter().enumerate() {
        let path = folder.join(format!("a_{index}.pgx"));
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    succeed(&folder, "decode --force in.jp2 a.pgx");
    for (index, mode) in modes.into_iter().enumerate() {
        let path = folder.join(format!("a_{index}.pgx"));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            mode
        );
        assert!(fs::read(path).unwrap().starts_with(b"PG ML"));
    }
}

/// The part of `pixels`, of rows of 40 and three samples each, that is in a
/// region.
fn part_of(pixels: &[u8], x: usize, y: usize, width: usize, height: usize) -> Vec<u8> {
    let rows = pixels.as_chunks::<{ WIDTH * 3 }>().0;
    rows[y..y + height]
        .iter()
        .flat_map(|row| &row[x * 3..(x + width) * 3])
        .copied()
        .collect()
}

#[test]
fn part_of_a_picture_is_rendered_as_in_the_whole() {
    let folder = folder("rendered-parts");
    let small = |seed: usize| {
        let plane = plane(seed);
        let rows = plane.as_chunks::<WIDTH>().0.iter().step_by(2);
        rows.flat_map(|row| row.iter().copied().step_by(2))
            .collect()
    };
    let planes: [Vec<u8>; 3] = [plane(0), small(1), small(2)];
    let components = [
        GeneralEncodeComponent::new(8, false, &planes[0], WIDTH),
        GeneralEncodeComponent::new(8, false, &planes[1], WIDTH / 2).with_separation(2, 2),
        GeneralEncodeComponent::new(8, false, &planes[2], WIDTH / 2).with_separation(2, 2),
    ];
    let sycc = encode_general_file(
        &GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components),
        &options().with_tile_size(16, 16),
        &GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[7, 255])),
        &GeneralEncodeControl::default(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Sycc),
    )
    .unwrap();
    for (input, bytes) in [
        ("in.jp2", srgb_file()),
        ("in.j2k", layered_codestream()),
        ("sycc.jp2", sycc),
    ] {
        fs::write(folder.join(input), &bytes).unwrap();
        succeed(&folder, &format!("decode {input} whole.ppm --force"));
        let whole = pixmap(&folder.join("whole.ppm"), "P6", WIDTH as u32, HEIGHT as u32);
        succeed(
            &folder,
            &format!("decode {input} a.ppm --force --region 3,5,9,6"),
        );
        assert_eq!(
            pixmap(&folder.join("a.ppm"), "P6", 9, 6),
            part_of(&whole, 3, 5, 9, 6),
            "{input}"
        );
        if input != "in.jp2" {
            succeed(&folder, &format!("decode {input} a.ppm --force --tile 1,1"));
            assert_eq!(
                pixmap(&folder.join("a.ppm"), "P6", 16, 8),
                part_of(&whole, 16, 16, 16, 8),
                "{input}"
            );
        }
        let half = ResolutionLevel::Reduced { discard_levels: 1 };
        let base = PartialDecodeOptions::default().with_target_layout(ComponentLayout::Interleaved);
        for (option, options, (width, height)) in [
            ("--reduce 1", base.clone().with_resolution(half), (20, 12)),
            (
                "--layers 1",
                base.clone().with_max_quality_layers(Some(1)),
                (40, 24),
            ),
            (
                "--reduce 1 --layers 1 --region 3,5,9,6",
                base.with_resolution(half)
                    .with_max_quality_layers(Some(1))
                    .with_region(Some(Region {
                        x: 3,
                        y: 5,
                        width: 9,
                        height: 6,
                    })),
                (4, 3),
            ),
        ] {
            let image = decode_rendered_partial(&bytes, &options).unwrap();
            let ImageData::Interleaved(expected) = image.data else {
                panic!("pixels were asked for");
            };
            succeed(&folder, &format!("decode {input} a.ppm --force {option}"));
            let written = pixmap(&folder.join("a.ppm"), "P6", width, height);
            assert_eq!(written, expected, "{input} {option}");
        }
    }
}

#[test]
fn a_refused_request_leaves_no_file() {
    let folder = folder("refusals");
    let input = srgb_file();
    fs::write(folder.join("in.jp2"), &input).unwrap();
    fs::write(folder.join("cut.jp2"), &input[..input.len() - 40]).unwrap();
    fs::write(folder.join("empty"), []).unwrap();
    fs::write(folder.join("noise"), "not an image").unwrap();
    let plane = vec![0; WIDTH * HEIGHT * 2];
    let mut subsampled = vec![
        GeneralEncodeComponent::new(12, true, &plane, WIDTH * 2),
        GeneralEncodeComponent::new(8, false, &plane, WIDTH / 2).with_separation(2, 2),
        GeneralEncodeComponent::new(8, false, &plane, WIDTH / 2).with_separation(2, 2),
    ];
    let write = |name: &str, components: &[GeneralEncodeComponent<'_>]| {
        let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, components);
        let codestream = encode_general(&image, &options()).unwrap();
        fs::write(folder.join(name), codestream).unwrap();
    };
    write("mixed.j2k", &subsampled);
    subsampled.truncate(1);
    write("signed.j2k", &subsampled);
    let before = names(&folder);
    for (line, message) in [
        ("decode missing.jp2 a.png", "cannot read missing.jp2"),
        ("decode empty a.png", "cannot decode empty"),
        ("decode noise a.png", "cannot decode noise"),
        ("decode cut.jp2 a.png", "cannot decode cut.jp2"),
        ("decode in.jp2 a.pgm", ".pgm file holds one component"),
        (
            "decode in.jp2 a.ppm --components 0",
            ".pgm file holds one component",
        ),
        ("decode in.jp2 a.png --components 0,1", "these 2 components"),
        ("decode in.jp2 a.png --components 3", "cannot decode"),
        ("decode in.jp2 a.png --components 0,0", "cannot decode"),
        (
            "decode in.jp2 a.png --components all --region 39,0,2,1",
            "cannot decode",
        ),
        (
            "decode in.jp2 a.png --components all --tile 1,0",
            "cannot decode",
        ),
        (
            "decode in.jp2 a.png --components all --reduce 3",
            "cannot decode",
        ),
        (
            "decode in.jp2 a.png --components all --region 0,0,8,8 --tile 0,0",
            "cannot decode",
        ),
        ("decode in.jp2 a.png --layers 0", "cannot decode"),
        ("decode in.jp2 a.png --region 39,0,2,1", "cannot decode"),
        ("decode in.jp2 a.png --tile 1,0", "cannot decode"),
        ("decode in.jp2 a.png --reduce 3", "cannot decode"),
        ("decode in.jp2 a.png --max-output-samples 2879", "2879"),
        ("decode mixed.j2k a.png --components all", "differ in size"),
        ("decode signed.j2k a.png --components 0", "signed"),
        ("decode in.jp2 missing/a.png", "cannot write missing/a.png"),
        ("info missing.jp2", "cannot read missing.jp2"),
        ("info empty", "cannot describe empty"),
        ("info noise", "cannot describe noise"),
        ("info", "info needs an INPUT"),
        ("info in.jp2 in.jp2", "info takes one INPUT"),
        ("info --xml in.jp2", "no option \"--xml\""),
        ("info --json --json in.jp2", "given twice"),
    ] {
        let error = fail(&folder, line);
        assert!(error.contains(message), "{line}: {error}");
        assert_eq!(names(&folder), before, "{line}");
    }
    // Each component of a mixed image has a file of its own.
    succeed(&folder, "decode mixed.j2k a.pgx --components all");
    for (name, header) in [
        ("a_0.pgx", "PG ML -12 40 24\n"),
        ("a_1.pgx", "PG ML +8 20 12\n"),
    ] {
        let file = fs::read(folder.join(name)).unwrap();
        assert!(file.starts_with(header.as_bytes()), "{name}");
    }
}

#[test]
fn missing_packets_name_the_tile_and_leave_the_output_alone() {
    let folder = folder("missing-packets");
    let mut bytes = layered_codestream();
    // Keep the last tile's header and EOC, with Psot shortened to match.
    let sot = bytes
        .windows(2)
        .rposition(|pair| pair == [0xff, 0x90])
        .unwrap();
    assert_eq!(&bytes[sot + 4..sot + 6], &[0, 5]);
    let header = bytes[sot..]
        .windows(2)
        .position(|pair| pair == [0xff, 0x93])
        .unwrap()
        + 2;
    bytes[sot + 6..sot + 10].copy_from_slice(&(header as u32).to_be_bytes());
    bytes.drain(sot + header..bytes.len() - 2);
    fs::write(folder.join("in.j2k"), bytes).unwrap();
    fs::write(folder.join("out.png"), b"original").unwrap();
    for selection in ["", "--components all", "--region 32,16,8,8"] {
        let error = fail(
            &folder,
            &format!("decode --force {selection} in.j2k out.png"),
        );
        assert!(
            error.contains("missing packets") && error.contains("tile 5"),
            "{error}"
        );
        assert!(
            !error.contains("overflow") && !error.contains("--components all"),
            "{error}"
        );
        assert_eq!(fs::read(folder.join("out.png")).unwrap(), b"original");
        assert_eq!(names(&folder), ["in.j2k", "out.png"]);
    }
}

#[test]
fn a_damaged_file_never_leaves_a_partial_picture() {
    let folder = folder("damage");
    let input = srgb_file();
    // Every header byte of the codestream once, and some of its data.
    let start = input
        .windows(4)
        .position(|marker| marker == [0xff, 0x4f, 0xff, 0x51])
        .unwrap();
    for at in (start..start + 120).chain((start + 120..input.len()).step_by(97)) {
        let mut damaged = input.clone();
        damaged[at] ^= 0x15;
        fs::write(folder.join("in.jp2"), damaged).unwrap();
        for line in [
            "decode in.jp2 a.png --max-output-samples 100000",
            "info --json in.jp2",
        ] {
            let output = program(&folder, line);
            let errors = String::from_utf8_lossy(&output.stderr);
            match output.status.code() {
                Some(0) => assert_eq!(errors, "", "byte {at}"),
                Some(2) => {
                    assert!(errors.starts_with("emuella-j2k: cannot "), "{errors}");
                    assert!(!folder.join("a.png").exists(), "byte {at}");
                }
                code => panic!("byte {at}: {code:?} {errors}"),
            }
        }
        if folder.join("a.png").exists() {
            fs::remove_file(folder.join("a.png")).unwrap();
        }
    }
}

/// A file with a value in every field that `info` prints.
fn described_file() -> Vec<u8> {
    let id = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd,
        0xef,
    ];
    let metadata = [
        FileMetadata::Xml("<a/>".as_bytes()),
        FileMetadata::Uuid {
            id,
            data: &[1, 2, 3],
        },
    ];
    let write = FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb)
        .with_resolution(ResolutionInfo::new(
            Some(GridResolution::new((3000, 1, 1), (5, 2, 4))),
            None,
        ))
        .with_metadata(&metadata);
    let planes = planes();
    encode_general_file(
        &GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components(&planes)),
        &options()
            .with_block_coder(HT)
            .with_progression(ProgressionOrder::Rpcl)
            .with_component_transform(true)
            .with_code_block_exponents(5, 4)
            .with_tile_size(32, 16),
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        &write,
    )
    .unwrap()
}

#[test]
fn info_describes_a_file_in_text_and_json() {
    let folder = folder("info");
    let input = described_file();
    fs::write(folder.join("in.jph"), &input).unwrap();
    let text = include_str!("info.txt").replace("BYTES", &input.len().to_string());
    assert_eq!(succeed(&folder, "info in.jph"), text);
    let json = include_str!("info.json").replace("\"BYTES\"", &input.len().to_string());
    assert_eq!(succeed(&folder, "info in.jph --json"), json);

    // A script can pass an arbitrary file name after the option terminator.
    fs::rename(folder.join("in.jph"), folder.join("--json")).unwrap();
    assert_eq!(succeed(&folder, "info --json -- --json"), json);
    assert!(!fail(&folder, "info --json --json").is_empty());
}

#[test]
fn a_raw_codestream_has_no_container_and_its_unlike_components_a_line_each() {
    let folder = folder("info-raw");
    let plane = vec![0; WIDTH * HEIGHT];
    let components = [
        GeneralEncodeComponent::new(8, false, &plane, WIDTH),
        GeneralEncodeComponent::new(1, false, &plane, WIDTH / 2).with_separation(2, 2),
        GeneralEncodeComponent::new(1, false, &plane, WIDTH / 2).with_separation(2, 2),
    ];
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    let codestream = encode_general(&image, &options().with_decomposition_levels(1)).unwrap();
    fs::write(folder.join("in.j2k"), codestream).unwrap();
    let text = succeed(&folder, "info in.j2k");
    // The two answers are those that `decode` gives.
    assert!(
        text.contains("Decodes         as components, but not rendered: "),
        "{text}"
    );
    for part in ["", " --region 0,0,8,8"] {
        let refused = fail(&folder, &format!("decode in.j2k a.pgx{part}"));
        assert!(refused.contains("--components all decodes"), "{refused}");
        let refused = fail(&folder, &format!("decode in.j2k a.png{part}"));
        assert!(!refused.contains("--components all"), "{refused}");
    }
    succeed(&folder, "decode in.j2k a.pgx --components all");
    let coding = "1 level of reversible 5/3, code-blocks 64 x 64";
    for line in [
        format!("Component 0     40 x 24, 8 bits unsigned, {coding}\n"),
        format!("Components 1-2  20 x 12, 1 bit unsigned, sampled 2 x 2, {coding}\n"),
    ] {
        assert!(text.contains(&line), "{text}");
    }
    let json = succeed(&folder, "info --json in.j2k");
    assert!(
        json.contains("\"container\": null,\n  \"metadata\": []"),
        "{json}"
    );
}

#[test]
fn a_part_2_codestream_is_described_by_the_extensions_it_uses() {
    let folder = folder("info-part2");
    let mut codestream = layered_codestream();
    // Declare and give, after the SIZ segment, the offset that each component
    // has without one: half its range.
    codestream[6..8].copy_from_slice(&[0x80, 0x01]);
    let end = 4 + usize::from(u16::from_be_bytes([codestream[4], codestream[5]]));
    codestream.splice(end..end, [0xff, 0x70, 0, 6, 0, 128, 128, 128]);
    fs::write(folder.join("in.j2k"), codestream).unwrap();
    let text = succeed(&folder, "info in.j2k");
    for line in [
        "Decodes         rendered, and as components\n",
        "Components 0-2  40 x 24, 8 bits unsigned\n",
        "Part 2          variable DC offset\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
    let json = succeed(&folder, "info --json in.j2k");
    for member in [
        "\"part2_extensions\": [\n      \"variable DC offset\"\n    ]",
        "\"layers\": null",
        "\"decomposition_levels\": null",
    ] {
        assert!(json.contains(member), "{json}");
    }
    succeed(&folder, "decode in.j2k a.ppm");
    succeed(&folder, "decode in.j2k a.pgx --components 1");
    assert!(
        fs::read(folder.join("a.pgx"))
            .unwrap()
            .ends_with(&planes()[1])
    );
    // A part of it is rendered too, and has the samples of the whole.
    succeed(&folder, "decode in.j2k b.ppm --region 3,2,8,5");
    let whole = pixmap(&folder.join("a.ppm"), "P6", WIDTH as u32, HEIGHT as u32);
    assert_eq!(
        pixmap(&folder.join("b.ppm"), "P6", 8, 5),
        part_of(&whole, 3, 2, 8, 5)
    );
    succeed(
        &folder,
        "decode in.j2k b.pgx --region 0,0,8,8 --components all",
    );
}

#[test]
fn help_is_printed_when_asked_for() {
    let folder = folder("help");
    for (line, usage) in [
        ("--help", "usage:"),
        ("info --help", "usage: emuella-j2k info"),
        ("decode --help", "usage: emuella-j2k decode"),
        ("encode --help", "usage: emuella-j2k encode"),
    ] {
        assert!(succeed(&folder, line).starts_with(usage), "{line}");
    }
}

#[cfg(unix)]
#[test]
fn a_name_need_not_be_unicode() {
    use std::os::unix::ffi::OsStrExt;
    let folder = folder("bytes");
    let input = folder.join(OsStr::from_bytes(b"in\xff.jp2"));
    fs::write(&input, srgb_file()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
        .arg("decode")
        .arg(&input)
        .arg(folder.join(OsStr::from_bytes(b"out\xff.pgx")))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(folder.join(OsStr::from_bytes(b"out\xff_2.pgx")).exists());
}
