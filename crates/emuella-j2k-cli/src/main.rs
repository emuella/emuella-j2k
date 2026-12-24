use emuella_j2k_core::{
    ColorModel, ComponentDomain, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode,
    DecodeOptions, DecodeRoute, Image, ImageData, ImageViewMut, InputFormat, InspectOptions,
    J2kError, PartialDecodeOptions, PlaneMut, Region, ResolutionLevel, SampleEndian, SampleFormat,
    UnsupportedFeature, component_domains_differ, decode_general_presentation,
    decode_partial_component_info, decode_partial_general_part1, decode_partial_info,
    decode_partial_into, decode_partial_with_route, decode_with_route, inspect,
};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

mod arguments;
mod decode;
mod encode;
mod fetch;
mod info;
mod jpx;
mod json;
mod measure;
mod measure_jpx;
mod mj2;
mod output;
mod picture;
mod serve;
mod signals;
mod source;

const MAX_INPUT_BYTES: u64 = 512 * 1024 * 1024;
/// The largest file that `info`, `decode` and `encode` read.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_REFERENCE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_COMPARISON_SAMPLES: u64 = 100_000_000;
const MAX_TIFF_TRAILING_ZERO_PADDING: usize = 4;
const RENDERED_LIMIT_EXCEEDED: &str = "rendered samples exceed the comparison limit";
/// A typed refusal that the worker reports on standard output as well.
const RENDERED_REFUSED: &str = "the codec refused the rendered comparison";

fn usage() -> &'static str {
    "usage:\n  emuella-j2k info [--jpx|--mj2] [--json] INPUT\n  emuella-j2k decode [options] INPUT OUTPUT\n  emuella-j2k encode [options] INPUT... OUTPUT\n  emuella-j2k serve [options] PATH...\n  emuella-j2k fetch [options] URL [PICTURE]\n  emuella-j2k inspect INPUT\n  emuella-j2k compare-pgx INPUT REFERENCE --component N [--all-components] [--before-component-transform] [--caller-owned-output] [--general-only] [--max-threads N] (--full-component|--output-window) --resolution-reduction N --output-origin-x N --output-origin-y N --width N --height N --bits-per-sample N (--signed|--unsigned) --peak-error-limit N --mean-squared-error-limit N\n  emuella-j2k compare-rendered-tiff-rgb INPUT REFERENCE --width N --height N --components 3 --peak-error-limit N [--general-only] [--max-threads N]\n  emuella-j2k compare-component-pgm INPUT REFERENCE --component N --width N --height N --peak-error-limit N [--general-only] [--max-threads N]\n  emuella-j2k measure-pgx [--max-threads N] INPUT REFERENCE...\n  emuella-j2k measure-jpx [--max-threads N] INPUT (REFERENCE|-)..."
}

/// The full-image comparison of one reconstructed image component with an
/// 8-bit binary PGM reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ComponentPgmContract {
    component: u16,
    width: u32,
    height: u32,
    peak_error_limit: u64,
    /// Decode through the general Part 1 path alone, failing where it
    /// refuses the request, rather than trying the domain adapter's
    /// admissions first.
    general_only: bool,
    /// The most threads the decode may use, as
    /// [`DecodeLimits::max_threads`] takes them; `None` keeps the default
    /// limits.
    max_threads: Option<usize>,
}

/// The outcome of a rendered or component comparison: aggregates, or the
/// codec's typed refusal of the request.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ComparisonOutcome {
    Compared(RenderedErrorAggregates),
    Refused(UnsupportedFeature, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RenderedComparisonContract {
    width: u32,
    height: u32,
    components: u16,
    peak_error_limit: u64,
    /// Render through the general presentation alone, failing where it does
    /// not render the input, rather than trying the domain adapter's
    /// admissions first.
    general_only: bool,
    /// The most threads the decode may use, as
    /// [`DecodeLimits::max_threads`] takes them; `None` keeps the default
    /// limits.
    max_threads: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RenderedErrorAggregates {
    samples: u64,
    peak_error: u64,
    /// The decode route that produced the compared samples.
    route: DecodeRoute,
}

impl RenderedErrorAggregates {
    fn passes(self, contract: RenderedComparisonContract) -> bool {
        self.peak_error <= contract.peak_error_limit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TiffEndian {
    Little,
    Big,
}

#[derive(Debug, PartialEq, Eq)]
struct TiffRgbImage {
    width: u32,
    height: u32,
    samples: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ComparisonContract {
    component: u16,
    /// Decode every component and compare the one at `component`, rather
    /// than requesting that component alone.
    all_components: bool,
    /// Compare the codestream component before the inverse multiple
    /// component transformation (ISO/IEC 15444-4 B.2.3.1.2, Class 0) rather
    /// than the reconstructed image component. It selects
    /// [`ComponentDomain::Codestream`] for partial requests: an output window
    /// or a resolution reduction. A full-resolution whole-component
    /// comparison keeps the full decode, whose output is the image domain.
    before_component_transform: bool,
    /// Serve a partial comparison through `decode_partial_into` into
    /// caller-owned planes sized from the partial descriptions, and require
    /// them to equal `decode_partial`'s output byte for byte. A comparison
    /// that the full decoder serves is unaffected.
    caller_owned_output: bool,
    /// Decode through the general Part 1 path alone, with the comparison's
    /// components, component domain, resolution reduction and output
    /// window, and fail where it refuses the request rather than try the
    /// domain adapter. It excludes `caller_owned_output`.
    general_only: bool,
    /// The most threads the decode may use, as
    /// [`DecodeLimits::max_threads`] takes them; `None` keeps the default
    /// limits.
    max_threads: Option<usize>,
    output_window: bool,
    resolution_reduction: u8,
    output_origin_x: u32,
    output_origin_y: u32,
    width: u32,
    height: u32,
    bits_per_sample: u8,
    signed: bool,
    peak_error_limit: u64,
    mean_squared_error_limit: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ErrorAggregates {
    samples: u64,
    peak_error: u64,
    mean_squared_error: f64,
}

impl ErrorAggregates {
    fn passes(self, contract: ComparisonContract) -> bool {
        self.peak_error <= contract.peak_error_limit
            && self.mean_squared_error <= contract.mean_squared_error_limit
    }
}

#[derive(Debug, PartialEq)]
struct PgxImage {
    width: u32,
    height: u32,
    bits_per_sample: u8,
    signed: bool,
    samples: Vec<i64>,
}

fn parse_number<T>(value: &str, label: &str) -> Result<T, String>
where
    T: std::str::FromStr,
{
    value
        .parse::<T>()
        .map_err(|_| format!("{label} is not a valid number"))
}

/// A `--max-threads` value: a thread count of at least one.
fn parse_max_threads(value: &str) -> Result<usize, String> {
    match parse_number(value, "maximum threads")? {
        0 => Err("maximum threads must be at least one".to_owned()),
        threads => Ok(threads),
    }
}

/// The default decode limits, using at most `max_threads` threads where
/// given.
fn comparison_limits(max_threads: Option<usize>) -> DecodeLimits {
    max_threads.map_or_else(DecodeLimits::default, |threads| {
        DecodeLimits::default().with_max_threads(threads)
    })
}

fn take_flag_value(arguments: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    arguments
        .get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn parse_comparison_arguments(
    arguments: Vec<OsString>,
) -> Result<(PathBuf, PathBuf, ComparisonContract), String> {
    if arguments.len() < 2 {
        return Err(usage().to_owned());
    }
    let input = PathBuf::from(&arguments[0]);
    let reference = PathBuf::from(&arguments[1]);
    let arguments = arguments[2..]
        .iter()
        .map(|argument| {
            argument
                .clone()
                .into_string()
                .map_err(|_| "comparison options must be valid UTF-8".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut component = None;
    let mut all_components = false;
    let mut before_component_transform = false;
    let mut caller_owned_output = false;
    let mut general_only = false;
    let mut max_threads = None;
    let mut output_window = None;
    let mut resolution_reduction = None;
    let mut output_origin_x = None;
    let mut output_origin_y = None;
    let mut width = None;
    let mut height = None;
    let mut bits_per_sample = None;
    let mut signed = None;
    let mut peak_error_limit = None;
    let mut mean_squared_error_limit = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--component" if component.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--component")?;
                component = Some(parse_number(&value, "component")?);
            }
            "--all-components" if !all_components => all_components = true,
            "--before-component-transform" if !before_component_transform => {
                before_component_transform = true;
            }
            "--caller-owned-output" if !caller_owned_output => caller_owned_output = true,
            "--general-only" if !general_only => general_only = true,
            "--max-threads" if max_threads.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--max-threads")?;
                max_threads = Some(parse_max_threads(&value)?);
            }
            "--full-component" if output_window.is_none() => output_window = Some(false),
            "--output-window" if output_window.is_none() => output_window = Some(true),
            "--resolution-reduction" if resolution_reduction.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--resolution-reduction")?;
                resolution_reduction = Some(parse_number(&value, "resolution reduction")?);
            }
            "--output-origin-x" if output_origin_x.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--output-origin-x")?;
                output_origin_x = Some(parse_number(&value, "output origin x")?);
            }
            "--output-origin-y" if output_origin_y.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--output-origin-y")?;
                output_origin_y = Some(parse_number(&value, "output origin y")?);
            }
            "--width" if width.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--width")?;
                width = Some(parse_number(&value, "width")?);
            }
            "--height" if height.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--height")?;
                height = Some(parse_number(&value, "height")?);
            }
            "--bits-per-sample" if bits_per_sample.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--bits-per-sample")?;
                bits_per_sample = Some(parse_number(&value, "bits per sample")?);
            }
            "--signed" if signed.is_none() => signed = Some(true),
            "--unsigned" if signed.is_none() => signed = Some(false),
            "--peak-error-limit" if peak_error_limit.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--peak-error-limit")?;
                peak_error_limit = Some(parse_number(&value, "peak-error limit")?);
            }
            "--mean-squared-error-limit" if mean_squared_error_limit.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--mean-squared-error-limit")?;
                mean_squared_error_limit = Some(parse_number(&value, "mean-squared-error limit")?);
            }
            _ => return Err(usage().to_owned()),
        }
        index += 1;
    }
    let contract = ComparisonContract {
        component: component.ok_or_else(|| usage().to_owned())?,
        all_components,
        before_component_transform,
        caller_owned_output,
        general_only,
        max_threads,
        output_window: output_window.ok_or_else(|| usage().to_owned())?,
        resolution_reduction: resolution_reduction.ok_or_else(|| usage().to_owned())?,
        output_origin_x: output_origin_x.ok_or_else(|| usage().to_owned())?,
        output_origin_y: output_origin_y.ok_or_else(|| usage().to_owned())?,
        width: width.ok_or_else(|| usage().to_owned())?,
        height: height.ok_or_else(|| usage().to_owned())?,
        bits_per_sample: bits_per_sample.ok_or_else(|| usage().to_owned())?,
        signed: signed.ok_or_else(|| usage().to_owned())?,
        peak_error_limit: peak_error_limit.ok_or_else(|| usage().to_owned())?,
        mean_squared_error_limit: mean_squared_error_limit.ok_or_else(|| usage().to_owned())?,
    };
    validate_contract(contract)?;
    Ok((input, reference, contract))
}

fn parse_rendered_comparison_arguments(
    arguments: Vec<OsString>,
) -> Result<(PathBuf, PathBuf, RenderedComparisonContract), String> {
    if arguments.len() < 2 {
        return Err(usage().to_owned());
    }
    let input = PathBuf::from(&arguments[0]);
    let reference = PathBuf::from(&arguments[1]);
    let arguments = arguments[2..]
        .iter()
        .map(|argument| {
            argument
                .clone()
                .into_string()
                .map_err(|_| "rendered comparison options must be valid UTF-8".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut width = None;
    let mut height = None;
    let mut components = None;
    let mut peak_error_limit = None;
    let mut general_only = false;
    let mut max_threads = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--width" if width.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--width")?;
                width = Some(parse_number(&value, "width")?);
            }
            "--height" if height.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--height")?;
                height = Some(parse_number(&value, "height")?);
            }
            "--components" if components.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--components")?;
                components = Some(parse_number(&value, "components")?);
            }
            "--peak-error-limit" if peak_error_limit.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--peak-error-limit")?;
                peak_error_limit = Some(parse_number(&value, "peak-error limit")?);
            }
            "--general-only" if !general_only => general_only = true,
            "--max-threads" if max_threads.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--max-threads")?;
                max_threads = Some(parse_max_threads(&value)?);
            }
            _ => return Err(usage().to_owned()),
        }
        index += 1;
    }
    let contract = RenderedComparisonContract {
        width: width.ok_or_else(|| usage().to_owned())?,
        height: height.ok_or_else(|| usage().to_owned())?,
        components: components.ok_or_else(|| usage().to_owned())?,
        peak_error_limit: peak_error_limit.ok_or_else(|| usage().to_owned())?,
        general_only,
        max_threads,
    };
    validate_rendered_contract(contract)?;
    Ok((input, reference, contract))
}

fn parse_component_pgm_arguments(
    arguments: Vec<OsString>,
) -> Result<(PathBuf, PathBuf, ComponentPgmContract), String> {
    if arguments.len() < 2 {
        return Err(usage().to_owned());
    }
    let input = PathBuf::from(&arguments[0]);
    let reference = PathBuf::from(&arguments[1]);
    let arguments = arguments[2..]
        .iter()
        .map(|argument| {
            argument
                .clone()
                .into_string()
                .map_err(|_| "component comparison options must be valid UTF-8".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut component = None;
    let mut width = None;
    let mut height = None;
    let mut peak_error_limit = None;
    let mut general_only = false;
    let mut max_threads = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--component" if component.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--component")?;
                component = Some(parse_number(&value, "component")?);
            }
            "--width" if width.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--width")?;
                width = Some(parse_number(&value, "width")?);
            }
            "--height" if height.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--height")?;
                height = Some(parse_number(&value, "height")?);
            }
            "--peak-error-limit" if peak_error_limit.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--peak-error-limit")?;
                peak_error_limit = Some(parse_number(&value, "peak-error limit")?);
            }
            "--general-only" if !general_only => general_only = true,
            "--max-threads" if max_threads.is_none() => {
                let value = take_flag_value(&arguments, &mut index, "--max-threads")?;
                max_threads = Some(parse_max_threads(&value)?);
            }
            _ => return Err(usage().to_owned()),
        }
        index += 1;
    }
    let contract = ComponentPgmContract {
        component: component.ok_or_else(|| usage().to_owned())?,
        width: width.ok_or_else(|| usage().to_owned())?,
        height: height.ok_or_else(|| usage().to_owned())?,
        peak_error_limit: peak_error_limit.ok_or_else(|| usage().to_owned())?,
        general_only,
        max_threads,
    };
    validate_component_pgm_contract(contract)?;
    Ok((input, reference, contract))
}

fn validate_component_pgm_contract(contract: ComponentPgmContract) -> Result<(), String> {
    let samples = u64::from(contract.width)
        .checked_mul(u64::from(contract.height))
        .ok_or_else(|| "component comparison dimensions overflow".to_owned())?;
    if samples == 0 || samples > MAX_COMPARISON_SAMPLES {
        return Err(
            "component comparison sample count is zero or exceeds the worker bound".to_owned(),
        );
    }
    if contract.peak_error_limit > u64::from(u8::MAX) {
        return Err("component peak-error limit exceeds the 8-bit sample range".to_owned());
    }
    Ok(())
}

/// An 8-bit binary greyscale PGM (`P5` with a maximum value of 255): its
/// dimensions and samples. Header comments are skipped, and exactly one
/// whitespace byte separates the maximum value from the samples, which must
/// fill the file exactly.
fn parse_pgm_grey_u8(bytes: &[u8]) -> Result<(u32, u32, &[u8]), String> {
    if !bytes.starts_with(b"P5") {
        return Err("reference is not a binary PGM".to_owned());
    }
    let mut position = 2;
    let mut fields = [0_u64; 3];
    for field in &mut fields {
        let mut digits = 0;
        loop {
            match bytes.get(position) {
                Some(b'#') => {
                    while bytes.get(position).is_some_and(|byte| *byte != b'\n') {
                        position += 1;
                    }
                }
                Some(byte) if byte.is_ascii_whitespace() => position += 1,
                _ => break,
            }
        }
        while let Some(byte) = bytes.get(position).filter(|byte| byte.is_ascii_digit()) {
            *field = field
                .checked_mul(10)
                .and_then(|value| value.checked_add(u64::from(byte - b'0')))
                .filter(|value| *value <= u64::from(u32::MAX))
                .ok_or_else(|| "PGM header value is out of range".to_owned())?;
            position += 1;
            digits += 1;
        }
        if digits == 0 {
            return Err("PGM header is malformed".to_owned());
        }
    }
    if !bytes.get(position).is_some_and(u8::is_ascii_whitespace) {
        return Err("PGM header is malformed".to_owned());
    }
    position += 1;
    let [width, height, maximum] = fields;
    if maximum != 255 {
        return Err("PGM reference is not 8-bit".to_owned());
    }
    let samples = &bytes[position..];
    if width == 0 || height == 0 || width.checked_mul(height) != Some(samples.len() as u64) {
        return Err("PGM samples disagree with its dimensions".to_owned());
    }
    Ok((width as u32, height as u32, samples))
}

/// Decode every image component of a JP2 or JPH file, after any inverse
/// component transformation, and compare the selected one with an 8-bit
/// PGM reference. No colour interpretation applies.
fn compare_component_to_pgm(
    input: &[u8],
    pgm_bytes: &[u8],
    contract: ComponentPgmContract,
) -> Result<ComparisonOutcome, String> {
    validate_component_pgm_contract(contract)?;
    let metadata = inspect(input, &InspectOptions::default())
        .map_err(|error| format!("input inspection failed: {error}"))?;
    if !matches!(metadata.format, InputFormat::Jp2 | InputFormat::Jph) {
        return Err("component comparison input is not JP2 or JPH".to_owned());
    }
    let (width, height, reference) = parse_pgm_grey_u8(pgm_bytes)?;
    if width != contract.width || height != contract.height {
        return Err("PGM metadata disagrees with the comparison contract".to_owned());
    }
    // Forced onto the general path, the same request is a whole-image
    // partial request for every component in the image domain, decoded by
    // the general Part 1 path alone.
    let decoded = if contract.general_only {
        decode_partial_general_part1(
            input,
            &PartialDecodeOptions::default()
                .with_components(ComponentSelection::All)
                .with_component_domain(ComponentDomain::Image)
                .with_target_layout(ComponentLayout::Planar)
                .with_limits(comparison_limits(contract.max_threads)),
        )
        .map(|image| (image, DecodeRoute::GeneralPart1))
    } else {
        decode_with_route(
            input,
            &DecodeOptions::default()
                .with_allow_best_effort_backend_decode(false)
                .with_mode(DecodeMode::Components)
                .with_requested_components(ComponentSelection::All)
                .with_max_quality_layers(None)
                .with_target_layout(ComponentLayout::Planar)
                .with_limits(comparison_limits(contract.max_threads)),
        )
    };
    let (decoded, route) = match decoded {
        Ok(decoded) => decoded,
        Err(J2kError::Unsupported { feature, detail }) => {
            return Ok(ComparisonOutcome::Refused(feature, detail));
        }
        Err(error) => return Err(format!("component decode failed: {error}")),
    };
    let index = usize::from(contract.component);
    let component = decoded
        .component_info
        .get(index)
        .ok_or_else(|| "component comparison selects an absent component".to_owned())?;
    if component.width != contract.width
        || component.height != contract.height
        || component.sample_format != SampleFormat::U8
    {
        return Err("component decode metadata disagrees with the comparison contract".to_owned());
    }
    let samples = match &decoded.data {
        ImageData::Planes(planes) if planes.len() == decoded.component_info.len() => &planes[index],
        _ => return Err("component decode did not produce one plane per component".to_owned()),
    };
    if samples.len() != reference.len() {
        return Err("component and reference sample counts differ".to_owned());
    }
    let peak_error = samples
        .iter()
        .zip(reference)
        .map(|(actual, expected)| u64::from(actual.abs_diff(*expected)))
        .max()
        .ok_or_else(|| "component comparison has no samples".to_owned())?;
    Ok(ComparisonOutcome::Compared(RenderedErrorAggregates {
        samples: u64::try_from(samples.len())
            .map_err(|_| "component sample count overflow".to_owned())?,
        peak_error,
        route,
    }))
}

fn validate_rendered_contract(contract: RenderedComparisonContract) -> Result<(), String> {
    if contract.components != 3 {
        return Err("rendered comparison requires exactly three components".to_owned());
    }
    let samples = u64::from(contract.width)
        .checked_mul(u64::from(contract.height))
        .and_then(|pixels| pixels.checked_mul(u64::from(contract.components)))
        .ok_or_else(|| "rendered comparison dimensions overflow".to_owned())?;
    if samples == 0 || samples > MAX_COMPARISON_SAMPLES {
        return Err(
            "rendered comparison sample count is zero or exceeds the worker bound".to_owned(),
        );
    }
    if contract.peak_error_limit > u64::from(u8::MAX) {
        return Err("rendered peak-error limit exceeds the 8-bit sample range".to_owned());
    }
    Ok(())
}

fn validate_contract(contract: ComparisonContract) -> Result<(), String> {
    let samples = u64::from(contract.width)
        .checked_mul(u64::from(contract.height))
        .ok_or_else(|| "comparison dimensions overflow".to_owned())?;
    if samples == 0 || samples > MAX_COMPARISON_SAMPLES {
        return Err("comparison sample count is zero or exceeds the runner bound".to_owned());
    }
    if contract.resolution_reduction > 5 {
        return Err("comparison resolution reduction must be between zero and five".to_owned());
    }
    if contract.before_component_transform && contract.all_components {
        return Err("a codestream-domain comparison requests its component alone".to_owned());
    }
    if contract.general_only && contract.caller_owned_output {
        return Err(
            "a general-only comparison does not decode into caller-owned planes".to_owned(),
        );
    }
    if !contract.output_window && (contract.output_origin_x != 0 || contract.output_origin_y != 0) {
        return Err("full-component comparison cannot select an output origin".to_owned());
    }
    if contract.output_window {
        comparison_source_region(contract)?;
    }
    if !(1..=32).contains(&contract.bits_per_sample) {
        return Err("comparison precision must be in 1..=32".to_owned());
    }
    if !contract.mean_squared_error_limit.is_finite() || contract.mean_squared_error_limit < 0.0 {
        return Err("mean-squared-error limit must be finite and non-negative".to_owned());
    }
    Ok(())
}

fn comparison_source_region(contract: ComparisonContract) -> Result<Region, String> {
    let scale = 1_u32
        .checked_shl(u32::from(contract.resolution_reduction))
        .ok_or_else(|| "comparison resolution scale overflow".to_owned())?;
    Ok(Region {
        x: contract
            .output_origin_x
            .checked_mul(scale)
            .ok_or_else(|| "comparison output origin overflow".to_owned())?,
        y: contract
            .output_origin_y
            .checked_mul(scale)
            .ok_or_else(|| "comparison output origin overflow".to_owned())?,
        width: contract
            .width
            .checked_mul(scale)
            .ok_or_else(|| "comparison output dimensions overflow".to_owned())?,
        height: contract
            .height
            .checked_mul(scale)
            .ok_or_else(|| "comparison output dimensions overflow".to_owned())?,
    })
}

fn read_bounded(path: &Path, maximum: u64, label: &str) -> Result<Vec<u8>, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("failed to inspect {label} {}: {error}", path.display()))?;
    if !metadata.is_file() || metadata.len() > maximum {
        return Err(format!(
            "{label} is not a regular file within the runner size bound"
        ));
    }
    fs::read(path).map_err(|error| format!("failed to read {label} {}: {error}", path.display()))
}

/// Print to standard output, which may be closed or full.
fn print_text(text: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| format!("cannot write to standard output: {error}"))
}

/// Tell the user how a long command goes. That nobody listens is no reason to
/// stop.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "emuella-j2k: {text}");
}

/// Read an input of `info`, `decode` or `encode` into memory.
fn read_input(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |error: std::io::Error| format!("cannot read {}: {error}", path.display());
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(failed)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "{} is larger than {MAX_FILE_BYTES} bytes",
            path.display()
        ));
    }
    Ok(bytes)
}

fn read_bounded_scrubbed(path: &Path, maximum: u64, label: &str) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|_| format!("cannot open {label}"))?;
    let metadata = file
        .metadata()
        .map_err(|_| format!("cannot inspect {label}"))?;
    if !metadata.is_file() || metadata.len() > maximum {
        return Err(format!(
            "{label} is not a regular file within the worker size bound"
        ));
    }
    let capacity = usize::try_from(metadata.len())
        .map_err(|_| format!("{label} size exceeds the host range"))?;
    let mut bytes = Vec::with_capacity(capacity);
    file.take(maximum.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| format!("cannot read {label}"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > maximum {
        return Err(format!(
            "{label} exceeds the worker size bound while reading"
        ));
    }
    Ok(bytes)
}

/// What the text line of a PGX file says, and where its samples start.
#[derive(Debug, PartialEq, Eq)]
struct PgxHeader {
    width: u32,
    height: u32,
    bits_per_sample: u8,
    signed: bool,
    little_endian: bool,
    samples: usize,
}

impl PgxHeader {
    /// The least of 1, 2 and 4 bytes that hold a sample.
    fn bytes_per_sample(&self) -> usize {
        match self.bits_per_sample {
            1..=8 => 1,
            9..=16 => 2,
            17..=32 => 4,
            _ => unreachable!("PGX precision was validated"),
        }
    }
}

fn parse_pgx_header(bytes: &[u8]) -> Result<PgxHeader, String> {
    let newline = bytes
        .iter()
        .take(256)
        .position(|byte| *byte == b'\n')
        .ok_or_else(|| "PGX header is absent or exceeds 255 bytes".to_owned())?;
    let header = std::str::from_utf8(&bytes[..newline])
        .map_err(|_| "PGX header is not UTF-8 text".to_owned())?
        .trim_end_matches('\r');
    if header
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() && byte != b' ')
    {
        return Err("PGX header fields must use spaces".to_owned());
    }
    let fields = header.split(' ').collect::<Vec<_>>();
    if !(5..=6).contains(&fields.len()) || fields[0] != "PG" {
        return Err("PGX header has an unsupported field structure".to_owned());
    }
    let little_endian = match fields[1] {
        "ML" => false,
        "LM" => true,
        _ => return Err("PGX byte order must be ML or LM".to_owned()),
    };
    let (depth_field, width_field, height_field) = match fields.as_slice() {
        [_, _, depth, width, height] => (*depth, *width, *height),
        [_, _, "", depth, width, height]
            if depth.as_bytes().first().is_some_and(u8::is_ascii_digit) =>
        {
            (*depth, *width, *height)
        }
        [_, _, sign @ ("+" | "-"), depth, width, height] => {
            let signed_depth = format!("{sign}{depth}");
            return parse_pgx_fields(newline + 1, little_endian, &signed_depth, width, height);
        }
        _ => return Err("PGX header has an unsupported sign and precision form".to_owned()),
    };
    parse_pgx_fields(
        newline + 1,
        little_endian,
        depth_field,
        width_field,
        height_field,
    )
}

fn parse_pgx_fields(
    samples: usize,
    little_endian: bool,
    depth_field: &str,
    width_field: &str,
    height_field: &str,
) -> Result<PgxHeader, String> {
    let (signed, depth_digits) = match depth_field.as_bytes().first() {
        Some(b'-') => (true, &depth_field[1..]),
        Some(b'+') => (false, &depth_field[1..]),
        Some(byte) if byte.is_ascii_digit() => (false, depth_field),
        _ => return Err("PGX precision has an unsupported sign form".to_owned()),
    };
    if depth_digits.is_empty() || !depth_digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("PGX precision must contain decimal digits".to_owned());
    }
    let bits_per_sample = parse_number::<u8>(depth_digits, "PGX bits per sample")?;
    let width = parse_number::<u32>(width_field, "PGX width")?;
    let height = parse_number::<u32>(height_field, "PGX height")?;
    if !(1..=32).contains(&bits_per_sample) || width == 0 || height == 0 {
        return Err("PGX dimensions or precision are outside the supported bounds".to_owned());
    }
    Ok(PgxHeader {
        width,
        height,
        bits_per_sample,
        signed,
        little_endian,
        samples,
    })
}

fn parse_pgx(bytes: &[u8]) -> Result<PgxImage, String> {
    let header = parse_pgx_header(bytes)?;
    let PgxHeader {
        width,
        height,
        bits_per_sample,
        signed,
        little_endian,
        ..
    } = header;
    let sample_count = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or_else(|| "PGX sample count overflow".to_owned())?;
    if sample_count > MAX_COMPARISON_SAMPLES {
        return Err("PGX sample count exceeds the runner bound".to_owned());
    }
    let bytes_per_sample = header.bytes_per_sample();
    let payload_length = usize::try_from(sample_count)
        .ok()
        .and_then(|count| count.checked_mul(bytes_per_sample))
        .ok_or_else(|| "PGX payload length overflow".to_owned())?;
    let payload = &bytes[header.samples..];
    if payload.len() != payload_length {
        return Err("PGX payload length disagrees with its header".to_owned());
    }
    let samples = payload
        .chunks_exact(bytes_per_sample)
        .map(|sample| logical_sample(sample, bits_per_sample, signed, little_endian))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(PgxImage {
        width,
        height,
        bits_per_sample,
        signed,
        samples,
    })
}

fn logical_sample(
    bytes: &[u8],
    bits_per_sample: u8,
    signed: bool,
    little_endian: bool,
) -> Result<i64, String> {
    if bytes.is_empty() || bytes.len() > 4 || !(1..=32).contains(&bits_per_sample) {
        return Err("sample storage is outside the supported bounds".to_owned());
    }
    let mut raw = 0_u64;
    if little_endian {
        for (shift, byte) in bytes.iter().enumerate() {
            raw |= u64::from(*byte) << (shift * 8);
        }
    } else {
        for byte in bytes {
            raw = (raw << 8) | u64::from(*byte);
        }
    }
    let storage_bits = u8::try_from(bytes.len() * 8).expect("at most four sample bytes");
    if bits_per_sample < storage_bits {
        let extension_bits = storage_bits - bits_per_sample;
        let actual_extension = raw >> bits_per_sample;
        let sign_bit_set = raw & (1_u64 << (bits_per_sample - 1)) != 0;
        let expected_extension = if signed && sign_bit_set {
            (1_u64 << extension_bits) - 1
        } else {
            0
        };
        if actual_extension != expected_extension {
            return Err("sample storage does not extend its logical precision".to_owned());
        }
    }
    let mask = (1_u64 << bits_per_sample) - 1;
    raw &= mask;
    if signed && raw & (1_u64 << (bits_per_sample - 1)) != 0 {
        Ok(i64::try_from(raw).expect("32-bit sample fits i64") - (1_i64 << bits_per_sample))
    } else {
        i64::try_from(raw).map_err(|_| "sample value exceeds i64".to_owned())
    }
}

fn tiff_u16(bytes: &[u8], offset: usize, endian: TiffEndian) -> Result<u16, String> {
    let value = bytes
        .get(
            offset
                ..offset
                    .checked_add(2)
                    .ok_or_else(|| "TIFF offset overflow".to_owned())?,
        )
        .ok_or_else(|| "TIFF field is truncated".to_owned())?;
    Ok(match endian {
        TiffEndian::Little => u16::from_le_bytes([value[0], value[1]]),
        TiffEndian::Big => u16::from_be_bytes([value[0], value[1]]),
    })
}

fn tiff_u32(bytes: &[u8], offset: usize, endian: TiffEndian) -> Result<u32, String> {
    let value = bytes
        .get(
            offset
                ..offset
                    .checked_add(4)
                    .ok_or_else(|| "TIFF offset overflow".to_owned())?,
        )
        .ok_or_else(|| "TIFF field is truncated".to_owned())?;
    Ok(match endian {
        TiffEndian::Little => u32::from_le_bytes([value[0], value[1], value[2], value[3]]),
        TiffEndian::Big => u32::from_be_bytes([value[0], value[1], value[2], value[3]]),
    })
}

fn register_tiff_range(
    ranges: &mut Vec<(usize, usize)>,
    start: usize,
    length: usize,
    file_length: usize,
) -> Result<(), String> {
    if length == 0 {
        return Err("TIFF contains an empty referenced range".to_owned());
    }
    let end = start
        .checked_add(length)
        .ok_or_else(|| "TIFF referenced range overflows".to_owned())?;
    if end > file_length {
        return Err("TIFF referenced range is truncated".to_owned());
    }
    if ranges
        .iter()
        .any(|(other_start, other_end)| start < *other_end && *other_start < end)
    {
        return Err("TIFF referenced ranges overlap".to_owned());
    }
    ranges.push((start, end));
    Ok(())
}

fn tiff_type_size(field_type: u16) -> Result<usize, String> {
    match field_type {
        1 | 7 => Ok(1),
        3 => Ok(2),
        4 => Ok(4),
        5 => Ok(8),
        _ => Err("TIFF field uses an unsupported type".to_owned()),
    }
}

fn tiff_entry_data<'a>(
    bytes: &'a [u8],
    endian: TiffEndian,
    field_type: u16,
    count: u32,
    value_field_offset: usize,
    ranges: &mut Vec<(usize, usize)>,
) -> Result<&'a [u8], String> {
    if count == 0 {
        return Err("TIFF field has an empty value count".to_owned());
    }
    let length = usize::try_from(count)
        .ok()
        .and_then(|value_count| value_count.checked_mul(tiff_type_size(field_type).ok()?))
        .ok_or_else(|| "TIFF field length overflows".to_owned())?;
    let start = if length <= 4 {
        value_field_offset
    } else {
        usize::try_from(tiff_u32(bytes, value_field_offset, endian)?)
            .map_err(|_| "TIFF value offset exceeds the host range".to_owned())?
    };
    if length > 4 {
        register_tiff_range(ranges, start, length, bytes.len())?;
    }
    let end = start
        .checked_add(length)
        .ok_or_else(|| "TIFF field range overflows".to_owned())?;
    bytes
        .get(start..end)
        .ok_or_else(|| "TIFF field value is truncated".to_owned())
}

fn tiff_unsigned_values(
    bytes: &[u8],
    endian: TiffEndian,
    field_type: u16,
    count: u32,
    value_field_offset: usize,
    ranges: &mut Vec<(usize, usize)>,
) -> Result<Vec<u32>, String> {
    if !matches!(field_type, 3 | 4) {
        return Err("TIFF integer field has an unsupported type".to_owned());
    }
    let data = tiff_entry_data(bytes, endian, field_type, count, value_field_offset, ranges)?;
    let width = tiff_type_size(field_type)?;
    (0..usize::try_from(count).map_err(|_| "TIFF value count is too large".to_owned())?)
        .map(|index| {
            let offset = index
                .checked_mul(width)
                .ok_or_else(|| "TIFF value offset overflows".to_owned())?;
            if field_type == 3 {
                tiff_u16(data, offset, endian).map(u32::from)
            } else {
                tiff_u32(data, offset, endian)
            }
        })
        .collect()
}

fn tiff_scalar(
    bytes: &[u8],
    endian: TiffEndian,
    field_type: u16,
    count: u32,
    value_field_offset: usize,
    ranges: &mut Vec<(usize, usize)>,
) -> Result<u32, String> {
    if count != 1 {
        return Err("TIFF scalar field has a conflicting value count".to_owned());
    }
    tiff_unsigned_values(bytes, endian, field_type, count, value_field_offset, ranges)?
        .into_iter()
        .next()
        .ok_or_else(|| "TIFF scalar field has no value".to_owned())
}

fn validate_tiff_rational(
    bytes: &[u8],
    endian: TiffEndian,
    field_type: u16,
    count: u32,
    value_field_offset: usize,
    ranges: &mut Vec<(usize, usize)>,
) -> Result<(), String> {
    if field_type != 5 || count != 1 {
        return Err("TIFF resolution field has an unsupported shape".to_owned());
    }
    let data = tiff_entry_data(bytes, endian, field_type, count, value_field_offset, ranges)?;
    if tiff_u32(data, 4, endian)? == 0 {
        return Err("TIFF resolution denominator is zero".to_owned());
    }
    Ok(())
}

fn validate_tiff_inert_bytes(
    bytes: &[u8],
    endian: TiffEndian,
    field_type: u16,
    expected_type: u16,
    count: u32,
    value_field_offset: usize,
    ranges: &mut Vec<(usize, usize)>,
) -> Result<(), String> {
    if field_type != expected_type {
        return Err("TIFF inert metadata field has an unsupported type".to_owned());
    }
    tiff_entry_data(bytes, endian, field_type, count, value_field_offset, ranges)?;
    Ok(())
}

struct TiffLzwBitReader<'a> {
    bytes: &'a [u8],
    bit_offset: usize,
}

impl<'a> TiffLzwBitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            bit_offset: 0,
        }
    }

    fn read(&mut self, width: u8) -> Result<u16, String> {
        let end = self
            .bit_offset
            .checked_add(usize::from(width))
            .ok_or_else(|| "TIFF LZW bit offset overflows".to_owned())?;
        let available = self
            .bytes
            .len()
            .checked_mul(8)
            .ok_or_else(|| "TIFF LZW input length overflows".to_owned())?;
        if end > available {
            return Err("TIFF LZW code is truncated".to_owned());
        }
        let mut value = 0_u16;
        for bit in self.bit_offset..end {
            value = (value << 1) | u16::from((self.bytes[bit / 8] >> (7 - bit % 8)) & 1);
        }
        self.bit_offset = end;
        Ok(value)
    }

    fn require_zero_padding(self) -> Result<(), String> {
        let available = self
            .bytes
            .len()
            .checked_mul(8)
            .ok_or_else(|| "TIFF LZW input length overflows".to_owned())?;
        let remaining = available
            .checked_sub(self.bit_offset)
            .ok_or_else(|| "TIFF LZW bit accounting underflows".to_owned())?;
        if remaining >= 8 {
            return Err("TIFF LZW stream has trailing bytes".to_owned());
        }
        for bit in self.bit_offset..available {
            if (self.bytes[bit / 8] >> (7 - bit % 8)) & 1 != 0 {
                return Err("TIFF LZW stream has non-zero padding".to_owned());
            }
        }
        Ok(())
    }
}

fn expand_tiff_lzw_code(
    code: u16,
    next_code: u16,
    prefixes: &[u16; 4096],
    suffixes: &[u8; 4096],
    lengths: &[usize; 4096],
    scratch: &mut Vec<u8>,
    output_bound: usize,
) -> Result<u8, String> {
    if code >= next_code || code == 256 || code == 257 {
        return Err("TIFF LZW code is outside the current dictionary".to_owned());
    }
    let expected_length = if code < 256 {
        1
    } else {
        lengths[usize::from(code)]
    };
    if expected_length == 0 || expected_length > output_bound {
        return Err("TIFF LZW expansion exceeds its output bound".to_owned());
    }
    scratch.clear();
    scratch.reserve(expected_length);
    let mut current = code;
    let mut steps = 0_usize;
    while current >= 258 {
        if current >= next_code || steps >= 4096 {
            return Err("TIFF LZW dictionary chain is invalid".to_owned());
        }
        scratch.push(suffixes[usize::from(current)]);
        current = prefixes[usize::from(current)];
        steps += 1;
    }
    if current >= 256 {
        return Err("TIFF LZW dictionary chain reaches a control code".to_owned());
    }
    let first = u8::try_from(current).expect("literal LZW code fits u8");
    scratch.push(first);
    if scratch.len() != expected_length {
        return Err("TIFF LZW dictionary length is inconsistent".to_owned());
    }
    scratch.reverse();
    Ok(first)
}

fn decode_tiff_lzw(bytes: &[u8], expected_output: usize) -> Result<Vec<u8>, String> {
    if bytes.is_empty() || expected_output == 0 {
        return Err("TIFF LZW input or output bound is empty".to_owned());
    }
    let mut reader = TiffLzwBitReader::new(bytes);
    let mut prefixes = [0_u16; 4096];
    let mut suffixes = [0_u8; 4096];
    let mut lengths = [0_usize; 4096];
    let mut scratch = Vec::new();
    let mut output = Vec::with_capacity(expected_output);
    let mut next_code = 258_u16;
    let mut code_width = 9_u8;
    let mut previous = None;
    let mut require_literal_after_clear = true;
    if reader.read(code_width)? != 256 {
        return Err("TIFF LZW strip does not begin with a clear code".to_owned());
    }
    loop {
        let code = reader.read(code_width)?;
        match code {
            256 => {
                if require_literal_after_clear {
                    return Err("TIFF LZW strip repeats a clear code".to_owned());
                }
                next_code = 258;
                code_width = 9;
                previous = None;
                require_literal_after_clear = true;
            }
            257 => {
                if output.len() != expected_output {
                    return Err("TIFF LZW output length disagrees with its strip".to_owned());
                }
                reader.require_zero_padding()?;
                return Ok(output);
            }
            _ => {
                let remaining = expected_output
                    .checked_sub(output.len())
                    .ok_or_else(|| "TIFF LZW output length exceeds its bound".to_owned())?;
                let first = if code == next_code {
                    let previous_code = previous.ok_or_else(|| {
                        "TIFF LZW special code has no previous dictionary entry".to_owned()
                    })?;
                    let first = expand_tiff_lzw_code(
                        previous_code,
                        next_code,
                        &prefixes,
                        &suffixes,
                        &lengths,
                        &mut scratch,
                        remaining,
                    )?;
                    let expanded = scratch
                        .len()
                        .checked_add(1)
                        .ok_or_else(|| "TIFF LZW expansion length overflows".to_owned())?;
                    if expanded > remaining {
                        return Err("TIFF LZW expansion exceeds its output bound".to_owned());
                    }
                    output.extend_from_slice(&scratch);
                    output.push(first);
                    first
                } else {
                    let first = expand_tiff_lzw_code(
                        code,
                        next_code,
                        &prefixes,
                        &suffixes,
                        &lengths,
                        &mut scratch,
                        remaining,
                    )?;
                    if scratch.len() > remaining {
                        return Err("TIFF LZW expansion exceeds its output bound".to_owned());
                    }
                    output.extend_from_slice(&scratch);
                    first
                };
                if let Some(previous_code) = previous
                    && next_code < 4096
                {
                    let previous_length = if previous_code < 256 {
                        1
                    } else {
                        lengths[usize::from(previous_code)]
                    };
                    let new_length = previous_length
                        .checked_add(1)
                        .ok_or_else(|| "TIFF LZW dictionary length overflows".to_owned())?;
                    if new_length > expected_output {
                        return Err("TIFF LZW dictionary entry exceeds its output bound".to_owned());
                    }
                    prefixes[usize::from(next_code)] = previous_code;
                    suffixes[usize::from(next_code)] = first;
                    lengths[usize::from(next_code)] = new_length;
                    next_code += 1;
                    if code_width < 12 && next_code == (1_u16 << code_width) - 1 {
                        code_width += 1;
                    }
                }
                previous = Some(code);
                require_literal_after_clear = false;
            }
        }
    }
}

fn reverse_tiff_horizontal_predictor(samples: &mut [u8], row_bytes: usize) -> Result<(), String> {
    if row_bytes == 0 || !row_bytes.is_multiple_of(3) || !samples.len().is_multiple_of(row_bytes) {
        return Err("TIFF horizontal predictor geometry is inconsistent".to_owned());
    }
    for row in samples.chunks_exact_mut(row_bytes) {
        for index in 3..row.len() {
            row[index] = row[index].wrapping_add(row[index - 3]);
        }
    }
    Ok(())
}

fn parse_tiff_rgb_u8_contiguous(bytes: &[u8]) -> Result<TiffRgbImage, String> {
    if bytes.len() < 8 {
        return Err("TIFF header is truncated".to_owned());
    }
    let endian = match &bytes[..2] {
        b"II" => TiffEndian::Little,
        b"MM" => TiffEndian::Big,
        _ => return Err("TIFF byte-order marker is invalid".to_owned()),
    };
    if tiff_u16(bytes, 2, endian)? != 42 {
        return Err("TIFF classic-file marker is invalid".to_owned());
    }
    let ifd_offset = usize::try_from(tiff_u32(bytes, 4, endian)?)
        .map_err(|_| "TIFF IFD offset exceeds the host range".to_owned())?;
    let entry_count = usize::from(tiff_u16(bytes, ifd_offset, endian)?);
    if entry_count == 0 || entry_count > 64 {
        return Err("TIFF IFD entry count is outside the worker bound".to_owned());
    }
    let table_length = entry_count
        .checked_mul(12)
        .and_then(|entries| entries.checked_add(6))
        .ok_or_else(|| "TIFF IFD length overflows".to_owned())?;
    let mut ranges = Vec::new();
    register_tiff_range(&mut ranges, 0, 8, bytes.len())?;
    register_tiff_range(&mut ranges, ifd_offset, table_length, bytes.len())?;
    let next_ifd_offset = ifd_offset
        .checked_add(2)
        .and_then(|start| start.checked_add(entry_count.checked_mul(12)?))
        .ok_or_else(|| "TIFF next-IFD offset overflows".to_owned())?;
    if tiff_u32(bytes, next_ifd_offset, endian)? != 0 {
        return Err("TIFF contains an unsupported additional IFD".to_owned());
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut width = None;
    let mut height = None;
    let mut bits_per_sample = None;
    let mut compression = None;
    let mut photometric = None;
    let mut strip_offsets = None;
    let mut samples_per_pixel = None;
    let mut rows_per_strip = None;
    let mut strip_byte_counts = None;
    let mut planar_configuration = None;
    let mut predictor = None;
    for index in 0..entry_count {
        let entry = ifd_offset
            .checked_add(2)
            .and_then(|start| start.checked_add(index.checked_mul(12)?))
            .ok_or_else(|| "TIFF entry offset overflows".to_owned())?;
        let tag = tiff_u16(bytes, entry, endian)?;
        let field_type = tiff_u16(bytes, entry + 2, endian)?;
        let count = tiff_u32(bytes, entry + 4, endian)?;
        let value_field_offset = entry + 8;
        if !seen.insert(tag) {
            return Err("TIFF IFD repeats a tag".to_owned());
        }
        match tag {
            254 => {
                if tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )? != 0
                {
                    return Err("TIFF subfile type is unsupported".to_owned());
                }
            }
            256 => {
                width = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            257 => {
                height = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            258 => {
                if field_type != 3 || count != 3 {
                    return Err("TIFF BitsPerSample has an unsupported shape".to_owned());
                }
                bits_per_sample = Some(tiff_unsigned_values(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            259 => {
                compression = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            262 => {
                photometric = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            266 => {
                if tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )? != 1
                {
                    return Err("TIFF fill order is unsupported".to_owned());
                }
            }
            273 => {
                strip_offsets = Some(tiff_unsigned_values(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            274 => {
                if tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )? != 1
                {
                    return Err("TIFF orientation is unsupported".to_owned());
                }
            }
            277 => {
                samples_per_pixel = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            278 => {
                rows_per_strip = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            279 => {
                strip_byte_counts = Some(tiff_unsigned_values(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            282 | 283 => validate_tiff_rational(
                bytes,
                endian,
                field_type,
                count,
                value_field_offset,
                &mut ranges,
            )?,
            284 => {
                planar_configuration = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            296 => {
                let unit = tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?;
                if !(1..=3).contains(&unit) {
                    return Err("TIFF resolution unit is unsupported".to_owned());
                }
            }
            317 => {
                predictor = Some(tiff_scalar(
                    bytes,
                    endian,
                    field_type,
                    count,
                    value_field_offset,
                    &mut ranges,
                )?);
            }
            320 => return Err("TIFF palette colour is unsupported".to_owned()),
            338 => return Err("TIFF extra samples are unsupported".to_owned()),
            34377 => validate_tiff_inert_bytes(
                bytes,
                endian,
                field_type,
                1,
                count,
                value_field_offset,
                &mut ranges,
            )?,
            37724 => validate_tiff_inert_bytes(
                bytes,
                endian,
                field_type,
                7,
                count,
                value_field_offset,
                &mut ranges,
            )?,
            _ => return Err("TIFF IFD contains an unsupported tag".to_owned()),
        }
    }

    let width = width.ok_or_else(|| "TIFF lacks ImageWidth".to_owned())?;
    let height = height.ok_or_else(|| "TIFF lacks ImageLength".to_owned())?;
    if width == 0 || height == 0 {
        return Err("TIFF dimensions must be positive".to_owned());
    }
    if bits_per_sample.as_deref() != Some(&[8, 8, 8]) {
        return Err("TIFF requires three unsigned 8-bit samples".to_owned());
    }
    let compression = compression.ok_or_else(|| "TIFF lacks Compression".to_owned())?;
    match (compression, predictor) {
        (1, None | Some(1)) | (5, Some(2)) => {}
        (5, _) => {
            return Err("TIFF LZW compression requires horizontal Predictor 2".to_owned());
        }
        (1, Some(_)) => {
            return Err("TIFF uncompressed data has an unsupported predictor".to_owned());
        }
        _ => return Err("TIFF compression is unsupported".to_owned()),
    }
    if photometric != Some(2) {
        return Err("TIFF photometric interpretation is not RGB".to_owned());
    }
    if samples_per_pixel != Some(3) {
        return Err("TIFF SamplesPerPixel must be three".to_owned());
    }
    if planar_configuration != Some(1) {
        return Err("TIFF requires contiguous sample layout".to_owned());
    }
    let rows_per_strip = rows_per_strip
        .filter(|rows| *rows != 0)
        .ok_or_else(|| "TIFF RowsPerStrip is absent or zero".to_owned())?;
    let strip_offsets = strip_offsets.ok_or_else(|| "TIFF lacks StripOffsets".to_owned())?;
    let strip_byte_counts =
        strip_byte_counts.ok_or_else(|| "TIFF lacks StripByteCounts".to_owned())?;
    let expected_strips = height.div_ceil(rows_per_strip);
    let expected_strips = usize::try_from(expected_strips)
        .map_err(|_| "TIFF strip count exceeds the host range".to_owned())?;
    if strip_offsets.len() != expected_strips || strip_byte_counts.len() != expected_strips {
        return Err("TIFF strip count disagrees with RowsPerStrip".to_owned());
    }
    let row_bytes = u64::from(width)
        .checked_mul(3)
        .ok_or_else(|| "TIFF row length overflows".to_owned())?;
    let sample_count = row_bytes
        .checked_mul(u64::from(height))
        .ok_or_else(|| "TIFF sample count overflows".to_owned())?;
    if sample_count == 0 || sample_count > MAX_COMPARISON_SAMPLES {
        return Err("TIFF sample count exceeds the worker bound".to_owned());
    }
    let mut samples = Vec::with_capacity(
        usize::try_from(sample_count)
            .map_err(|_| "TIFF sample count exceeds the host range".to_owned())?,
    );
    for (index, (&offset, &byte_count)) in strip_offsets.iter().zip(&strip_byte_counts).enumerate()
    {
        let first_row = u32::try_from(index)
            .ok()
            .and_then(|strip| strip.checked_mul(rows_per_strip))
            .ok_or_else(|| "TIFF strip row offset overflows".to_owned())?;
        let rows = rows_per_strip.min(height - first_row);
        let expected_bytes = row_bytes
            .checked_mul(u64::from(rows))
            .ok_or_else(|| "TIFF strip byte count overflows".to_owned())?;
        let start = usize::try_from(offset)
            .map_err(|_| "TIFF strip offset exceeds the host range".to_owned())?;
        let length = usize::try_from(byte_count)
            .map_err(|_| "TIFF strip length exceeds the host range".to_owned())?;
        register_tiff_range(&mut ranges, start, length, bytes.len())?;
        let expected_bytes = usize::try_from(expected_bytes)
            .map_err(|_| "TIFF strip output length exceeds the host range".to_owned())?;
        if compression == 1 {
            if length != expected_bytes {
                return Err("TIFF strip contains missing or trailing sample bytes".to_owned());
            }
            samples.extend_from_slice(&bytes[start..start + length]);
        } else {
            let mut strip = decode_tiff_lzw(&bytes[start..start + length], expected_bytes)?;
            reverse_tiff_horizontal_predictor(
                &mut strip,
                usize::try_from(row_bytes)
                    .map_err(|_| "TIFF row length exceeds the host range".to_owned())?,
            )?;
            samples.extend_from_slice(&strip);
        }
    }
    let referenced_end = ranges
        .iter()
        .map(|(_, end)| *end)
        .max()
        .ok_or_else(|| "TIFF contains no referenced ranges".to_owned())?;
    let trailing = bytes
        .get(referenced_end..)
        .ok_or_else(|| "TIFF referenced range exceeds the file".to_owned())?;
    if trailing.len() > MAX_TIFF_TRAILING_ZERO_PADDING || trailing.iter().any(|&value| value != 0) {
        return Err("TIFF contains unsupported unreferenced trailing data".to_owned());
    }
    if samples.len()
        != usize::try_from(sample_count)
            .map_err(|_| "TIFF sample count exceeds the host range".to_owned())?
    {
        return Err("TIFF logical sample length is inconsistent".to_owned());
    }
    Ok(TiffRgbImage {
        width,
        height,
        samples,
    })
}

fn decoded_logical_samples(samples: &[u8], format: SampleFormat) -> Result<Vec<i64>, String> {
    let bytes_per_sample = usize::from(format.bits_per_sample).div_ceil(8);
    if !samples.len().is_multiple_of(bytes_per_sample) {
        return Err("decoded plane length is not sample-aligned".to_owned());
    }
    let little_endian = match format.byte_order {
        None => false,
        Some(SampleEndian::Little) => true,
        Some(SampleEndian::Big) => false,
    };
    samples
        .chunks_exact(bytes_per_sample)
        .map(|sample| logical_sample(sample, format.bits_per_sample, format.signed, little_endian))
        .collect()
}

/// Apply the arithmetic bit-depth scaling required by ISO/IEC 15444-4:2024,
/// B.2.3.1.5 after decode and clipping, without changing codec output.
fn scale_decoded_samples_to_reference_precision(
    samples: Vec<i64>,
    decoded_bits_per_sample: u8,
    reference_bits_per_sample: u8,
) -> Result<Vec<i64>, String> {
    let shift = decoded_bits_per_sample
        .checked_sub(reference_bits_per_sample)
        .ok_or_else(|| "decoded precision is lower than the comparison reference".to_owned())?;
    if shift == 0 {
        return Ok(samples);
    }
    Ok(samples.into_iter().map(|sample| sample >> shift).collect())
}

fn compare_samples(decoded: &[i64], reference: &[i64]) -> Result<ErrorAggregates, String> {
    if decoded.len() != reference.len() || decoded.is_empty() {
        return Err("decoded and reference sample counts differ or are empty".to_owned());
    }
    let mut peak_error = 0_u64;
    let mut squared_error_sum = 0_u128;
    for (actual, expected) in decoded.iter().zip(reference) {
        let difference = actual.abs_diff(*expected);
        peak_error = peak_error.max(difference);
        squared_error_sum = squared_error_sum
            .checked_add(u128::from(difference) * u128::from(difference))
            .ok_or_else(|| "squared-error aggregate overflow".to_owned())?;
    }
    let samples = u64::try_from(decoded.len()).map_err(|_| "sample count overflow".to_owned())?;
    Ok(ErrorAggregates {
        samples,
        peak_error,
        mean_squared_error: squared_error_sum as f64 / samples as f64,
    })
}

/// Decode `options` into caller-owned planes with `decode_partial_into`, each
/// plane sized from `decode_partial_component_info`, and return them in
/// place of `owned`'s planes. The descriptions must equal `owned`'s, and the
/// caller-owned planes must equal its planes byte for byte; `owned` is the
/// `decode_partial` output of the same request, so every plane is allocated
/// at a size that decode already produced.
fn decode_partial_into_caller_owned(
    codestream: &[u8],
    options: &PartialDecodeOptions,
    mut owned: Image,
) -> Result<Image, String> {
    let info = decode_partial_info(codestream, options)
        .map_err(|error| format!("partial description failed: {error}"))?;
    let component_info = decode_partial_component_info(codestream, options)
        .map_err(|error| format!("partial component description failed: {error}"))?;
    if info != owned.info || component_info != owned.component_info {
        return Err("partial descriptions disagree with the partial decode".to_owned());
    }
    let mut storage = component_info
        .iter()
        .map(|component| {
            let row_bytes = usize::try_from(component.width)
                .ok()?
                .checked_mul(component.sample_format.bytes_per_sample())?;
            let len = row_bytes.checked_mul(usize::try_from(component.height).ok()?)?;
            Some((row_bytes, vec![0_u8; len]))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "caller-owned plane size overflows".to_owned())?;
    {
        let mut planes = storage
            .iter_mut()
            .zip(&component_info)
            .map(|((row_bytes, samples), component)| {
                PlaneMut::new(
                    samples,
                    component.width,
                    component.height,
                    *row_bytes,
                    component.sample_format,
                )
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("caller-owned plane is invalid: {error}"))?;
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        decode_partial_into(codestream, &mut target, options)
            .map_err(|error| format!("caller-owned decode failed: {error}"))?;
    }
    let planes = storage
        .into_iter()
        .map(|(_, samples)| samples)
        .collect::<Vec<_>>();
    if !matches!(&owned.data, ImageData::Planes(owned_planes) if *owned_planes == planes) {
        return Err("caller-owned output differs from the partial decode".to_owned());
    }
    owned.data = ImageData::Planes(planes);
    Ok(owned)
}

/// [`compare_j2k_to_pgx_reporting_output`] without the output location.
#[cfg(test)]
fn compare_j2k_to_pgx(
    codestream: &[u8],
    pgx_bytes: &[u8],
    contract: ComparisonContract,
) -> Result<(ErrorAggregates, &'static str), String> {
    compare_j2k_to_pgx_reporting_output(codestream, pgx_bytes, contract)
        .map(|(aggregates, route, _)| (aggregates, route))
}

/// [`compare_j2k_to_pgx`], also reporting whether the compared samples were
/// decoded into caller-owned planes.
fn compare_j2k_to_pgx_reporting_output(
    codestream: &[u8],
    pgx_bytes: &[u8],
    contract: ComparisonContract,
) -> Result<(ErrorAggregates, &'static str, bool), String> {
    validate_contract(contract)?;
    let reference = parse_pgx(pgx_bytes)?;
    if reference.width != contract.width
        || reference.height != contract.height
        || reference.bits_per_sample != contract.bits_per_sample
        || reference.signed != contract.signed
    {
        return Err("PGX metadata disagrees with the comparison contract".to_owned());
    }
    let components = if contract.all_components {
        ComponentSelection::All
    } else {
        ComponentSelection::Indices(vec![contract.component])
    };
    // A codestream-domain comparison whose component the multiple component
    // transformation reaches goes through the partial decoder, which returns
    // components before the inverse transformation or refuses the request;
    // the full decoder would return image components. Elsewhere the two
    // domains coincide.
    let codestream_domain_differs = contract.before_component_transform
        && !contract.general_only
        && component_domains_differ(codestream, &components)
            .map_err(|error| format!("decode failed: {error}"))?;
    let partial = contract.general_only
        || contract.output_window
        || contract.resolution_reduction != 0
        || codestream_domain_differs;
    let caller_owned = partial && contract.caller_owned_output;
    let (decoded, route) = if partial {
        let options = PartialDecodeOptions::default()
            .with_region(
                contract
                    .output_window
                    .then(|| comparison_source_region(contract))
                    .transpose()?,
            )
            .with_resolution(if contract.resolution_reduction == 0 {
                ResolutionLevel::Full
            } else {
                ResolutionLevel::Reduced {
                    discard_levels: contract.resolution_reduction,
                }
            })
            .with_components(components)
            .with_target_layout(ComponentLayout::Planar)
            .with_component_domain(if contract.before_component_transform {
                ComponentDomain::Codestream
            } else {
                ComponentDomain::Image
            })
            .with_limits(comparison_limits(contract.max_threads));
        if contract.general_only {
            (
                decode_partial_general_part1(codestream, &options),
                DecodeRoute::GeneralPart1.name(),
            )
        } else {
            match decode_partial_with_route(codestream, &options) {
                Ok((image, route)) if caller_owned => (
                    Ok(decode_partial_into_caller_owned(
                        codestream, &options, image,
                    )?),
                    route.name(),
                ),
                Ok((image, route)) => (Ok(image), route.name()),
                Err(error) => (Err(error), ""),
            }
        }
    } else {
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_requested_components(components)
            .with_target_layout(ComponentLayout::Planar)
            .with_limits(comparison_limits(contract.max_threads));
        match decode_with_route(codestream, &options) {
            Ok((image, route)) => (Ok(image), route.name()),
            Err(error) => (Err(error), ""),
        }
    };
    let decoded = decoded.map_err(|error| format!("decode failed: {error}"))?;
    let selected = decoded
        .component_info
        .iter()
        .position(|info| info.source_component == Some(contract.component));
    let Some(selected) =
        selected.filter(|_| contract.all_components || decoded.component_info.len() == 1)
    else {
        return Err("decoded component metadata disagrees with the comparison contract".to_owned());
    };
    let info = &decoded.component_info[selected];
    if info.width != contract.width
        || info.height != contract.height
        || info.sample_format.bits_per_sample < contract.bits_per_sample
        || info.sample_format.signed != contract.signed
    {
        return Err("decoded component metadata disagrees with the comparison contract".to_owned());
    }
    let decoded_format = info.sample_format;
    let plane = match decoded.data {
        ImageData::Planes(planes) if planes.len() == decoded.component_info.len() => {
            planes.into_iter().nth(selected)
        }
        _ => None,
    }
    .ok_or_else(|| "component decode did not produce one planar buffer per component".to_owned())?;
    let samples = decoded_logical_samples(&plane, decoded_format)?;
    let samples = scale_decoded_samples_to_reference_precision(
        samples,
        decoded_format.bits_per_sample,
        contract.bits_per_sample,
    )?;
    Ok((
        compare_samples(&samples, &reference.samples)?,
        route,
        caller_owned,
    ))
}

/// Compare a JP2 or JPH file's rendered image, as 8-bit sRGB, with an RGB
/// TIFF reference, or report the codec's typed refusal to render it.
fn compare_rendered_to_tiff(
    input: &[u8],
    tiff_bytes: &[u8],
    contract: RenderedComparisonContract,
) -> Result<ComparisonOutcome, String> {
    validate_rendered_contract(contract)?;
    let metadata = inspect(input, &InspectOptions::default())
        .map_err(|error| format!("input inspection failed: {error}"))?;
    if !matches!(metadata.format, InputFormat::Jp2 | InputFormat::Jph) {
        return Err("rendered comparison input is not JP2 or JPH".to_owned());
    }
    let reference = parse_tiff_rgb_u8_contiguous(tiff_bytes)?;
    if reference.width != contract.width || reference.height != contract.height {
        return Err("TIFF metadata disagrees with the comparison contract".to_owned());
    }
    let options = DecodeOptions::default()
        .with_allow_best_effort_backend_decode(false)
        .with_mode(DecodeMode::Rendered)
        .with_requested_components(ComponentSelection::All)
        .with_max_quality_layers(None)
        .with_target_layout(ComponentLayout::Interleaved)
        .with_limits(comparison_limits(contract.max_threads));
    let decoded = if contract.general_only {
        decode_general_presentation(input, &options).map(|image| (image, DecodeRoute::GeneralPart1))
    } else {
        decode_with_route(input, &options)
    };
    let (decoded, route) = match decoded {
        Ok(decoded) => decoded,
        Err(J2kError::Unsupported { feature, detail }) => {
            return Ok(ComparisonOutcome::Refused(feature, detail));
        }
        Err(error) => return Err(format!("rendered decode failed: {error}")),
    };
    let samples = rendered_srgb_u8(decoded, contract)?;
    if samples.len() != reference.samples.len() || samples.is_empty() {
        return Err("rendered and reference sample counts differ or are empty".to_owned());
    }
    let peak_error = samples
        .iter()
        .zip(&reference.samples)
        .map(|(actual, expected)| u64::from(actual.abs_diff(*expected)))
        .max()
        .ok_or_else(|| "rendered comparison has no samples".to_owned())?;
    Ok(ComparisonOutcome::Compared(RenderedErrorAggregates {
        samples: u64::try_from(samples.len())
            .map_err(|_| "rendered sample count overflow".to_owned())?,
        peak_error,
        route,
    }))
}

/// The 8-bit sRGB samples, interleaved R, G and B, by which ISO/IEC
/// 15444-4:2024 G.3 compares a rendered image with its reference.
///
/// Rendered greyscale and sRGB channels are unsigned. A channel of `B` bits
/// maps to `255 * x / (2^B - 1)` (ISO/IEC 15444-1:2024 I.5.3.3: Lmin 0 and
/// Lmax 255 for sRGB, and the sRGB non-linearity over 0 to 1 for
/// greyscale), rounded to the nearest integer with halves upwards, so 8-bit
/// channels compare as stored. Greyscale takes the same value in R, G and
/// B. Opacity has no comparison here.
fn rendered_srgb_u8(
    decoded: Image,
    contract: RenderedComparisonContract,
) -> Result<Vec<u8>, String> {
    let channels = match decoded.info.color_model {
        ColorModel::Grayscale => 1_usize,
        ColorModel::Rgb => 3,
        _ => {
            return Err(
                "rendered decode metadata disagrees with the comparison contract".to_owned(),
            );
        }
    };
    let format = decoded.info.sample_format;
    if decoded.info.width != contract.width
        || decoded.info.height != contract.height
        || usize::from(decoded.info.components) != channels
        || usize::from(contract.components) != 3
        || format.signed
        || !(1..=32).contains(&format.bits_per_sample)
        || decoded.info.layout != ComponentLayout::Interleaved
        || decoded.component_info.len() != channels
        || decoded.component_info.iter().any(|component| {
            component.width != contract.width
                || component.height != contract.height
                || component.sample_format != format
                || component.source_component.is_some()
        })
    {
        return Err("rendered decode metadata disagrees with the comparison contract".to_owned());
    }
    let samples = match decoded.data {
        ImageData::Interleaved(samples) => samples,
        _ => return Err("rendered decode did not produce one interleaved buffer".to_owned()),
    };
    let bytes = format.bytes_per_sample();
    let pixels = usize::try_from(u64::from(contract.width) * u64::from(contract.height))
        .map_err(|_| "rendered sample count overflow".to_owned())?;
    if samples.len() != pixels * channels * bytes {
        return Err("rendered decode disagrees with its image description".to_owned());
    }
    if format.bits_per_sample == 8 && channels == 3 {
        return Ok(samples);
    }
    project_to_srgb_u8(&samples, format, channels)
}

/// Projects unsigned rendered samples of any Part 1 precision onto the 8-bit
/// comparison scale, replicating a greyscale channel into R, G and B.
fn project_to_srgb_u8(
    samples: &[u8],
    format: SampleFormat,
    channels: usize,
) -> Result<Vec<u8>, String> {
    let bytes = format.bytes_per_sample();
    let maximum = (1_u64 << format.bits_per_sample) - 1;
    let mut rendered = Vec::with_capacity(samples.len() / bytes * 3 / channels);
    for sample in samples.chunks_exact(bytes) {
        let value = match format.byte_order {
            Some(SampleEndian::Big) => sample
                .iter()
                .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte)),
            _ => sample
                .iter()
                .rev()
                .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte)),
        };
        if value > maximum {
            return Err("rendered sample exceeds its precision".to_owned());
        }
        // round(255 * value / maximum), halves upwards, in integers.
        let scaled = u8::try_from((value * 510 + maximum) / (2 * maximum))
            .map_err(|_| "rendered sample scaling overflowed".to_owned())?;
        let copies = if channels == 1 { 3 } else { 1 };
        rendered.extend(core::iter::repeat_n(scaled, copies));
    }
    Ok(rendered)
}

fn run_inspect(input: &Path) -> Result<(), String> {
    let bytes =
        fs::read(input).map_err(|error| format!("failed to read {}: {error}", input.display()))?;
    let metadata = inspect(&bytes, &InspectOptions::default())
        .map_err(|error| format!("failed to inspect {}: {error}", input.display()))?;
    println!("{metadata:#?}");
    Ok(())
}

fn run_compare(arguments: Vec<OsString>) -> Result<(), String> {
    let (input, reference, contract) = parse_comparison_arguments(arguments)?;
    let codestream = read_bounded(&input, MAX_INPUT_BYTES, "input")?;
    let pgx = read_bounded(&reference, MAX_REFERENCE_BYTES, "reference")?;
    let (aggregates, route, caller_owned) =
        compare_j2k_to_pgx_reporting_output(&codestream, &pgx, contract)?;
    let passed = aggregates.passes(contract);
    // The output field appears only when the runner asked for caller-owned
    // output, so the aggregate record is otherwise unchanged.
    let output = match (contract.caller_owned_output, caller_owned) {
        (false, _) => "",
        (true, true) => " output=caller-owned",
        (true, false) => " output=owned",
    };
    println!(
        "component={} route={} width={} height={} samples={} peak_error={} mean_squared_error={:.17} peak_error_limit={} mean_squared_error_limit={:.17} passed={}{}",
        contract.component,
        route,
        contract.width,
        contract.height,
        aggregates.samples,
        aggregates.peak_error,
        aggregates.mean_squared_error,
        contract.peak_error_limit,
        contract.mean_squared_error_limit,
        passed,
        output
    );
    if passed {
        Ok(())
    } else {
        Err("decoded samples exceed the comparison limits".to_owned())
    }
}

/// Print a typed refusal as the worker's record, so that a runner can tell
/// it from a failed comparison.
fn report_refusal(feature: UnsupportedFeature, detail: &str) -> Result<(), String> {
    println!("refused=unsupported feature={feature:?}");
    Err(format!("{RENDERED_REFUSED}: {detail}"))
}

fn run_rendered_compare(arguments: Vec<OsString>) -> Result<(), String> {
    let (input, reference, contract) = parse_rendered_comparison_arguments(arguments)?;
    let input = read_bounded_scrubbed(&input, MAX_INPUT_BYTES, "input")?;
    let tiff = read_bounded_scrubbed(&reference, MAX_REFERENCE_BYTES, "reference")?;
    let aggregates = match compare_rendered_to_tiff(&input, &tiff, contract)? {
        ComparisonOutcome::Compared(aggregates) => aggregates,
        ComparisonOutcome::Refused(feature, detail) => return report_refusal(feature, &detail),
    };
    let passed = aggregates.passes(contract);
    println!(
        "components={} route={} width={} height={} samples={} peak={} limit={} passed={}",
        contract.components,
        aggregates.route.name(),
        contract.width,
        contract.height,
        aggregates.samples,
        aggregates.peak_error,
        contract.peak_error_limit,
        passed
    );
    if passed {
        Ok(())
    } else {
        Err(RENDERED_LIMIT_EXCEEDED.to_owned())
    }
}

fn run_component_pgm_compare(arguments: Vec<OsString>) -> Result<(), String> {
    let (input, reference, contract) = parse_component_pgm_arguments(arguments)?;
    let input = read_bounded_scrubbed(&input, MAX_INPUT_BYTES, "input")?;
    let pgm = read_bounded_scrubbed(&reference, MAX_REFERENCE_BYTES, "reference")?;
    let aggregates = match compare_component_to_pgm(&input, &pgm, contract)? {
        ComparisonOutcome::Compared(aggregates) => aggregates,
        ComparisonOutcome::Refused(feature, detail) => return report_refusal(feature, &detail),
    };
    let passed = aggregates.peak_error <= contract.peak_error_limit;
    println!(
        "component={} route={} width={} height={} samples={} peak={} limit={} passed={}",
        contract.component,
        aggregates.route.name(),
        contract.width,
        contract.height,
        aggregates.samples,
        aggregates.peak_error,
        contract.peak_error_limit,
        passed
    );
    if passed {
        Ok(())
    } else {
        Err(RENDERED_LIMIT_EXCEEDED.to_owned())
    }
}

fn run_arguments(arguments: Vec<OsString>) -> Result<(), String> {
    let mut arguments = arguments.into_iter();
    let command = arguments.next().ok_or_else(|| usage().to_owned())?;
    let remaining = arguments.collect::<Vec<_>>();
    match command.to_str() {
        Some("--help") => print_text(&format!("{}\n", usage())),
        Some("info") => info::run(remaining),
        Some("decode") => decode::run(remaining),
        Some("encode") => encode::run(remaining),
        Some("serve") => serve::run(remaining),
        Some("fetch") => fetch::run(remaining),
        Some("inspect") if remaining.len() == 1 => run_inspect(Path::new(&remaining[0])),
        Some("compare-pgx") => run_compare(remaining),
        Some("measure-pgx") => measure::run(remaining),
        Some("measure-jpx") => measure_jpx::run(remaining),
        Some("compare-rendered-tiff-rgb") => run_rendered_compare(remaining),
        Some("compare-component-pgm") => run_component_pgm_compare(remaining),
        _ => Err(usage().to_owned()),
    }
}

fn run() -> Result<(), String> {
    run_arguments(env::args_os().skip(1).collect())
}

fn main() {
    if let Err(error) = run() {
        if error != RENDERED_LIMIT_EXCEEDED {
            eprintln!("emuella-j2k: {error}");
        }
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emuella_j2k_core::{
        EncodeOptions, Htj2kEncodeOptions, ImageInfo, ImageView, OutputFormat, encode,
        encode_htj2k_jph,
    };

    fn grayscale_gradient(width: u32, height: u32) -> Vec<u8> {
        (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| {
                    ((x.wrapping_mul(11) + y.wrapping_mul(17) + x.wrapping_mul(y) * 5) & 0xff) as u8
                })
            })
            .collect()
    }

    fn generate_grayscale_j2k(width: u32, height: u32) -> Result<Vec<u8>, String> {
        let samples = grayscale_gradient(width, height);
        let info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .map_err(|error| error.to_string())?;
        encode(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: width as usize,
            },
            &EncodeOptions::default().with_format(OutputFormat::J2kCodestream),
        )
        .map_err(|error| error.to_string())
    }

    fn rgb_gradient(width: u32, height: u32) -> Vec<u8> {
        (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    [
                        ((x * 19 + y * 7) & 0xff) as u8,
                        ((x * 3 + y * 23 + 41) & 0xff) as u8,
                        ((x * 11 + y * 5 + 97) & 0xff) as u8,
                    ]
                })
            })
            .collect()
    }

    fn generate_rgb(width: u32, height: u32, format: OutputFormat) -> Result<Vec<u8>, String> {
        let samples = rgb_gradient(width, height);
        let info = ImageInfo::new(
            width,
            height,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Interleaved,
        )
        .map_err(|error| error.to_string())?;
        encode(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: width as usize * 3,
            },
            &EncodeOptions::default().with_format(format),
        )
        .map_err(|error| error.to_string())
    }

    fn append_tiff_u16(bytes: &mut Vec<u8>, value: u16, endian: TiffEndian) {
        let encoded = match endian {
            TiffEndian::Little => value.to_le_bytes(),
            TiffEndian::Big => value.to_be_bytes(),
        };
        bytes.extend_from_slice(&encoded);
    }

    fn append_tiff_u32(bytes: &mut Vec<u8>, value: u32, endian: TiffEndian) {
        let encoded = match endian {
            TiffEndian::Little => value.to_le_bytes(),
            TiffEndian::Big => value.to_be_bytes(),
        };
        bytes.extend_from_slice(&encoded);
    }

    fn write_tiff_u16(bytes: &mut [u8], offset: usize, value: u16, endian: TiffEndian) {
        let value = match endian {
            TiffEndian::Little => value.to_le_bytes(),
            TiffEndian::Big => value.to_be_bytes(),
        };
        bytes[offset..offset + 2].copy_from_slice(&value);
    }

    fn write_tiff_u32(bytes: &mut [u8], offset: usize, value: u32, endian: TiffEndian) {
        let value = match endian {
            TiffEndian::Little => value.to_le_bytes(),
            TiffEndian::Big => value.to_be_bytes(),
        };
        bytes[offset..offset + 4].copy_from_slice(&value);
    }

    fn tiff_entry_offset(bytes: &[u8], endian: TiffEndian, wanted: u16) -> usize {
        let ifd = tiff_u32(bytes, 4, endian).unwrap() as usize;
        let count = tiff_u16(bytes, ifd, endian).unwrap() as usize;
        (0..count)
            .map(|index| ifd + 2 + index * 12)
            .find(|offset| tiff_u16(bytes, *offset, endian).unwrap() == wanted)
            .expect("synthetic TIFF contains requested tag")
    }

    fn tiff_rgb(
        width: u32,
        height: u32,
        samples: &[u8],
        endian: TiffEndian,
        rows_per_strip: u32,
        reverse_physical_strips: bool,
    ) -> Vec<u8> {
        assert_eq!(samples.len(), width as usize * height as usize * 3);
        assert!(rows_per_strip > 0);
        let strip_count = height.div_ceil(rows_per_strip) as usize;
        let ifd_offset = 8_u32;
        let ifd_length = 2 + 10 * 12 + 4;
        let bits_offset = ifd_offset as usize + ifd_length;
        let offsets_array_length = if strip_count > 1 { strip_count * 4 } else { 0 };
        let counts_array_length = if strip_count > 1 { strip_count * 4 } else { 0 };
        let offsets_offset = bits_offset + 6;
        let counts_offset = offsets_offset + offsets_array_length;
        let pixel_offset = counts_offset + counts_array_length;
        let row_bytes = width as usize * 3;
        let strip_lengths = (0..strip_count)
            .map(|index| {
                let first_row = index as u32 * rows_per_strip;
                rows_per_strip.min(height - first_row) as usize * row_bytes
            })
            .collect::<Vec<_>>();
        let physical_order = if reverse_physical_strips {
            (0..strip_count).rev().collect::<Vec<_>>()
        } else {
            (0..strip_count).collect::<Vec<_>>()
        };
        let mut strip_offsets = vec![0_u32; strip_count];
        let mut next_offset = pixel_offset;
        for &logical_index in &physical_order {
            strip_offsets[logical_index] = next_offset as u32;
            next_offset += strip_lengths[logical_index];
        }

        let mut bytes = Vec::with_capacity(next_offset);
        bytes.extend_from_slice(match endian {
            TiffEndian::Little => b"II",
            TiffEndian::Big => b"MM",
        });
        append_tiff_u16(&mut bytes, 42, endian);
        append_tiff_u32(&mut bytes, ifd_offset, endian);
        append_tiff_u16(&mut bytes, 10, endian);
        let mut entry = |tag: u16, field_type: u16, count: u32, value: u32| {
            append_tiff_u16(&mut bytes, tag, endian);
            append_tiff_u16(&mut bytes, field_type, endian);
            append_tiff_u32(&mut bytes, count, endian);
            if field_type == 3 && count == 1 {
                append_tiff_u16(&mut bytes, value as u16, endian);
                append_tiff_u16(&mut bytes, 0, endian);
            } else {
                append_tiff_u32(&mut bytes, value, endian);
            }
        };
        entry(256, 4, 1, width);
        entry(257, 4, 1, height);
        entry(258, 3, 3, bits_offset as u32);
        entry(259, 3, 1, 1);
        entry(262, 3, 1, 2);
        entry(
            273,
            4,
            strip_count as u32,
            if strip_count == 1 {
                strip_offsets[0]
            } else {
                offsets_offset as u32
            },
        );
        entry(277, 3, 1, 3);
        entry(278, 4, 1, rows_per_strip);
        entry(
            279,
            4,
            strip_count as u32,
            if strip_count == 1 {
                strip_lengths[0] as u32
            } else {
                counts_offset as u32
            },
        );
        entry(284, 3, 1, 1);
        append_tiff_u32(&mut bytes, 0, endian);
        for _ in 0..3 {
            append_tiff_u16(&mut bytes, 8, endian);
        }
        if strip_count > 1 {
            for &offset in &strip_offsets {
                append_tiff_u32(&mut bytes, offset, endian);
            }
            for &length in &strip_lengths {
                append_tiff_u32(&mut bytes, length as u32, endian);
            }
        }
        for logical_index in physical_order {
            let first_row = logical_index as u32 * rows_per_strip;
            let start = first_row as usize * row_bytes;
            bytes.extend_from_slice(&samples[start..start + strip_lengths[logical_index]]);
        }
        bytes
    }

    fn pack_tiff_lzw_codes(codes: &[u16]) -> (Vec<u8>, u8) {
        let mut bytes = Vec::new();
        let mut current = 0_u8;
        let mut used = 0_u8;
        let mut width = 9_u8;
        let mut maximum_width = width;
        let mut next_code = 258_u16;
        let mut previous = None;
        for &code in codes {
            assert!(code < (1_u16 << width));
            for shift in (0..width).rev() {
                current = (current << 1) | ((code >> shift) & 1) as u8;
                used += 1;
                if used == 8 {
                    bytes.push(current);
                    current = 0;
                    used = 0;
                }
            }
            match code {
                256 => {
                    width = 9;
                    next_code = 258;
                    previous = None;
                }
                257 => {}
                _ => {
                    if previous.is_some() && next_code < 4096 {
                        next_code += 1;
                        if width < 12 && next_code == (1_u16 << width) - 1 {
                            width += 1;
                            maximum_width = maximum_width.max(width);
                        }
                    }
                    previous = Some(code);
                }
            }
        }
        if used != 0 {
            bytes.push(current << (8 - used));
        }
        (bytes, maximum_width)
    }

    fn encode_tiff_lzw(samples: &[u8], reset_at: Option<u16>) -> (Vec<u8>, u8, usize) {
        assert!(!samples.is_empty());
        let mut dictionary = std::collections::BTreeMap::<Vec<u8>, u16>::new();
        let initialise = |dictionary: &mut std::collections::BTreeMap<Vec<u8>, u16>| {
            dictionary.clear();
            for value in 0_u16..=255 {
                dictionary.insert(vec![value as u8], value);
            }
        };
        initialise(&mut dictionary);
        let mut codes = vec![256];
        let mut clears = 1;
        let mut next_code = 258_u16;
        let mut current = vec![samples[0]];
        for &sample in &samples[1..] {
            let mut extended = current.clone();
            extended.push(sample);
            if dictionary.contains_key(&extended) {
                current = extended;
                continue;
            }
            codes.push(dictionary[&current]);
            if reset_at.is_some_and(|limit| next_code >= limit) || next_code >= 4096 {
                codes.push(256);
                clears += 1;
                initialise(&mut dictionary);
                next_code = 258;
            } else {
                dictionary.insert(extended, next_code);
                next_code += 1;
            }
            current = vec![sample];
        }
        codes.push(dictionary[&current]);
        codes.push(257);
        let (bytes, maximum_width) = pack_tiff_lzw_codes(&codes);
        (bytes, maximum_width, clears)
    }

    fn apply_horizontal_predictor(samples: &[u8], row_bytes: usize) -> Vec<u8> {
        let mut predicted = samples.to_vec();
        for row in predicted.chunks_exact_mut(row_bytes) {
            for index in (3..row.len()).rev() {
                row[index] = row[index].wrapping_sub(row[index - 3]);
            }
        }
        predicted
    }

    fn tiff_rgb_lzw(
        width: u32,
        height: u32,
        samples: &[u8],
        endian: TiffEndian,
        rows_per_strip: u32,
        reverse_physical_strips: bool,
        reset_at: Option<u16>,
    ) -> (Vec<u8>, u8, usize) {
        assert_eq!(samples.len(), width as usize * height as usize * 3);
        let strip_count = height.div_ceil(rows_per_strip) as usize;
        let row_bytes = width as usize * 3;
        let mut maximum_width = 9_u8;
        let mut clear_count = 0_usize;
        let compressed = (0..strip_count)
            .map(|index| {
                let first_row = index as u32 * rows_per_strip;
                let rows = rows_per_strip.min(height - first_row) as usize;
                let start = first_row as usize * row_bytes;
                let predicted = apply_horizontal_predictor(
                    &samples[start..start + rows * row_bytes],
                    row_bytes,
                );
                let (encoded, width, clears) = encode_tiff_lzw(&predicted, reset_at);
                maximum_width = maximum_width.max(width);
                clear_count += clears;
                encoded
            })
            .collect::<Vec<_>>();

        let ifd_offset = 8_u32;
        let ifd_length = 2 + 13 * 12 + 4;
        let bits_offset = ifd_offset as usize + ifd_length;
        let offsets_array_length = if strip_count > 1 { strip_count * 4 } else { 0 };
        let counts_array_length = if strip_count > 1 { strip_count * 4 } else { 0 };
        let offsets_offset = bits_offset + 6;
        let counts_offset = offsets_offset + offsets_array_length;
        let photoshop_offset = counts_offset + counts_array_length;
        let photoshop = b"photo";
        let document_offset = photoshop_offset + photoshop.len();
        let document = b"docblk";
        let pixel_offset = document_offset + document.len();
        let physical_order = if reverse_physical_strips {
            (0..strip_count).rev().collect::<Vec<_>>()
        } else {
            (0..strip_count).collect::<Vec<_>>()
        };
        let mut strip_offsets = vec![0_u32; strip_count];
        let mut next_offset = pixel_offset;
        for &logical_index in &physical_order {
            strip_offsets[logical_index] = next_offset as u32;
            next_offset += compressed[logical_index].len();
        }

        let mut bytes = Vec::with_capacity(next_offset);
        bytes.extend_from_slice(match endian {
            TiffEndian::Little => b"II",
            TiffEndian::Big => b"MM",
        });
        append_tiff_u16(&mut bytes, 42, endian);
        append_tiff_u32(&mut bytes, ifd_offset, endian);
        append_tiff_u16(&mut bytes, 13, endian);
        let mut entry = |tag: u16, field_type: u16, count: u32, value: u32| {
            append_tiff_u16(&mut bytes, tag, endian);
            append_tiff_u16(&mut bytes, field_type, endian);
            append_tiff_u32(&mut bytes, count, endian);
            if field_type == 3 && count == 1 {
                append_tiff_u16(&mut bytes, value as u16, endian);
                append_tiff_u16(&mut bytes, 0, endian);
            } else {
                append_tiff_u32(&mut bytes, value, endian);
            }
        };
        entry(256, 4, 1, width);
        entry(257, 4, 1, height);
        entry(258, 3, 3, bits_offset as u32);
        entry(259, 3, 1, 5);
        entry(262, 3, 1, 2);
        entry(
            273,
            4,
            strip_count as u32,
            if strip_count == 1 {
                strip_offsets[0]
            } else {
                offsets_offset as u32
            },
        );
        entry(277, 3, 1, 3);
        entry(278, 4, 1, rows_per_strip);
        entry(
            279,
            4,
            strip_count as u32,
            if strip_count == 1 {
                compressed[0].len() as u32
            } else {
                counts_offset as u32
            },
        );
        entry(284, 3, 1, 1);
        entry(317, 3, 1, 2);
        entry(34377, 1, photoshop.len() as u32, photoshop_offset as u32);
        entry(37724, 7, document.len() as u32, document_offset as u32);
        append_tiff_u32(&mut bytes, 0, endian);
        for _ in 0..3 {
            append_tiff_u16(&mut bytes, 8, endian);
        }
        if strip_count > 1 {
            for &offset in &strip_offsets {
                append_tiff_u32(&mut bytes, offset, endian);
            }
            for strip in &compressed {
                append_tiff_u32(&mut bytes, strip.len() as u32, endian);
            }
        }
        bytes.extend_from_slice(photoshop);
        bytes.extend_from_slice(document);
        for logical_index in physical_order {
            bytes.extend_from_slice(&compressed[logical_index]);
        }
        (bytes, maximum_width, clear_count)
    }

    fn compare_rendered_jp2_to_tiff(
        input: &[u8],
        tiff: &[u8],
        contract: RenderedComparisonContract,
    ) -> Result<RenderedErrorAggregates, String> {
        match compare_rendered_to_tiff(input, tiff, contract)? {
            ComparisonOutcome::Compared(aggregates) => Ok(aggregates),
            ComparisonOutcome::Refused(feature, detail) => {
                Err(format!("refused {feature:?}: {detail}"))
            }
        }
    }

    fn rendered_contract(width: u32, height: u32, limit: u64) -> RenderedComparisonContract {
        RenderedComparisonContract {
            width,
            height,
            components: 3,
            peak_error_limit: limit,
            general_only: false,
            max_threads: None,
        }
    }

    fn pgx(width: u32, height: u32, samples: &[u8]) -> Vec<u8> {
        let mut bytes = format!("PG ML + 8 {width} {height}\n").into_bytes();
        bytes.extend_from_slice(samples);
        bytes
    }

    fn contract(width: u32, height: u32) -> ComparisonContract {
        ComparisonContract {
            component: 0,
            all_components: false,
            before_component_transform: false,
            caller_owned_output: false,
            general_only: false,
            max_threads: None,
            output_window: false,
            resolution_reduction: 0,
            output_origin_x: 0,
            output_origin_y: 0,
            width,
            height,
            bits_per_sample: 8,
            signed: false,
            peak_error_limit: 0,
            mean_squared_error_limit: 0.0,
        }
    }

    #[test]
    fn parses_pgx_byte_order_and_signed_samples() {
        let parsed =
            parse_pgx(b"PG LM -12 2 1\n\xff\xff\x00\xf8").expect("project-authored PGX parses");
        assert_eq!(parsed.width, 2);
        assert_eq!(parsed.height, 1);
        assert_eq!(parsed.bits_per_sample, 12);
        assert!(parsed.signed);
        assert_eq!(parsed.samples, [-1, -2048]);

        let spaced =
            parse_pgx(b"PG ML - 4 2 1\n\xff\xf8").expect("separated project-authored sign parses");
        assert_eq!(spaced.samples, [-1, -8]);

        let joined_unsigned =
            parse_pgx(b"PG ML +4 1 1\r\n\x07").expect("joined unsigned precision parses");
        assert_eq!(joined_unsigned.samples, [7]);
        let unsigned_without_sign =
            parse_pgx(b"PG ML 4 1 1\n\x07").expect("unsigned precision parses");
        assert_eq!(unsigned_without_sign.samples, [7]);
        let blank_separated_sign =
            parse_pgx(b"PG ML  8 1 1\n\x07").expect("blank sign position parses as unsigned");
        assert_eq!(blank_separated_sign.samples, [7]);

        parse_pgx(b"PG ML +17 1 1\n\x00\x00\x00\x01").expect("17-bit PGX uses four-byte storage");
    }

    #[test]
    fn scales_decoded_precision_with_arithmetic_shifts() {
        assert_eq!(
            scale_decoded_samples_to_reference_precision(vec![0, 15, 16, 4095], 12, 8).unwrap(),
            [0, 0, 1, 255]
        );
        assert_eq!(
            scale_decoded_samples_to_reference_precision(vec![-16, -1, 0, 15], 12, 8).unwrap(),
            [-1, -1, 0, 0]
        );
        assert!(scale_decoded_samples_to_reference_precision(vec![0], 8, 12).is_err());
    }

    #[test]
    fn compares_project_authored_decode_with_pgx_in_memory() {
        let width = 4;
        let height = 3;
        let samples = grayscale_gradient(width, height);
        let codestream = generate_grayscale_j2k(width, height).expect("synthetic J2K encodes");
        let (exact, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &samples),
            contract(width, height),
        )
        .expect("synthetic comparison succeeds");
        assert_eq!(route, "general-part1");
        assert_eq!(exact.peak_error, 0);
        assert_eq!(exact.mean_squared_error, 0.0);

        let mut changed = samples;
        changed[0] = changed[0].saturating_add(1);
        let (mismatch, _) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &changed),
            contract(width, height),
        )
        .expect("synthetic mismatch produces aggregates");
        assert_eq!(mismatch.peak_error, 1);
        assert_eq!(mismatch.mean_squared_error, 1.0 / 12.0);
    }

    #[test]
    fn parses_little_and_big_endian_tiff_with_odd_multi_strip_geometry() {
        let width = 3;
        let height = 5;
        let samples = rgb_gradient(width, height);
        for endian in [TiffEndian::Little, TiffEndian::Big] {
            let parsed =
                parse_tiff_rgb_u8_contiguous(&tiff_rgb(width, height, &samples, endian, 2, true))
                    .expect("project-authored multi-strip TIFF parses");
            assert_eq!(parsed.width, width);
            assert_eq!(parsed.height, height);
            assert_eq!(parsed.samples, samples);
        }
    }

    #[test]
    fn decodes_tiff_lzw_controls_width_transitions_and_dictionary_resets() {
        let (special, _) = pack_tiff_lzw_codes(&[256, 65, 258, 257]);
        assert_eq!(decode_tiff_lzw(&special, 3).unwrap(), b"AAA");

        let mut seed = 0x1234_5678_u32;
        let varied = (0..2_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        let (transitioned, maximum_width, clears) = encode_tiff_lzw(&varied, None);
        assert_eq!(
            maximum_width, 12,
            "fixture must cross every TIFF LZW code-width boundary"
        );
        assert_eq!(clears, 1);
        assert_eq!(
            decode_tiff_lzw(&transitioned, varied.len()).unwrap(),
            varied
        );

        let (reset, reset_width, clears) = encode_tiff_lzw(&varied, Some(300));
        assert!(reset_width >= 9);
        assert!(
            clears > 2,
            "fixture must exercise repeated dictionary reset"
        );
        assert_eq!(decode_tiff_lzw(&reset, varied.len()).unwrap(), varied);
    }

    #[test]
    fn rejects_invalid_truncated_and_over_bound_tiff_lzw_streams() {
        for codes in [[256, 258, 257].as_slice(), [256, 65, 300, 257].as_slice()] {
            let (encoded, _) = pack_tiff_lzw_codes(codes);
            assert!(decode_tiff_lzw(&encoded, 1).is_err());
        }

        let (valid, _) = pack_tiff_lzw_codes(&[256, 65, 258, 257]);
        assert!(decode_tiff_lzw(&valid, 2).is_err());
        let mut truncated = valid.clone();
        truncated.pop();
        assert!(decode_tiff_lzw(&truncated, 3).is_err());
        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(decode_tiff_lzw(&trailing, 3).is_err());
        let mut non_zero_padding = valid;
        let last = non_zero_padding.last_mut().unwrap();
        *last |= 1;
        assert!(decode_tiff_lzw(&non_zero_padding, 3).is_err());

        let (reset, _) = pack_tiff_lzw_codes(&[256, 65, 66, 256, 67, 68, 257]);
        assert_eq!(decode_tiff_lzw(&reset, 4).unwrap(), b"ABCD");
    }

    #[test]
    fn parses_lzw_predictor_strips_and_inert_adobe_metadata() {
        let width = 5;
        let height = 7;
        let samples = rgb_gradient(width, height);
        for endian in [TiffEndian::Little, TiffEndian::Big] {
            let (tiff, _, clears) =
                tiff_rgb_lzw(width, height, &samples, endian, 2, true, Some(270));
            assert!(clears > height.div_ceil(2) as usize);
            let parsed = parse_tiff_rgb_u8_contiguous(&tiff)
                .expect("project-authored LZW predictor TIFF parses");
            assert_eq!(parsed.width, width);
            assert_eq!(parsed.height, height);
            assert_eq!(parsed.samples, samples);
        }
    }

    #[test]
    fn compares_project_authored_rendered_jp2_with_lzw_tiff() {
        let width = 7;
        let height = 5;
        let samples = rgb_gradient(width, height);
        let jp2 = generate_rgb(width, height, OutputFormat::Jp2).expect("synthetic JP2 encodes");
        let (tiff, _, _) = tiff_rgb_lzw(width, height, &samples, TiffEndian::Little, 2, true, None);
        let aggregates =
            compare_rendered_jp2_to_tiff(&jp2, &tiff, rendered_contract(width, height, 0))
                .expect("synthetic LZW rendered comparison succeeds");
        assert_eq!(aggregates.peak_error, 0);
        assert_eq!(aggregates.samples, u64::from(width) * u64::from(height) * 3);
    }

    #[test]
    fn compares_project_authored_rendered_jp2_and_tiff_in_memory() {
        let width = 3;
        let height = 5;
        let samples = rgb_gradient(width, height);
        let jp2 = generate_rgb(width, height, OutputFormat::Jp2).expect("synthetic JP2 encodes");
        let exact = compare_rendered_jp2_to_tiff(
            &jp2,
            &tiff_rgb(width, height, &samples, TiffEndian::Little, 2, false),
            rendered_contract(width, height, 0),
        )
        .expect("synthetic rendered comparison succeeds");
        assert_eq!(exact.samples, u64::from(width) * u64::from(height) * 3);
        assert_eq!(exact.peak_error, 0);

        let mut changed = samples;
        changed[7] = changed[7].saturating_add(4);
        let mismatch = compare_rendered_jp2_to_tiff(
            &jp2,
            &tiff_rgb(width, height, &changed, TiffEndian::Big, height, false),
            rendered_contract(width, height, 4),
        )
        .expect("synthetic rendered mismatch produces aggregates");
        assert_eq!(mismatch.peak_error, 4);
        assert!(mismatch.passes(rendered_contract(width, height, 4)));
        assert!(!mismatch.passes(rendered_contract(width, height, 3)));
    }

    #[test]
    fn rendered_worker_requires_the_jp2_rendered_route_and_declared_shape() {
        let width = 2;
        let height = 3;
        let samples = rgb_gradient(width, height);
        let tiff = tiff_rgb(width, height, &samples, TiffEndian::Little, height, false);
        let jp2 = generate_rgb(width, height, OutputFormat::Jp2).expect("synthetic JP2 encodes");
        let rendered =
            compare_rendered_jp2_to_tiff(&jp2, &tiff, rendered_contract(width, height, 0))
                .expect("JP2 rendered route succeeds");
        // The worker records the route that rendered the samples.
        assert_eq!(rendered.route, DecodeRoute::GeneralPart1);
        let j2k = generate_rgb(width, height, OutputFormat::J2kCodestream)
            .expect("synthetic J2K encodes");
        assert!(
            compare_rendered_jp2_to_tiff(&j2k, &tiff, rendered_contract(width, height, 0))
                .unwrap_err()
                .contains("not JP2")
        );
        assert!(
            compare_rendered_jp2_to_tiff(&jp2, &tiff, rendered_contract(width + 1, height, 0))
                .unwrap_err()
                .contains("TIFF metadata")
        );
        assert!(
            validate_rendered_contract(RenderedComparisonContract {
                components: 4,
                ..rendered_contract(width, height, 0)
            })
            .is_err()
        );
        assert!(validate_rendered_contract(rendered_contract(width, height, 256)).is_err());
    }

    #[test]
    fn rejects_malformed_tiff_headers_ifds_and_ranges() {
        let endian = TiffEndian::Little;
        let samples = rgb_gradient(2, 3);
        let valid = tiff_rgb(2, 3, &samples, endian, 2, false);

        for malformed in [Vec::new(), b"ZZ\x2a\0\x08\0\0\0".to_vec()] {
            assert!(parse_tiff_rgb_u8_contiguous(&malformed).is_err());
        }
        let mut bad_magic = valid.clone();
        write_tiff_u16(&mut bad_magic, 2, 43, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&bad_magic).is_err());

        let mut duplicate = valid.clone();
        let planar = tiff_entry_offset(&duplicate, endian, 284);
        write_tiff_u16(&mut duplicate, planar, 256, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&duplicate).is_err());

        let mut additional_ifd = valid.clone();
        let ifd = tiff_u32(&additional_ifd, 4, endian).unwrap() as usize;
        let count = tiff_u16(&additional_ifd, ifd, endian).unwrap() as usize;
        write_tiff_u32(&mut additional_ifd, ifd + 2 + count * 12, 8, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&additional_ifd).is_err());

        let mut bad_type = valid.clone();
        let width_entry = tiff_entry_offset(&bad_type, endian, 256);
        write_tiff_u16(&mut bad_type, width_entry + 2, 5, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&bad_type).is_err());

        let mut bad_count = valid.clone();
        let bits = tiff_entry_offset(&bad_count, endian, 258);
        write_tiff_u32(&mut bad_count, bits + 4, 2, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&bad_count).is_err());

        let mut bad_offset = valid.clone();
        let bits = tiff_entry_offset(&bad_offset, endian, 258);
        write_tiff_u32(&mut bad_offset, bits + 8, u32::MAX, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&bad_offset).is_err());

        let mut duplicate_strips = valid.clone();
        let offsets_entry = tiff_entry_offset(&duplicate_strips, endian, 273);
        let offsets = tiff_u32(&duplicate_strips, offsets_entry + 8, endian).unwrap() as usize;
        let first_offset = tiff_u32(&duplicate_strips, offsets, endian).unwrap();
        write_tiff_u32(&mut duplicate_strips, offsets + 4, first_offset, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&duplicate_strips).is_err());

        let mut trailing_strip = valid.clone();
        let counts_entry = tiff_entry_offset(&trailing_strip, endian, 279);
        let counts = tiff_u32(&trailing_strip, counts_entry + 8, endian).unwrap() as usize;
        let first_count = tiff_u32(&trailing_strip, counts, endian).unwrap();
        write_tiff_u32(&mut trailing_strip, counts, first_count + 1, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&trailing_strip).is_err());

        let mut truncated = valid.clone();
        truncated.pop();
        assert!(parse_tiff_rgb_u8_contiguous(&truncated).is_err());
        let mut overflow = valid.clone();
        let width_entry = tiff_entry_offset(&overflow, endian, 256);
        let height_entry = tiff_entry_offset(&overflow, endian, 257);
        write_tiff_u32(&mut overflow, width_entry + 8, u32::MAX, endian);
        write_tiff_u32(&mut overflow, height_entry + 8, u32::MAX, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&overflow).is_err());

        for padding in 1..=MAX_TIFF_TRAILING_ZERO_PADDING {
            let mut padded = valid.clone();
            padded.extend(std::iter::repeat_n(0, padding));
            assert_eq!(
                parse_tiff_rgb_u8_contiguous(&padded)
                    .expect("bounded zero terminal padding is inert")
                    .samples,
                samples
            );
        }
        let mut non_zero_trailing = valid.clone();
        non_zero_trailing.push(1);
        assert!(parse_tiff_rgb_u8_contiguous(&non_zero_trailing).is_err());
        let mut oversized_trailing = valid;
        oversized_trailing.extend(std::iter::repeat_n(0, MAX_TIFF_TRAILING_ZERO_PADDING + 1));
        assert!(parse_tiff_rgb_u8_contiguous(&oversized_trailing).is_err());
    }

    #[test]
    fn rejects_unsupported_tiff_pixel_models() {
        let endian = TiffEndian::Big;
        let samples = rgb_gradient(2, 2);
        let valid = tiff_rgb(2, 2, &samples, endian, 2, false);
        for (tag, value) in [(259, 5), (262, 3), (277, 4), (284, 2)] {
            let mut malformed = valid.clone();
            let entry = tiff_entry_offset(&malformed, endian, tag);
            write_tiff_u16(&mut malformed, entry + 8, value, endian);
            assert!(
                parse_tiff_rgb_u8_contiguous(&malformed).is_err(),
                "tag {tag} value {value} must be rejected"
            );
        }
        let mut non_u8 = valid;
        let bits_entry = tiff_entry_offset(&non_u8, endian, 258);
        let bits = tiff_u32(&non_u8, bits_entry + 8, endian).unwrap() as usize;
        write_tiff_u16(&mut non_u8, bits, 16, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&non_u8).is_err());

        for unsupported_tag in [320, 338] {
            let mut tagged = tiff_rgb(2, 2, &samples, endian, 2, false);
            let planar = tiff_entry_offset(&tagged, endian, 284);
            write_tiff_u16(&mut tagged, planar, unsupported_tag, endian);
            assert!(parse_tiff_rgb_u8_contiguous(&tagged).is_err());
        }
    }

    #[test]
    fn rejects_invalid_lzw_predictor_and_inert_metadata_shapes() {
        let endian = TiffEndian::Little;
        let samples = rgb_gradient(4, 3);
        let (valid, _, _) = tiff_rgb_lzw(4, 3, &samples, endian, 2, false, None);
        let predictor = tiff_entry_offset(&valid, endian, 317);
        let compression = tiff_entry_offset(&valid, endian, 259);

        let mut wrong_predictor = valid.clone();
        write_tiff_u16(&mut wrong_predictor, predictor + 8, 1, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&wrong_predictor).is_err());

        let mut missing_predictor = valid.clone();
        write_tiff_u16(&mut missing_predictor, predictor, 274, endian);
        write_tiff_u16(&mut missing_predictor, predictor + 8, 1, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&missing_predictor).is_err());

        let mut illegal_uncompressed_predictor = valid.clone();
        write_tiff_u16(
            &mut illegal_uncompressed_predictor,
            compression + 8,
            1,
            endian,
        );
        assert!(parse_tiff_rgb_u8_contiguous(&illegal_uncompressed_predictor).is_err());

        let photoshop = tiff_entry_offset(&valid, endian, 34377);
        let document = tiff_entry_offset(&valid, endian, 37724);
        let mut wrong_type = valid.clone();
        write_tiff_u16(&mut wrong_type, photoshop + 2, 7, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&wrong_type).is_err());

        let mut empty_metadata = valid.clone();
        write_tiff_u32(&mut empty_metadata, photoshop + 4, 0, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&empty_metadata).is_err());

        let mut truncated_metadata = valid.clone();
        write_tiff_u32(&mut truncated_metadata, document + 8, u32::MAX, endian);
        assert!(parse_tiff_rgb_u8_contiguous(&truncated_metadata).is_err());

        let document_offset = tiff_u32(&valid, document + 8, endian).unwrap();
        let mut overlapping_metadata = valid;
        write_tiff_u32(
            &mut overlapping_metadata,
            photoshop + 8,
            document_offset,
            endian,
        );
        assert!(parse_tiff_rgb_u8_contiguous(&overlapping_metadata).is_err());
    }

    #[test]
    fn rendered_comparison_maps_channel_precision_to_eight_bits() {
        // 255 * x / (2^B - 1), rounded with halves upwards: 8 / 4095 lies
        // just below one half of an 8-bit step and 9 / 4095 just above it.
        let render = |bits: u8, values: &[u16]| {
            let format = SampleFormat::with_byte_order(
                bits,
                false,
                (bits > 8).then_some(SampleEndian::Little),
            )
            .unwrap();
            let samples = values
                .iter()
                .flat_map(|value| value.to_le_bytes()[..format.bytes_per_sample()].to_vec())
                .collect::<Vec<_>>();
            project_to_srgb_u8(&samples, format, 1)
        };
        assert_eq!(
            render(12, &[0, 8, 9, 2048, 4095]).unwrap(),
            [0, 0, 0, 0, 0, 0, 1, 1, 1, 128, 128, 128, 255, 255, 255]
        );
        assert_eq!(render(1, &[0, 1]).unwrap(), [0, 0, 0, 255, 255, 255]);
        assert_eq!(render(8, &[7]).unwrap(), [7, 7, 7]);
        assert!(render(12, &[4096]).is_err());
    }

    #[test]
    fn parses_only_exact_eight_bit_binary_pgm() {
        let mut pgm = b"P5\n# project-authored\n3 2\n255\n".to_vec();
        pgm.extend_from_slice(&[0, 1, 2, 253, 254, 255]);
        assert_eq!(
            parse_pgm_grey_u8(&pgm).unwrap(),
            (3, 2, [0, 1, 2, 253, 254, 255].as_slice())
        );
        let mut short = pgm.clone();
        short.pop();
        assert!(parse_pgm_grey_u8(&short).is_err());
        let mut long = pgm.clone();
        long.push(0);
        assert!(parse_pgm_grey_u8(&long).is_err());
        assert!(parse_pgm_grey_u8(b"P5 3 2 65535\n\0\0").is_err());
        assert!(parse_pgm_grey_u8(b"P2 1 1 255\n0").is_err());
        assert!(parse_pgm_grey_u8(b"P5 0 1 255\n").is_err());
        assert!(parse_pgm_grey_u8(b"P5 1 1 255").is_err());
    }

    #[test]
    fn compares_jph_components_and_rendering_with_their_references() {
        let width = 4;
        let height = 3;
        let samples = rgb_gradient(width, height);
        let info = ImageInfo::new(
            width,
            height,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let jph = encode_htj2k_jph(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: width as usize * 3,
            },
            &Htj2kEncodeOptions::default(),
        )
        .unwrap();
        let tiff = tiff_rgb(width, height, &samples, TiffEndian::Little, height, false);
        assert_eq!(
            compare_rendered_jp2_to_tiff(&jph, &tiff, rendered_contract(width, height, 0))
                .unwrap()
                .peak_error,
            0
        );
        let contract = |component, limit| ComponentPgmContract {
            component,
            width,
            height,
            peak_error_limit: limit,
            general_only: false,
            max_threads: None,
        };
        for component in 0..3_u16 {
            let mut pgm = format!("P5 {width} {height} 255\n").into_bytes();
            pgm.extend(
                samples
                    .iter()
                    .skip(usize::from(component))
                    .step_by(3)
                    .copied(),
            );
            assert_eq!(
                compare_component_to_pgm(&jph, &pgm, contract(component, 0)).unwrap(),
                ComparisonOutcome::Compared(RenderedErrorAggregates {
                    samples: u64::from(width * height),
                    peak_error: 0,
                    route: DecodeRoute::GeneralPart1,
                })
            );
            // Forced onto the general Part 1 path, which serves it anyway,
            // the same component compares equal and names that path.
            assert_eq!(
                compare_component_to_pgm(
                    &jph,
                    &pgm,
                    ComponentPgmContract {
                        general_only: true,
                        max_threads: None,
                        ..contract(component, 0)
                    }
                )
                .unwrap(),
                ComparisonOutcome::Compared(RenderedErrorAggregates {
                    samples: u64::from(width * height),
                    peak_error: 0,
                    route: DecodeRoute::GeneralPart1,
                })
            );
        }
        let mut pgm = format!("P5 {width} {height} 255\n").into_bytes();
        pgm.extend(samples.iter().step_by(3).map(|value| value ^ 1));
        assert_eq!(
            compare_component_to_pgm(&jph, &pgm, contract(0, 0)).unwrap(),
            ComparisonOutcome::Compared(RenderedErrorAggregates {
                samples: u64::from(width * height),
                peak_error: 1,
                route: DecodeRoute::GeneralPart1,
            })
        );
        assert!(compare_component_to_pgm(&jph, &pgm, contract(3, 0)).is_err());
        assert!(
            compare_component_to_pgm(
                &jph,
                &pgm,
                ComponentPgmContract {
                    width: width + 1,
                    ..contract(0, 0)
                }
            )
            .unwrap_err()
            .contains("PGM metadata")
        );
        let j2k = generate_rgb(width, height, OutputFormat::J2kCodestream).unwrap();
        assert!(
            compare_component_to_pgm(&j2k, &pgm, contract(0, 0))
                .unwrap_err()
                .contains("not JP2 or JPH")
        );
        assert!(validate_component_pgm_contract(contract(0, 256)).is_err());
    }

    #[test]
    fn rendered_worker_rejects_decoded_model_mismatch_and_scrubs_open_paths() {
        let width = 2;
        let height = 2;
        let reference = tiff_rgb(
            width,
            height,
            &rgb_gradient(width, height),
            TiffEndian::Little,
            height,
            false,
        );
        let greyscale = grayscale_gradient(width, height);
        let info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let jp2 = encode(
            ImageView::Interleaved {
                info: &info,
                samples: &greyscale,
                stride_bytes: width as usize,
            },
            &EncodeOptions::default(),
        )
        .unwrap();
        let aggregates =
            compare_rendered_jp2_to_tiff(&jp2, &reference, rendered_contract(width, height, 255))
                .expect("greyscale renders into R, G and B");
        assert_eq!(aggregates.samples, u64::from(width) * u64::from(height) * 3);
        let replicated = greyscale
            .iter()
            .flat_map(|grey| [*grey; 3])
            .collect::<Vec<_>>();
        let exact = tiff_rgb(
            width,
            height,
            &replicated,
            TiffEndian::Little,
            height,
            false,
        );
        assert_eq!(
            compare_rendered_jp2_to_tiff(&jp2, &exact, rendered_contract(width, height, 0))
                .unwrap()
                .peak_error,
            0
        );

        // An enumerated colourspace that Part 1 does not define is a typed
        // refusal, reported as such rather than as a comparison.
        let mut unknown = jp2.clone();
        let colour = unknown
            .windows(4)
            .position(|window| window == b"colr")
            .expect("synthetic JP2 has a colour specification")
            + 4;
        assert_eq!(unknown[colour], 1);
        unknown[colour + 3..colour + 7].copy_from_slice(&12_u32.to_be_bytes());
        assert!(matches!(
            compare_rendered_to_tiff(&unknown, &exact, rendered_contract(width, height, 0)),
            Ok(ComparisonOutcome::Refused(
                UnsupportedFeature::ColorModel,
                _
            ))
        ));

        let absent = Path::new("/project-authored/secret/absent.jp2");
        let diagnostic = read_bounded_scrubbed(absent, MAX_INPUT_BYTES, "input").unwrap_err();
        assert_eq!(diagnostic, "cannot open input");
        assert!(!diagnostic.contains("secret"));
    }

    #[test]
    fn codestream_domain_comparisons_never_use_the_image_domain_full_decode() {
        let width = 5;
        let height = 4;
        let samples = rgb_gradient(width, height);
        let codestream = generate_rgb(width, height, OutputFormat::J2kCodestream)
            .expect("synthetic RGB encodes");
        let red = samples.iter().step_by(3).copied().collect::<Vec<_>>();
        // Image component zero is the red plane, from the full decode.
        let (image, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &red),
            ComparisonContract {
                all_components: true,
                ..contract(width, height)
            },
        )
        .expect("image-domain comparison succeeds");
        assert_eq!((image.peak_error, route), (0, "general-part1"));
        // A full-resolution codestream-domain comparison goes through the
        // partial decoder, whose component zero precedes the inverse RCT:
        // the first output of the forward RCT (ISO/IEC 15444-1:2024 G.2.1,
        // page 154), which DC level shifting (G.1) leaves unchanged.
        let luma = samples
            .chunks(3)
            .map(|rgb| {
                let sum = u32::from(rgb[0]) + 2 * u32::from(rgb[1]) + u32::from(rgb[2]);
                u8::try_from(sum / 4).unwrap()
            })
            .collect::<Vec<_>>();
        assert_ne!(luma, red);
        let (codestream_domain, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &luma),
            ComparisonContract {
                before_component_transform: true,
                ..contract(width, height)
            },
        )
        .expect("codestream-domain comparison succeeds");
        assert_eq!(route, "general-part1");
        assert_eq!(codestream_domain.peak_error, 0);
    }

    #[test]
    fn codestream_domain_comparisons_without_a_component_transform_use_the_full_decoder() {
        let width = 6;
        let height = 5;
        let codestream = generate_grayscale_j2k(width, height).expect("synthetic grey encodes");
        let reference = pgx(width, height, &grayscale_gradient(width, height));
        let (image, image_route) =
            compare_j2k_to_pgx(&codestream, &reference, contract(width, height))
                .expect("image-domain comparison succeeds");
        let (codestream_domain, route) = compare_j2k_to_pgx(
            &codestream,
            &reference,
            ComparisonContract {
                before_component_transform: true,
                ..contract(width, height)
            },
        )
        .expect("codestream-domain comparison succeeds");
        assert_eq!(route, "general-part1");
        assert_eq!(route, image_route);
        assert_eq!((image.peak_error, codestream_domain.peak_error), (0, 0));
    }

    #[test]
    fn compares_one_image_component_of_an_all_component_decode() {
        let width = 5;
        let height = 4;
        let samples = rgb_gradient(width, height);
        let codestream = generate_rgb(width, height, OutputFormat::J2kCodestream)
            .expect("synthetic RGB encodes");
        let green = samples
            .iter()
            .skip(1)
            .step_by(3)
            .copied()
            .collect::<Vec<_>>();
        let (aggregates, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &green),
            ComparisonContract {
                component: 1,
                all_components: true,
                ..contract(width, height)
            },
        )
        .expect("all-component comparison succeeds");
        assert_eq!(aggregates.peak_error, 0);
        assert_eq!(aggregates.samples, u64::from(width * height));
        assert_eq!(route, "general-part1");
        assert!(
            compare_j2k_to_pgx(
                &codestream,
                &pgx(width, height, &green),
                ComparisonContract {
                    component: 3,
                    all_components: true,
                    ..contract(width, height)
                },
            )
            .is_err(),
            "a component the image does not have is refused"
        );

        let arguments = |extra: &[&str]| {
            let mut arguments = vec!["in.j2k", "ref.pgx", "--component", "1"];
            arguments.extend_from_slice(extra);
            arguments.extend_from_slice(&[
                "--full-component",
                "--resolution-reduction",
                "0",
                "--output-origin-x",
                "0",
                "--output-origin-y",
                "0",
                "--width",
                "5",
                "--height",
                "4",
                "--bits-per-sample",
                "8",
                "--unsigned",
                "--peak-error-limit",
                "0",
                "--mean-squared-error-limit",
                "0.0",
            ]);
            arguments
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        };
        let (_, _, parsed) =
            parse_comparison_arguments(arguments(&["--all-components"])).expect("flag parses");
        assert!(parsed.all_components);
        let (_, _, parsed) = parse_comparison_arguments(arguments(&[])).expect("default parses");
        assert!(!parsed.all_components);
        assert!(
            parse_comparison_arguments(arguments(&["--all-components", "--all-components"]))
                .is_err()
        );
        assert!(!parsed.before_component_transform);
        let (_, _, parsed) =
            parse_comparison_arguments(arguments(&["--before-component-transform"]))
                .expect("flag parses");
        assert!(parsed.before_component_transform);
        assert!(
            parse_comparison_arguments(arguments(&[
                "--before-component-transform",
                "--before-component-transform"
            ]))
            .is_err()
        );
        assert!(
            parse_comparison_arguments(arguments(&[
                "--all-components",
                "--before-component-transform"
            ]))
            .is_err(),
            "a codestream-domain comparison requests its component alone"
        );
        assert!(!parsed.caller_owned_output);
        let (_, _, parsed) =
            parse_comparison_arguments(arguments(&["--caller-owned-output"])).expect("flag parses");
        assert!(parsed.caller_owned_output);
        assert!(
            parse_comparison_arguments(arguments(&[
                "--caller-owned-output",
                "--caller-owned-output"
            ]))
            .is_err()
        );
        assert!(!parsed.general_only);
        let (_, _, parsed) =
            parse_comparison_arguments(arguments(&["--general-only"])).expect("flag parses");
        assert!(parsed.general_only);
        assert!(
            parse_comparison_arguments(arguments(&["--general-only", "--general-only"])).is_err()
        );
        assert!(
            parse_comparison_arguments(arguments(&["--general-only", "--caller-owned-output"]))
                .is_err(),
            "a general-only comparison does not decode into caller-owned planes"
        );
        assert_eq!(parsed.max_threads, None);
        let (_, _, parsed) = parse_comparison_arguments(arguments(&["--max-threads", "8"]))
            .expect("thread limit parses");
        assert_eq!(parsed.max_threads, Some(8));
        for refused in [
            &["--max-threads", "0"][..],
            &["--max-threads"],
            &["--max-threads", "2", "--max-threads", "2"],
        ] {
            assert!(parse_comparison_arguments(arguments(refused)).is_err());
        }
    }

    #[test]
    fn general_only_comparisons_decode_through_the_general_path_alone() {
        let width = 4;
        let height = 3;
        let samples = grayscale_gradient(width, height);
        let codestream = generate_grayscale_j2k(width, height).expect("synthetic J2K encodes");
        let general = |contract: ComparisonContract| ComparisonContract {
            general_only: true,
            max_threads: None,
            ..contract
        };
        // A full-component comparison, ordinary and general-only.
        let reference = pgx(width, height, &samples);
        let (established, route) =
            compare_j2k_to_pgx(&codestream, &reference, contract(width, height))
                .expect("established comparison succeeds");
        assert_eq!(route, "general-part1");
        let (forced, route) =
            compare_j2k_to_pgx(&codestream, &reference, general(contract(width, height)))
                .expect("general-only comparison succeeds");
        assert_eq!(route, "general-part1");
        assert_eq!(forced, established);
        // A window and a reduction keep their geometry on the general path.
        let window = ComparisonContract {
            output_window: true,
            output_origin_x: 1,
            output_origin_y: 1,
            ..contract(2, 2)
        };
        let expected = vec![samples[5], samples[6], samples[9], samples[10]];
        let (forced, route) =
            compare_j2k_to_pgx(&codestream, &pgx(2, 2, &expected), general(window))
                .expect("general-only window succeeds");
        assert_eq!((forced.peak_error, route), (0, "general-part1"));
        // The thread limit reaches the decode: eight threads compare as one,
        // and a limit of zero, which the parser refuses, fails the decode.
        let threaded = |threads| ComparisonContract {
            max_threads: Some(threads),
            ..general(window)
        };
        assert_eq!(
            compare_j2k_to_pgx(&codestream, &pgx(2, 2, &expected), threaded(8)),
            Ok((forced, "general-part1"))
        );
        assert!(compare_j2k_to_pgx(&codestream, &pgx(2, 2, &expected), threaded(0)).is_err());
        let larger_samples = grayscale_gradient(16, 12);
        let larger_info = ImageInfo::new(
            16,
            12,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let larger = encode(
            ImageView::Interleaved {
                info: &larger_info,
                samples: &larger_samples,
                stride_bytes: 16,
            },
            &EncodeOptions::default()
                .with_format(OutputFormat::J2kCodestream)
                .with_decomposition_levels(2),
        )
        .expect("synthetic J2K encodes");
        let reduced = ComparisonContract {
            resolution_reduction: 1,
            ..contract(8, 6)
        };
        let reference = pgx(8, 6, &grayscale_gradient(8, 6));
        let (established, _) = compare_j2k_to_pgx(&larger, &reference, reduced)
            .expect("established reduction succeeds");
        let (forced, route) = compare_j2k_to_pgx(&larger, &reference, general(reduced))
            .expect("general-only reduction succeeds");
        assert_eq!(route, "general-part1");
        assert_eq!(forced, established);

        // In both component domains of an RGB codestream with the
        // reversible component transform.
        let samples = rgb_gradient(width, height);
        let codestream = generate_rgb(width, height, OutputFormat::J2kCodestream)
            .expect("synthetic RGB encodes");
        let red = samples.iter().step_by(3).copied().collect::<Vec<_>>();
        let (image, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &red),
            general(ComparisonContract {
                all_components: true,
                ..contract(width, height)
            }),
        )
        .expect("general-only image-domain comparison succeeds");
        assert_eq!((image.peak_error, route), (0, "general-part1"));
        let luma = samples
            .chunks(3)
            .map(|rgb| {
                let sum = u32::from(rgb[0]) + 2 * u32::from(rgb[1]) + u32::from(rgb[2]);
                u8::try_from(sum / 4).unwrap()
            })
            .collect::<Vec<_>>();
        let (codestream_domain, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &luma),
            general(ComparisonContract {
                before_component_transform: true,
                ..contract(width, height)
            }),
        )
        .expect("general-only codestream-domain comparison succeeds");
        assert_eq!((codestream_domain.peak_error, route), (0, "general-part1"));
        // A request the general path refuses fails; nothing else serves it.
        let error = compare_j2k_to_pgx(
            &codestream,
            &pgx(width, height, &luma),
            general(ComparisonContract {
                component: 1,
                before_component_transform: true,
                ..contract(width, height)
            }),
        )
        .unwrap_err();
        assert!(error.starts_with("decode failed"), "{error}");
        assert!(
            validate_contract(ComparisonContract {
                caller_owned_output: true,
                ..general(contract(width, height))
            })
            .is_err()
        );
    }

    #[test]
    fn general_only_rendering_uses_the_general_presentation_alone() {
        let width = 3;
        let height = 5;
        let samples = rgb_gradient(width, height);
        let tiff = tiff_rgb(width, height, &samples, TiffEndian::Little, height, false);
        let jp2 = generate_rgb(width, height, OutputFormat::Jp2).expect("synthetic JP2 encodes");
        let general = RenderedComparisonContract {
            general_only: true,
            max_threads: None,
            ..rendered_contract(width, height, 0)
        };
        let established =
            compare_rendered_jp2_to_tiff(&jp2, &tiff, rendered_contract(width, height, 0))
                .expect("established rendering succeeds");
        assert_eq!(established.route, DecodeRoute::GeneralPart1);
        let forced =
            compare_rendered_jp2_to_tiff(&jp2, &tiff, general).expect("general rendering succeeds");
        assert_eq!(forced.route, DecodeRoute::GeneralPart1);
        assert_eq!(
            (forced.samples, forced.peak_error),
            (established.samples, 0)
        );
        let j2k = generate_rgb(width, height, OutputFormat::J2kCodestream)
            .expect("synthetic J2K encodes");
        assert!(
            compare_rendered_jp2_to_tiff(&j2k, &tiff, general)
                .unwrap_err()
                .contains("not JP2")
        );
        let arguments = |extra: &[&str]| {
            [
                "in.jp2",
                "ref.tif",
                "--width",
                "3",
                "--height",
                "5",
                "--components",
                "3",
            ]
            .iter()
            .chain(["--peak-error-limit", "0"].iter())
            .chain(extra)
            .map(OsString::from)
            .collect::<Vec<_>>()
        };
        assert!(
            !parse_rendered_comparison_arguments(arguments(&[]))
                .unwrap()
                .2
                .general_only
        );
        assert!(
            parse_rendered_comparison_arguments(arguments(&["--general-only"]))
                .unwrap()
                .2
                .general_only
        );
        assert!(
            parse_rendered_comparison_arguments(arguments(&["--general-only", "--general-only"]))
                .is_err()
        );
        assert_eq!(
            parse_rendered_comparison_arguments(arguments(&["--max-threads", "8"]))
                .unwrap()
                .2
                .max_threads,
            Some(8)
        );
        assert!(parse_rendered_comparison_arguments(arguments(&["--max-threads", "0"])).is_err());
        let arguments = |extra: &[&str]| {
            [
                "in.jph",
                "ref.pgm",
                "--component",
                "0",
                "--width",
                "3",
                "--height",
                "5",
            ]
            .iter()
            .chain(["--peak-error-limit", "0"].iter())
            .chain(extra)
            .map(OsString::from)
            .collect::<Vec<_>>()
        };
        assert!(
            !parse_component_pgm_arguments(arguments(&[]))
                .unwrap()
                .2
                .general_only
        );
        assert!(
            parse_component_pgm_arguments(arguments(&["--general-only"]))
                .unwrap()
                .2
                .general_only
        );
        assert!(
            parse_component_pgm_arguments(arguments(&["--general-only", "--general-only"]))
                .is_err()
        );
        assert_eq!(
            parse_component_pgm_arguments(arguments(&["--max-threads", "8"]))
                .unwrap()
                .2
                .max_threads,
            Some(8)
        );
        assert!(parse_component_pgm_arguments(arguments(&["--max-threads", "0"])).is_err());
    }

    #[test]
    fn compares_an_explicit_project_authored_output_window() {
        let source_width = 4;
        let source_height = 3;
        let samples = grayscale_gradient(source_width, source_height);
        let codestream =
            generate_grayscale_j2k(source_width, source_height).expect("synthetic J2K encodes");
        let expected = vec![samples[5], samples[6], samples[9], samples[10]];
        let (aggregates, route) = compare_j2k_to_pgx(
            &codestream,
            &pgx(2, 2, &expected),
            ComparisonContract {
                output_window: true,
                output_origin_x: 1,
                output_origin_y: 1,
                ..contract(2, 2)
            },
        )
        .expect("synthetic output-window comparison succeeds");
        assert_eq!(route, "general-part1");
        assert_eq!(aggregates.peak_error, 0);
        assert_eq!(aggregates.mean_squared_error, 0.0);
        // One component and no component transform: the two domains agree.
        assert_eq!(
            compare_j2k_to_pgx(
                &codestream,
                &pgx(2, 2, &expected),
                ComparisonContract {
                    before_component_transform: true,
                    output_window: true,
                    output_origin_x: 1,
                    output_origin_y: 1,
                    ..contract(2, 2)
                },
            ),
            Ok((aggregates, route))
        );
    }

    #[test]
    fn caller_owned_output_serves_partial_comparisons_only() {
        let source_width = 4;
        let source_height = 3;
        let samples = grayscale_gradient(source_width, source_height);
        let codestream =
            generate_grayscale_j2k(source_width, source_height).expect("synthetic J2K encodes");
        let window = |caller_owned_output: bool, reference: &[u8]| {
            compare_j2k_to_pgx_reporting_output(
                &codestream,
                &pgx(2, 2, reference),
                ComparisonContract {
                    caller_owned_output,
                    output_window: true,
                    output_origin_x: 1,
                    output_origin_y: 1,
                    ..contract(2, 2)
                },
            )
        };
        let expected = vec![samples[5], samples[6], samples[9], samples[10]];
        let (owned, owned_route, owned_output) =
            window(false, &expected).expect("owned window comparison succeeds");
        assert!(!owned_output);
        assert_eq!(
            window(true, &expected),
            Ok((owned, owned_route, true)),
            "caller-owned planes give the owned decode's aggregates and route"
        );
        let mut changed = expected.clone();
        changed[3] = changed[3].saturating_add(2);
        let (mismatch, _, caller_owned) =
            window(true, &changed).expect("caller-owned mismatch produces aggregates");
        assert!(caller_owned);
        assert_eq!(mismatch.peak_error, 2);

        // A comparison that the full decoder serves is unaffected.
        let reference = pgx(source_width, source_height, &samples);
        let full = compare_j2k_to_pgx_reporting_output(
            &codestream,
            &reference,
            contract(source_width, source_height),
        )
        .expect("full comparison succeeds");
        assert_eq!(
            compare_j2k_to_pgx_reporting_output(
                &codestream,
                &reference,
                ComparisonContract {
                    caller_owned_output: true,
                    ..contract(source_width, source_height)
                },
            ),
            Ok(full)
        );
        assert!(!full.2);
    }

    #[test]
    fn rejects_malformed_or_unbounded_comparison_inputs() {
        assert!(parse_pgx(b"PG ML + 8 1 1\n").is_err());
        assert!(parse_pgx(b"PG ML -4 1 1\n\x0f").is_err());
        assert!(parse_pgx(b"PG\tML -4 1 1\n\xff").is_err());
        assert!(parse_pgx(b"PG ML - 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML +-4 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML --4 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML +x 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG  ML 8 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML 8  1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML   8 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML  +8 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML  -8 1 1\n\x00").is_err());
        assert!(parse_pgx(b"PG ML +17 1 1\n\x00\x00\x01").is_err());
        assert!(
            validate_contract(ComparisonContract {
                width: 0,
                ..contract(1, 1)
            })
            .is_err()
        );
        validate_contract(ComparisonContract {
            resolution_reduction: 5,
            output_window: true,
            ..contract(1, 1)
        })
        .expect("output-window comparison admits five reduced levels");
        assert!(
            validate_contract(ComparisonContract {
                resolution_reduction: 6,
                output_window: true,
                ..contract(1, 1)
            })
            .is_err()
        );
        validate_contract(ComparisonContract {
            resolution_reduction: 5,
            ..contract(1, 1)
        })
        .expect("full-component comparison admits five reduced levels");
        assert!(
            validate_contract(ComparisonContract {
                resolution_reduction: 6,
                ..contract(1, 1)
            })
            .is_err()
        );
        assert!(
            validate_contract(ComparisonContract {
                resolution_reduction: 1,
                output_window: true,
                output_origin_x: u32::MAX,
                ..contract(1, 1)
            })
            .is_err()
        );
        assert!(
            validate_contract(ComparisonContract {
                mean_squared_error_limit: f64::INFINITY,
                ..contract(1, 1)
            })
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn inspect_preserves_non_utf8_unix_paths() {
        use std::os::unix::ffi::OsStringExt;

        let mut filename = format!("emuella-j2k-cli-{}-", std::process::id()).into_bytes();
        filename.push(0xff);
        filename.extend_from_slice(b".j2k");
        let path = std::env::temp_dir().join(OsString::from_vec(filename));
        let codestream = generate_grayscale_j2k(2, 2).expect("synthetic J2K encodes");
        fs::write(&path, codestream).expect("synthetic J2K fixture is written");
        let result = run_arguments(vec![
            OsString::from("inspect"),
            path.clone().into_os_string(),
        ]);
        fs::remove_file(&path).expect("synthetic J2K fixture is removed");
        result.expect("inspect accepts a native non-UTF-8 path");
    }
}
