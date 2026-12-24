//! Rendering of one compositing layer of a JPX file.
//!
//! Clauses that name no part are of ISO/IEC 15444-2:2021 (retrieval revision
//! `cfb91bb6371f797e23b4a589faa555746fef4be6`), with PDF pages. `docs/jpx.md`
//! has the contract, and each reading chosen where the text is unclear.

mod channels;
pub(super) mod check;
mod colour;
#[cfg(test)]
pub(super) mod tests;

use super::map_error;
use crate::general_presentation::{Axis, channel_format, native_value};
use crate::*;
use alloc::format;
use channels::{Channel, Meanings, Number, Opacity, layer_channels, table};
use colour::{Colour, Conversion};

/// Pixels that are worked on together.
const RUN: usize = 4096;

/// Render compositing layer `layer` of `file`, alone, of the
/// [`JpxFile::layer_count`] that it has: the channels of its
/// codestreams on the layer's own grid, in the colours that the file states
/// for them. Layers are not combined, and what a Composition box does with the
/// layer is not applied: [`compose_jpx`] does both.
///
/// The result has one plane for each of its channels:
///
/// - [`ColorModel::Grayscale`] for grey and bi-level layers, with white as the
///   greatest value, and [`ColorModel::Rgb`] for the others in sRGB. sYCC,
///   CIELab of illuminant D50 and ICC colours are converted to sRGB.
/// - [`ColorModel::Cmyk`] for enumerated CMYK, which is not converted.
/// - [`ColorModel::Rgba`] or [`ColorModel::RgbaPremultiplied`] when the layer
///   has an opacity channel, or a chroma key: then the last plane is 0 where a
///   pixel has the key's colour, and the greatest value elsewhere. Grey is
///   repeated into red, green and blue.
///
/// Unsigned integer channels that need no conversion are given exactly. Other
/// channels take the finest precision among them, and count for 16 bits when
/// they are fixed-point or floating-point numbers. What is beyond the nominal
/// range is clipped.
///
/// Of `options`, the mode must be [`DecodeMode::Rendered`] with every
/// component and quality layer. [`DecodeOptions::any_icc_profile`] opts in to
/// ICC profiles of any kind, as it does for JP2 files. A layer that has several
/// colour specifications is rendered by the one of highest precedence that its
/// channels can be rendered by. [`DecodeLimits::max_output_samples`] bounds the samples of the layer, and
/// those of all the codestream components that it uses.
///
/// ```
/// # use emuella_j2k_core::{
/// #     ColorModel, DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage,
/// #     GeneralEncodeOptions, ImageData, JpxLimits, decode_jpx_layer, encode_general,
/// #     read_jpx,
/// # };
/// # let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// # let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// # let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// # let boxed = |kind: &[u8; 4], contents: &[u8]| {
/// #     [&(contents.len() as u32 + 8).to_be_bytes()[..], kind, contents].concat()
/// # };
/// # let header = [
/// #     boxed(b"ihdr", &[0, 0, 0, 2, 0, 0, 0, 2, 0, 1, 7, 7, 0, 0]),
/// #     boxed(b"colr", &[1, 0, 1, 0, 0, 0, 17]),
/// # ];
/// # let file = [
/// #     boxed(b"jP  ", &[13, 10, 0x87, 10]),
/// #     boxed(b"ftyp", b"jpx \0\0\0\x01jpx "),
/// #     boxed(b"rreq", &[1, 0, 0, 0, 0, 0, 0]),
/// #     boxed(b"jp2h", &header.concat()),
/// #     boxed(b"jplh", &boxed(b"opct", &[2, 1, 3])),
/// #     boxed(b"jp2c", &codestream),
/// # ]
/// # .concat();
/// // `file` has a grey layer in which 3 is transparent.
/// let jpx = read_jpx(&file, &JpxLimits::default())?;
/// let layer = decode_jpx_layer(&jpx, 0, &DecodeOptions::default())?;
/// assert_eq!(layer.info.color_model, ColorModel::Rgba);
/// let grey = vec![1, 2, 3, 4];
/// let opacity = vec![255, 255, 0, 255];
/// assert_eq!(layer.data, ImageData::Planes(vec![grey.clone(), grey.clone(), grey, opacity]));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// - [`J2kError::InvalidParameter`] when the file has no layer of this number.
/// - [`J2kError::Unsupported`], naming the rule, for a file that breaks one of
///   [`JpxRule`] in a way that leaves a picture in doubt
///   ([`JpxDeparture::doubt`]). [`JpxFile::departures`] lists every rule that
///   the file breaks. The same, naming the feature, for a colourspace, an opacity
///   or a registration that is not rendered, for a sample that is not a number,
///   and for what the codestreams use that is not decoded.
/// - [`J2kError::InvalidInput`] when the file's boxes contradict one another or
///   its codestreams.
/// - [`J2kError::LimitExceeded`] before more is decoded or allocated than the
///   limits admit.
pub fn decode_jpx_layer(
    file: &JpxFile<'_>,
    layer: usize,
    options: &DecodeOptions,
) -> Result<Image> {
    render_layer(file, layer, options, &mut |_| Ok(()))
}

/// The most samples that `options` admit, when they are options that a layer
/// can be rendered with.
pub(super) fn admit_options(options: &DecodeOptions) -> Result<u64> {
    if options.mode != DecodeMode::Rendered
        || options.requested_components != ComponentSelection::All
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "a compositing layer is rendered whole; take the codestream to decode its components",
        ));
    }
    validate_max_quality_layers(options.mode, options.max_quality_layers)?;
    Ok(options
        .limits
        .lowered_max_output_samples()?
        .unwrap_or(DecodeLimits::BUILT_IN_MAX_OUTPUT_SAMPLES))
}

/// Render `layer` as [`decode_jpx_layer`] does. `charge` is told of each part
/// of the work before it is done, in samples or what takes about as long, and
/// can refuse it.
pub(super) fn render_layer(
    file: &JpxFile<'_>,
    layer: usize,
    options: &DecodeOptions,
    charge: &mut dyn FnMut(u64) -> Result<()>,
) -> Result<Image> {
    if layer >= file.layer_count() {
        return Err(J2kError::InvalidParameter {
            parameter: "layer",
            message: "the file has no compositing layer of this number",
        });
    }
    let maximum = admit_options(options)?;

    let sources = container::jpx::layer_codestreams(file, layer).map_err(map_error)?;
    let mut numbers = sources.clone();
    let placed = file.registration(layer);
    numbers.sort_unstable();
    numbers.dedup();
    let specifications = file.color_specifications(layer);
    charge(
        numbers
            .iter()
            .filter_map(|&number| file.codestreams.get(number))
            .map(coded_bytes)
            .chain(specifications.iter().map(colour_bytes))
            .fold(0, u64::saturating_add),
    )?;
    let codestreams = container::jpx::read_codestreams(file, &numbers).map_err(map_error)?;
    let members = members(&sources, placed, &numbers, &codestreams)?;
    if placed.is_some() && members.iter().any(|member| member.origin != (0, 0)) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "the registration of a codestream whose image area does not begin at the origin of \
             its reference grid is not implemented, as the text does not say what it places",
        ));
    }

    let channels = layer_channels(file, &members)?;
    charge((specifications.len() as u64).saturating_add(channels.len() as u64))?;
    let mut meanings = Meanings::new(file, layer, &channels);
    let (used, rendering) = colour::choose(specifications, |specification| {
        let colour = Colour::new(&specification.method, options)?;
        let (used, meaning) = meanings.of(colour.channels())?;
        Ok((used, Rendering::new(colour, meaning)?))
    })?;
    if options.target_layout == ComponentLayout::Interleaved
        && rendering
            .formats
            .iter()
            .any(|format| *format != rendering.formats[0])
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "interleaved rendered output requires one sample format across its channels; use \
             planar output",
        ));
    }

    // The layer's area is the intersection of those that the codestreams cover,
    // grown out to whole points of its grid (M.11.7.7, page 205).
    let extent = |axis: fn(&Member) -> u64| members.iter().map(axis).min().unwrap_or(0);
    let width = extent(|member| member.across.extent());
    let height = extent(|member| member.down.extent());
    let planes = used.channels().len().max(rendering.formats.len()) as u64;
    let samples = width.saturating_mul(height).saturating_mul(planes);
    check_output_sample_limit(Some(samples), maximum)?;
    charge(samples)?;
    let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
        return Err(sample_size_overflow());
    };
    if let Conversion::AnyIcc(transform) = &rendering.conversion {
        icc::check_work(transform, u64::from(width) * u64::from(height))?;
    }

    let used = used
        .channels()
        .iter()
        .map(|&number| &channels[number])
        .collect::<Vec<_>>();
    let requests = component_requests(file, &numbers, &codestreams, &used, options, maximum)?;
    charge(requests.iter().map(|request| request.samples).sum())?;
    let components = decode_components(requests)?;
    let sources = used
        .iter()
        .map(|channel| Source::new(file, channel, &components, width))
        .collect::<Result<Vec<_>>>()?;
    let planes = rendering.render(&sources, width, height)?;
    image(planes, &rendering, width, height, options)
}

fn coded_bytes(codestream: &JpxCodestream) -> u64 {
    match codestream {
        JpxCodestream::Contiguous { length, .. } => *length,
        JpxCodestream::Fragmented(fragments) => {
            fragments.iter().map(|one| u64::from(one.length)).sum()
        }
        _ => 0,
    }
}

fn colour_bytes(specification: &JpxColorSpecification<'_>) -> u64 {
    match &specification.method {
        JpxColorMethod::RestrictedIcc(profile) | JpxColorMethod::AnyIcc(profile) => {
            profile.len() as u64
        }
        _ => 0,
    }
}

/// A codestream in its place in the layer.
struct Member {
    codestream: usize,
    /// Where the image area begins on the codestream's reference grid.
    origin: (u32, u32),
    across: Placement,
    down: Placement,
}

/// One axis of a codestream's image area on the registration grid of the layer
/// (M.11.7.7, pages 204 to 206), in fractional points.
#[derive(Clone, Copy)]
struct Placement {
    /// Points of the codestream's reference grid that the image area has.
    size: u32,
    /// In one step of the layer's grid, 1 or more.
    grid: u64,
    /// In one step of the codestream's reference grid, 1 or more.
    step: u64,
    /// To the first point.
    offset: u64,
}

impl Placement {
    /// Points of the layer's grid that the image area reaches, grown out. Each
    /// of its own points covers the step up to the next.
    fn extent(&self) -> u64 {
        (self.offset + self.step * u64::from(self.size)).div_ceil(self.grid)
    }

    /// The point of the image area that point `point` of the layer shows: the
    /// nearest one, and the earlier of two that are as near.
    fn shown(&self, point: u32) -> u32 {
        let distance = (u64::from(point) * self.grid).saturating_sub(self.offset);
        let nearest = (2 * distance + self.step - 1) / (2 * self.step);
        u32::try_from(nearest)
            .unwrap_or(u32::MAX)
            .min(self.size - 1)
    }
}

/// The codestreams of a layer, in the order of their channels (M.5.1.2, page
/// 164), as `registration` places each of them. `codestreams` are the bytes of
/// `numbers`.
fn members(
    sources: &[usize],
    registration: Option<&JpxRegistration>,
    numbers: &[usize],
    codestreams: &[Cow<'_, [u8]>],
) -> Result<Vec<Member>> {
    // Each with the grid, the step and the offset on both axes. Without a box
    // the reference grids are aligned (page 204), and the layer has one
    // codestream.
    let sources = sources.iter().copied();
    let placed = match registration {
        None => sources
            .map(|codestream| (codestream, (1, 1, 0), (1, 1, 0)))
            .collect::<Vec<_>>(),
        Some(registration) => sources
            .zip(&registration.codestreams)
            .map(|(codestream, one)| {
                let (grid, step, offset) = (registration.grid, one.resolution, one.offset);
                (
                    codestream,
                    (grid.0, step.0, offset.0),
                    (grid.1, step.1, offset.1),
                )
            })
            .collect(),
    };
    placed
        .into_iter()
        .map(|(codestream, across, down)| {
            let bytes = numbers
                .binary_search(&codestream)
                .ok()
                .and_then(|at| codestreams[at].first_chunk::<24>())
                .ok_or_else(disagreement)?;
            // SIZ gives the end of the image area on the reference grid, and
            // then its beginning (Part 1, A.5.1).
            let field = |at: usize| {
                u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
            };
            let origin = (field(16), field(20));
            let axis = |end: u32, start: u32, (grid, step, offset): (u16, u8, u8)| {
                let size = end.checked_sub(start).filter(|size| *size != 0);
                let size =
                    size.ok_or_else(|| invalid("a codestream of the layer has no image area"))?;
                if grid == 0 || step == 0 {
                    return Err(invalid(
                        "a Codestream Registration box has grid points at no distance from one \
                         another",
                    ));
                }
                Ok(Placement {
                    size,
                    grid: grid.into(),
                    step: step.into(),
                    offset: offset.into(),
                })
            };
            Ok(Member {
                codestream,
                origin,
                across: axis(field(8), origin.0, across)?,
                down: axis(field(12), origin.1, down)?,
            })
        })
        .collect()
}

/// A decoded component of a codestream.
struct Component {
    codestream: usize,
    info: ComponentInfo,
    samples: Vec<u8>,
}

/// The components to decode of a codestream.
struct Request<'b> {
    codestream: usize,
    bytes: &'b [u8],
    options: DecodeOptions,
    samples: u64,
}

/// Each component that `used` needs, once.
fn component_requests<'b>(
    file: &JpxFile<'_>,
    numbers: &[usize],
    codestreams: &'b [Cow<'_, [u8]>],
    used: &[&Channel<'_>],
    options: &DecodeOptions,
    maximum: u64,
) -> Result<Vec<Request<'b>>> {
    let mut requests = Vec::new();
    let mut total = 0_u64;
    for (&number, bytes) in numbers.iter().zip(codestreams) {
        let mut components = used
            .iter()
            .filter(|channel| channel.member.codestream == number)
            .map(|channel| channel.component)
            .collect::<Vec<_>>();
        components.sort_unstable();
        components.dedup();
        if components.is_empty() {
            continue;
        }
        let options = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(components.clone()),
            target_layout: ComponentLayout::Planar,
            ..options.clone()
        };
        let info = decode_component_info(bytes, &options)?;
        let mut samples = 0_u64;
        for (info, &component) in info.iter().zip(&components) {
            let stated = file.component_format(number, component);
            if stated.is_none_or(|stated| {
                (stated.bits_per_sample, stated.signed)
                    != (
                        info.sample_format.bits_per_sample,
                        info.sample_format.signed,
                    )
            }) {
                return Err(invalid(format!(
                    "component {component} of codestream {number} is not of the format that the \
                     file states"
                )));
            }
            samples = samples.saturating_add(u64::from(info.width) * u64::from(info.height));
        }
        total = total.saturating_add(samples);
        check_output_sample_limit(Some(total), maximum)?;
        refuse_component_registration(bytes)?;
        requests.push(Request {
            codestream: number,
            bytes,
            options,
            samples,
        });
    }
    Ok(requests)
}

fn decode_components(requests: Vec<Request<'_>>) -> Result<Vec<Component>> {
    let mut decoded = Vec::new();
    for request in requests {
        let image = decode(request.bytes, &request.options)?;
        let ImageData::Planes(planes) = image.data else {
            return Err(disagreement());
        };
        for (info, samples) in image.component_info.into_iter().zip(planes) {
            decoded.push(Component {
                codestream: request.codestream,
                info,
                samples,
            });
        }
    }
    Ok(decoded)
}

/// Refuse components that a CRG marker segment moves between grid points.
fn refuse_component_registration(bytes: &[u8]) -> Result<()> {
    if let Some(part2) = part2_decode::open(bytes)? {
        return general_presentation::refuse_registration(
            part2.0.header_bytes(),
            part2.0.codestream(),
        );
    }
    let parsed = codestream::parse(bytes).map_err(map_codestream_error)?;
    general_presentation::refuse_registration(bytes, &parsed)
}

/// Where the values of a channel are at each point of the layer.
struct Source<'a> {
    component: &'a Component,
    /// The component's column at each column of the layer.
    columns: Vec<u32>,
    down: (Placement, Axis),
    /// The palette column that the component selects from.
    table: Option<Vec<i64>>,
}

impl<'a> Source<'a> {
    fn new(
        file: &JpxFile<'_>,
        channel: &Channel<'_>,
        components: &'a [Component],
        width: u32,
    ) -> Result<Self> {
        let member = channel.member;
        let component = components
            .iter()
            .find(|one| {
                one.codestream == member.codestream
                    && one.info.source_component == Some(channel.component)
            })
            .ok_or_else(disagreement)?;
        let info = &component.info;
        let axis = |origin: u32, size: u32, separation: u8| {
            let end = origin.checked_add(size).ok_or_else(sample_size_overflow)?;
            Axis::new(origin, end, separation)
        };
        let across = axis(
            member.origin.0,
            member.across.size,
            info.horizontal_separation,
        )?;
        let down = axis(member.origin.1, member.down.size, info.vertical_separation)?;
        let (columns, rows) = (across.samples(), down.samples());
        if (columns, rows) != (info.width as usize, info.height as usize) {
            return Err(disagreement());
        }
        if columns == 0 || rows == 0 {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "a component of the layer has no samples in its image area",
            ));
        }
        let expected = columns
            .checked_mul(rows)
            .and_then(|samples| samples.checked_mul(info.sample_format.bytes_per_sample()));
        if expected != Some(component.samples.len()) {
            return Err(disagreement());
        }
        let mut held = Vec::new();
        held.try_reserve_exact(width as usize)
            .map_err(|_| sample_size_overflow())?;
        held.extend((0..width).map(|x| across.sample(member.across.shown(x)) as u32));
        Ok(Self {
            component,
            columns: held,
            down: (member.down, down),
            table: channel
                .column
                .map(|column| table(file.palette(member.codestream), column))
                .transpose()?,
        })
    }

    /// Fill `values` with those of row `y` from column `x` on.
    fn read(&self, x: usize, y: u32, values: &mut [i64]) -> Result<()> {
        let info = &self.component.info;
        let format = info.sample_format;
        let bytes = format.bytes_per_sample();
        let row = self.down.1.sample(self.down.0.shown(y)) * info.width as usize * bytes;
        let row = &self.component.samples[row..row + info.width as usize * bytes];
        for (value, &column) in values.iter_mut().zip(&self.columns[x..]) {
            let sample = &row[column as usize * bytes..][..bytes];
            *value = native_value(sample, format.signed);
        }
        if let Some(table) = &self.table {
            for value in values {
                *value = usize::try_from(*value)
                    .ok()
                    .and_then(|index| table.get(index).copied())
                    .ok_or_else(|| {
                        general_presentation::unsupported_presentation(
                            "palette index is outside the table; rendered sample is indeterminate \
                             (no clamping or substitution)",
                        )
                    })?;
            }
        }
        Ok(())
    }
}

/// How the channels of a layer make those of its image.
struct Rendering<'a> {
    conversion: Conversion<'a>,
    colours: Vec<Number>,
    opacity: Option<Opacity>,
    formats: Vec<SampleFormat>,
    color_model: ColorModel,
}

impl<'a> Rendering<'a> {
    fn new(colour: Colour<'a>, meaning: channels::Meaning) -> Result<Self> {
        let channels::Meaning { colours, opacity } = meaning;
        let grey = colour.is_grey();
        let premultiplied = matches!(
            opacity,
            Some(Opacity::Channel {
                premultiplied: true,
                ..
            })
        );
        let color_model = match (&colour, &opacity) {
            (Colour::Cmyk, None) => ColorModel::Cmyk,
            (Colour::Cmyk, Some(_)) => {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    "opacity with enumerated CMYK colour is not implemented",
                ));
            }
            (_, None) if grey => ColorModel::Grayscale,
            (_, None) => ColorModel::Rgb,
            (_, Some(_)) if premultiplied => ColorModel::RgbaPremultiplied,
            (_, Some(_)) => ColorModel::Rgba,
        };
        let (conversion, format) = colour.conversion(&colours)?;
        if premultiplied && !matches!(conversion, Conversion::Exact | Conversion::Scaled) {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "premultiplied opacity is not implemented with colour that is converted",
            ));
        }
        let count = match color_model {
            ColorModel::Grayscale => 1,
            ColorModel::Cmyk => 4,
            _ => 3,
        };
        let mut formats = Vec::new();
        for index in 0..count {
            formats.push(match format {
                Some(format) => format,
                // Grey is repeated.
                None => colours[index.min(colours.len() - 1)].exact()?,
            });
        }
        match &opacity {
            None => {}
            Some(Opacity::Channel { number, .. }) => formats.push(if number.is_exact() {
                number.exact()?
            } else {
                channel_format(number.precision(), false)?
            }),
            Some(Opacity::Key(_)) => formats.push(formats[0]),
        }
        Ok(Self {
            conversion,
            colours,
            opacity,
            formats,
            color_model,
        })
    }

    fn render(&self, sources: &[Source<'_>], width: u32, height: u32) -> Result<Vec<Vec<u8>>> {
        let mut planes = Vec::new();
        for format in &self.formats {
            let bytes = (width as usize)
                .checked_mul(height as usize)
                .and_then(|pixels| pixels.checked_mul(format.bytes_per_sample()))
                .ok_or_else(sample_size_overflow)?;
            let mut plane = Vec::new();
            plane
                .try_reserve_exact(bytes)
                .map_err(|_| sample_size_overflow())?;
            planes.push(plane);
        }
        let width = width as usize;
        let mut rows = alloc::vec![alloc::vec![0_i64; RUN.min(width)]; sources.len()];
        for y in 0..height {
            for x in (0..width).step_by(RUN) {
                let run = RUN.min(width - x);
                for (source, row) in sources.iter().zip(&mut rows) {
                    source.read(x, y, &mut row[..run])?;
                }
                self.render_run(&rows, run, &mut planes)?;
            }
        }
        Ok(planes)
    }

    fn render_run(&self, rows: &[Vec<i64>], run: usize, planes: &mut [Vec<u8>]) -> Result<()> {
        let count = self.formats.len() - usize::from(self.opacity.is_some());
        let (colours, opacity) = planes.split_at_mut(count);
        if matches!(self.conversion, Conversion::Exact) {
            for (index, (plane, format)) in colours.iter_mut().zip(&self.formats).enumerate() {
                let number = &self.colours[index.min(self.colours.len() - 1)];
                push_exact(plane, &rows[number.slot][..run], *format);
            }
        } else {
            let steps = restricted_icc::maximum(self.formats[0].bits_per_sample);
            let mut device = alloc::vec![0.0; self.colours.len()];
            for at in 0..run {
                for (value, number) in device.iter_mut().zip(&self.colours) {
                    *value = number.value(rows, at)?;
                }
                let colour = self
                    .conversion
                    .convert(&device, &self.colours, steps)
                    .ok_or_else(disagreement)?;
                for ((plane, format), value) in colours.iter_mut().zip(&self.formats).zip(colour) {
                    restricted_icc::push_rounded(plane, value, *format);
                }
            }
        }
        let ([plane], Some(format)) = (opacity, self.formats.last()) else {
            return Ok(());
        };
        match &self.opacity {
            None => {}
            Some(Opacity::Channel { number, .. }) if number.is_exact() => {
                push_exact(plane, &rows[number.slot][..run], *format);
            }
            Some(Opacity::Channel { number, .. }) => {
                let steps = restricted_icc::maximum(format.bits_per_sample);
                for at in 0..run {
                    let value = number.value(rows, at)? / number.maximum * steps;
                    restricted_icc::push_rounded(plane, value, *format);
                }
            }
            Some(Opacity::Key(key)) => {
                let steps = restricted_icc::maximum(format.bits_per_sample);
                let mut transparent = alloc::vec![true; run];
                for (slot, value) in key {
                    for (transparent, sample) in transparent.iter_mut().zip(&rows[*slot]) {
                        *transparent &= sample == value;
                    }
                }
                for transparent in transparent {
                    let value = if transparent { 0.0 } else { steps };
                    restricted_icc::push_rounded(plane, value, *format);
                }
            }
        }
        Ok(())
    }
}

fn push_exact(plane: &mut Vec<u8>, values: &[i64], format: SampleFormat) {
    let bytes = format.bytes_per_sample();
    for value in values {
        plane.extend_from_slice(&value.to_le_bytes()[..bytes]);
    }
}

fn image(
    planes: Vec<Vec<u8>>,
    rendering: &Rendering<'_>,
    width: u32,
    height: u32,
    options: &DecodeOptions,
) -> Result<Image> {
    let info = ImageInfo::new(
        width,
        height,
        rendering.formats.len() as u16,
        rendering.formats[0],
        rendering.color_model,
        options.target_layout,
    )?;
    let mut component_info = uniform_component_info(&info, false);
    for (descriptor, format) in component_info.iter_mut().zip(&rendering.formats) {
        descriptor.sample_format = *format;
    }
    let data = match options.target_layout {
        ComponentLayout::Planar => ImageData::Planes(planes),
        ComponentLayout::Interleaved => ImageData::Interleaved(interleave_planes_on_threads(
            &planes,
            width,
            height,
            info.sample_format,
            options.limits.decode_threads(),
        )?),
    };
    Ok(Image {
        info,
        component_info,
        data,
    })
}

fn invalid(message: impl Into<String>) -> J2kError {
    J2kError::InvalidInput {
        offset: None,
        message: message.into(),
    }
}

fn disagreement() -> J2kError {
    J2kError::InternalInvariant {
        message: "the decoded components of a compositing layer disagree with their description"
            .into(),
    }
}
