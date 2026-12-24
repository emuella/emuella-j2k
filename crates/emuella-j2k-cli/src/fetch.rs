//! `fetch`: get a window of an image from a JPIP server, and write it as a
//! picture, as a file, or as both.

use crate::arguments::{Argument, Arguments, set};
use crate::picture::{self, Format};
use crate::{decode, jpx, output, print_text, say, signals};
use decode::Source;
use emuella_j2k_core::{
    ComponentSelection, DataBinRebuild, DecodeLimits, InspectOptions, PartialDecodeOptions,
    RebuiltImage, Region, ResolutionLevel, component_domains_differ, decode_partial_component_info,
    decode_rendered_partial_info, decode_shape, inspect,
};
use emuella_jpip::{FrameSize, ImageArea, IndexRange, Query, Reply, Round, StreamKind};
use emuella_jpip_http::{Client, ClientError, ClientOptions};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) const HELP: &str = "\
usage: emuella-j2k fetch [options] URL [PICTURE]

Get an image, or a part of one, from a JPIP server over HTTP. PICTURE is what
decode would write of it. --save writes the file that the image came from, as
far as its data was needed, and at least one of the two must be given. Data that
did not come is left out of the file as a server could have left it out: every
decoder reads it as an image of lower quality there.

URL is like http://host:port/image.jp2. The connection is not encrypted.
Standard error tells how it goes. Nothing is written until everything has come.

options:
  --save FILE                  write what came as a codestream or file
  --region X,Y,WIDTH,HEIGHT    get a rectangle of the full-size image
  --reduce N                   leave out the N finest levels; each halves the size
  --layers N                   get the first N quality layers only
  --components all|N,N,...     get stored components, counted from 0
  --max-bytes N                stop after some N bytes, with what has come then
  --max-time N                 give up after N seconds
  --stream jpp|jpt             ask for data by precincts, or by tiles; not jpp
  --step N                     ask for N bytes at a time, not 1048576
  --max-cache-bytes N          hold at most N bytes, not 134217728
  --force                      replace files that exist, keeping their mode
  --help                       show this help

options for PICTURE, as decode has them:
  --format FORMAT              pnm, pgx or png, whatever PICTURE's name
  --icc-intent INTENT          render through any ICC profile, with the intent
                               perceptual, relative, saturation or absolute
  --black-point-compensation   compensate for the profile's black point
  --max-output-samples N       refuse an image of more samples
  --max-threads N              use at most N threads
";

/// What one request asks for, at least and at most. A server cannot send
/// anything in fewer bytes than some, and a client holds a limit on the whole of
/// a response.
const STEPS: std::ops::RangeInclusive<u64> = 1024..=128 << 20;
/// What a rebuilt file may have besides what is held: a byte for each packet
/// that has not come, and headers.
const REBUILD_EXTRA: u64 = 16 << 20;

/// So many requests must have brought this many bytes each on average. A server
/// could otherwise make a fetch last for as long as it likes.
const LEAST: (u64, u64) = (1000, 32);

#[derive(Debug)]
struct Request {
    url: String,
    save: Option<PathBuf>,
    picture: Option<PathBuf>,
    /// The window, and how the picture is made and written.
    decode: decode::Request,
    force: bool,
    client: ClientOptions,
    step: u64,
    most: Option<u64>,
    time: Option<Duration>,
}

pub(crate) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let Some(request) = parse(arguments)? else {
        return print_text(HELP);
    };
    request.check_names()?;
    let mut client = Client::new(&request.url, request.client.clone()).map_err(failed)?;
    // What is past the end of all time is as good as no limit.
    let end = request
        .time
        .and_then(|time| Instant::now().checked_add(time));
    client.finish_by(end);
    let result = get(&mut client, &request).map_err(|error| match end {
        Some(end) if Instant::now() >= end => format!("{error}; --max-time is over"),
        _ => error,
    });
    // The server ends the session by itself, but only after a time.
    client.close();
    let rebuilt = result?;
    write(&request, &rebuilt)
}

impl Request {
    /// Refuse the names that cannot be written before anything is fetched.
    fn check_names(&self) -> Result<(), String> {
        // The names of a PGX set depend on the image.
        let picture = self.picture.iter();
        let picture = picture.filter(|_| self.decode.format != Format::Pgx);
        for path in self.save.iter().chain(picture) {
            output::check(path, &[], self.force)?;
            if !folder(path).is_dir() {
                return Err(format!(
                    "cannot write {}: its directory does not exist",
                    path.display()
                ));
            }
        }
        if let (Some(save), Some(picture)) = (&self.save, &self.picture) {
            differ(save, picture)?;
        }
        Ok(())
    }
}

/// The directory that `path` names a file in.
fn folder(path: &Path) -> &Path {
    match path.parent() {
        Some(folder) if folder != Path::new("") => folder,
        _ => Path::new("."),
    }
}

/// Refuse to write both files under one name.
fn differ(save: &Path, picture: &Path) -> Result<(), String> {
    let place = |path: &Path| {
        let name = path.file_name().map(|name| match cfg!(windows) {
            // There it does not depend on case.
            true => name.to_string_lossy().to_lowercase().into(),
            false => name.to_owned(),
        });
        (folder(path).canonicalize().ok(), name)
    };
    if place(save) == place(picture) {
        return Err(format!(
            "{} cannot be the picture and the file of --save",
            save.display()
        ));
    }
    Ok(())
}

fn failed(error: ClientError) -> String {
    let advice = match error {
        ClientError::CacheFull => {
            "; --max-cache-bytes allows more bytes, and --stream jpt has fewer parts"
        }
        ClientError::Stalled(_) => {
            "; a smaller --region, a larger --reduce or --stream jpt may come whole, and \
             --max-bytes takes part"
        }
        ClientError::Changed => "; run the command again for the new one",
        _ => "",
    };
    format!("cannot fetch: {error}{advice}")
}

/// Fetch what the request needs, and make a file of it.
fn get(client: &mut Client, request: &Request) -> Result<RebuiltImage, String> {
    let mut progress = Reported::default();
    // Without a window come the headers alone.
    progress.fetch(client, Query::default(), request.step, None)?;
    let area = client
        .image_area()
        .ok_or("cannot fetch: the server did not send the size of the image")?;
    let headers = match client.picture().map_err(failed)? {
        DataBinRebuild::Rebuilt(image) => Some(image.bytes),
        // Some images need the header of every tile, which come with the window.
        _ => None,
    };
    if let Some(headers) = &headers {
        check(headers, request)?;
        check_picture(headers, area, request)?;
    }
    let query = window(area, &request.decode.source, headers.as_deref())?;
    let most = request
        .most
        .map(|most| most.saturating_sub(client.bytes_received()));
    let whole = progress.fetch(client, query, request.step, most)?;
    if whole {
        say("everything that the window needs has come");
    } else {
        say("stopped at --max-bytes, so the quality is lower");
    }
    match client.picture().map_err(failed)? {
        DataBinRebuild::Rebuilt(image) => Ok(image),
        _ => Err("cannot fetch: too little has come to make an image of".to_owned()),
    }
}

/// How much has come so far, as standard error has it.
#[derive(Default)]
struct Reported {
    requests: u64,
    warned: bool,
}

impl Reported {
    /// Fetch a window, and tell whether it is complete. It is not when `most`
    /// bytes are used up first.
    fn fetch(
        &mut self,
        client: &mut Client,
        mut query: Query,
        step: u64,
        most: Option<u64>,
    ) -> Result<bool, String> {
        let mut left = most.unwrap_or(u64::MAX);
        while left > 0 {
            let len = left.min(step);
            query.len = Some(len);
            let fetched = match client.fetch(&query) {
                Ok(fetched) => fetched,
                // What is left has no room for the next message.
                Err(ClientError::Stalled(_)) if len < step => break,
                Err(error) => return Err(failed(error)),
            };
            left = left.saturating_sub(fetched.bytes);
            self.requests += u64::from(fetched.attempts);
            say(&format!(
                "received {} bytes by request {}",
                client.bytes_received(),
                self.requests
            ));
            if differs(&fetched.reply, &query) && !self.warned {
                self.warned = true;
                say("the server gives another window than this, so parts may have a lower quality");
            }
            if fetched.is_complete() {
                return Ok(true);
            }
            let (requests, bytes) = LEAST;
            if self.requests >= requests && client.cache().bytes() as u64 / self.requests < bytes {
                return Err("cannot fetch: the server sends too little at a time".to_owned());
            }
        }
        Ok(false)
    }
}

/// Whether the server says that it serves something else than was asked for. It
/// need not say what is the same.
fn differs(reply: &Reply, query: &Query) -> bool {
    let other = |told: Option<[u64; 2]>, asked: Option<[u64; 2]>| told.is_some() && told != asked;
    other(reply.fsiz, query.fsiz.map(|frame| frame.size))
        || other(reply.roff, query.roff)
        || other(reply.rsiz, query.rsiz)
        || reply.comps.is_some() && reply.comps != query.comps
}

/// Refuse what the picture could not be, as far as the headers tell.
fn check(headers: &[u8], request: &Request) -> Result<(), String> {
    let source = &request.decode.source;
    let checked = match source {
        _ if request.picture.is_none() => {
            // Only the window matters here, not how large a picture would be.
            let any = DecodeLimits::default().with_max_output_samples(u64::MAX);
            return part(source).map_or(Ok(()), |part| {
                let part = part.clone().with_limits(any);
                decode_partial_component_info(headers, &part)
                    .map(drop)
                    .map_err(|error| format!("cannot fetch: {error}"))
            });
        }
        Source::Rendered(options) => decode_shape(headers, options).is_ok(),
        Source::RenderedPartial(options) => decode_rendered_partial_info(headers, options).is_ok(),
        Source::Components(options) => decode_partial_component_info(headers, options).is_ok(),
    };
    if checked {
        return Ok(());
    }
    // This has the messages for people, and ends as early as the check.
    picture_of(headers, request).map(drop)
}

/// Refuse what the picture could not be written as, and names that are taken, as
/// far as a corner of it tells.
fn check_picture(headers: &[u8], area: ImageArea, request: &Request) -> Result<(), String> {
    let Some(output) = &request.picture else {
        return Ok(());
    };
    let (mut part, components) = match &request.decode.source {
        Source::Components(options) => (options.clone(), true),
        Source::RenderedPartial(options) => (options.clone(), false),
        Source::Rendered(options) => {
            let part = PartialDecodeOptions::default()
                .with_target_layout(options.target_layout)
                .with_limits(options.limits)
                .with_any_icc_profile(options.any_icc_profile)
                .with_icc_black_point_compensation(options.icc_black_point_compensation);
            (part, false)
        }
    };
    let reduce = match part.resolution {
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
        _ => 0,
    };
    // Every component of the usual samplings has a sample in it.
    let side = 8_u32.checked_shl(reduce.into()).unwrap_or(u32::MAX);
    let mut corner = part.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: area.end[0] - area.start[0],
        height: area.end[1] - area.start[1],
    });
    corner.width = corner.width.min(side);
    corner.height = corner.height.min(side);
    part.region = Some(corner);
    let corner = if components {
        Source::Components(part)
    } else {
        Source::RenderedPartial(part)
    };
    // What fails here has a better message once everything has come.
    let Ok((image, srgb)) = decode::decode_image(headers, &corner) else {
        return Ok(());
    };
    let pictures = decode::pictures(&image, srgb, &request.decode, output)?;
    check_pictures(&pictures, request)
}

/// Refuse pictures that the format does not hold, and names that are taken.
fn check_pictures(
    pictures: &[(PathBuf, picture::Picture<'_>)],
    request: &Request,
) -> Result<(), String> {
    for (path, picture) in pictures {
        picture::check(picture, request.decode.format)?;
        output::check(path, &[], request.force)?;
        if let Some(save) = &request.save {
            differ(save, path)?;
        }
    }
    Ok(())
}

fn picture_of(bytes: &[u8], request: &Request) -> Result<(emuella_j2k_core::Image, bool), String> {
    let source = &request.decode.source;
    decode::decode_image(bytes, source).map_err(|error| {
        let error = decode::explained(&error, bytes, source);
        let hint = match inspect(bytes, &InspectOptions::default()) {
            // It is read as something else than a JPX file.
            Ok(_) => String::new(),
            Err(_) => jpx::hint(
                bytes,
                "--save without a PICTURE writes this JPX file, and decode --layer reads it",
            ),
        };
        format!("cannot decode what was fetched: {error}{hint}")
    })
}

/// The options of a decode that takes only a part.
fn part(source: &Source) -> Option<&PartialDecodeOptions> {
    match source {
        Source::Rendered(_) => None,
        Source::Components(options) | Source::RenderedPartial(options) => Some(options),
    }
}

/// The request for what `source` decodes of an image.
fn window(area: ImageArea, source: &Source, headers: Option<&[u8]>) -> Result<Query, String> {
    let part = part(source);
    let reduce = match part.map(|part| part.resolution) {
        Some(ResolutionLevel::Reduced { discard_levels }) => discard_levels,
        _ => 0,
    };
    let scale = 1_u64
        .checked_shl(u32::from(reduce))
        .filter(|scale| *scale <= 1 << 32)
        .ok_or("--reduce: no image has so many levels")?;
    let start = area.start.map(|at| u64::from(at).div_ceil(scale));
    let end = area.end.map(|at| u64::from(at).div_ceil(scale));
    let size = [0, 1].map(|axis| end[axis] - start[axis]);
    if size.contains(&0) {
        return Err(format!(
            "--reduce: nothing is left of the image without {reduce} levels"
        ));
    }
    let mut query = Query::default();
    query.fsiz = Some(FrameSize {
        size,
        round: Round::Down,
    });
    let Some(part) = part else {
        return Ok(query);
    };
    if let Some(region) = part.region {
        let sides = [(region.x, region.width), (region.y, region.height)];
        let (mut offset, mut length) = ([0; 2], [0; 2]);
        for (axis, (from, count)) in sides.into_iter().enumerate() {
            // A component with fewer samples than the grid may begin before the
            // first sample of the frame that is in the region.
            let from = u64::from(area.start[axis]) + u64::from(from);
            let to = from + u64::from(count);
            offset[axis] = (from / scale).saturating_sub(start[axis]);
            let to = to.div_ceil(scale).min(end[axis]) - start[axis];
            length[axis] = to.saturating_sub(offset[axis]);
        }
        if length.contains(&0) {
            return Err("--region: it has nothing of the image".to_owned());
        }
        (query.roff, query.rsiz) = (Some(offset), Some(length));
    }
    query.layers = part.max_quality_layers.map(u64::from);
    if let ComponentSelection::Indices(wanted) = &part.components {
        let mut wanted = wanted.clone();
        // A component transform may join the first three, and a server need not
        // look at that.
        if headers.is_none_or(|headers| {
            component_domains_differ(headers, &part.components).unwrap_or(false)
        }) {
            wanted.extend([0, 1, 2]);
        }
        query.comps = Some(ranges(wanted));
    }
    Ok(query)
}

/// Numbers in any order as ranges.
fn ranges(mut numbers: Vec<u16>) -> Vec<IndexRange> {
    numbers.sort_unstable();
    numbers.dedup();
    let mut ranges = Vec::<IndexRange>::new();
    for number in numbers.into_iter().map(u64::from) {
        match ranges.last_mut() {
            Some(range) if range.last == Some(number - 1) => range.last = Some(number),
            _ => ranges.push(IndexRange::one(number)),
        }
    }
    ranges
}

/// Write the picture, the file, or both, or neither.
fn write(request: &Request, rebuilt: &RebuiltImage) -> Result<(), String> {
    let decoded = match &request.picture {
        Some(_) => Some(picture_of(&rebuilt.bytes, request)?),
        None => None,
    };
    let pictures = match (&decoded, &request.picture) {
        (Some((image, srgb)), Some(output)) => {
            decode::pictures(image, *srgb, &request.decode, output)?
        }
        _ => Vec::new(),
    };
    check_pictures(&pictures, request)?;
    // An interrupted write must not leave half a file.
    let mut files = output::Files::new(&[], request.force);
    files.stop_at_a_signal()?;
    for (path, picture) in &pictures {
        files.add(path, |out| {
            picture::write(picture, request.decode.format, out)
        })?;
    }
    if let Some(save) = &request.save {
        files.add(save, |out| {
            out.write_all(&rebuilt.bytes)
                .map_err(|error| error.to_string())
        })?;
    }
    if let Some(signal) = signals::caught() {
        return Err(format!("{signal} came, so nothing is written"));
    }
    files.finish()?;
    for (path, _) in &pictures {
        say(&format!("wrote {path:?}"));
    }
    if let Some(save) = &request.save {
        say(&format!("wrote {save:?}, which has {}", contents(rebuilt)));
    }
    Ok(())
}

/// What a rebuilt file has of the original.
fn contents(rebuilt: &RebuiltImage) -> String {
    if rebuilt.is_complete() {
        return "all data of the image".to_owned();
    }
    let packets = rebuilt.packets.saturating_add(rebuilt.absent_packets);
    let mut text = format!("{} of {packets} packets", rebuilt.packets);
    if rebuilt.absent_boxes > 0 {
        text += &format!(", and lacks {} boxes", rebuilt.absent_boxes);
    }
    text
}

/// The request, or `None` for `--help`.
fn parse(arguments: Vec<OsString>) -> Result<Option<Request>, String> {
    let mut arguments = Arguments::new(arguments);
    let mut paths = Vec::new();
    // What `decode` parses, and the first of these that only a picture has.
    let (mut passed, mut only_picture) = (Vec::<OsString>::new(), None);
    let (mut save, mut force, mut form, mut step) = (None, None, None, None);
    let (mut most, mut cache, mut time) = (None, None, None);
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
            "--save" => set(&mut save, &name, arguments.path(&name)?)?,
            "--stream" => {
                let value = match arguments.value(&name)?.as_str() {
                    "jpp" => StreamKind::Jpp,
                    "jpt" => StreamKind::Jpt,
                    other => return Err(format!("{name}: {other:?} is not jpp or jpt")),
                };
                set(&mut form, &name, value)?;
            }
            "--step" => {
                let value = arguments.number::<u64>(&name)?;
                if !STEPS.contains(&value) {
                    let (least, most) = STEPS.into_inner();
                    return Err(format!("{name} takes {least} to {most}"));
                }
                set(&mut step, &name, value)?;
            }
            "--max-bytes" => set(&mut most, &name, arguments.number::<u64>(&name)?)?,
            "--max-time" => {
                let seconds = arguments.number::<u64>(&name)?;
                if seconds == 0 {
                    return Err(format!("{name} must be at least 1"));
                }
                set(&mut time, &name, Duration::from_secs(seconds))?;
            }
            "--max-cache-bytes" => set(&mut cache, &name, arguments.number::<usize>(&name)?)?,
            "--region" | "--reduce" | "--layers" | "--components" => {
                passed.push(format!("{name}={}", arguments.value(&name)?).into());
            }
            "--format" | "--icc-intent" | "--max-output-samples" | "--max-threads" => {
                passed.push(format!("{name}={}", arguments.value(&name)?).into());
                only_picture.get_or_insert(name);
            }
            "--black-point-compensation" => {
                passed.push(name.as_str().into());
                only_picture.get_or_insert(name);
            }
            "--codestream" | "--layer" | "--frame" | "--thread" | "--max-boxes" | "--track"
            | "--time" | "--field" => {
                return Err(format!(
                    "fetch has no option {name:?}: it gets the one image of a file, and not the \
                     layers of a JPX file or the frames of a Motion JPEG 2000 file"
                ));
            }
            _ => return Err(format!("fetch has no option {name:?}\n{HELP}")),
        }
    }
    let mut paths = paths.into_iter();
    let (Some(url), picture, None) = (paths.next(), paths.next(), paths.next()) else {
        return Err(format!("fetch takes a URL and a PICTURE\n{HELP}"));
    };
    let url = url
        .into_os_string()
        .into_string()
        .map_err(|_| "the URL must be valid UTF-8".to_owned())?;
    if picture.is_none() {
        if save.is_none() {
            return Err(format!("fetch needs a PICTURE, --save or both\n{HELP}"));
        }
        if let Some(name) = only_picture {
            return Err(format!("{name} needs a PICTURE"));
        }
    }
    // Without a picture nothing uses its name.
    let output = picture.clone().unwrap_or_else(|| "none.png".into());
    passed.extend(["--".into(), url.as_str().into(), output.into()]);
    let Some(decode::Command::Pictures(decode)) = decode::parse(passed)? else {
        return Err("fetch has no such request".to_owned());
    };

    let mut client = ClientOptions::default();
    client.form = form.unwrap_or(client.form);
    if let Some(bytes) = cache {
        let limits = &mut client.limits;
        limits.cache.bytes = bytes;
        limits.cache.max_bin_length = bytes as u64;
    }
    let limits = &mut client.limits;
    let most_rebuilt = (limits.cache.bytes as u64).saturating_add(REBUILD_EXTRA);
    limits.rebuild = limits.rebuild.with_max_bytes(most_rebuilt);
    Ok(Some(Request {
        url,
        save,
        picture,
        decode,
        force: force.is_some(),
        client,
        step: step.unwrap_or(1 << 20),
        most,
        time,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Option<Request>, String> {
        parse(line.split_whitespace().map(OsString::from).collect())
    }

    fn asked(area: ImageArea, line: &str) -> Result<Query, String> {
        let request = read(&format!("http://a/b x.png {line}")).unwrap().unwrap();
        window(area, &request.decode.source, None)
    }

    #[test]
    fn options_go_to_the_fetch_and_to_the_decode() {
        let request = read(
            "--region 1,2,3,4 --save=a.jp2 http://a/b --force --stream jpt --step 2048 \
             --max-bytes 9 --max-time 7 --max-cache-bytes 5000 --format pnm out",
        )
        .unwrap()
        .unwrap();
        assert_eq!(request.url, "http://a/b");
        assert_eq!(request.save.as_deref(), Some(Path::new("a.jp2")));
        assert_eq!(request.picture.as_deref(), Some(Path::new("out")));
        assert_eq!(request.decode.format, Format::Pnm);
        assert!(request.force);
        assert_eq!((request.step, request.most), (2048, Some(9)));
        assert_eq!(request.time, Some(Duration::from_secs(7)));
        assert_eq!(request.client.form, StreamKind::Jpt);
        assert_eq!(request.client.limits.cache.bytes, 5000);
        let region = Region {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        };
        assert_eq!(part(&request.decode.source).unwrap().region, Some(region));
        assert!(read("--help").unwrap().is_none());
    }

    #[test]
    fn a_window_is_that_of_the_decode() {
        let area = ImageArea {
            start: [5, 9],
            end: [45, 33],
        };
        let query = asked(area, "").unwrap();
        assert_eq!(query.fsiz.unwrap().size, [40, 24]);
        assert_eq!((query.roff, query.rsiz, query.comps), (None, None, None));
        // The grid of the frame starts at 3,5 and ends before 23,17.
        let query = asked(area, "--reduce 1 --region 2,3,10,5 --layers 2").unwrap();
        assert_eq!(query.fsiz.unwrap().size, [20, 12]);
        assert_eq!(query.roff, Some([0, 1]));
        assert_eq!(query.rsiz, Some([6, 3]));
        assert_eq!(query.layers, Some(2));
        let query = asked(area, "--components 5,3,4,9").unwrap();
        let ranges = [(0, 5), (9, 9)].map(|(first, last)| IndexRange {
            first,
            last: Some(last),
        });
        assert_eq!(query.comps.unwrap(), ranges);
        for line in ["--reduce 33", "--reduce 200", "--region 40,0,5,5"] {
            assert!(asked(area, line).is_err(), "{line}");
        }
    }
}
