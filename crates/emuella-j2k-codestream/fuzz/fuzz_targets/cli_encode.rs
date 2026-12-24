#![no_main]
// Of the program, only `encode` and the descriptions are used here.
#![allow(dead_code)]

use emuella_j2k_core::{JpxLimits, decode_partial, read_jpx_codestream};
use libfuzzer_sys::fuzz_target;

// The program's modules name one another from its root, so its root is this
// target's.
include!("../../../emuella-j2k-cli/src/main.rs");

#[path = "support/jpx.rs"]
mod jpx_file;
#[path = "support/mj2.rs"]
mod mj2_file;

/// The bytes that choose the command line, before the bytes of a file.
const DRAWN: usize = 12;

/// The bytes that choose, and zeros after them.
struct Choices<'a>(&'a [u8]);

impl Choices<'_> {
    fn below(&mut self, end: u8) -> u8 {
        self.0.split_off_first().copied().unwrap_or(0) % end
    }

    /// One of `all`, whose first stands for the option left out.
    fn one<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[usize::from(self.below(all.len() as u8))]
    }
}

/// A directory for the files of one command.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let name = format!("emuella-cli-encode-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // A finding leaves it, and another process may have the number again.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).expect("a directory");
        Self(path)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).expect("a file");
    }

    /// What `encode` writes to `output`, or `None` if it refuses. The words of
    /// `line` that name a file begin with `@`.
    fn encode(&self, line: &str, output: &str) -> Option<Vec<u8>> {
        let words = line.split_whitespace().map(|word| {
            let file = word.strip_prefix('@').map(|name| self.0.join(name));
            file.map_or_else(|| word.into(), PathBuf::into_os_string)
        });
        let output = self.0.join(output);
        let common = ["--max-threads", "2", "--max-output-bytes", "1048576"];
        let common = common.map(OsString::from);
        let arguments = common
            .into_iter()
            .chain(words)
            .chain([output.clone().into()]);
        let encoded = encode::run(arguments.collect());
        assert!(encoded.as_ref().err().is_none_or(|error| !error.is_empty()));
        // A command that is refused leaves nothing behind.
        assert_eq!(output.exists(), encoded.is_ok(), "{line}: {encoded:?}");
        encoded
            .is_ok()
            .then(|| std::fs::read(output).expect("the output"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // One that is left is no fault of the program.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// `encode` with what others write: the text of `--part2` for a picture, and raw
// codestreams that go into a JPX file or a movie. What it writes is read back.
fuzz_target!(|data: &[u8]| {
    let Some((chosen, file)) = data.split_at_checked(DRAWN) else {
        return;
    };
    let mut choices = Choices(chosen);
    let folder = Folder::new();
    match choices.below(4) {
        0 | 1 => extended(&folder, &mut choices, file),
        2 => layers(&folder, &mut choices, file),
        _ => frames(&folder, &mut choices, file),
    }
});

/// Writes a small PGX picture.
fn picture(folder: &Folder, name: &str, (width, height): (u8, u8), bits: u8, signed: bool) {
    let sign = if signed { '-' } else { '+' };
    let mut bytes = format!("PG ML {sign}{bits} {width} {height}\n").into_bytes();
    let mut state = u32::from(bits) << 8 | u32::from(name.as_bytes()[0]);
    for _ in 0..u16::from(width) * u16::from(height) {
        state = state.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        let sample = state >> (32 - u32::from(bits));
        bytes.extend_from_slice(&sample.to_be_bytes()[4 - usize::from(bits.div_ceil(8))..]);
    }
    folder.write(name, &bytes);
}

/// Encodes a picture with the settings of a text.
fn extended(folder: &Folder, choices: &mut Choices<'_>, text: &[u8]) {
    folder.write("text", text);
    let size = (1 + choices.below(24), 1 + choices.below(24));
    let bits = 1 + choices.below(16);
    let form = choices.below(8);
    let count = 1 + choices.below(4);
    let mut line = "--part2 @text".to_owned();
    for name in &["a", "b", "c", "d"][..count.into()] {
        // Not all alike, one time in four.
        let own = if form & 3 == 3 && *name == "b" {
            1 + bits % 12
        } else {
            bits
        };
        picture(folder, name, size, own, form & 4 != 0);
        line += &format!(" @{name}");
    }
    for all in [
        ["", "--levels 1", "--levels 2", "--levels 3"],
        ["", "--step 0.5", "--step 4", "--derived-step 9:100"],
        ["", "--style bypass", "--coder high-throughput", "--rate 2"],
        [
            "",
            "--trellis on",
            "--deadzone 9000",
            "--component 1 --levels 2",
        ],
        [
            "",
            "--bypass-start 3",
            "--dc-offsets signed-16:1,2,3",
            "--point-transform sign-magnitude",
        ],
        ["", "--tile-size 9x9", "--roi 1,1,3,3", "--code-block 8x8"],
    ] {
        line = format!("{} {line}", choices.one(&all));
    }
    // A JPX file has a layer for each picture of this kind.
    if choices.below(4) == 3 {
        let line = format!("--color grayscale {line}");
        if let Some(file) = folder.encode(&line, "out.jpx") {
            jpx_file::walk(&file);
        }
        return;
    }
    let Some(codestream) = folder.encode(&line, "out.j2k") else {
        return;
    };
    let description = info::Description::read(&codestream).expect("a codestream that was written");
    assert!(description.text().ends_with('\n'));
    let decoded = decode_partial(&codestream, &PartialDecodeOptions::default());
    let decoded = decoded.unwrap_or_else(|error| panic!("{line}: {error}"));
    assert_eq!(
        (decoded.info.width, decoded.info.height),
        (size.0.into(), size.1.into())
    );
    assert_eq!(decoded.info.components, u16::from(count));
}

/// The colours and channels of a file round codestreams.
const COLOURS: [&str; 6] = [
    "--color grayscale",
    "--color srgb",
    "--color sycc",
    "--color grayscale --channels 0=color:1,1=opacity",
    "--color srgb --channels 0=color:1,1=color:2,2=color:3,3=opacity",
    "",
];

/// Puts a codestream into a JPX file, alone or with others.
fn layers(folder: &Folder, choices: &mut Choices<'_>, codestream: &[u8]) {
    folder.write("a", codestream);
    picture(folder, "b", (5, 7), 8, false);
    let line = [
        choices.one(&COLOURS),
        choices.one(&[
            "",
            "--baseline",
            "--canvas 16x16 --repeat forever",
            "--label all",
        ]),
        choices.one(&[
            "",
            "--time 5",
            "--scale 8x8",
            "--crop 0,0,2,2 --turn 90,flip",
        ]),
        choices.one(&["@a", "@a @a", "@a @b", "@a @b --layer 0 --codestreams 0,1"]),
    ];
    let Some(file) = folder.encode(&line.join(" "), "out.jpx") else {
        return;
    };
    let read = emuella_j2k_core::read_jpx(&file, &JpxLimits::default()).expect("a written file");
    assert!(read.departures().is_empty());
    if codestream.starts_with(&[0xff, 0x4f, 0xff, 0x51]) {
        let kept = read_jpx_codestream(&read, 0).expect("a codestream");
        assert!(*kept == *codestream);
    }
    jpx_file::walk(&file);
}

/// Makes a movie with a codestream for a frame, alone or with others.
fn frames(folder: &Folder, choices: &mut Choices<'_>, codestream: &[u8]) {
    folder.write("a", codestream);
    picture(folder, "b", (5, 7), 8, false);
    let line = [
        "--frame-rate 25",
        choices.one(&COLOURS),
        choices.one(&["", "", "--fields top-first", "--fields unknown"]),
        choices.one(&["@a", "@a @a", "@a @b", "@b @a"]),
    ];
    if let Some(file) = folder.encode(&line.join(" "), "out.mj2") {
        mj2::read(&file).expect("a written movie");
        mj2_file::walk(&file);
    }
}
