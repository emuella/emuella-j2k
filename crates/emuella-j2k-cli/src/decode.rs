//! `decode`: write a picture file from a codestream or file.

use crate::arguments::{Argument, Arguments, number, set};
use crate::picture::{self, Channel, Color, Format, Picture};
use crate::{jpx, mj2, output, parse_max_threads, print_text, read_input};
use emuella_j2k_core::{
    ColorModel, ComponentInfo, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode,
    DecodeOptions, FileColorInfo, FileMetadataLimits, IccRenderingIntent, Image, ImageData,
    InspectOptions, J2kError, JpxColorMethod, JpxFile, JpxLimits, Mj2Frame, Mj2Picture,
    PartialDecodeOptions, Region, ResolutionLevel, TileSelection, UnsupportedFeature, decode,
    decode_jpx_layer, decode_partial, decode_partial_component_info, decode_rendered_partial,
    decode_rendered_partial_info, decode_shape, inspect, inspect_file_color,
    read_file_icc_profiles, read_jpx_codestream,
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

--track reads INPUT as a Motion JPEG 2000 file. --frame then takes one frame of
the track, or all of them, and --time the one that the movie shows at a time. A
track of sound needs neither: its samples are written to OUTPUT as they are.

--icc-profile writes an ICC profile of a JP2 or JPH file to OUTPUT as it is, in
place of a picture.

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
  --icc-profile N              write the ICC profile of the file's Colour
                               Specification box N, from 0, and no picture
  --codestream N               decode codestream N of a JPX file, from 0
  --layer N                    render compositing layer N of a JPX file, from 0
  --frame N|all                compose picture N of a JPX file, from 0, or all;
                               with --track, decode frame N, or all
  --thread N                   take the pictures of presentation thread N, not 0
  --max-boxes N                refuse a JPX file of more boxes than N
  --track ID                   take a track of a Motion JPEG 2000 file
  --time SECONDS               ... and its frame at this time, as 12.5 or as
                               1001/24000, counted from the start of the movie
  --field FIELD                ... and first, second, top or bottom, one field
                               of a frame that has two
  --max-output-samples N       refuse an image of more samples
  --max-threads N              use at most N threads
  --help                       show this help
";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    input: PathBuf,
    output: PathBuf,
    pub(crate) format: Format,
    force: bool,
    jpx: Option<Jpx>,
    mj2: Option<Mj2>,
    pub(crate) source: Source,
}

/// What a command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Pictures(Request),
    Sound(Sound),
    IccProfile(IccProfile),
}

/// A profile of a file, as the file has it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct IccProfile {
    input: PathBuf,
    output: PathBuf,
    force: bool,
    /// Which Colour Specification box holds it.
    specification: usize,
}

/// The samples of a track, as they are stored.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sound {
    input: PathBuf,
    output: PathBuf,
    force: bool,
    track: u32,
}

/// Which frames to take from a Motion JPEG 2000 file, and what of each.
#[derive(Debug, PartialEq, Eq)]
struct Mj2 {
    track: u32,
    frames: mj2::Frames,
    picture: Mj2Picture,
}

/// What to take from a JPX file, and the limits of reading it.
#[derive(Debug, PartialEq, Eq)]
struct Jpx {
    part: jpx::Part,
    limits: JpxLimits,
}

/// Which decode serves a request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Components(PartialDecodeOptions),
    Rendered(DecodeOptions),
    /// A rendered part, resolution or quality.
    RenderedPartial(PartialDecodeOptions),
}

pub(crate) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let request = match parse(arguments)? {
        None => return print_text(HELP),
        Some(Command::Sound(sound)) => return write_sound(&sound),
        Some(Command::IccProfile(profile)) => return write_icc_profile(&profile),
        Some(Command::Pictures(request)) => request,
    };
    let bytes = read_input(&request.input)?;
    if let Some(from) = &request.mj2 {
        return write_mj2(&bytes, from, &request);
    }
    let failed = |error: String| format!("cannot decode {}: {error}", request.input.display());
    let (image, srgb) = match &request.jpx {
        None => decode_image(&bytes, &request.source).map_err(|error| {
            let mut message = explained(&error, &bytes, &request);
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
                message += &mj2::hint(&bytes, MJ2_ADVICE);
            }
            failed(message)
        })?,
        Some(from) => {
            let file = jpx::read(&bytes, &from.limits, &request.input)
                .map_err(|error| failed(error + &mj2::hint(&bytes, MJ2_ADVICE)))?;
            if let jpx::Part::Frames {
                thread,
                frame: None,
            } = from.part
            {
                return write_frames(&file, thread, &request);
            }
            decode_jpx(&file, from.part, &request).map_err(failed)?
        }
    };
    write_picture(&image, srgb, &request)
}

const MJ2_ADVICE: &str = "--track decodes a Motion JPEG 2000 file";

/// Write the files of one picture.
fn write_picture(image: &Image, srgb: bool, request: &Request) -> Result<(), String> {
    let pictures = pictures(image, srgb, request, &request.output)?;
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

/// Write what is asked for of the frames of a track, holding one at a time.
fn write_mj2(bytes: &[u8], from: &Mj2, request: &Request) -> Result<(), String> {
    let failed = |error: String| format!("cannot decode {}: {error}", request.input.display());
    let movie = mj2::read(bytes).map_err(failed)?;
    let track = mj2::track(&movie, from.track).map_err(failed)?;
    let rendered = !matches!(request.source, Source::Components(_));
    let decode = |frame: &Mj2Frame<'_, '_>| decode_mj2(frame, from.picture, request);
    let frame = match from.frames {
        mj2::Frames::Index(Some(index)) => mj2::frame(track, index),
        mj2::Frames::At { time, timescale } => mj2::frame_at(track, time, timescale),
        mj2::Frames::Index(None) => {
            let inputs = [request.input.as_path()];
            let mut files = output::Files::new(&inputs, request.force);
            for frame in mj2::frames(track).map_err(failed)? {
                let (index, frame) = frame.map_err(failed)?;
                let image =
                    decode(&frame).map_err(|error| failed(format!("frame {index}: {error}")))?;
                let output = numbered(&request.output, index);
                for (path, picture) in pictures(&image, rendered, request, &output)? {
                    picture::check(&picture, request.format)?;
                    files.add(&path, |out| picture::write(&picture, request.format, out))?;
                }
            }
            return files.finish();
        }
    };
    let image = frame.and_then(|frame| decode(&frame)).map_err(failed)?;
    write_picture(&image, rendered, request)
}

/// Decode a frame or a field of it. What is rendered has the colours of sRGB,
/// or another colour model.
fn decode_mj2(
    frame: &Mj2Frame<'_, '_>,
    picture: Mj2Picture,
    request: &Request,
) -> Result<Image, String> {
    let source = &request.source;
    let result = match source {
        Source::Components(options) => frame.decode_partial(picture, options),
        Source::Rendered(options) => frame.decode(picture, options),
        Source::RenderedPartial(options) => frame.decode_rendered_partial(picture, options),
    };
    result.map_err(|error| {
        // The headers of a frame are not at hand, so the advice is tried.
        let (partial, intent) = match source {
            Source::Rendered(options) => (
                PartialDecodeOptions::default().with_limits(options.limits),
                options.any_icc_profile,
            ),
            Source::RenderedPartial(options) => (options.clone(), options.any_icc_profile),
            Source::Components(_) => return error.to_string(),
        };
        if intent.is_some() || !matches!(error, J2kError::Unsupported { .. }) {
            return error.to_string();
        }
        let perceptual = partial
            .clone()
            .with_any_icc_profile(Some(IccRenderingIntent::Perceptual));
        if frame.decode_rendered_partial(picture, &perceptual).is_ok() {
            format!("{error}; {INTENT_ADVICE}")
        } else if frame
            .decode_partial(picture, &partial)
            .is_ok_and(|image| components_fit(request, &image.component_info))
        {
            format!("{error}; {COMPONENTS_ADVICE}")
        } else {
            error.to_string()
        }
    })
}

/// Write the samples of a track as they are stored.
fn write_sound(request: &Sound) -> Result<(), String> {
    let bytes = read_input(&request.input)?;
    let failed = |error: String| {
        format!(
            "cannot take the sound of {}: {error}",
            request.input.display()
        )
    };
    let movie = mj2::read(&bytes).map_err(failed)?;
    let track = mj2::track(&movie, request.track).map_err(failed)?;
    mj2::check_sound(track).map_err(failed)?;
    let inputs = [request.input.as_path()];
    let mut files = output::Files::new(&inputs, request.force);
    files.add(&request.output, |out| {
        mj2::write_sound(track, bytes.len(), out)
    })?;
    files.finish()
}

/// Write the ICC profile of a Colour Specification box as it is.
fn write_icc_profile(request: &IccProfile) -> Result<(), String> {
    let bytes = read_input(&request.input)?;
    let failed = |error: String| {
        format!(
            "cannot take the ICC profile of {}: {error}",
            request.input.display()
        )
    };
    let profiles = read_file_icc_profiles(&bytes, &FileMetadataLimits::default())
        .map_err(|error| failed(error.to_string()))?;
    let wanted = request.specification;
    let found = profiles
        .iter()
        .find(|found| found.specification == wanted)
        .ok_or_else(|| {
            failed(if profiles.is_empty() {
                "it has none".to_owned()
            } else {
                let held = profiles.iter().map(|found| found.specification.to_string());
                let held = held.collect::<Vec<_>>().join(", ");
                format!("box {wanted} holds none, and these do: {held}")
            })
        })?;
    let inputs = [request.input.as_path()];
    let mut files = output::Files::new(&inputs, request.force);
    files.add(&request.output, |out| {
        out.write_all(found.profile)
            .map_err(|error| error.to_string())
    })?;
    files.finish()
}

/// The image that is asked for from a JPX file, and whether its colours are
/// those of sRGB.
fn decode_jpx(
    file: &JpxFile<'_>,
    part: jpx::Part,
    request: &Request,
) -> Result<(Image, bool), String> {
    let source = &request.source;
    if let jpx::Part::Codestream(index) = part {
        let bytes = read_jpx_codestream(file, index).map_err(|error| error.to_string())?;
        return decode_image(&bytes, source).map_err(|error| explained(&error, &bytes, request));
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
pub(crate) fn parse(arguments: Vec<OsString>) -> Result<Option<Command>, String> {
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
    let mut specification = None;
    let mut codestream = None;
    let mut layer = None;
    let mut frame = None;
    let mut thread = None;
    let mut max_boxes = None;
    let mut track = None;
    let mut time = None;
    let mut field = None;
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
            "--icc-profile" => {
                let value = arguments.number(&name)?;
                set(&mut specification, &name, value)?;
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
            "--track" => {
                let value = arguments.number::<u32>(&name)?;
                set(&mut track, &name, value)?;
            }
            "--time" => {
                let value = mj2::time(&arguments.value(&name)?, &name)?;
                set(&mut time, &name, value)?;
            }
            "--field" => {
                let value = mj2::field(&arguments.value(&name)?, &name)?;
                set(&mut field, &name, value)?;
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
    let of_pictures = format.is_some()
        || components.is_some()
        || region.is_some()
        || tile.is_some()
        || reduce.is_some()
        || layers.is_some()
        || intent.is_some()
        || compensation.is_some()
        || field.is_some()
        || max_samples.is_some()
        || max_threads.is_some();
    if let Some(specification) = specification {
        let of_other_files = codestream.is_some()
            || layer.is_some()
            || frame.is_some()
            || thread.is_some()
            || max_boxes.is_some()
            || track.is_some()
            || time.is_some();
        if of_pictures || of_other_files {
            return Err(
                "--icc-profile takes a profile as it is, and only --force goes with that"
                    .to_owned(),
            );
        }
        return Ok(Some(Command::IccProfile(IccProfile {
            input,
            output,
            force: force.is_some(),
            specification,
        })));
    }
    if track.is_none() && (time.is_some() || field.is_some()) {
        return Err("--time and --field need --track".to_owned());
    }
    if let Some(track) = track {
        if codestream.is_some() || layer.is_some() || thread.is_some() || max_boxes.is_some() {
            return Err(
                "--track is for a Motion JPEG 2000 file, and --codestream, --layer, --thread and \
                 --max-boxes for a JPX file"
                    .to_owned(),
            );
        }
        if frame.is_some() && time.is_some() {
            return Err("--frame and --time do not go together".to_owned());
        }
        if frame.is_none() && time.is_none() {
            if of_pictures {
                return Err(
                    "--track without --frame or --time takes sound as it is, and only --force \
                     goes with that"
                        .to_owned(),
                );
            }
            return Ok(Some(Command::Sound(Sound {
                input,
                output,
                force: force.is_some(),
                track,
            })));
        }
    }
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
    let mj2 = match track {
        None => None,
        Some(track) => {
            let frames = match (time, frame.take().flatten()) {
                (Some((time, timescale)), _) => mj2::Frames::At { time, timescale },
                (None, None) => mj2::Frames::Index(None),
                (None, Some(index)) => mj2::Frames::Index(Some(
                    u32::try_from(index)
                        .map_err(|_| format!("--frame: no track has a frame {index}"))?,
                )),
            };
            let picture = field.unwrap_or(Mj2Picture::Frame);
            Some(Mj2 {
                track,
                frames,
                picture,
            })
        }
    };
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
    Ok(Some(Command::Pictures(Request {
        input,
        output,
        format,
        force: force.is_some(),
        jpx,
        mj2,
        source,
    })))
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
pub(crate) fn decode_image(bytes: &[u8], source: &Source) -> Result<(Image, bool), J2kError> {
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

const INTENT_ADVICE: &str = "--icc-intent renders through the file's ICC profile";
const COMPONENTS_ADVICE: &str = "--components all decodes the components as they are stored";

/// `error`, and what serves the request instead.
pub(crate) fn explained(error: &J2kError, bytes: &[u8], request: &Request) -> String {
    let hint = match error {
        // Component discovery can succeed even if packet decoding cannot.
        // Changing the presentation cannot help with a coding refusal.
        J2kError::Unsupported {
            feature:
                UnsupportedFeature::ColorModel
                | UnsupportedFeature::ComponentLayout
                | UnsupportedFeature::ContainerBox,
            ..
        } => hint(bytes, request),
        _ => None,
    };
    match hint {
        Some(hint) => format!("{error}; {hint}"),
        None => error.to_string(),
    }
}

/// What serves a rendered request that the codec does not, as far as the
/// headers tell.
fn hint(bytes: &[u8], request: &Request) -> Option<&'static str> {
    let any_profile = matches!(
        inspect_file_color(bytes),
        Ok(Some(FileColorInfo::AnyIccProfile))
    );
    let intent = Some(IccRenderingIntent::Perceptual);
    // Neither suggestion can be added to an existing ICC intent.
    let (renders, components) = match &request.source {
        Source::Components(_) => return None,
        Source::Rendered(options) if options.any_icc_profile.is_some() => return None,
        Source::RenderedPartial(options) if options.any_icc_profile.is_some() => return None,
        Source::Rendered(options) => (
            any_profile
                && decode_shape(bytes, &options.clone().with_any_icc_profile(intent)).is_ok(),
            PartialDecodeOptions::default().with_limits(options.limits),
        ),
        Source::RenderedPartial(options) => (
            any_profile
                && decode_rendered_partial_info(
                    bytes,
                    &options.clone().with_any_icc_profile(intent),
                )
                .is_ok(),
            options.clone(),
        ),
    };
    if renders {
        Some(INTENT_ADVICE)
    } else if decode_partial_component_info(bytes, &components)
        .is_ok_and(|infos| components_fit(request, &infos))
    {
        Some(COMPONENTS_ADVICE)
    } else {
        None
    }
}

/// Apply the writer's checks to the descriptors alone. In particular a PGX
/// set can hold unlike component grids that a PNG file cannot.
fn components_fit(request: &Request, infos: &[ComponentInfo]) -> bool {
    let per_file = if request.format == Format::Pgx {
        1
    } else {
        infos.len()
    };
    !infos.is_empty()
        && infos.chunks(per_file).all(|chunk| {
            let channels = chunk
                .iter()
                .map(|info| Channel { info, samples: &[] })
                .collect();
            picture(channels, None, false, request.format, &request.output)
                .is_ok_and(|one| picture::check(&one, request.format).is_ok())
        })
}

/// The picture of each file to write, for `output`.
pub(crate) fn pictures<'a>(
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
    let rendered =
        (!matches!(request.source, Source::Components(_))).then_some(image.info.color_model);
    let picture = picture(channels, rendered, srgb, request.format, output)?;
    Ok(vec![(output.to_owned(), picture)])
}

/// A single file of rendered channels or stored components.
fn picture<'a>(
    channels: Vec<Channel<'a>>,
    rendered: Option<ColorModel>,
    srgb: bool,
    format: Format,
    output: &Path,
) -> Result<Picture<'a>, String> {
    let color = if let Some(model) = rendered {
        match model {
            ColorModel::Grayscale => Color::Grey,
            ColorModel::Rgb => Color::Rgb,
            ColorModel::Rgba => Color::Rgba,
            _ => Color::Other,
        }
    } else {
        // The caller chose the components, so their number says what they are.
        match channels.len() {
            1 => Color::Grey,
            3 => Color::Rgb,
            _ => Color::Other,
        }
    };
    if format == Format::Pnm {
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
    Ok(Picture {
        channels,
        color,
        srgb,
    })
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
        match command(line)? {
            Command::Pictures(request) => Ok(request),
            other => panic!("{line} asks for no picture: {other:?}"),
        }
    }

    fn command(line: &str) -> Result<Command, String> {
        parse(line.split_whitespace().map(OsString::from).collect())
            .map(|command| command.expect("not a request for help"))
    }

    #[test]
    fn a_coding_refusal_gets_no_component_hint_even_when_discovery_succeeds() {
        use emuella_j2k_core::{
            GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode_general,
        };
        let components = [GeneralEncodeComponent::new(8, false, &[42; 64], 8)];
        let bytes = encode_general(
            &GeneralEncodeImage::new(8, 8, &components),
            &GeneralEncodeOptions::default(),
        )
        .unwrap();
        let request = request("in.j2k out.pgm").unwrap();
        assert_eq!(hint(&bytes, &request), Some(COMPONENTS_ADVICE));
        let error = J2kError::Unsupported {
            feature: UnsupportedFeature::EntropyCoder,
            detail: "packet coding".to_owned(),
        };
        assert_eq!(explained(&error, &bytes, &request), error.to_string());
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
                mj2: None,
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
    fn frames_of_a_track_are_chosen_by_their_options() {
        for (line, track, frames, picture) in [
            (
                "--track 1 --frame 4",
                1,
                mj2::Frames::Index(Some(4)),
                Mj2Picture::Frame,
            ),
            (
                "--frame all --track 7 --field top",
                7,
                mj2::Frames::Index(None),
                Mj2Picture::TopField,
            ),
            (
                "--track 2 --time 0.5 --field=second",
                2,
                mj2::Frames::At {
                    time: 5,
                    timescale: 10,
                },
                Mj2Picture::SecondField,
            ),
        ] {
            let request = request(&format!("a b.png {line}")).unwrap();
            assert_eq!(request.jpx, None, "{line}");
            let expected = Mj2 {
                track,
                frames,
                picture,
            };
            assert_eq!(request.mj2, Some(expected), "{line}");
        }
        // A frame is decoded in every way that a file of its own is.
        let parts = request("a b.png --track 1 --time 3 --reduce 1 --tile 0,1").unwrap();
        assert!(matches!(parts.source, Source::RenderedPartial(_)));
        assert_eq!(
            command("--track 3 a b.anything --force").unwrap(),
            Command::Sound(Sound {
                input: "a".into(),
                output: "b.anything".into(),
                force: true,
                track: 3
            })
        );
        assert_eq!(
            command("--icc-profile 2 a b.anything").unwrap(),
            Command::IccProfile(IccProfile {
                input: "a".into(),
                output: "b.anything".into(),
                force: false,
                specification: 2
            })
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
            ("a b.png --time 1", "need --track"),
            ("a b.png --frame 0 --field top", "need --track"),
            ("a b.png --track 1 --layer 0", "for a JPX file"),
            ("a b.png --track 1 --frame 0 --thread 1", "for a JPX file"),
            ("a b.png --track 1 --time 0 --max-boxes 1", "for a JPX file"),
            ("a b.png --track 1 --time 0 --frame 0", "do not go together"),
            ("a b.png --track 1 --time 1e3", "is not seconds"),
            ("a b.png --track 1 --frame 0 --field left", "is not first"),
            (
                "a b.png --track 1 --frame 4294967296",
                "no track has a frame",
            ),
            ("a b.png --track 1 --reduce 1", "takes sound as it is"),
            ("a b.png --track 1 --format png", "takes sound as it is"),
            ("a b.png --track 1 --field top", "takes sound as it is"),
            ("a b --track 1 --frame 0", "choose a --format"),
            ("a b --icc-profile first", "--icc-profile"),
            ("a b --icc-profile 0 --reduce 1", "takes a profile as it is"),
            ("a b --icc-profile 0 --layer 0", "takes a profile as it is"),
            ("a b --icc-profile 0 --track 1", "takes a profile as it is"),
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
