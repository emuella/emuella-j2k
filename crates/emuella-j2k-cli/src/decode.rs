//! `decode`: write a picture file from a codestream or file.

use crate::arguments::{Argument, Arguments, number, set};
use crate::picture::{self, Channel, Color, Format, Picture};
use crate::{jpx, output, parse_max_threads, print_text, read_input};
use emuella_j2k_core::{
    ColorModel, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions,
    FileColorInfo, IccRenderingIntent, Image, ImageData, InspectOptions, J2kError, JpxColorMethod,
    JpxFile, JpxLimits, PartialDecodeOptions, Region, ResolutionLevel, TileSelection, decode,
    decode_jpx_layer, decode_partial, decode_partial_component_info, decode_rendered_partial,
    decode_rendered_partial_info, decode_shape, inspect, inspect_file_color, read_jpx_codestream,
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) const HELP: &str = "\
usage: emuella-j2k decode [options] INPUT OUTPUT

Decode a raw codestream, or a JP2 or JPH file, to a picture file. The colours
that the file describes are rendered as greyscale or sRGB, unless --components
asks for the components as they are stored.

OUTPUT's name gives the format: .pgm, .ppm or .pnm, .pgx or .png. A PGX file
holds one component, so several are written to NAME_0.pgx, NAME_1.pgx and so on.

--codestream, --layer or --frame reads INPUT as a JPX file, and tells on
standard error which rules of the standard it breaks. The first two take one
codestream, as if it were a file of its own, or one compositing layer. --frame
takes one picture of the layers together, or all of them, written to NAME_0.png,
NAME_1.png and so on.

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
  --codestream N               decode codestream N of a JPX file, from 0
  --layer N                    render compositing layer N of a JPX file, from 0
  --frame N|all                compose picture N of a JPX file, from 0, or all
  --thread N                   take the pictures of presentation thread N, not 0
  --max-boxes N                refuse a JPX file of more boxes than N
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
    jpx: Option<Jpx>,
    source: Source,
}

/// What to take from a JPX file, and the limits of reading it.
#[derive(Debug, PartialEq, Eq)]
struct Jpx {
    part: jpx::Part,
    limits: JpxLimits,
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
    let failed = |error: String| format!("cannot decode {}: {error}", request.input.display());
    let (image, srgb) = match &request.jpx {
        None => decode_image(&bytes, &request.source).map_err(|error| {
            let mut message = explained(&error, &bytes, &request.source);
            // Those options help with a file that cannot be read without them,
            // or that has several codestreams, but not with a limit.
            let helps = match inspect(&bytes, &InspectOptions::default()) {
                Ok(metadata) => {
                    let container = metadata.container;
                    matches!(error, J2kError::Unsupported { .. })
                        && container.is_some_and(|one| one.codestream_count > 1)
                }
                Err(_) => true,
            };
            if helps {
                let advice = "--codestream, --layer or --frame decodes a JPX file";
                message += &jpx::hint(&bytes, advice);
            }
            failed(message)
        })?,
        Some(from) => {
            let file = jpx::read(&bytes, &from.limits, &request.input).map_err(failed)?;
            if let jpx::Part::Frames {
                thread,
                frame: None,
            } = from.part
            {
                return write_frames(&file, thread, &request);
            }
            decode_jpx(&file, from.part, &request.source).map_err(failed)?
        }
    };
    let pictures = pictures(&image, srgb, &request, &request.output)?;
    for (_, picture) in &pictures {
        picture::check(picture, request.format)?;
    }
    output::write(
        &pictures,
        &[&request.input],
        request.force,
        |picture, out| picture::write(picture, request.format, out),
    )
}

/// The image that is asked for from a JPX file, and whether its colours are
/// those of sRGB.
fn decode_jpx(
    file: &JpxFile<'_>,
    part: jpx::Part,
    source: &Source,
) -> Result<(Image, bool), String> {
    if let jpx::Part::Codestream(index) = part {
        let bytes = read_jpx_codestream(file, index).map_err(|error| error.to_string())?;
        return decode_image(&bytes, source).map_err(|error| explained(&error, &bytes, source));
    }
    let options = whole_layers(source)?;
    // What is rendered has the colours of sRGB, or another colour model.
    match part {
        jpx::Part::Layer(index) => match decode_jpx_layer(file, index, options) {
            Ok(image) => Ok((image, true)),
            Err(error @ J2kError::Unsupported { .. })
                if options.any_icc_profile.is_none()
                    && file
                        .color_specifications(index)
                        .iter()
                        .any(|one| matches!(one.method, JpxColorMethod::AnyIcc(_))) =>
            {
                Err(format!(
                    "{error}; --icc-intent renders through the file's ICC profile"
                ))
            }
            Err(error) => Err(error.to_string()),
        },
        jpx::Part::Frames {
            thread,
            frame: Some(index),
        } => jpx::frame(file, thread, index, options).map(|image| (image, true)),
        jpx::Part::Frames { frame: None, .. } | jpx::Part::Codestream(_) => {
            Err("this is not one picture".to_owned())
        }
    }
}

/// The options of rendering, which takes whole layers.
fn whole_layers(source: &Source) -> Result<&DecodeOptions, String> {
    match source {
        Source::Rendered(options) => Ok(options),
        _ => Err("only whole layers are rendered".to_owned()),
    }
}

/// Write every picture of a presentation thread, holding one at a time.
fn write_frames(file: &JpxFile<'_>, thread: usize, request: &Request) -> Result<(), String> {
    let failed = |error: String| format!("cannot decode {}: {error}", request.input.display());
    let options = whole_layers(&request.source).map_err(failed)?;
    let inputs = [request.input.as_path()];
    let mut files = output::Files::new(&inputs, request.force);
    let frames = jpx::frames(file, thread, options).map_err(|error| failed(error.to_string()))?;
    let mut made = 0;
    for frame in frames {
        if made == jpx::MAX_FRAMES {
            return Err(failed(format!(
                "presentation thread {thread} has more than {made} pictures; --frame takes one"
            )));
        }
        let frame = frame.map_err(|error| failed(format!("picture {made}: {error}")))?;
        let output = numbered(&request.output, made);
        for (path, picture) in pictures(&frame.image, true, request, &output)? {
            picture::check(&picture, request.format)?;
            files.add(&path, |out| picture::write(&picture, request.format, out))?;
        }
        made += 1;
    }
    if made == 0 {
        return Err(failed(format!(
            "presentation thread {thread} has no pictures"
        )));
    }
    files.finish()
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
    let mut codestream = None;
    let mut layer = None;
    let mut frame = None;
    let mut thread = None;
    let mut max_boxes = None;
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
            "--codestream" => {
                let value = arguments.number(&name)?;
                set(&mut codestream, &name, jpx::Part::Codestream(value))?;
            }
            "--layer" => {
                let value = arguments.number(&name)?;
                set(&mut layer, &name, jpx::Part::Layer(value))?;
            }
            "--frame" => {
                let value = match arguments.value(&name)?.as_str() {
                    "all" => None,
                    value => Some(number(value, &name)?),
                };
                set(&mut frame, &name, value)?;
            }
            "--thread" => {
                let value = arguments.number(&name)?;
                set(&mut thread, &name, value)?;
            }
            "--max-boxes" => {
                let value = arguments.number(&name)?;
                set(&mut max_boxes, &name, value)?;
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
    if thread.is_some() && frame.is_none() {
        return Err("--thread needs --frame".to_owned());
    }
    let whole = layer.is_some() || frame.is_some();
    let frames = frame.map(|frame| jpx::Part::Frames {
        thread: thread.unwrap_or(0),
        frame,
    });
    let mut parts = [codestream, layer, frames].into_iter().flatten();
    let jpx = parts.next().map(|part| Jpx {
        part,
        limits: jpx::limits(max_boxes),
    });
    if parts.next().is_some() {
        return Err("--codestream, --layer and --frame do not go together".to_owned());
    }
    if max_boxes.is_some() && jpx.is_none() {
        return Err("--max-boxes needs --codestream, --layer or --frame".to_owned());
    }
    if whole && (part || components.is_some()) {
        return Err(
            "--layer and --frame render whole layers: only --codestream goes with --components, \
             --region, --tile, --reduce and --layers"
                .to_owned(),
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
        jpx,
        source,
    }))
}

fn format_of(output: &Path) -> Result<Format, String> {
    match output::extension(output).as_deref() {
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
fn decode_image(bytes: &[u8], source: &Source) -> Result<(Image, bool), J2kError> {
    let image = match source {
        Source::Components(options) => {
            return decode_partial(bytes, options).map(|image| (image, false));
        }
        Source::Rendered(options) => decode(bytes, options)?,
        Source::RenderedPartial(options) => decode_rendered_partial(bytes, options)?,
    };
    let color = inspect_file_color(bytes);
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

/// `error`, and what serves the request instead.
fn explained(error: &J2kError, bytes: &[u8], source: &Source) -> String {
    let hint = match error {
        J2kError::Unsupported { .. } => hint(bytes, source),
        _ => None,
    };
    match hint {
        Some(hint) => format!("{error}; {hint}"),
        None => error.to_string(),
    }
}

/// What serves a rendered request that the codec does not, as far as the
/// headers tell.
fn hint(bytes: &[u8], source: &Source) -> Option<&'static str> {
    let any_profile = matches!(
        inspect_file_color(bytes),
        Ok(Some(FileColorInfo::AnyIccProfile))
    );
    let intent = Some(IccRenderingIntent::Perceptual);
    let (renders, components) = match source {
        Source::Components(_) => return None,
        Source::Rendered(options) => (
            any_profile
                && options.any_icc_profile.is_none()
                && decode_shape(bytes, &options.clone().with_any_icc_profile(intent)).is_ok(),
            PartialDecodeOptions::default().with_limits(options.limits),
        ),
        Source::RenderedPartial(options) => (
            any_profile
                && options.any_icc_profile.is_none()
                && decode_rendered_partial_info(
                    bytes,
                    &options.clone().with_any_icc_profile(intent),
                )
                .is_ok(),
            options
                .clone()
                .with_any_icc_profile(None)
                .with_icc_black_point_compensation(false),
        ),
    };
    if renders {
        Some("--icc-intent renders through the file's ICC profile")
    } else if decode_partial_component_info(bytes, &components).is_ok() {
        Some("--components all decodes the components as they are stored")
    } else {
        None
    }
}

/// The picture of each file to write, for `output`.
fn pictures<'a>(
    image: &'a Image,
    srgb: bool,
    request: &Request,
    output: &Path,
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
                (numbered(output, index), picture)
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
        let wanted = match output::extension(output).as_deref() {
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
    Ok(vec![(output.to_owned(), picture)])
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
                jpx: None,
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
    fn parts_of_a_jpx_file_are_chosen_by_their_options() {
        let limits = JpxLimits::default();
        let frames = |thread, frame| jpx::Part::Frames { thread, frame };
        for (line, part, limits) in [
            ("--codestream 3", jpx::Part::Codestream(3), limits.clone()),
            (
                "--layer 2 --max-boxes 9",
                jpx::Part::Layer(2),
                limits.clone().with_max_boxes(9),
            ),
            ("--frame 4", frames(0, Some(4)), limits.clone()),
            ("--thread 5 --frame all", frames(5, None), limits),
        ] {
            let request = request(&format!("a b.png {line}")).unwrap();
            assert_eq!(request.jpx, Some(Jpx { part, limits }), "{line}");
            assert_eq!(
                request.source,
                Source::Rendered(DecodeOptions::default().with_mode(DecodeMode::Rendered))
            );
        }
        // A codestream is decoded in every way that a raw one is.
        let request = request("a b.pgm --codestream 0 --components 1 --reduce 1").unwrap();
        assert!(matches!(request.source, Source::Components(_)));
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
            ("a b.png --layer 0 --codestream 0", "do not go together"),
            ("a b.png --layer 0 --frame all", "do not go together"),
            ("a b.png --thread 1", "--thread needs --frame"),
            ("a b.png --thread 1 --layer 1", "--thread needs --frame"),
            ("a b.png --max-boxes 1", "--max-boxes needs"),
            ("a b.png --frame none", "--frame"),
            ("a b.png --layer -1", "--layer"),
            ("a b.png --layer 0 --components all", "whole layers"),
            ("a b.png --layer 0 --region 0,0,1,1", "whole layers"),
            ("a b.png --layer 0 --tile 0,0", "whole layers"),
            ("a b.png --frame 0 --reduce 1", "whole layers"),
            ("a b.png --frame 0 --layers 1", "whole layers"),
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
