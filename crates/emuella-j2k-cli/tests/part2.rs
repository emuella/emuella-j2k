//! `encode` with the extensions of Part 2, asked for by options, in a file and
//! by both, against what the library writes of the same picture.

#[allow(dead_code)]
mod common;
/// The encodes that every adapter is asked for.
#[allow(clippy::all, dead_code)]
mod shared {
    include!("../../emuella-j2k-capi/tests/native/part2_fixtures.rs");
}

/// The library, by the name that the shared encodes know it by.
extern crate emuella_j2k_core as emuella_j2k;

use common::{HEIGHT, WIDTH, fail, folder, grey_profile, interleaved, names, planes, succeed};
use emuella_j2k_core::{
    GeneralEncodeSplit, GeneralEncodeStep, Image, ImageData, JpxLimits, PartialDecodeOptions,
    decode_partial, read_jpx, read_jpx_codestream,
};
use shared::{
    Part2Case, Part2Deadzone, Part2Kernel, Part2Numbers, Part2Own, Part2Plane, Part2Point,
    Part2Splits, Part2Steps, part2_alone, part2_refused, part2_together,
};
use std::fmt::LowerExp;
use std::fs;
use std::path::{Path, PathBuf};

const GAMMA: &str = "gamma:32768,196605,8192,72089,6560:10";
const REAL: &str = "kernel irreversible starts-odd scale 1.0625\n\
                    step -0.25 -0.1875 step 0.1875 0.0625 step -0.0625\n";

fn encoded() -> Vec<Part2Case> {
    part2_alone().into_iter().chain(part2_together()).collect()
}

fn list<T: ToString>(values: &[T], between: &str) -> String {
    let values: Vec<_> = values.iter().map(T::to_string).collect();
    values.join(between)
}

/// Decimals, where a number without an end is one that no type here holds.
fn reals<T: LowerExp>(values: &[T]) -> Vec<String> {
    let word = |value: &T| match format!("{value:e}").as_str() {
        "inf" => "1e999".to_owned(),
        "-inf" => "-1e999".to_owned(),
        number => number.to_owned(),
    };
    values.iter().map(word).collect()
}

fn numbers(numbers: &Part2Numbers) -> (&'static str, Vec<String>) {
    match numbers {
        Part2Numbers::Unsigned8(all) => ("unsigned-8", all.iter().map(u8::to_string).collect()),
        Part2Numbers::Signed16(all) => ("signed-16", all.iter().map(i16::to_string).collect()),
        Part2Numbers::Signed32(all) => ("signed-32", all.iter().map(i32::to_string).collect()),
        Part2Numbers::Float32(all) => ("float-32", reals(all)),
        Part2Numbers::Float64(all) => ("float-64", reals(all)),
    }
}

fn splits(splits: &[GeneralEncodeSplit]) -> String {
    let word = |split: &GeneralEncodeSplit| match split {
        GeneralEncodeSplit::None => " none",
        GeneralEncodeSplit::Both => " both",
        GeneralEncodeSplit::Horizontal => " horizontal",
        GeneralEncodeSplit::Vertical => " vertical",
        _ => panic!("a split without a name"),
    };
    splits.iter().map(word).collect()
}

/// What is asked for: options of a command, and the text of its `--part2`.
#[derive(Default)]
struct Words {
    options: String,
    file: String,
}

impl Words {
    /// Give a setting as an option if `option`, or else in the file.
    fn give(&mut self, option: bool, name: &str, values: &str, joined: &str) {
        if option {
            self.options += &format!(" --{name} {joined}");
        } else {
            self.file += &format!("{name} {values}\n");
        }
    }

    fn list<T: ToString>(&mut self, option: bool, name: &str, values: &[T]) {
        self.give(option, name, &list(values, " "), &list(values, ","));
    }

    /// The settings of one component, with options where there are any if
    /// `options`.
    fn component(&mut self, options: bool, own: &Part2Own) {
        match &own.point {
            Part2Point::None => {}
            Part2Point::SignMagnitude => {
                let name = "sign-magnitude";
                self.give(options, "point-transform", name, name);
            }
            Part2Point::Gamma(all, bits) => {
                let values = format!("gamma {} {bits}", list(all, " "));
                let joined = format!("gamma:{}:{bits}", list(all, ","));
                self.give(options, "point-transform", &values, &joined);
            }
            Part2Point::Table {
                range: (minimum, maximum),
                precision,
                values,
                coded_bits,
                coded_signed,
            } => {
                self.file += &format!(
                    "point-transform table\n  precision {precision}\n  coded-bits {coded_bits}\n"
                );
                if *coded_signed {
                    self.file += "  coded-signed\n";
                }
                if (*minimum, *maximum) != (0, u32::MAX) {
                    self.file += &format!("  range {minimum} {maximum}\n");
                }
                self.file += &format!("  values {}\n", list(values, " "));
            }
        }
        match &own.deadzone {
            Part2Deadzone::Standard => {}
            Part2Deadzone::Derived(one) => self.list(options, "deadzone", &[*one]),
            Part2Deadzone::Expounded(all) => self.list(options, "deadzone", all),
        }
        if own.trellis {
            self.list(options, "trellis", &["on"]);
        }
        if let Some(Part2Splits {
            splits: first,
            depths,
            structure,
        }) = &own.decomposition
        {
            self.file += &format!("splits{}", splits(first));
            if !depths.is_empty() {
                self.file += &format!(" depths {}", list(depths, " "));
            }
            if !structure.is_empty() {
                self.file += &format!(" structure{}", splits(structure));
            }
            self.file += "\n";
        }
        let odd = |odd: bool| if odd { " starts-odd" } else { "" };
        match &own.kernel {
            None => {}
            Some(Part2Kernel::Reversible(starts_odd, steps)) => {
                self.file += &format!("kernel reversible{}  # rounded\n", odd(*starts_odd));
                for (exponent, residue, all) in steps {
                    let all = list(all, " ");
                    self.file += &format!("  step {exponent} {residue}  {all}\n");
                }
            }
            Some(Part2Kernel::Irreversible(starts_odd, scale, steps)) => {
                let scale = &reals(&[*scale])[0];
                self.file += &format!("kernel irreversible{} scale {scale}", odd(*starts_odd));
                for step in steps {
                    self.file += &format!(" step {}", list(&reals(step), ","));
                }
                self.file += "\n";
            }
        }
    }
}

/// A case in the words of the command: with options for what has one if
/// `options`, and with everything of Part 2 in the file if not.
fn words(case: &Part2Case, options: bool) -> Words {
    let on = |on| if on { "on" } else { "off" };
    let mut words = Words::default();
    words.options += &format!("--levels {}", case.levels);
    // For colours that is on by itself.
    words.options += &format!(" --component-transform {}", on(case.component_transform));
    if case.bypass {
        words.options += " --style bypass";
    }
    if case.high_throughput {
        words.options += " --coder high-throughput";
    }
    if let Some((width, height)) = case.tile {
        words.options += &format!(" --tile-size {width}x{height}");
    }
    if let Some(passes) = &case.passes {
        let word = |passes: &u8| match *passes {
            u8::MAX => "all".to_owned(),
            _ => passes.to_string(),
        };
        let passes: Vec<_> = passes.iter().map(word).collect();
        words.options += &format!(" --passes {}", passes.join(","));
    }
    let part2 = &case.part2;
    if part2.bypass_start != 0 {
        words.list(options, "bypass-start", &[part2.bypass_start]);
    }
    if let Some(offsets) = &part2.dc_offsets {
        let (kind, values) = numbers(offsets);
        let joined = format!("{kind}:{}", values.join(","));
        let values = format!("{kind} {}", values.join(" "));
        words.give(options, "dc-offsets", &values, &joined);
    }
    for stage in &part2.stages {
        words.file += "stage\n";
        for own in stage {
            let (inputs, outputs) = (list(&own.inputs, " "), list(&own.outputs, " "));
            words.file += &format!("  collection inputs {inputs} outputs {outputs}\n");
            for (name, given) in [("array", &own.array), ("offsets", &own.offsets)] {
                if let Some(given) = given {
                    let (kind, values) = numbers(given);
                    words.file += &format!("    {name} {kind} {}\n", values.join(" "));
                }
            }
        }
    }
    let apart = case.planes.len() > 1;
    for (index, plane) in case.planes.iter().enumerate() {
        if apart {
            words.options += &format!(" --component {index}");
            words.file += &format!("component {index}\n");
        }
        let step = |(exponent, mantissa): &(u8, u16)| format!("{exponent}:{mantissa}");
        words.options += &match &plane.steps {
            Part2Steps::Reversible => " --reversible".to_owned(),
            Part2Steps::Derived(exponent, mantissa) => {
                format!(" --derived-step {}", step(&(*exponent, *mantissa)))
            }
            Part2Steps::Expounded(steps) => {
                let steps: Vec<_> = steps.iter().map(step).collect();
                format!(" --steps {}", steps.join(","))
            }
        };
        if let Some(own) = part2.components.get(index) {
            words.component(options, own);
        }
    }
    words
}

/// Whether the case has the colours of a PNM file, which its files are then
/// one of. A PGX file has one component.
fn is_colour(case: &Part2Case) -> bool {
    case.planes.len() == 3 && case.planes.iter().all(|own| own.bits == 8 && !own.signed)
}

/// Write the image of a case, and give the names of its files.
fn picture(folder: &Path, case: &Part2Case) -> String {
    let (width, height) = (case.width, case.height);
    if is_colour(case) {
        let planes: Vec<_> = case.planes.iter().map(|own| own.samples.clone()).collect();
        let bytes = pnm("P6", width, height, &interleaved(&planes));
        fs::write(folder.join("picture"), bytes).unwrap();
        return "picture".to_owned();
    }
    let files = case.planes.iter().enumerate().map(|(index, plane)| {
        let Part2Plane { bits, signed, .. } = plane;
        let sign = if *signed { '-' } else { '+' };
        let header = format!("PG LM {sign}{bits} {width} {height}\n");
        let name = format!("picture{index}");
        fs::write(
            folder.join(&name),
            [header.as_bytes(), &plane.samples].concat(),
        )
        .unwrap();
        name
    });
    files.collect::<Vec<_>>().join(" ")
}

/// The arguments that ask for `case`, with its files written.
fn line(folder: &Path, case: &Part2Case, options: bool) -> String {
    let Words { options, file } = words(case, options);
    fs::write(folder.join("part2.txt"), file).unwrap();
    format!("{options} --part2 part2.txt {}", picture(folder, case))
}

fn pnm(magic: &str, width: u32, height: u32, samples: &[u8]) -> Vec<u8> {
    let header = format!("{magic}\n{width} {height}\n255\n");
    [header.as_bytes(), samples].concat()
}

/// A folder with pictures of three components and of one.
fn with_pictures(name: &str) -> PathBuf {
    let folder = folder(name);
    let write = |name: &str, bytes: Vec<u8>| fs::write(folder.join(name), bytes).unwrap();
    let (planes, width, height) = (planes(), WIDTH as u32, HEIGHT as u32);
    write("color", pnm("P6", width, height, &interleaved(&planes)));
    write("grey", pnm("P5", width, height, &planes[0]));
    write("grey.icc", grey_profile());
    folder
}

fn planes_of(image: &Image) -> &[Vec<u8>] {
    match &image.data {
        ImageData::Planes(planes) => planes,
        _ => panic!("the planes are apart"),
    }
}

fn remove(folder: &Path, start: &str) {
    for made in names(folder) {
        if made.starts_with(start) {
            fs::remove_file(folder.join(made)).unwrap();
        }
    }
}

#[test]
fn the_library_writes_the_same_of_every_case() {
    let folder = folder("part2-cases");
    let mut parts = 0;
    for case in encoded() {
        let name = case.name;
        let expected = case.encode().unwrap();
        for options in [true, false] {
            let line = line(&folder, &case, options);
            assert_eq!(
                succeed(&folder, &format!("encode --force {line} a.j2k")),
                ""
            );
            let made = fs::read(folder.join("a.j2k")).unwrap();
            assert!(made == expected, "{name}: {line}");
        }

        // It comes back from this command as from the library.
        succeed(&folder, "decode a.j2k a.pgx --components all");
        let image = decode_partial(&expected, &PartialDecodeOptions::default()).unwrap();
        for (component, plane) in planes_of(&image).iter().enumerate() {
            let read = match image.info.components {
                1 => fs::read(folder.join("a.pgx")),
                _ => fs::read(folder.join(format!("a_{component}.pgx"))),
            };
            let read = read.unwrap();
            let samples = &read[read.len() - plane.len()..];
            // PGX files of two bytes here have the high one first.
            let same = match case.planes[component].bits {
                ..=8 => samples == plane,
                _ => samples
                    .chunks(2)
                    .zip(plane.chunks(2))
                    .all(|(one, other)| [one[1], one[0]] == other[..]),
            };
            assert!(same, "{name}, component {component}");
        }
        if let [
            Part2Plane {
                bits: 8,
                signed: false,
                ..
            },
        ] = case.planes[..]
        {
            succeed(&folder, "decode a.j2k a.pgx --force --region 3,2,9,5");
            let read = fs::read(folder.join("a.pgx")).unwrap();
            assert!(read.starts_with(b"PG ML +8 9 5\n"), "{name}");
            let whole = planes_of(&image)[0].chunks(case.width as usize);
            let rows = whole.skip(2).take(5);
            let part: Vec<u8> = rows.flat_map(|row| row[3..12].to_vec()).collect();
            assert!(read.ends_with(&part), "{name}");
            parts += 1;
        }
        remove(&folder, "a");
    }
    assert!(parts > 10);
}

#[test]
fn the_library_refuses_the_same_by_name() {
    let folder = folder("part2-refused");
    let mut own = 0;
    for (case, _) in part2_refused() {
        // What no command asks for: a list of components that ends before the
        // image does, numbers that are none, and lists of nothing.
        let library = case.encode().unwrap_err().to_string();
        for options in [true, false] {
            let error = match (case.name, options) {
                ("own-missing", _) => continue,
                ("dc-nan", true) => "is not a decimal number",
                // The file has a name where a number is missing.
                ("dc-nan" | "offsets-nan" | "kernel-nan", _) => "needs a number",
                ("stage-empty", _) => "a stage needs a collection",
                ("collection-empty", _) => "inputs needs a number",
                _ => &library,
            };
            own += usize::from(error != library);
            let line = line(&folder, &case, options);
            let said = fail(&folder, &format!("encode {line} a.j2k"));
            assert!(said.contains(error), "{}: {said}", case.name);
            assert!(!folder.join("a.j2k").exists());
        }
    }
    assert_eq!(own, 10);
}

/// A target quality is one of samples, and a curve codes other values.
#[test]
fn a_quality_of_a_curve_is_refused() {
    let folder = with_pictures("part2-quality");
    let line = format!("encode --psnr 30 --point-transform {GAMMA} grey a.j2k");
    let error = fail(&folder, &line);
    assert!(error.contains("`quality_layers`"), "{error}");
}

#[test]
fn a_jpx_file_has_every_one_of_the_codestreams() {
    let folder = folder("part2-jpx");
    let sent = |name: &str| succeed(&folder, name);
    for case in encoded() {
        let name = case.name;
        let line = line(&folder, &case, true);
        let expected = case.encode().unwrap();
        let color = match case.planes.len() {
            1 => "--color grayscale",
            2 => "--color grayscale --channels 0=color:1,1=opacity",
            _ => "--color srgb",
        };
        fs::write(folder.join("kept.j2k"), &expected).unwrap();
        // Of the picture, of the codestream, and of both.
        let mut made = vec![format!("{color} kept.j2k")];
        if case.planes.len() == 1 || is_colour(&case) {
            made.push(format!("{color} {line}"));
            made.push(format!("{color} {line} kept.j2k"));
        }
        for arguments in made {
            assert_eq!(sent(&format!("encode --force {arguments} a.jpx")), "");
            let file = fs::read(folder.join("a.jpx")).unwrap();
            let file = read_jpx(&file, &JpxLimits::default()).unwrap();
            assert!(file.departures().is_empty(), "{name}: {arguments}");
            for index in 0..file.codestreams.len() {
                let kept = read_jpx_codestream(&file, index).unwrap();
                assert!(*kept == expected, "{name}: {arguments}");
            }
        }
        sent("decode a.jpx layer.png --layer 0");
        sent("decode kept.j2k kept.pgx --components all");
        sent("decode a.jpx within.pgx --codestream 0 --components all");
        for made in names(&folder) {
            let Some(rest) = made.strip_prefix("within") else {
                continue;
            };
            let kept = fs::read(folder.join(format!("kept{rest}"))).unwrap();
            let within = fs::read(folder.join(&made)).unwrap();
            assert!(within == kept, "{name}: {made}");
        }
        for made in ["layer", "kept", "within"] {
            remove(&folder, made);
        }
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
