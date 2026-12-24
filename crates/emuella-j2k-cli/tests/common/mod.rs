//! What the tests of reading and of writing share: folders, runs of the
//! program and a picture.

use emuella_j2k_core::{
    GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeOptions, encode_general,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// An empty folder for one test.
pub fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if folder.exists() {
        fs::remove_dir_all(&folder).unwrap();
    }
    fs::create_dir(&folder).unwrap();
    folder
}

pub fn names(folder: &Path) -> Vec<String> {
    let mut names = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Run the program in `folder` with the words of `line`.
pub fn program(folder: &Path, line: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
        .args(line.split_whitespace())
        .current_dir(folder)
        .output()
        .unwrap()
}

/// Run the program without a message, and return its standard output.
pub fn succeed(folder: &Path, line: &str) -> String {
    let output = program(folder, line);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{line}: {errors}");
    assert_eq!(errors, "", "{line}");
    String::from_utf8(output.stdout).unwrap()
}

/// Run the program to a refusal, and return its message.
pub fn fail(folder: &Path, line: &str) -> String {
    let output = program(folder, line);
    assert_eq!(output.status.code(), Some(2), "{line}");
    assert!(output.stdout.is_empty(), "{line}");
    String::from_utf8(output.stderr).unwrap()
}

pub const WIDTH: usize = 40;
pub const HEIGHT: usize = 24;

/// Samples that vary in both directions, so that a crop, a smaller size and
/// the order of the components all show.
pub fn plane(seed: usize) -> Vec<u8> {
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x * 5 + y * 3 + seed * 60 + x * y % 7) as u8))
        .collect()
}

/// The three planes of an 8-bit colour image.
pub fn planes() -> [Vec<u8>; 3] {
    [0, 1, 2].map(plane)
}

pub fn components(planes: &[Vec<u8>]) -> Vec<GeneralEncodeComponent<'_>> {
    planes
        .iter()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, WIDTH))
        .collect()
}

/// A codestream of three components, of which the last two have fewer samples
/// and bits than the first.
#[allow(dead_code, reason = "only files that are written need it")]
pub fn unlike() -> Vec<u8> {
    let half = |seed| {
        let samples = plane(seed).into_iter().step_by(2);
        samples.take(20 * 12).map(|sample| sample >> 3).collect()
    };
    let planes: [Vec<u8>; 3] = [plane(0), half(1), half(2)];
    let less = |plane| GeneralEncodeComponent::new(5, false, plane, 20).with_separation(2, 2);
    let components = [
        GeneralEncodeComponent::new(8, false, &planes[0], WIDTH),
        less(&planes[1]),
        less(&planes[2]),
    ];
    let image = GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components);
    encode_general(&image, &GeneralEncodeOptions::default()).unwrap()
}

/// The block coder of a JPH file.
pub const HT: GeneralEncodeBlockCoder =
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup);

/// The samples of a PGM or PPM file of 8-bit samples.
pub fn pixmap(path: &Path, magic: &str, width: u32, height: u32) -> Vec<u8> {
    let file = fs::read(path).unwrap();
    let header = format!("{magic}\n{width} {height}\n255\n");
    assert!(file.starts_with(header.as_bytes()), "{}", path.display());
    file[header.len()..].to_vec()
}

pub fn interleaved(planes: &[Vec<u8>]) -> Vec<u8> {
    (0..planes[0].len())
        .flat_map(|at| planes.iter().map(move |plane| plane[at]))
        .collect()
}

/// An ICC s15Fixed16Number.
pub fn fixed(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

/// A synthetic version 4.3 greyscale input profile whose curve is a power of
/// two.
pub fn grey_profile() -> Vec<u8> {
    let white = [0.9642, 1.0, 0.8249].map(fixed).concat();
    let tags: [(&[u8; 4], Vec<u8>); 4] = [
        (b"desc", [&b"desc"[..], &[0; 12]].concat()),
        (b"cprt", b"text\0\0\0\0none".to_vec()),
        (b"wtpt", [b"XYZ \0\0\0\0", &white[..]].concat()),
        // One entry of a curve is its exponent as an u8Fixed8Number.
        (b"kTRC", b"curv\0\0\0\0\0\0\0\x01\x02\0".to_vec()),
    ];
    let mut offset = 132 + 12 * tags.len();
    let mut table = (tags.len() as u32).to_be_bytes().to_vec();
    let mut elements = Vec::new();
    for (signature, element) in &tags {
        table.extend(*signature);
        table.extend((offset as u32).to_be_bytes());
        table.extend((element.len() as u32).to_be_bytes());
        elements.extend(element);
        elements.resize(elements.len().next_multiple_of(4), 0);
        offset = 132 + 12 * tags.len() + elements.len();
    }
    let mut header = vec![0; 128];
    header[..4].copy_from_slice(&(offset as u32).to_be_bytes());
    header[8..10].copy_from_slice(&[4, 0x30]);
    header[12..24].copy_from_slice(b"scnrGRAYXYZ ");
    header[36..40].copy_from_slice(b"acsp");
    header[68..80].copy_from_slice(&white);
    [header, table, elements].concat()
}
