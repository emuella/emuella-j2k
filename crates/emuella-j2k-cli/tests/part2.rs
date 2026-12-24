//! `encode` with the extensions of Part 2, asked for by options, in a file and
//! by both, against what the library writes of the same picture.

#[allow(dead_code)]
mod common;
/// The encodes that every adapter is asked for.
#[path = "../../emuella-j2k-test-support/src/part2.rs"]
mod shared;

use common::{HEIGHT, WIDTH, fail, folder, grey_profile, interleaved, names, succeed};
use emuella_j2k_core::{
    GeneralEncodeStep, Image, ImageData, JpxLimits, PartialDecodeOptions, decode_partial, read_jpx,
    read_jpx_codestream,
};
use shared::{Case, Picture, encoded, refused};
use std::fs;
use std::path::{Path, PathBuf};

const GAMMA: &str = "gamma:32768,196605,8192,72089,6560:10";
const TABLE: &str = "point-transform table precision 10 coded-bits 9\n\
                     values 0 90 250 480 700 1000\n";
const KERNEL: &str = "kernel reversible  # two steps\n\
                      step 4 8  -5 -3\n\
                      step 4 8   3  1\n";
const REAL: &str = "kernel irreversible starts-odd scale 1.0625\n\
                    step -0.25 -0.1875 step 0.1875 0.0625 step -0.0625\n";
const REAL_STAGE: &str = "stage\n\
                          collection inputs 0 1 2 outputs 0 1 2\n\
                          array float-64\n  0.6 0.8 0\n  -0.8 0.6 0.1\n  0 0.1 1\n\
                          offsets float-64 100 0.1 -3e-2\n";
const KEPT: &str = "collection inputs 0 1 outputs 0 1 2\n\
                    array float-32 0.5 0.25 0.75 -0.5 0.625 0.3\n\
                    offsets signed-16 90 100 110\n";
const APART: &str = "stage\n\
                     collection inputs 2 outputs 0\n\
                     collection inputs 0 1 outputs 1 2 array signed-16 1 0 3 1\n";

/// The options, and the file of `--part2` if it is not empty, that ask for a
/// case. All have two decomposition levels.
fn asked(name: &str) -> (String, String) {
    let line = |line: &str| (line.to_owned(), String::new());
    let file = |line: &str, file: &str| (line.to_owned(), file.to_owned());
    let square = "stage collection inputs 0,1,2 outputs 0,1,2";
    match name {
        "bypass start 2" => line("--style bypass --bypass-start 2"),
        "bypass start 3" => file("--style bypass", "bypass-start 3"),
        "bypass start 4" => line("--style bypass --bypass-start=4"),
        "offsets unsigned 8" => line("--dc-offsets unsigned-8:90,0,255"),
        "offsets signed 16" => line("--dc-offsets signed-16:-3,120,300"),
        "offsets float 32" => line("--derived-step 9:100 --dc-offsets float-32:100.25,-0.1,1.5e2"),
        "offsets float 64" => file(
            "--derived-step 9:100",
            "dc-offsets float-64 100.1 0 -2.5e-3",
        ),
        "deadzone of all" => line("--derived-step 9:100 --deadzone -9000"),
        "deadzones" => line(
            "--steps 9:64,9:64,9:64,10:64,9:64,9:64,10:64 \
             --deadzone 0,32767,-32768,1,-1,500,-12000",
        ),
        "trellis" => line("--derived-step 9:100 --trellis on"),
        "trellis and deadzone of components" => line(
            "--derived-step 9:100 --deadzone -9000 --component 0 --deadzone 0 --trellis on \
             --component 2 --trellis off --deadzone 0",
        ),
        "sign and magnitude" => line("--point-transform sign-magnitude"),
        "gamma" => line(&format!("--point-transform {GAMMA}")),
        "table" => file("", TABLE),
        "table of signed samples" => file(
            "",
            "point-transform table\n\
             precision 10\ncoded-bits 13\ncoded-signed\nrange 1073741824 3221225472\n\
             values 0 90 250 480 700 1000",
        ),
        "splits" => file("", "splits horizontal both"),
        "depths" => file("", "splits both both depths 1 2"),
        "structure" => file("", "splits both,both depths 2 structure none vertical both"),
        "reversible kernel" => file("", KERNEL),
        "irreversible kernel" => file("--derived-step 9:100", REAL),
        "stage of 16 and 32 bits" => file(
            "--derived-step 16:0",
            &format!("{square} array signed-16 1 0 0 -1 1 0 2 1 1 offsets signed-32 100 -20 70000"),
        ),
        "stage of 32 bits and float" => file(
            "--derived-step 16:0",
            &format!("{square} array signed-32 2 0 1 0 1 0 -1 0 1 offsets float-32 0.5 1.25e2 -.1"),
        ),
        "stage of 64 bits" => file("--derived-step 16:0", REAL_STAGE),
        "stage of fewer components" => file("--derived-step 16:0", &format!("stage {KEPT}")),
        "two stages" => file("--derived-step 16:0", &format!("{APART}{REAL_STAGE}")),
        "together" | "together in high throughput" => {
            let own = match name {
                "together" => "--style bypass --bypass-start 3",
                _ => "--coder high-throughput",
            };
            file(
                &format!(
                    "{own} --derived-step 12:7 --component 2 --reversible \
                     --component 0 --point-transform {GAMMA} --trellis on"
                ),
                &format!(
                    "dc-offsets signed-16 500 250 128\n\
                     component 1\n{TABLE}deadzone 4000\n\
                     component 0\n{REAL}splits both both depths 1 2\n\
                     component 2\n{KERNEL}"
                ),
            )
        }
        "together with stages" | "together with stages in high throughput" => {
            let own = match name {
                "together with stages" => "--style bypass --bypass-start 2",
                _ => "--coder high-throughput",
            };
            file(
                &format!(
                    "{own} --derived-step 16:0 \
                     --component 1 --deadzone 4000 --component 0 --trellis on"
                ),
                &format!(
                    "stage {KEPT}{APART}component 0\npoint-transform gamma \
                     32768 196605 8192 72089 6560 10\n{REAL}splits both both depths 1 2\n\
                     component 2\n{TABLE}"
                ),
            )
        }

        "a start without a bypass" => line("--bypass-start 3"),
        "too few offsets" => line("--derived-step 9:100 --dc-offsets signed-16:1,2"),
        "an infinite offset" => line("--derived-step 9:100 --dc-offsets float-32:1e99,0,0"),
        "a fraction without quantisation" => line("--dc-offsets float-64:0.5,0,0"),
        "an offset far from the samples" => line("--dc-offsets float-64:1e300,0,0"),
        "a gamma curve of signs" => line(&format!("--point-transform {GAMMA}")),
        "a gamma curve without an exponent" => line("--point-transform gamma:0,65535,0,65535,0:10"),
        "a gamma parameter over 24 bits" => {
            line("--point-transform gamma:4294967295,65535,0,65535,0:10")
        }
        "a table that falls" => file(
            "",
            "point-transform table precision 10 coded-bits 9 values 0 500 400",
        ),
        "a table of one value" => file(
            "",
            "point-transform table precision 10 coded-bits 9 values 7",
        ),
        "coded values of 28 bits" => file("", &TABLE.replace("bits 9", "bits 28")),
        "a deadzone without quantisation" => line("--deadzone 100"),
        "deadzones beside a derived step" => line("--derived-step 9:100 --deadzone 1,2,3"),
        "a trellis without quantisation" => line("--trellis on"),
        "a trellis and a deadzone" => line("--derived-step 9:100 --trellis on --deadzone 100"),
        "fewer splits than levels" => file("", "splits horizontal"),
        "a level that does not split" => file("", "splits none both"),
        "a depth of four" => file("", "splits both both depths 4"),
        "a structure that ends within a level" => {
            file("", "splits both both depths 3 structure both")
        }
        "a kernel of no gain" => file("", "kernel reversible step 4 8 -5 -3"),
        "a reversible kernel with quantisation" => file("--derived-step 9:100", KERNEL),
        "an irreversible kernel without quantisation" => file("", REAL),
        "a scale of zero" => file("--derived-step 9:100", &REAL.replace("1.0625", "0")),
        "an infinite coefficient" => file(
            "--derived-step 9:100",
            "kernel irreversible starts-odd scale 1.0625 step -1e999",
        ),
        "a stage without quantisation" => file("", square),
        "an array without an inverse" => file(
            "--derived-step 16:0",
            &format!("{square} array signed-16 1 1 0 1 1 0 0 0 1"),
        ),
        "an array of another size" => file(
            "--derived-step 16:0",
            &format!("{square} array float-64 1 0"),
        ),
        "an infinite element" => file(
            "--derived-step 16:0",
            &format!("{square} offsets float-32 0 -1e39 0"),
        ),
        "a component that no collection makes" => file(
            "--derived-step 16:0",
            "stage collection inputs 0 1 outputs 0 1",
        ),
        "more components than the image has" => file(
            "--derived-step 16:0",
            "stage collection inputs 0 1 2 3 outputs 0 1 2",
        ),
        "a stage and offsets" => file("--derived-step 16:0 --dc-offsets unsigned-8:1,2,3", square),
        "a stage and a transform" => file("--derived-step 16:0 --component-transform on", square),
        "a trellis of no coded component" => file(
            "--derived-step 16:0",
            "stage collection inputs 0 1 outputs 0 1 2\n\
             array float-32 0.5 0.25 0.75 -0.5 0.625 0.3\ncomponent 2 trellis on",
        ),
        "a quality of a curve" => line(&format!("--psnr 30 --point-transform {GAMMA}")),
        _ => panic!("{name}: not asked for here"),
    }
}

fn pnm(magic: &str, samples: &[u8]) -> Vec<u8> {
    let header = format!("{magic}\n{WIDTH} {HEIGHT}\n255\n");
    [header.as_bytes(), samples].concat()
}

/// A folder with the pictures of the cases.
fn with_pictures(name: &str) -> PathBuf {
    let folder = folder(name);
    let write = |name: &str, bytes: Vec<u8>| fs::write(folder.join(name), bytes).unwrap();
    write("color", pnm("P6", &interleaved(&Picture::Color.planes())));
    write("grey", pnm("P5", &Picture::Grey.planes()[0]));
    let header = format!("PG LM -12 {WIDTH} {HEIGHT}\n");
    let signed = [header.as_bytes(), &Picture::Signed.planes()[0]].concat();
    write("signed", signed);
    write("grey.icc", grey_profile());
    folder
}

/// The arguments that ask for `case`, with its file written.
fn line(folder: &Path, case: &Case) -> String {
    let (options, file) = asked(case.name);
    let file = if file.is_empty() {
        String::new()
    } else {
        fs::write(folder.join("part2.txt"), file).unwrap();
        " --part2 part2.txt".to_owned()
    };
    let transform = match options.contains("--component-transform") {
        true => "",
        // That is the usual one for colours, and none of the cases'.
        false => "--component-transform off",
    };
    let picture = case.picture.name();
    format!("--levels 2 {transform} {options}{file} {picture}")
}

fn planes(image: &Image) -> &[Vec<u8>] {
    match &image.data {
        ImageData::Planes(planes) => planes,
        _ => panic!("the planes are apart"),
    }
}

#[test]
fn the_library_writes_the_same_of_every_case() {
    let folder = with_pictures("part2-cases");
    for case in encoded() {
        let name = case.name;
        let line = line(&folder, &case);
        let expected = case.result.unwrap();
        assert_eq!(succeed(&folder, &format!("encode {line} a.j2k")), "");
        assert!(
            fs::read(folder.join("a.j2k")).unwrap() == expected,
            "{name}"
        );

        // It comes back from this command as from the library.
        succeed(&folder, "decode a.j2k a.pgx --components all");
        let image = decode_partial(&expected, &PartialDecodeOptions::default()).unwrap();
        for (component, plane) in planes(&image).iter().enumerate() {
            let read = match image.info.components {
                1 => fs::read(folder.join("a.pgx")),
                _ => fs::read(folder.join(format!("a_{component}.pgx"))),
            };
            let read = read.unwrap();
            let samples = &read[read.len() - plane.len()..];
            // PGX files of two bytes here have the high one first.
            let same = match plane.len() / (WIDTH * HEIGHT) {
                1 => samples == plane,
                _ => samples
                    .chunks(2)
                    .zip(plane.chunks(2))
                    .all(|(one, other)| [one[1], one[0]] == other[..]),
            };
            assert!(same, "{name}, component {component}");
        }
        if case.picture == Picture::Grey {
            succeed(&folder, "decode a.j2k a.pgx --force --region 3,2,9,5");
            let read = fs::read(folder.join("a.pgx")).unwrap();
            assert!(read.starts_with(b"PG ML +8 9 5\n"), "{name}");
            let whole = planes(&image)[0].chunks(WIDTH);
            let part: Vec<u8> = whole
                .skip(2)
                .take(5)
                .flat_map(|row| row[3..12].to_vec())
                .collect();
            assert!(read.ends_with(&part), "{name}");
        }
        for made in names(&folder) {
            if made.starts_with("a") {
                fs::remove_file(folder.join(made)).unwrap();
            }
        }
    }
}

#[test]
fn the_library_refuses_the_same_by_name() {
    let folder = with_pictures("part2-refused");
    for case in refused() {
        let error = fail(&folder, &format!("encode {} a.j2k", line(&folder, &case)));
        let expected = case.result.unwrap_err().to_string();
        assert!(error.contains(&expected), "{}: {error}", case.name);
        assert!(!folder.join("a.j2k").exists());
    }
}

#[test]
fn a_jpx_file_has_every_one_of_the_codestreams() {
    let folder = with_pictures("part2-jpx");
    let sent = |name: &str| succeed(&folder, name);
    for case in encoded() {
        let name = case.name;
        let line = line(&folder, &case);
        let expected = case.result.unwrap();
        let color = match case.picture {
            Picture::Color => "--color srgb",
            _ => "--color grayscale",
        };
        fs::write(folder.join("kept.j2k"), &expected).unwrap();
        // Of the picture, of the codestream, and of both.
        for arguments in [
            format!("{color} {line}"),
            format!("{color} kept.j2k"),
            format!("{color} {line} kept.j2k"),
        ] {
            assert_eq!(sent(&format!("encode --force {arguments} a.jpx")), "");
            let file = fs::read(folder.join("a.jpx")).unwrap();
            let file = read_jpx(&file, &JpxLimits::default()).unwrap();
            assert!(file.departures().is_empty(), "{name}: {arguments}");
            for index in 0..file.codestreams.len() {
                let kept = read_jpx_codestream(&file, index).unwrap();
                assert!(*kept == expected, "{name}: {arguments}");
            }
        }
        sent("decode a.jpx layer.png --layer 1");
        sent("decode kept.j2k kept.pgx --components all");
        sent("decode a.jpx within.pgx --codestream 1 --components all");
        for made in names(&folder) {
            let Some(rest) = made.strip_prefix("within") else {
                continue;
            };
            let kept = fs::read(folder.join(format!("kept{rest}"))).unwrap();
            assert!(
                fs::read(folder.join(&made)).unwrap() == kept,
                "{name}: {made}"
            );
            fs::remove_file(folder.join(&made)).unwrap();
            fs::remove_file(folder.join(format!("kept{rest}"))).unwrap();
        }
        fs::remove_file(folder.join("layer.png")).unwrap();
    }
}

#[test]
fn other_files_have_no_place_for_them() {
    let folder = with_pictures("part2-files");
    for output in ["a.jp2", "a.jph", "a.mj2 --frame-rate 25"] {
        let coder = match output {
            "a.jph" => "",
            _ => "--coder classic",
        };
        let error = fail(
            &folder,
            &format!("encode {coder} --dc-offsets signed-16:1,2,3 color {output}"),
        );
        assert!(error.contains("`part2`"), "{output}: {error}");
    }
    assert!(!names(&folder).iter().any(|name| name.starts_with("a.")));
}

/// Steps in sample values go by the depth that is coded, and the transform of
/// colours is on where it can be.
#[test]
fn defaults_go_by_what_is_coded() {
    let folder = with_pictures("part2-defaults");
    let same = |one: &str, other: &str| {
        succeed(&folder, &format!("encode --force {one} one.j2k"));
        succeed(&folder, &format!("encode --force {other} other.j2k"));
        let read = |name: &str| fs::read(folder.join(name)).unwrap();
        assert!(read("one.j2k") == read("other.j2k"), "{one}: {other}");
    };
    let step = |bits| {
        let step = GeneralEncodeStep::derived_for_size(0.5, bits, 5).unwrap();
        format!("--derived-step {}:{}", step.exponent(), step.mantissa())
    };
    let curve = format!("--point-transform {GAMMA} grey");
    same(
        &format!("--step 0.5 {curve}"),
        &format!("{} {curve}", step(10)),
    );
    // The stage makes 8 bits of the first component and 11 of the last.
    let stage = "--part2 stage --step 0.5 color";
    fs::write(
        folder.join("stage"),
        "stage collection inputs 0 1 2 outputs 0 1 2 \
         array float-32 1 0 0  0 1 0  0 0 0.125 offsets signed-16 128 128 128",
    )
    .unwrap();
    let last = step(11);
    same(
        stage,
        &format!("--part2 stage {} --component 2 {last} color", step(8)),
    );

    let offsets = "--dc-offsets signed-16:1,2,3 color";
    same(offsets, &format!("--component-transform on {offsets}"));
    // Whose components are not coded alike, so that it is off.
    let curve = format!("--component 1 --point-transform {GAMMA} color");
    same(&curve, &format!("--component-transform off {curve}"));
}

#[test]
fn a_mistake_is_named_with_its_place() {
    let folder = with_pictures("part2-mistakes");
    let before = names(&folder).len() + 1;
    for (options, file, expected) in [
        ("--bypass-start 5", "", "is not one of 2, 3, 4"),
        (
            "--dc-offsets 1,2,3",
            "",
            "is not a type, a colon and numbers",
        ),
        (
            "--dc-offsets signed-32:1",
            "",
            "\"signed-32\" is not one of",
        ),
        ("--dc-offsets unsigned-8:-1,0,0", "", "\"-1\""),
        ("--dc-offsets unsigned-8:256,0,0", "", "\"256\""),
        ("--dc-offsets signed-16:32768,0,0", "", "\"32768\""),
        ("--dc-offsets signed-16:1.0,0,0", "", "\"1.0\""),
        (
            "--dc-offsets float-32:nan,0,0",
            "",
            "\"nan\" is not a decimal",
        ),
        (
            "--dc-offsets float-64:inf,0,0",
            "",
            "\"inf\" is not a decimal",
        ),
        ("--dc-offsets float-64:,0,0", "", "\"\" is not a decimal"),
        ("--deadzone -32769", "", "\"-32769\""),
        ("--deadzone +1", "", "\"+1\""),
        ("--deadzone -", "", "\"-\""),
        ("--trellis yes", "", "is not one of on, off"),
        ("--point-transform gamma:1,2,3,4:5", "", "five numbers"),
        ("--point-transform gamma:1,2,3,4,5", "", "is not none"),
        ("--point-transform gamma:1,2,3,4,5:256", "", "\"256\""),
        (
            "--point-transform gamma:1,2,3,4,4294967296:8",
            "",
            "\"4294967296\"",
        ),
        ("--point-transform table", "", "is not none"),
        ("--trellis on --trellis off", "", "--trellis is given twice"),
        (
            "--component 3 --trellis on",
            "",
            "component 3: the picture has",
        ),
        ("", "component 3 trellis on", "component 3: the picture has"),
        (
            "--trellis on",
            "trellis on",
            "--trellis and part2.txt give the same",
        ),
        (
            "--dc-offsets signed-16:1",
            "dc-offsets signed-16 1",
            "the same setting",
        ),
        (
            "--component 1 --deadzone 1",
            "component 1 deadzone 2",
            "--deadzone and",
        ),
        (
            "",
            "\n# nothing\n\ntrelis on",
            "part2.txt: line 4: \"trelis\" is not",
        ),
        (
            "",
            "trellis on\ntrellis on",
            "line 2: trellis is given twice",
        ),
        ("", "trellis", "line 1: trellis needs a value"),
        (
            "",
            "component 1\ncomponent 1",
            "line 2: component 1 is given twice",
        ),
        ("", "component 18446744073709551616", "18446744073709551616"),
        (
            "",
            "deadzone\ntrellis on",
            "line 1: deadzone needs a number",
        ),
        ("", "deadzone 1 2 x", "line 1: \"x\" is not a setting"),
        ("", "deadzone 1\n 2.5", "line 2: deadzone: \"2.5\""),
        ("", "splits", "splits needs none, both"),
        ("", "splits up", "splits needs none, both"),
        ("", "splits both depths 256", "\"256\""),
        (
            "",
            "depths 1",
            "\"depths\" is not a setting, or not one that can",
        ),
        ("", "stage", "a stage needs a collection"),
        (
            "",
            "collection inputs 0 outputs 0",
            "\"collection\" is not a setting",
        ),
        (
            "",
            "stage collection inputs 0",
            "a collection needs outputs",
        ),
        ("", "stage collection inputs 65536 outputs 0", "\"65536\""),
        (
            "",
            "stage collection inputs 0 outputs 0 array unsigned-8 1",
            "\"unsigned-8\" is not one of signed-16, signed-32",
        ),
        (
            "",
            "stage collection inputs 0 outputs 0 array signed-32 2147483648",
            "\"2147483648\"",
        ),
        ("", "point-transform curve", "is not one of none"),
        ("", "point-transform gamma 1 2 3", "gamma needs a value"),
        (
            "",
            "point-transform table values 1",
            "a table needs precision",
        ),
        (
            "",
            "point-transform table precision 8 precision 8",
            "given twice",
        ),
        ("", "kernel irreversible step 1", "needs scale"),
        (
            "",
            "kernel reversible scale 1",
            "\"scale\" is not a setting",
        ),
        ("", "kernel reversible step 1 1", "step needs a number"),
        ("", "kernel both", "is not one of none"),
    ] {
        let mut line = format!("encode {options}");
        if !file.is_empty() {
            fs::write(folder.join("part2.txt"), file).unwrap();
            line += " --part2 part2.txt";
        }
        let error = fail(&folder, &format!("{line} color a.j2k"));
        assert!(error.contains(expected), "{options} {file}: {error}");
        assert!(names(&folder).len() <= before, "{options} {file}");
    }
    fs::write(folder.join("part2.txt"), [0xff]).unwrap();
    let error = fail(&folder, "encode --part2 part2.txt color a.j2k");
    assert!(error.contains("not text in UTF-8"), "{error}");
    let error = fail(&folder, "encode --part2 absent color a.j2k");
    assert!(error.contains("absent"), "{error}");
    let error = fail(
        &folder,
        "encode --part2 part2.txt color part2.txt --format j2k --force",
    );
    assert!(error.contains("is the input"), "{error}");
    // Every input is kept as it is, so that nothing is to be encoded.
    fs::write(folder.join("part2.txt"), "trellis on").unwrap();
    succeed(&folder, "encode grey kept.j2k");
    for option in ["--part2 part2.txt", "--trellis on"] {
        let error = fail(
            &folder,
            &format!("encode --color grayscale {option} kept.j2k a.jpx"),
        );
        assert!(error.contains("no option can say how"), "{error}");
    }
}

/// `none` and `off` take back for one component what is of every one.
#[test]
fn a_component_can_go_without() {
    let folder = with_pictures("part2-without");
    let encode = |line: &str| {
        succeed(&folder, &format!("encode --force {line} color a.j2k"));
        fs::read(folder.join("a.j2k")).unwrap()
    };
    fs::write(folder.join("own"), format!("component 1 {REAL}")).unwrap();
    fs::write(
        folder.join("every"),
        format!("{REAL} component 0 kernel none component 2 kernel none"),
    )
    .unwrap();
    let step = "--derived-step 9:0";
    let plain = encode(step);
    assert!(encode(&format!("{step} --part2 own")) == encode(&format!("{step} --part2 every")));
    for (option, none) in [
        ("--trellis on", "--trellis off"),
        ("--deadzone 9", "--deadzone 0"),
        ("--point-transform sign-magnitude", "--point-transform none"),
    ] {
        let without = (0..3).map(|component| format!(" --component {component} {none}"));
        let without: String = without.collect();
        assert!(encode(&format!("{step} {option}")) != plain, "{option}");
        assert!(
            encode(&format!("{step} {option} {without}")) == plain,
            "{option}"
        );
    }
}

/// The colours of a profile are counted, so that a layer that has more says
/// what they are.
#[test]
fn a_layer_has_no_more_channels_than_its_profile_has_colours() {
    let folder = with_pictures("part2-profile");
    let profile = "--color icc --icc-profile grey.icc";
    for output in ["a.jpx", "a.mj2 --frame-rate 25"] {
        let error = fail(&folder, &format!("encode {profile} color {output}"));
        let expected = "has 3 channels, and its colourspace has 1;";
        assert!(error.contains(expected), "{error}");
        succeed(&folder, &format!("encode {profile} grey {output}"));
    }
    let channels = "--channels 0=color:1,1=unspecified,2=unspecified";
    succeed(
        &folder,
        &format!("encode --force {profile} {channels} color a.jpx"),
    );
}
