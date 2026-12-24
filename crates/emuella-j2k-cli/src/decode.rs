//! `decode`: write a picture file from a codestream or file.

use crate::arguments::{Argument, Arguments, number, set};
use crate::picture::{self, Channel, Color, Format, Picture};
use crate::{parse_max_threads, print_text, read_input};
use emuella_j2k_core::{
    ColorModel, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions,
    FileColorInfo, IccRenderingIntent, Image, ImageData, J2kError, PartialDecodeOptions, Region,
    ResolutionLevel, TileSelection, decode, decode_partial, decode_rendered_partial,
    inspect_file_color,
};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

pub(crate) const HELP: &str = "\
usage: emuella-j2k decode [options] INPUT OUTPUT

Decode a raw codestream, or a JP2 or JPH file, to a picture file. The colours
that the file describes are rendered as greyscale or sRGB, unless --components
asks for the components as they are stored.

OUTPUT's name gives the format: .pgm, .ppm or .pnm, .pgx or .png. A PGX file
holds one component, so several are written to NAME_0.pgx, NAME_1.pgx and so on.

options:
  --format FORMAT              pnm, pgx or png, whatever OUTPUT's name
  --force                      replace files that exist, keeping their mode
  --components all|N,N,...     write stored components, counted from 0
  --region X,Y,WIDTH,HEIGHT    decode a rectangle of the full-size image
  --tile X,Y                   decode one tile, by its column and row from 0
  --reduce N                   leave out the N finest levels; each halves the size
  --layers N                   use the first N quality layers only
  --icc-intent INTENT          render through any ICC profile, with the intent
                               perceptual, relative, saturation or absolute
  --black-point-compensation   compensate for the profile's black point
  --max-output-samples N       refuse an image of more samples
  --max-threads N              use at most N threads
  --help                       show this help
";

#[derive(Debug, PartialEq, Eq)]
struct Request {
    input: PathBuf,
    output: PathBuf,
    format: Format,
    force: bool,
    source: Source,
}

/// Which decode serves a request.
#[derive(Debug, PartialEq, Eq)]
enum Source {
    Components(PartialDecodeOptions),
    Rendered(DecodeOptions),
    /// A rendered part, resolution or quality.
    RenderedPartial(PartialDecodeOptions),
}

pub(crate) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let Some(request) = parse(arguments)? else {
        return print_text(HELP);
    };
    let bytes = read_input(&request.input)?;
    let (image, srgb) = decode_image(&bytes, &request.source)
        .map_err(|error| format!("cannot decode {}: {error}", request.input.display()))?;
    let pictures = pictures(&image, srgb, &request)?;
    for (_, picture) in &pictures {
        picture::check(picture, request.format)?;
    }
    write_files(&pictures, &request)
}

/// The request, or `None` for `--help`.
fn parse(arguments: Vec<OsString>) -> Result<Option<Request>, String> {
    let mut arguments = Arguments::new(arguments);
    let mut paths = Vec::new();
    let mut format = None;
    let mut force = None;
    let mut components = None;
    let mut region = None;
    let mut tile = None;
    let mut reduce = None;
    let mut layers = None;
    let mut intent = None;
    let mut compensation = None;
    let mut max_samples = None;
    let mut max_threads = None;
    while let Some(argument) = arguments.next()? {
        let name = match argument {
            Argument::Option(name) => name,
            Argument::Positional(path) => {
                paths.push(path);
                continue;
            }
        };
        match name.as_str() {
            "--help" => return Ok(None),
            "--force" => set(&mut force, &name, ())?,
            "--black-point-compensation" => set(&mut compensation, &name, ())?,
            "--format" => {
                let value = match arguments.value(&name)?.as_str() {
                    "pnm" => Format::Pnm,
                    "pgx" => Format::Pgx,
                    "png" => Format::Png,
                    other => return Err(format!("{name}: {other:?} is not pnm, pgx or png")),
                };
                set(&mut format, &name, value)?;
            }
            "--components" => {
                let value = arguments.value(&name)?;
                let value = if value == "all" {
                    ComponentSelection::All
                } else {
                    let indices = value.split(',').map(|index| number(index, &name));
                    ComponentSelection::Indices(indices.collect::<Result<_, _>>()?)
                };
                set(&mut components, &name, value)?;
            }
            "--region" => {
                let [x, y, width, height] = arguments.numbers(&name)?;
                let value = Region {
                    x,
                    y,
                    width,
                    height,
                };
                set(&mut region, &name, value)?;
            }
            "--tile" => {
                let [tile_x, tile_y] = arguments.numbers(&name)?;
                set(&mut tile, &name, TileSelection { tile_x, tile_y })?;
            }
            "--reduce" => {
                let value = arguments.number(&name)?;
                set(&mut reduce, &name, value)?;
            }
            "--layers" => {
                let value = arguments.number::<u16>(&name)?;
                set(&mut layers, &name, value)?;
            }
            "--icc-intent" => {
                let value = match arguments.value(&name)?.as_str() {
                    "perceptual" => IccRenderingIntent::Perceptual,
                    "relative" => IccRenderingIntent::MediaRelativeColorimetric,
                    "saturation" => IccRenderingIntent::Saturation,
                    "absolute" => IccRenderingIntent::IccAbsoluteColorimetric,
                    other => {
                        return Err(format!(
                            "{name}: {other:?} is not perceptual, relative, saturation or absolute"
                        ));
                    }
                };
                set(&mut intent, &name, value)?;
            }
            "--max-output-samples" => {
                let value = arguments.number(&name)?;
                set(&mut max_samples, &name, value)?;
            }
            "--max-threads" => {
                let value = parse_max_threads(&arguments.value(&name)?)?;
                set(&mut max_threads, &name, value)?;
            }
            _ => return Err(format!("decode has no option {name:?}\n{HELP}")),
        }
    }
    let [input, output] = <[PathBuf; 2]>::try_from(paths)
        .map_err(|_| format!("decode takes an INPUT and an OUTPUT\n{HELP}"))?;
    let format = match format {
        Some(format) => format,
        None => format_of(&output)?,
    };

    let part = region.is_some()
        || tile.is_some()
        || layers.is_some()
        || reduce.is_some_and(|levels| levels != 0);
    if compensation.is_some() && intent.is_none() {
        return Err("--black-point-compensation needs --icc-intent".to_owned());
    }
    if intent.is_some() && components.is_some() {
        return Err(
            "--icc-intent renders colours, and --components asks for what is stored".to_owned(),
        );
    }
    let mut limits = DecodeLimits::default();
    if let Some(samples) = max_samples {
        limits = limits.with_max_output_samples(samples);
    }
    if let Some(threads) = max_threads {
        limits = limits.with_max_threads(threads);
    }
    let partial = PartialDecodeOptions::default()
        .with_region(region)
        .with_tile(tile)
        .with_resolution(match reduce.unwrap_or(0) {
            0 => ResolutionLevel::Full,
            discard_levels => ResolutionLevel::Reduced { discard_levels },
        })
        .with_max_quality_layers(layers)
        .with_target_layout(ComponentLayout::Planar)
        .with_limits(limits);
    let source = match components {
        Some(components) => Source::Components(partial.with_components(components)),
        None if part => Source::RenderedPartial(
            partial
                .with_any_icc_profile(intent)
                .with_icc_black_point_compensation(compensation.is_some()),
        ),
        None => Source::Rendered(
            DecodeOptions::default()
                .with_mode(DecodeMode::Rendered)
                .with_target_layout(ComponentLayout::Planar)
                .with_any_icc_profile(intent)
                .with_icc_black_point_compensation(compensation.is_some())
                .with_limits(limits),
        ),
    };
    Ok(Some(Request {
        input,
        output,
        format,
        force: force.is_some(),
        source,
    }))
}

/// The lower-case extension of `path`.
fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

fn format_of(output: &Path) -> Result<Format, String> {
    match extension(output).as_deref() {
        Some("pgm" | "ppm" | "pnm") => Ok(Format::Pnm),
        Some("pgx") => Ok(Format::Pgx),
        Some("png") => Ok(Format::Png),
        _ => Err(format!(
            "the name of {} does not end in .pgm, .ppm, .pnm, .pgx or .png; choose a --format",
            output.display()
        )),
    }
}

/// Decode a request, and tell whether its colours are those of sRGB.
fn decode_image(bytes: &[u8], source: &Source) -> Result<(Image, bool), String> {
    let (rendered, intent) = match source {
        Source::Components(options) => {
            return decode_partial(bytes, options)
                .map(|image| (image, false))
                .map_err(|error| error.to_string());
        }
        Source::Rendered(options) => (decode(bytes, options), options.any_icc_profile),
        Source::RenderedPartial(options) => (
            decode_rendered_partial(bytes, options),
            options.any_icc_profile,
        ),
    };
    let color = inspect_file_color(bytes);
    let image = rendered.map_err(|error| match error {
        J2kError::Unsupported { .. } => {
            let any_profile = matches!(color, Ok(Some(FileColorInfo::AnyIccProfile)));
            let hint = if any_profile && intent.is_none() {
                "--icc-intent renders through the file's ICC profile"
            } else {
                "--components all decodes the components as they are stored"
            };
            format!("{error}; {hint}")
        }
        _ => error.to_string(),
    })?;
    // A raw codestream names no colour space.
    let srgb = matches!(
        color,
        Ok(Some(
            FileColorInfo::Grayscale
                | FileColorInfo::Srgb
                | FileColorInfo::Sycc
                | FileColorInfo::RestrictedIccProfile
                | FileColorInfo::AnyIccProfile
                // Code points of Rec. ITU-T H.273, which are rendered as sRGB.
                | FileColorInfo::OtherMethod(5)
        ))
    );
    Ok((image, srgb))
}

/// The picture of each file to write.
fn pictures<'a>(
    image: &'a Image,
    srgb: bool,
    request: &Request,
) -> Result<Vec<(PathBuf, Picture<'a>)>, String> {
    let ImageData::Planes(planes) = &image.data else {
        return Err("the codec returned interleaved samples for a planar request".to_owned());
    };
    let channels = image
        .component_info
        .iter()
        .zip(planes)
        .map(|(info, samples)| Channel { info, samples })
        .collect::<Vec<_>>();
    if channels.is_empty() || channels.len() != planes.len() {
        return Err("the codec described other planes than it returned".to_owned());
    }
    if request.format == Format::Pgx && channels.len() > 1 {
        return Ok(channels
            .into_iter()
            .enumerate()
            .map(|(position, channel)| {
                let index = channel.info.source_component.map_or(position, usize::from);
                let picture = Picture {
                    channels: vec![channel],
                    color: Color::Other,
                    srgb,
                };
                (numbered(&request.output, index), picture)
            })
            .collect());
    }
    let color = if matches!(request.source, Source::Components(_)) {
        // The caller chose the components, so their number says what they are.
        match channels.len() {
            1 => Color::Grey,
            3 => Color::Rgb,
            _ => Color::Other,
        }
    } else {
        match image.info.color_model {
            ColorModel::Grayscale => Color::Grey,
            ColorModel::Rgb => Color::Rgb,
            ColorModel::Rgba => Color::Rgba,
            _ => Color::Other,
        }
    };
    if request.format == Format::Pnm {
        let wanted = match extension(&request.output).as_deref() {
            Some("pgm") => Some(Color::Grey),
            Some("ppm") => Some(Color::Rgb),
            _ => None,
        };
        if matches!(color, Color::Grey | Color::Rgb) && wanted.is_some_and(|wanted| wanted != color)
        {
            return Err(format!(
                "a .pgm file holds one component and a .ppm file three, not {}; a .pnm file holds either",
                channels.len()
            ));
        }
    }
    let picture = Picture {
        channels,
        color,
        srgb,
    };
    Ok(vec![(request.output.clone(), picture)])
}

/// `NAME_INDEX.pgx` for `NAME.pgx`.
fn numbered(output: &Path, index: usize) -> PathBuf {
    let mut name = output.file_stem().unwrap_or_default().to_owned();
    name.push(format!("_{index}"));
    if let Some(extension) = output.extension() {
        name.push(".");
        name.push(extension);
    }
    output.with_file_name(name)
}

/// One file being written.
struct Target<'a> {
    path: &'a Path,
    /// The file that holds the picture until `path` is replaced.
    temporary: Option<PathBuf>,
    /// Whether this program made the file that it writes, and so may remove it.
    made: bool,
}

/// Write every picture, or none: the files that this call made are removed when
/// one fails, and a file that `--force` replaces stays whole until every
/// picture is written beside it. The files are then replaced one by one, so a
/// failure there leaves those before it replaced.
fn write_files(pictures: &[(PathBuf, Picture<'_>)], request: &Request) -> Result<(), String> {
    for (path, _) in pictures {
        if !request.force && path.symlink_metadata().is_ok() {
            return Err(exists(path));
        }
        if same_file(path, &request.input) {
            return Err(format!("{} is the input", path.display()));
        }
    }
    let mut targets = Vec::new();
    let mut temporary_names = 0..=u32::from(u16::MAX);
    let mut result = pictures.iter().try_for_each(|(path, picture)| {
        let (file, target) = open(path, request.force, &mut temporary_names)?;
        targets.push(target);
        let mut out = BufWriter::new(file);
        picture::write(picture, request.format, &mut out)
            .map_err(|error| cannot_write(path, error))?;
        out.flush().map_err(|error| cannot_write(path, error))
    });
    if result.is_ok() {
        result = targets.iter_mut().try_for_each(|target| {
            if let Some(temporary) = &target.temporary {
                // Renaming replaces the name. What another name of the old
                // file holds, or a link led to, stays as it is.
                fs::rename(temporary, target.path)
                    .map_err(|error| cannot_write(target.path, error))?;
                target.temporary = None;
                target.made = false;
            }
            Ok(())
        });
    }
    if result.is_err() {
        for target in targets.iter().filter(|target| target.made) {
            // The first error is the one to report.
            let _ = fs::remove_file(target.temporary.as_deref().unwrap_or(target.path));
        }
    }
    result
}

/// Open a file for the picture that `path` is to hold, never one that exists
/// unless it is a device, a pipe or a standard stream. `temporary_names` has the
/// numbers of temporary files that this call has not tried.
fn open<'a>(
    path: &'a Path,
    force: bool,
    temporary_names: &mut impl Iterator<Item = u32>,
) -> Result<(File, Target<'a>), String> {
    let mut options = OpenOptions::new();
    options.write(true);
    let existing = if force { fs::metadata(path).ok() } else { None };
    let direct = match &existing {
        // The name leads to a file that this program was started with, such
        // as /dev/stdout, so replacing the name would not reach it.
        Some(metadata) if metadata.is_file() => standard_stream(metadata).map(Ok),
        Some(_) => Some(options.open(path)),
        None => None,
    };
    if let Some(file) = direct {
        let file = file.map_err(|error| cannot_write(path, error))?;
        let target = Target {
            path,
            temporary: None,
            made: false,
        };
        return Ok((file, target));
    }
    options.create_new(true);
    if !force {
        // Another program may have made the file since it was looked for.
        let file = options.open(path).map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                exists(path)
            } else {
                cannot_write(path, error)
            }
        })?;
        let target = Target {
            path,
            temporary: None,
            made: true,
        };
        return Ok((file, target));
    }
    for number in temporary_names {
        let name = format!(".emuella-j2k-{}-{number}.tmp", std::process::id());
        let temporary = path.with_file_name(name);
        let file = match options.open(&temporary) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(cannot_write(path, error)),
        };
        if let Some(metadata) = &existing
            && let Err(error) = keep_mode(&file, metadata)
        {
            // The first error is the one to report.
            let _ = fs::remove_file(temporary);
            return Err(cannot_write(path, error));
        }
        let target = Target {
            path,
            temporary: Some(temporary),
            made: true,
        };
        return Ok((file, target));
    }
    Err(cannot_write(
        path,
        "every name for a temporary file beside it is taken",
    ))
}

/// The standard output or error stream, when it is the file of `metadata`. It
/// is written from where the stream stands, or at the end of one that appends.
#[cfg(unix)]
fn standard_stream(metadata: &fs::Metadata) -> Option<File> {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    let (output, error) = (std::io::stdout(), std::io::stderr());
    [output.as_fd(), error.as_fd()]
        .into_iter()
        .filter_map(|stream| stream.try_clone_to_owned().ok())
        .map(File::from)
        .find(|stream| {
            stream.metadata().is_ok_and(|stream| {
                (stream.dev(), stream.ino()) == (metadata.dev(), metadata.ino())
            })
        })
}

#[cfg(not(unix))]
fn standard_stream(_: &fs::Metadata) -> Option<File> {
    None
}

/// Let those read and write `file` who could the file that it replaces.
#[cfg(unix)]
fn keep_mode(file: &File, replaced: &fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = |metadata: &fs::Metadata| metadata.permissions().mode() & 0o777;
    // Some file systems have one mode for every file and take no other.
    if mode(&file.metadata()?) == mode(replaced) {
        return Ok(());
    }
    file.set_permissions(fs::Permissions::from_mode(mode(replaced)))
}

#[cfg(not(unix))]
fn keep_mode(_: &File, _: &fs::Metadata) -> std::io::Result<()> {
    Ok(())
}

fn cannot_write(path: &Path, error: impl std::fmt::Display) -> String {
    format!("cannot write {}: {error}", path.display())
}

fn exists(path: &Path) -> String {
    format!("{} exists; --force replaces it", path.display())
}

fn same_file(output: &Path, input: &Path) -> bool {
    match (output.canonicalize(), input.canonicalize()) {
        (Ok(output), Ok(input)) => output == input,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(line: &str) -> Result<Request, String> {
        parse(line.split_whitespace().map(OsString::from).collect())
            .map(|request| request.expect("not a request for help"))
    }

    #[test]
    fn a_plain_request_renders_the_whole_image() {
        let request = request("a.jp2 b.PNG").unwrap();
        assert_eq!(
            request,
            Request {
                input: "a.jp2".into(),
                output: "b.PNG".into(),
                format: Format::Png,
                force: false,
                source: Source::Rendered(DecodeOptions::default().with_mode(DecodeMode::Rendered)),
            }
        );
    }

    #[test]
    fn every_option_reaches_the_codec() {
        let limits = DecodeLimits::default()
            .with_max_output_samples(99)
            .with_max_threads(3);
        let window = PartialDecodeOptions::default()
            .with_region(Some(Region {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            }))
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 2 })
            .with_max_quality_layers(Some(5))
            .with_limits(limits);
        let options =
            "--region 1,2,3,4 --reduce 2 --layers 5 --max-output-samples 99 --max-threads 3";
        let parsed = request(&format!("{options} --force --format pgx a b")).unwrap();
        assert_eq!((parsed.format, parsed.force), (Format::Pgx, true));
        assert_eq!(parsed.source, Source::RenderedPartial(window.clone()));
        assert_eq!(
            request(&format!("a b.ppm {options} --components=2,0"))
                .unwrap()
                .source,
            Source::Components(window.with_components(ComponentSelection::Indices(vec![2, 0])))
        );
        assert_eq!(
            request("--tile 1,2 --components all a b.pgm")
                .unwrap()
                .source,
            Source::Components(
                PartialDecodeOptions::default().with_tile(Some(TileSelection {
                    tile_x: 1,
                    tile_y: 2
                }))
            )
        );
        for (option, part) in [
            (
                "--tile 1,2",
                PartialDecodeOptions::default().with_tile(Some(TileSelection {
                    tile_x: 1,
                    tile_y: 2,
                })),
            ),
            (
                "--reduce 1",
                PartialDecodeOptions::default()
                    .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 }),
            ),
            (
                "--layers 2",
                PartialDecodeOptions::default().with_max_quality_layers(Some(2)),
            ),
        ] {
            assert_eq!(
                request(&format!(
                    "{option} --icc-intent saturation --black-point-compensation a b.png"
                ))
                .unwrap()
                .source,
                Source::RenderedPartial(
                    part.with_any_icc_profile(Some(IccRenderingIntent::Saturation))
                        .with_icc_black_point_compensation(true)
                )
            );
        }
        assert_eq!(
            request("--reduce 0 --icc-intent relative --black-point-compensation a b.png")
                .unwrap()
                .source,
            Source::Rendered(
                DecodeOptions::default()
                    .with_any_icc_profile(Some(IccRenderingIntent::MediaRelativeColorimetric))
                    .with_icc_black_point_compensation(true)
            )
        );
    }

    #[test]
    fn requests_that_make_no_sense_are_refused() {
        for (line, message) in [
            ("a", "takes an INPUT and an OUTPUT"),
            ("a b.png c", "takes an INPUT and an OUTPUT"),
            ("a b", "choose a --format"),
            ("a b.jpg", "choose a --format"),
            ("a b.png --format jpg", "not pnm, pgx or png"),
            ("a b.png --reduced 1", "no option \"--reduced\""),
            ("a b.png --reduce 256", "--reduce"),
            ("a b.png --reduce 1 --reduce 1", "given twice"),
            ("a b.png --region 1,2,3", "4 numbers"),
            ("a b.png --components", "needs a value"),
            ("a b.png --components 1,,2", "--components"),
            ("a b.png --components -1", "--components"),
            ("a b.png --max-threads 0", "at least one"),
            ("a b.png --icc-intent vivid", "is not perceptual"),
            ("a b.png --black-point-compensation", "needs --icc-intent"),
            (
                "a b.png --icc-intent absolute --components all",
                "what is stored",
            ),
        ] {
            let error = request(line).unwrap_err();
            assert!(error.contains(message), "{line}: {error}");
        }
    }

    #[test]
    fn numbered_files_keep_their_folder_and_extension() {
        assert_eq!(
            numbered(Path::new("d.x/a.b.pgx"), 12),
            Path::new("d.x/a.b_12.pgx")
        );
        assert_eq!(numbered(Path::new("d/a"), 0), Path::new("d/a_0"));
    }
}
