//! `encode`: write a codestream or file from picture files.

mod coding;
mod file;
mod jpx;
mod movie;
mod part2;
mod region;
mod stream;
mod values;

use crate::arguments::{Argument, Arguments, set};
use crate::source::{self, ReadOptions, Source};
use crate::{output, parse_max_threads, print_text, read_input};
use coding::CodingOptions;
use emuella_j2k_core::{
    DecodeLimits, FileFormat, FileWriteOptions, GeneralEncodeComponent, GeneralEncodeControl,
    GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions, J2kError, encode_general_file,
    encode_general_with, general_encode_component_depths,
};
use file::FileOptions;
use jpx::{Input, JpxOptions};
use movie::Movie;
use part2::{Extensions, Part2Options};
use region::Masks;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use stream::StreamOptions;
use values::{choice, list, pair};

pub(crate) const HELP: &str = "\
usage: emuella-j2k encode [options] INPUT... OUTPUT

Encode a PGM, PPM, PBM, PGX or PNG picture as JPEG 2000 or HTJ2K, without loss
unless an option asks for it. A PGX file holds one component, so several may be
given, in the order of the components.

OUTPUT's name gives the format: .j2k, .j2c or .jpc for a raw codestream and
.jhc for one of high throughput, or .jp2 and .jph for a file of either kind. A
.jpx file has several pictures: each INPUT is a layer of its own. A .mj2 or .mjp2
file is a movie, each INPUT of which is a frame. An INPUT of these two can also
be a raw codestream, which is kept as it is.

files:
  --format FORMAT              j2k, jhc, jp2, jph, jpx or mj2, whatever OUTPUT's
                               name
  --force                      replace a file that exists, keeping its mode
  --max-input-samples N        limit each picture, all its PGX files together
  --significant-bits           take only the bits that a PNG's sBIT chunk gives
  --palette expand|keep        turn a PNG's palette into colours, or keep it

quality layers, with one value each and the last for the whole; at most one of
  --rate BITS,...              at most so many bits for each sample
  --bytes N|all,...            at most so many bytes
  --psnr DB|all,...            aim at such a peak signal-to-noise ratio, by the
                               encoder's estimate and without a promise
  --passes N|all,...           so many coding passes of each code-block

coding, of every component, or after --component of that one alone:
  --component N                give component N, from 0, coding of its own
  --reversible                 without loss, by the 5-3 wavelet; the default
  --step SIZE                  the 9-7 wavelet, with steps from SIZE at the
                               finest level, in sample values
  --derived-step E:M           ... with the exponent and mantissa to write
  --steps E:M,...              ... with those of each sub-band
  --levels N                   wavelet decompositions; 5
  --code-block WxH             code-block size; 64x64
  --coder CODER                classic, high-throughput or mixed
  --ht-passes PASSES           cleanup or refinement for high-throughput or mixed
                               coding, after --component N if only N uses it
  --style STYLE,...            bypass, reset, terminate, causal, predictable or
                               segmentation
  --precincts WxH,...          one size, or one for each resolution from the
                               lowest
  --guard-bits N               guard bits, 0 to 7
  --roi X,Y,WIDTH,HEIGHT       code this part of the component first; or none
  --roi-mask FILE              ... the samples that are not 0 in this picture

extensions of Part 2, which many readers do not know, in a raw codestream or a
JPX file; those marked * also after --component of that one alone:
  --part2 FILE                 all that this file asks for; docs/command-line.md
                               has its words
  --bypass-start N             start --style bypass N bit-planes below the first,
                               2 to 4, not 5
  --dc-offsets TYPE:N,...      an offset for each component; TYPE is
                               unsigned-8, signed-16, float-32 or float-64
  --deadzone N|N,...         * quantise to zero below 1 - N/32768 steps, with one N
                               for every sub-band or one for each
  --trellis on|off           * choose the indices that together give the least
                               error
  --point-transform WHAT     * code other values than the samples: sign-magnitude,
                               gamma:E,S,T,A,B:BITS or none

image and tiles:
  --image-size WxH             size on the reference grid
  --origin X,Y                 its place on the reference grid
  --separation HxV,...         grid points between samples, for each component
  --tile-size WxH              size of the tiles
  --tile-origin X,Y            place of the first tile
  --tile-parts BY              divide tiles by resolution or component
  --component-transform on|off  turn red, green and blue into luminance and
                               chrominance; on for RGB pictures
  --progression ORDER          lrcp, rlcp, rpcl, pcrl or cprl
  --volume ORDER[,resolutions=A-B][,components=A-B][,layers=N]
                               one progression volume; may be repeated
  --tile-volume TILE:VOLUME    one of a single tile; may be repeated
  --profile PROFILE            keep to cinema2k or cinema4k
  --frame-rate N[/M]           frames a second of a profile, or of a movie

markers:
  --sop, --eph                 mark the packets, and the ends of their headers
  --tlm, --plt                 list the lengths of tile-parts, and of packets
  --packet-headers WHERE       gather them in the main or tile-parts header
  --comment TEXT               add a comment; may be repeated
  --comment-file FILE          add a binary comment; may be repeated

JP2, JPH and JPX files:
  --color COLOR                grayscale, srgb, sycc or icc; any-icc, not in a
                               JP2 file; or unspecified, in a JPH file
  --icc-profile FILE           the profile of icc and any-icc
  --channels N=KIND[:OF],...   what each channel is: color:1, opacity,
                               premultiplied-opacity, application, unspecified
  --capture-resolution R       N[/D][eEXP] samples a metre or Ndpi, or two of
  --display-resolution R       them for HORIZONTAL,VERTICAL
  --xml FILE                   add XML; may be repeated, as may the others
  --uuid UUID=FILE             add data of a UUID
  --uuid-info UUID,...=URL     tell where UUIDs are explained; not in JPX files
  --intellectual-property FILE  add a statement of rights

JPX files, whose layers, from 0, are the inputs in turn:
  --layer N                    give layer N alone the options after this: those
                               of files above, and those marked * here
  --codestreams N,...        * make the layer of these inputs, one upon another;
                               then every layer says its own
  --label TEXT               * name the layer, or before --layer the whole
  --baseline                   keep the first layer to what all readers show
 and to show the layers in turn, as an animation or one picture:
  --time MS|wait             * how long until the next layer; 0, to show both at
                               once, unless given
  --at X,Y                   * where the layer goes in the picture; 0,0
  --crop X,Y,WIDTH,HEIGHT    * take only this part of the layer
  --turn DEGREES[,flip]      * then turn it by 90, 180 or 270 clockwise, and
                               exchange left and right; or flip alone
  --scale WxH                * then scale it to this size
  --keep on|off              * leave the layer in the picture after its time; on
  --canvas WxH                 size of the picture; what holds every layer
  --repeat N|forever           play the whole again so many times; 0

Motion JPEG 2000 files, which have the options of files above but metadata:
  --frame-rate N[/M]           frames a second, as 25 or 24000/1001; needed
  --fields ORDER               make each frame of two fields: top-first,
                               bottom-first, or unknown for an order not told

limits:
  --max-threads N              use at most N threads
  --max-working-bytes N        use at most N bytes of working storage
  --max-output-bytes N         refuse a larger codestream, of any picture; the
                               rest of a file is not counted
  --help                       show this help
";

/// The kinds of output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    /// A raw codestream, whose coder is usually of high throughput or not.
    Raw {
        high_throughput: bool,
    },
    File(FileFormat),
    Jpx,
    Movie,
}

impl Format {
    fn high_throughput(self) -> bool {
        matches!(
            self,
            Self::Raw {
                high_throughput: true
            } | Self::File(FileFormat::Jph)
        )
    }

    /// The format of a file of one picture.
    fn file(self) -> Option<FileFormat> {
        match self {
            Self::Raw { .. } | Self::Jpx | Self::Movie => None,
            Self::File(format) => Some(format),
        }
    }

    fn is_raw(self) -> bool {
        matches!(self, Self::Raw { .. })
    }
}

#[derive(Debug, PartialEq)]
struct Request {
    inputs: Vec<PathBuf>,
    output: PathBuf,
    format: Format,
    force: bool,
    read: ReadOptions,
    grid: Grid,
    coding: CodingOptions,
    /// Coding options of single components.
    components: BTreeMap<usize, CodingOptions>,
    component_transform: Option<bool>,
    stream: StreamOptions,
    part2: Part2Options,
    file: FileOptions,
    jpx: JpxOptions,
    /// What a Motion JPEG 2000 file needs, when it is one.
    movie: Option<Movie>,
    max_threads: Option<usize>,
    max_working_bytes: Option<u64>,
    max_output_bytes: Option<u64>,
}

/// Where the image and its samples are on the reference grid.
#[derive(Debug, Default, PartialEq, Eq)]
struct Grid {
    size: Option<(u32, u32)>,
    origin: Option<(u32, u32)>,
    separations: Option<Vec<(u8, u8)>>,
}

impl Request {
    /// The coding options of a component.
    fn coding_of(&self, index: usize) -> CodingOptions {
        match self.components.get(&index) {
            Some(own) => own.over(&self.coding),
            None => self.coding.clone(),
        }
    }

    /// The files that masks are read from.
    fn masks(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(&self.coding)
            .chain(self.components.values())
            .filter_map(|coding| coding.region.as_ref()?.file())
    }

    /// Whether an option says how to encode a picture.
    fn says_how_to_encode(&self) -> bool {
        self.coding != CodingOptions::default()
            || !self.components.is_empty()
            || self.stream != StreamOptions::default()
            || self.part2 != Part2Options::default()
            || self.grid != Grid::default()
            || self.component_transform.is_some()
            || self.read.significant_bits
            || self.read.keep_palette
    }

    /// Refuse to say how to encode when every input is kept as it is.
    fn check_kept(&self) -> Result<(), String> {
        if self.says_how_to_encode() {
            return Err(
                "every INPUT is a codestream, which is kept as it is, so no option can say how to encode it"
                    .to_owned(),
            );
        }
        Ok(())
    }
}

pub(crate) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let Some(request) = parse(arguments)? else {
        return print_text(HELP);
    };
    let inputs = request
        .inputs
        .iter()
        .map(PathBuf::as_path)
        .chain(request.stream.files())
        .chain(request.part2.file())
        .chain(request.file.files())
        .chain(request.jpx.files())
        .chain(request.masks())
        .collect::<Vec<_>>();
    // Before the work of an encode that could not be written.
    output::check(&request.output, &inputs, request.force)?;
    if let Some(movie) = &request.movie {
        return movie.write(&request, &inputs);
    }
    let encoded = if request.format == Format::Jpx {
        encode_jpx(&request)?
    } else {
        let sources = read_sources(&request.inputs, &request.read)?;
        encode(&request, &sources)
            .map_err(|error| format!("cannot encode {}: {error}", request.output.display()))?
    };
    output::write(
        &[(request.output.clone(), encoded)],
        &inputs,
        request.force,
        |encoded, out| out.write_all(encoded).map_err(|error| error.to_string()),
    )
}

/// The request, or `None` for `--help`.
fn parse(arguments: Vec<OsString>) -> Result<Option<Request>, String> {
    let mut arguments = Arguments::new(arguments);
    let mut paths = Vec::new();
    let mut format = None;
    let mut force = None;
    let mut max_samples = None;
    let mut significant_bits = None;
    let mut keep_palette = None;
    let mut grid = Grid::default();
    let mut coding = CodingOptions::default();
    let mut components = BTreeMap::new();
    let mut component = None;
    let mut component_transform = None;
    let mut stream = StreamOptions::default();
    let mut part2 = Part2Options::default();
    let mut file = FileOptions::default();
    let mut jpx = JpxOptions::default();
    let mut fields = None;
    let mut max_threads = None;
    let mut max_working_bytes = None;
    let mut max_output_bytes = None;
    while let Some(argument) = arguments.next()? {
        let name = match argument {
            Argument::Option(name) => name,
            Argument::Positional(path) => {
                paths.push(path);
                continue;
            }
        };
        let scope = match component {
            None => &mut coding,
            Some(component) => components.entry(component).or_default(),
        };
        if scope.take(&name, &mut arguments)?
            || stream.take(&name, &mut arguments)?
            || part2.take(component, &name, &mut arguments)?
            || jpx.take(&name, &mut arguments)?
            || file.take(&name, &mut arguments)?
        {
            continue;
        }
        match name.as_str() {
            "--help" => return Ok(None),
            "--force" => set(&mut force, &name, ())?,
            "--format" => {
                let raw = |high_throughput| Format::Raw { high_throughput };
                let choices = [
                    ("j2k", raw(false)),
                    ("jhc", raw(true)),
                    ("jp2", Format::File(FileFormat::Jp2)),
                    ("jph", Format::File(FileFormat::Jph)),
                    ("jpx", Format::Jpx),
                    ("mj2", Format::Movie),
                ];
                let value = choice(&arguments.value(&name)?, &name, &choices)?;
                set(&mut format, &name, value)?;
            }
            "--max-input-samples" => {
                let value = arguments.number(&name)?;
                set(&mut max_samples, &name, value)?;
            }
            "--significant-bits" => set(&mut significant_bits, &name, ())?,
            "--palette" => {
                let choices = [("expand", false), ("keep", true)];
                let value = choice(&arguments.value(&name)?, &name, &choices)?;
                set(&mut keep_palette, &name, value)?;
            }
            "--component" => {
                let value = arguments.number::<usize>(&name)?;
                if components.insert(value, CodingOptions::default()).is_some() {
                    return Err(format!("{name} {value} is given twice"));
                }
                component = Some(value);
            }
            "--image-size" => {
                let value = pair(&arguments.value(&name)?, &name)?;
                set(&mut grid.size, &name, value)?;
            }
            "--origin" => {
                let [x, y] = arguments.numbers(&name)?;
                set(&mut grid.origin, &name, (x, y))?;
            }
            "--separation" => {
                let value = list(&arguments.value(&name)?, |item| pair(item, &name))?;
                set(&mut grid.separations, &name, value)?;
            }
            "--component-transform" => {
                let choices = [("on", true), ("off", false)];
                let value = choice(&arguments.value(&name)?, &name, &choices)?;
                set(&mut component_transform, &name, value)?;
            }
            "--fields" => {
                let value = choice(&arguments.value(&name)?, &name, &movie::FIELDS)?;
                set(&mut fields, &name, value)?;
            }
            "--max-threads" => {
                let value = parse_max_threads(&arguments.value(&name)?)?;
                set(&mut max_threads, &name, value)?;
            }
            "--max-working-bytes" => {
                let value = arguments.number(&name)?;
                set(&mut max_working_bytes, &name, value)?;
            }
            "--max-output-bytes" => {
                let value = arguments.number(&name)?;
                set(&mut max_output_bytes, &name, value)?;
            }
            _ => return Err(format!("encode has no option {name:?}\n{HELP}")),
        }
    }
    let output = paths.pop().filter(|_| !paths.is_empty());
    let output =
        output.ok_or_else(|| format!("encode takes one INPUT or more, and an OUTPUT\n{HELP}"))?;
    let format = match format {
        Some(format) => format,
        None => format_of(&output)?,
    };
    let movie = if format == Format::Movie {
        file.check_movie()?;
        Some(Movie {
            rate: stream.movie_rate()?,
            fields,
        })
    } else if fields.is_some() {
        return Err("--fields is for Motion JPEG 2000 files, and OUTPUT is not one".to_owned());
    } else {
        None
    };
    stream.check()?;
    jpx.check(format == Format::Jpx)?;
    file.check(format.is_raw())?;
    let keep_palette = keep_palette.unwrap_or(false);
    if keep_palette && format.is_raw() {
        return Err(
            "--palette keep is for JP2, JPH, JPX and Motion JPEG 2000 files, and OUTPUT is a raw codestream"
                .to_owned(),
        );
    }
    Ok(Some(Request {
        inputs: paths,
        output,
        format,
        force: force.is_some(),
        read: ReadOptions {
            max_samples: max_samples.unwrap_or(DecodeLimits::BUILT_IN_MAX_OUTPUT_SAMPLES),
            significant_bits: significant_bits.is_some(),
            keep_palette,
        },
        grid,
        coding,
        components,
        component_transform,
        stream,
        part2,
        file,
        jpx,
        movie,
        max_threads,
        max_working_bytes,
        max_output_bytes,
    }))
}

fn format_of(output: &Path) -> Result<Format, String> {
    match output::extension(output).as_deref() {
        Some("j2k" | "j2c" | "jpc") => Ok(Format::Raw {
            high_throughput: false,
        }),
        Some("jhc") => Ok(Format::Raw {
            high_throughput: true,
        }),
        Some("jp2") => Ok(Format::File(FileFormat::Jp2)),
        Some("jph") => Ok(Format::File(FileFormat::Jph)),
        Some("jpx") => Ok(Format::Jpx),
        Some("mj2" | "mjp2") => Ok(Format::Movie),
        _ => Err(format!(
            "the name of {} does not end in .j2k, .j2c, .jpc, .jhc, .jp2, .jph, .jpx, .mj2 or .mjp2; choose a --format",
            output.display()
        )),
    }
}

/// Read every input, which are one picture, or PGX files of a component each.
/// `options` limits the samples of all together.
fn read_sources(paths: &[PathBuf], options: &ReadOptions) -> Result<Vec<Source>, String> {
    let mut sources = Vec::new();
    let mut previous = 0;
    for path in paths {
        let name = path.display();
        let bytes = read_input(path)?;
        if paths.len() > 1 && !bytes.starts_with(b"PG ") {
            return Err(format!(
                "{name} is not a PGX file, and only those are read several at once"
            ));
        }
        let source = if sources.is_empty() {
            source::read(bytes, options)
        } else {
            source::read_pgx(bytes, previous, options.max_samples)
        }
        .map_err(|error| format!("cannot read {name}: {error}"))?;
        // Each PGX file is one plane, and the reader checked the total.
        if paths.len() > 1 {
            previous += u64::from(source.width) * u64::from(source.height);
        }
        sources.push(source);
    }
    Ok(sources)
}

/// The JPX file of a request, each of whose inputs is a codestream.
fn encode_jpx(request: &Request) -> Result<Vec<u8>, String> {
    let comments = request.stream.read_files()?;
    let extensions = request.part2.read()?;
    let mut files = BTreeMap::new();
    for path in request.file.files().chain(request.jpx.files()) {
        // Once, since a pipe has its contents once.
        if !files.contains_key(path) {
            files.insert(path.to_owned(), read_input(path)?);
        }
    }
    let mut inputs = Vec::with_capacity(request.inputs.len());
    let mut encoded = false;
    for (index, path) in request.inputs.iter().enumerate() {
        let bytes = read_input(path)?;
        let (codestream, source) = if jpx::is_codestream(&bytes) {
            (bytes, Source::unknown())
        } else {
            let source = source::read(bytes, &request.read)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            let rgb = request.jpx.rgb(index, &request.file, source.kind);
            let sources = std::slice::from_ref(&source);
            let codestream = encode_stream(request, sources, rgb, &comments, &extensions, None)
                .map_err(|error| format!("cannot encode {}: {error}", path.display()))?;
            encoded = true;
            (codestream, source.without_planes())
        };
        inputs.push(Input::new(path, codestream, source)?);
    }
    if !encoded {
        request.check_kept()?;
    }
    request
        .jpx
        .write(&request.file, &inputs, &files)
        .map_err(|error| format!("cannot write {}: {error}", request.output.display()))
}

/// The codestream, or file of one picture, of a request.
fn encode(request: &Request, sources: &[Source]) -> Result<Vec<u8>, String> {
    let first = sources.first().ok_or("there is no picture")?;
    let comments = request.stream.read_files()?;
    let extensions = request.part2.read()?;
    let rgb = request.file.rgb(first.kind);
    let Some(format) = request.format.file() else {
        return encode_stream(request, sources, rgb, &comments, &extensions, None);
    };
    let files = request.file.read_files()?;
    let files = files.iter().map(Vec::as_slice);
    let description = request.file.describe(first, files)?;
    let options = description.options(format);
    let file = Some(&options);
    encode_stream(request, sources, rgb, &comments, &extensions, file)
}

/// The codestream of one picture, or the file round it that `file` describes.
fn encode_stream(
    request: &Request,
    sources: &[Source],
    rgb: bool,
    comments: &[Vec<u8>],
    extensions: &Extensions,
    file: Option<&FileWriteOptions<'_>>,
) -> Result<Vec<u8>, String> {
    encode_picture(
        request,
        sources,
        rgb,
        comments,
        extensions,
        |image, options, markers, control| match file {
            None => encode_general_with(image, options, markers, control),
            Some(file) => encode_general_file(image, options, markers, control, file),
        },
    )
}

/// Give one picture to `encode` with all that the request says of its
/// encoding. `rgb` tells whether components 0 to 2 are red, green and blue.
fn encode_picture<T>(
    request: &Request,
    sources: &[Source],
    rgb: bool,
    comments: &[Vec<u8>],
    extensions: &Extensions,
    encode: impl FnOnce(
        &GeneralEncodeImage<'_>,
        &GeneralEncodeOptions,
        &GeneralEncodeMarkers<'_>,
        &GeneralEncodeControl,
    ) -> Result<T, J2kError>,
) -> Result<T, String> {
    let first = sources.first().ok_or("there is no picture")?;
    let planes = sources
        .iter()
        .flat_map(|source| source.planes.iter().map(move |plane| (source, plane)))
        .collect::<Vec<_>>();
    let last = request.components.keys().next_back().copied();
    if let Some(component) = last.max(extensions.last_component())
        && component >= planes.len()
    {
        return Err(format!(
            "component {component}: the picture has components 0 to {}",
            planes.len() - 1
        ));
    }

    let (size, separations) = grid(&request.grid, &planes)?;
    let (x, y) = request.grid.origin.unwrap_or((0, 0));
    let components = planes
        .iter()
        .zip(&separations)
        .map(|((source, plane), separation)| {
            GeneralEncodeComponent::new(
                plane.bits,
                plane.signed,
                source.samples(plane),
                plane.stride,
            )
            .with_step_bytes(plane.step)
            .with_big_endian(plane.big_endian)
            .with_separation(separation.0, separation.1)
        })
        .collect::<Vec<_>>();
    let lent = extensions.lent(planes.len());
    let lists = lent.lists();
    let part2 = lists.part2();
    // The depths that are coded, by which steps are measured.
    let depths = if part2.is_used() {
        let image = GeneralEncodeImage::new(size.0, size.1, &components).with_origin(x, y);
        general_encode_component_depths(&image, &part2).map_err(|error| error.to_string())?
    } else {
        planes.iter().map(|(_, plane)| plane.bits).collect()
    };
    // With component stages, these are options of the codestream's components.
    let coded = extensions.coded_components(planes.len());
    let depth = |index: usize| depths.get(index).or(depths.first()).copied();
    let depth = |index| depth(index).unwrap_or(first.planes[0].bits);

    let high_throughput = request.format.high_throughput();
    let image_coding = request.coding.resolve(depth(0), high_throughput)?;
    request.coding.check(&image_coding.coding)?;
    let mut codings = Vec::new();
    let mut regions = Vec::new();
    let mut masks = Masks::default();
    for (index, (source, _)) in planes.iter().enumerate() {
        let mut options = request.coding_of(index);
        let own = request.components.get(&index);
        let coding = options.resolve(depth(index), high_throughput)?;
        if let Some(own) = own {
            own.check(&coding.coding)?;
        }
        if index >= coded {
            // The region of all is not of a component that nothing codes.
            options.region = own.and_then(|own| own.region.clone());
        }
        codings.push(coding);
        if let Some(region) = &options.region {
            let size = (source.width, source.height);
            masks.read(region, size, request.read.max_samples)?;
        }
        regions.push(options.region);
    }

    let components = components
        .into_iter()
        .zip(&codings)
        .zip(&regions)
        .map(|((component, coding), region)| {
            let component = component.with_quantization(coding.quantization());
            let component = match coding.guard_bits {
                Some(guard_bits) => component.with_guard_bits(guard_bits),
                None => component,
            };
            let region = region.as_ref().and_then(|region| region.borrowed(&masks));
            let component = match region {
                Some(region) => component.with_region(region),
                None => component,
            };
            if coding.coding == image_coding.coding {
                component
            } else {
                component.with_coding(&coding.coding)
            }
        })
        .collect::<Vec<_>>();
    let image = GeneralEncodeImage::new(size.0, size.1, &components).with_origin(x, y);

    // The transform takes three components that are coded alike.
    let coded_signed = |index: usize| extensions.coded_signed(index, planes[index].1.signed);
    let alike = planes.len() >= 3
        && first.palette.is_none()
        && rgb
        && !extensions.has_stages()
        && (1..3).all(|index| {
            depth(index) == depth(0)
                && coded_signed(index) == coded_signed(0)
                && separations[index] == separations[0]
                && codings[index].reversible() == codings[0].reversible()
        });
    let coding = image_coding.coding;
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(coding.decomposition_levels)
        .with_code_block_exponents(coding.code_block_exponents.0, coding.code_block_exponents.1)
        .with_code_block_style(coding.code_block_style)
        .with_block_coder(coding.block_coder)
        .with_precinct_exponents(coding.precinct_exponents)
        .with_component_transform(request.component_transform.unwrap_or(alike));
    let options = request.stream.apply(options);

    let borrowed = request.stream.borrowed(comments);
    let markers = request.stream.markers(&borrowed).with_part2(part2);
    let mut control = GeneralEncodeControl::default();
    if let Some(threads) = request.max_threads {
        control = control.with_max_threads(threads);
    }
    if let Some(bytes) = request.max_working_bytes {
        control = control.with_max_working_bytes(bytes);
    }
    if let Some(bytes) = request.max_output_bytes {
        control = control.with_max_output_bytes(bytes);
    }

    encode(&image, &options, &markers, &control).map_err(
        |error| match error {
            J2kError::InvalidParameter {
                parameter: "color", ..
            } if request.file.embedded(first) => format!(
                "{error}; this is the profile of the PNG file, for which --color srgb, --color grayscale or, in a JPH file, --color any-icc may serve"
            ),
            _ => error.to_string(),
        },
    )
}

/// A width and a height.
type Size = (u32, u32);

/// The size of the image on the reference grid, and the separation of each
/// component's samples, which its plane must agree with.
fn grid(
    grid: &Grid,
    planes: &[(&Source, &source::Plane)],
) -> Result<(Size, Vec<(u8, u8)>), String> {
    let separations = match &grid.separations {
        None => vec![(1, 1); planes.len()],
        Some(separations) if separations.len() == planes.len() => separations.clone(),
        Some(separations) => {
            return Err(format!(
                "--separation has {} values for {} components",
                separations.len(),
                planes.len()
            ));
        }
    };
    if separations.iter().any(|(h, v)| *h == 0 || *v == 0) {
        return Err("--separation is of 1 to 255 grid points".to_owned());
    }
    let size = grid.size.or_else(|| {
        // A component of every grid point is the size of the image.
        let full = separations.iter().position(|each| *each == (1, 1))?;
        Some((planes[full].0.width, planes[full].0.height))
    });
    let size = size.ok_or("no component has a separation of 1x1, so --image-size is needed")?;
    let origin = grid.origin.unwrap_or((0, 0));
    let samples = |start: u32, length: u32, separation: u8| {
        let separation = u64::from(separation);
        let end = u64::from(start) + u64::from(length);
        end.div_ceil(separation) - u64::from(start).div_ceil(separation)
    };
    for (index, ((source, _), (h, v))) in planes.iter().zip(&separations).enumerate() {
        let width = samples(origin.0, size.0, *h);
        let height = samples(origin.1, size.1, *v);
        if (width, height) != (source.width.into(), source.height.into()) {
            return Err(format!(
                "component {index} has {}x{} samples, but an image of {}x{} at {},{} has {width}x{height} with a separation of {h}x{v}",
                source.width, source.height, size.0, size.1, origin.0, origin.1
            ));
        }
    }
    Ok((size, separations))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(line: &[&str]) -> Result<Request, String> {
        parse(line.iter().map(OsString::from).collect())
            .map(|request| request.expect("not a request for help"))
    }

    #[test]
    fn a_name_or_an_option_gives_the_format() {
        for (name, high_throughput, file) in [
            ("a.j2k", false, None),
            ("a.J2C", false, None),
            ("a.jpc", false, None),
            ("a.jhc", true, None),
            ("a.jp2", false, Some(FileFormat::Jp2)),
            ("a.jph", true, Some(FileFormat::Jph)),
        ] {
            let format = request(&["in", name]).unwrap().format;
            assert_eq!(format.high_throughput(), high_throughput, "{name}");
            assert_eq!(format.file(), file, "{name}");
        }
        let format = request(&["in", "a.jp2", "--format=jhc"]).unwrap().format;
        assert_eq!(
            format,
            Format::Raw {
                high_throughput: true
            }
        );
        assert_eq!(request(&["in", "a.jpx"]).unwrap().format, Format::Jpx);
        for name in ["a.mj2", "a.MJP2"] {
            let request = request(&["in", name, "--frame-rate=25"]).unwrap();
            assert_eq!(request.format, Format::Movie, "{name}");
        }
        for name in ["a", "a.jpm", "a.png", ".jp2"] {
            let error = request(&["in", name]).unwrap_err();
            assert!(error.contains("choose a --format"), "{error}");
        }
    }

    #[test]
    fn the_last_path_is_the_output() {
        let request = request(&["a", "--force", "b", "c.j2k"]).unwrap();
        assert_eq!(request.inputs, [Path::new("a"), Path::new("b")]);
        assert_eq!(request.output, Path::new("c.j2k"));
        assert!(request.force);
        for line in [&[][..], &["a.j2k"]] {
            let error = super::tests::request(line).unwrap_err();
            assert!(error.contains("one INPUT or more"), "{error}");
        }
    }

    #[test]
    fn coding_options_belong_to_the_component_before_them() {
        let request = request(&[
            "a",
            "b.j2k",
            "--levels=3",
            "--component=2",
            "--levels=1",
            "--sop",
            "--component=0",
            "--step=1",
        ])
        .unwrap();
        let options = |line: &[&str]| super::tests::request(line).unwrap().coding;
        assert_eq!(request.coding, options(&["a", "b.j2k", "--levels=3"]));
        assert_eq!(
            request.components,
            BTreeMap::from([
                (0, options(&["a", "b.j2k", "--step=1"])),
                (2, options(&["a", "b.j2k", "--levels=1"])),
            ])
        );
    }

    #[test]
    fn a_movie_has_a_rate_that_a_profile_may_share() {
        let request = request(&["a", "b.mj2", "--frame-rate=24000/1001"]).unwrap();
        let movie = Movie {
            rate: (24_000, 1001),
            fields: None,
        };
        assert_eq!(request.movie, Some(movie));
        // It does not say how to encode a frame, unless a profile takes it.
        assert!(!request.says_how_to_encode());
        for (line, message) in [
            (&[][..], "needs a --frame-rate"),
            (&["--frame-rate=0"], "is 0"),
            (&["--frame-rate=1/0"], "is 0"),
            (&["--frame-rate=1", "--xml=x"], "--xml is not for"),
            (
                &[
                    "--frame-rate=1",
                    "--uuid-info=00000000000000000000000000000000=u",
                ],
                "--uuid-info is not for",
            ),
            (&["--frame-rate=1", "--layer=0"], "is for JPX files"),
            (&["--frame-rate=1", "--time=5"], "is for JPX files"),
            (&["--frame-rate=1", "--fields=both"], "--fields"),
        ] {
            let line = [&["a", "b.mj2"], line].concat();
            let error = super::tests::request(&line).unwrap_err();
            assert!(error.contains(message), "{line:?}: {error}");
        }
    }

    #[test]
    fn contradictions_are_refused() {
        for (line, message) in [
            (&["--quality=5"][..], "encode has no option"),
            (&["--force", "--force"], "given twice"),
            (&["--component=1", "--component=1"], "given twice"),
            (&["--palette=keep"], "raw codestream"),
            (&["--color=srgb"], "raw codestream"),
            (&["--frame-rate=24"], "--profile"),
            (&["--max-threads=0"], "thread"),
            (&["--fields=top-first"], "for Motion JPEG 2000 files"),
        ] {
            let line = [&["a", "b.j2k"], line].concat();
            let error = request(&line).unwrap_err();
            assert!(error.contains(message), "{line:?}: {error}");
        }
    }
}
