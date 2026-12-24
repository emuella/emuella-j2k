//! `measure-jpx`: what a JPX file breaks, and how far each picture is from its
//! TIFF reference. Like `measure-pgx`, it takes no limit and returns no
//! verdict.

pub(crate) mod tiff;

use super::{
    MAX_COMPARISON_SAMPLES, MAX_INPUT_BYTES, MAX_REFERENCE_BYTES, compare_samples,
    comparison_limits, decoded_logical_samples, parse_max_threads, read_bounded_scrubbed,
    report_refusal, usage,
};
use emuella_j2k_core::{
    ComponentLayout, ComponentSelection, DecodeMode, DecodeOptions, Image, ImageData, J2kError,
    JpxChannelDefinition, JpxChannelFormat, JpxColorMethod, JpxDeparture, JpxFile, JpxLimits,
    UnsupportedFeature, decode, decode_jpx_layer, read_jpx, read_jpx_codestream,
};
use std::ffi::OsString;
use std::path::PathBuf;
use tiff::Reference;

const MAX_PICTURES: usize = 16;

#[derive(Debug, PartialEq)]
struct Arguments {
    max_threads: Option<usize>,
    input: PathBuf,
    /// The reference of each compositing layer, where it has one.
    references: Vec<Option<PathBuf>>,
}

fn parse_arguments(arguments: Vec<OsString>) -> Result<Arguments, String> {
    let mut arguments = arguments.into_iter().peekable();
    let max_threads = arguments
        .next_if(|argument| argument == "--max-threads")
        .map(|_| {
            let value = arguments.next().and_then(|value| value.into_string().ok());
            parse_max_threads(&value.ok_or("--max-threads requires a value")?)
        })
        .transpose()?;
    let input = arguments.next().ok_or_else(|| usage().to_owned())?.into();
    let references: Vec<_> = arguments
        .map(|argument| (argument != "-").then(|| argument.into()))
        .collect();
    if !(1..=MAX_PICTURES).contains(&references.len()) {
        return Err(format!(
            "measure-jpx takes a reference, or -, for each of 1 to {MAX_PICTURES} pictures"
        ));
    }
    Ok(Arguments {
        max_threads,
        input,
        references,
    })
}

/// The channels of a picture, each with all of its samples.
#[derive(Debug, PartialEq)]
pub(crate) enum Samples {
    Integers(Vec<Vec<i64>>),
    Numbers(Vec<Vec<f64>>),
}

/// A compositing layer of one codestream, as its headers describe it, with the
/// samples that a reference is compared with. Those of an integer layer are
/// the rendered ones. Rendering clips floating-point ones to the nominal
/// range, so those are the codestream's own, widened.
#[derive(Debug, PartialEq)]
struct Picture {
    codestream: usize,
    width: u32,
    height: u32,
    bits_per_sample: u8,
    signed: bool,
    colour_space: &'static str,
    samples: Samples,
}

#[derive(Debug, PartialEq)]
struct ChannelErrors {
    picture: usize,
    reference: usize,
    channel: usize,
    samples: u64,
    peak_error: f64,
    mean_squared_error: f64,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Measured {
        pictures: Vec<Picture>,
        references: Vec<Option<Reference>>,
        /// Every picture against every reference of its size and its kind of
        /// sample. A mapping that was only inferred can so be tested.
        errors: Vec<ChannelErrors>,
    },
    /// The codec does not give what the file asks for.
    Refused(UnsupportedFeature, String),
}

#[derive(Debug)]
enum Failure {
    Codec(J2kError),
    Other(String),
}

impl From<J2kError> for Failure {
    fn from(error: J2kError) -> Self {
        Self::Codec(error)
    }
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl From<&str> for Failure {
    fn from(error: &str) -> Self {
        Self::Other(error.to_owned())
    }
}

/// The number that an IEEE 60559 binary16 has, which binary64 holds exactly.
fn half(bits: u16) -> Result<f64, String> {
    let mantissa = f64::from(bits & 0x3ff);
    let magnitude = match i32::from(bits >> 10 & 0x1f) {
        0 => mantissa * 2_f64.powi(-24),
        31 => return Err("a decoded sample is infinite or not a number".to_owned()),
        exponent => (1024.0 + mantissa) * 2_f64.powi(exponent - 25),
    };
    Ok(if bits & 0x8000 == 0 {
        magnitude
    } else {
        -magnitude
    })
}

/// The samples of `image`, which must have this many planes of this form.
fn channels(
    image: Image,
    count: usize,
    (width, height): (u32, u32),
    (bits_per_sample, signed): (u8, bool),
) -> Result<Vec<Vec<i64>>, String> {
    let ImageData::Planes(planes) = image.data else {
        return Err("decode did not produce planes".to_owned());
    };
    if planes.len() != count || image.component_info.len() != count {
        return Err(format!(
            "decode did not produce {count} planes for {count} channels"
        ));
    }
    let points = u64::from(width) * u64::from(height);
    planes
        .iter()
        .zip(&image.component_info)
        .map(|(plane, info)| {
            let format = info.sample_format;
            if (info.width, info.height) != (width, height)
                || (format.bits_per_sample, format.signed) != (bits_per_sample, signed)
            {
                return Err("a plane is not of the picture's size and format".to_owned());
            }
            let samples = decoded_logical_samples(plane, format)?;
            if samples.len() as u64 != points {
                return Err("a plane does not have a sample for each point".to_owned());
            }
            Ok(samples)
        })
        .collect()
}

fn picture(file: &JpxFile<'_>, layer: usize, options: &DecodeOptions) -> Result<Picture, Failure> {
    let [codestream] = file.layer_codestreams(layer)[..] else {
        return Err("a picture is not of one codestream".into());
    };
    let header = file.image_header(codestream).ok_or("no Image Header box")?;
    let size = (header.width, header.height);
    let format = file
        .component_format(codestream, 0)
        .ok_or("no format of the first component")?;
    let form = (format.bits_per_sample, format.signed);
    // With another specification, the layer might be rendered from that one.
    let [specification] = file.color_specifications(layer) else {
        return Err("a picture does not have one colour specification".into());
    };
    let (colour_space, count) = match &specification.method {
        JpxColorMethod::Enumerated { space: 16, .. } => ("srgb", 3),
        JpxColorMethod::Enumerated { space: 17, .. } => ("greyscale", 1),
        _ => return Err("a picture is neither in sRGB nor greyscale by number".into()),
    };
    if usize::from(header.components) != count || file.component_mapping(codestream).is_some() {
        return Err("the components of a picture are not its colours".into());
    }
    let formats = file.pixel_formats(layer).unwrap_or(&[]);
    let half_float = JpxChannelFormat::FloatingPoint { mantissa_bits: 10 };
    let floating = !formats.is_empty() && formats.iter().all(|one| one.format == half_float);
    if floating && (formats.len() != count || format.bits_per_sample != 16)
        || !floating
            && formats
                .iter()
                .any(|one| one.format != JpxChannelFormat::Integer)
    {
        return Err("a picture has neither integers nor half floats alone".into());
    }
    // Rendering puts the colours in order. The samples of a codestream are taken
    // as they are, so their order must be that.
    let in_order = file.channel_definitions(layer).is_none_or(|definitions| {
        let colour = |channel| JpxChannelDefinition::new(channel, 0, channel + 1);
        definitions.len() == count
            && (0..count as u16).all(|channel| definitions.contains(&colour(channel)))
    });
    if floating && (file.opacity(layer).is_some() || !in_order) {
        return Err("the half floats of a picture are not its colours in order".into());
    }

    let rendered = decode_jpx_layer(file, layer, options)?;
    if (rendered.info.width, rendered.info.height) != size {
        return Err("a rendered layer is not of the picture's size".into());
    }
    let samples = if floating {
        let components = options
            .clone()
            .with_mode(DecodeMode::Components)
            .with_requested_components(ComponentSelection::All);
        let image = decode(&read_jpx_codestream(file, codestream)?, &components)?;
        let numbers = |channel: Vec<i64>| {
            // The bits of the sample, whatever its sign.
            channel
                .into_iter()
                .map(|sample| half(sample as u16))
                .collect()
        };
        let channels = channels(image, count, size, form)?.into_iter().map(numbers);
        Samples::Numbers(channels.collect::<Result<_, String>>()?)
    } else {
        Samples::Integers(channels(rendered, count, size, form)?)
    };
    Ok(Picture {
        codestream,
        width: size.0,
        height: size.1,
        bits_per_sample: form.0,
        signed: form.1,
        colour_space,
        samples,
    })
}

/// Samples, peak absolute error and mean-squared error. Neither side is
/// clipped, rounded or scaled.
fn compare_numbers(decoded: &[f64], reference: &[f64]) -> (u64, f64, f64) {
    let (mut peak, mut squares) = (0_f64, 0_f64);
    for (decoded, reference) in decoded.iter().zip(reference) {
        let error = (decoded - reference).abs();
        peak = peak.max(error);
        squares += error * error;
    }
    let samples = decoded.len() as u64;
    (samples, peak, squares / samples as f64)
}

fn compare(
    pictures: &[Picture],
    references: &[Option<Reference>],
) -> Result<Vec<ChannelErrors>, String> {
    let mut errors = Vec::new();
    for (at, picture) in pictures.iter().enumerate() {
        for (against, reference) in references.iter().enumerate() {
            let Some(reference) = reference else {
                continue;
            };
            let same_size = (picture.width, picture.height) == (reference.width, reference.height);
            let measured = match (&picture.samples, &reference.samples) {
                (Samples::Integers(decoded), Samples::Integers(expected))
                    if same_size && decoded.len() == expected.len() =>
                {
                    let integers = decoded.iter().zip(expected).map(|(decoded, expected)| {
                        let found = compare_samples(decoded, expected)?;
                        let peak = found.peak_error as f64;
                        Ok((found.samples, peak, found.mean_squared_error))
                    });
                    integers.collect::<Result<Vec<_>, String>>()?
                }
                (Samples::Numbers(decoded), Samples::Numbers(expected))
                    if same_size && decoded.len() == expected.len() =>
                {
                    let numbers = decoded.iter().zip(expected);
                    numbers
                        .map(|(one, other)| compare_numbers(one, other))
                        .collect()
                }
                _ if at == against => {
                    return Err(format!(
                        "picture {at} and its reference differ in size, channels or kind of sample"
                    ));
                }
                _ => continue,
            };
            errors.extend(measured.into_iter().enumerate().map(
                |(channel, (samples, peak_error, mean_squared_error))| ChannelErrors {
                    picture: at,
                    reference: against,
                    channel,
                    samples,
                    peak_error,
                    mean_squared_error,
                },
            ));
        }
    }
    Ok(errors)
}

/// Render every compositing layer of `file`, and measure layer `i` against
/// `references[i]`, when it is there. There must be one for each layer.
fn pictures(
    file: &JpxFile<'_>,
    references: &[Option<Vec<u8>>],
    max_threads: Option<usize>,
) -> Result<Outcome, Failure> {
    if file.layer_count() != references.len() {
        return Err(Failure::Other(format!(
            "the file has {} compositing layers, not one for each of {} references",
            file.layer_count(),
            references.len()
        )));
    }
    let options = DecodeOptions::default()
        .with_allow_best_effort_backend_decode(false)
        .with_max_quality_layers(None)
        .with_target_layout(ComponentLayout::Planar)
        .with_limits(comparison_limits(max_threads));
    let mut samples = 0_u64;
    let mut decoded = Vec::with_capacity(references.len());
    for layer in 0..references.len() {
        let picture = picture(file, layer, &options)?;
        samples = samples.saturating_add(match &picture.samples {
            Samples::Integers(channels) => channels.iter().map(Vec::len).sum::<usize>() as u64,
            Samples::Numbers(channels) => channels.iter().map(Vec::len).sum::<usize>() as u64,
        });
        if samples > MAX_COMPARISON_SAMPLES {
            return Err("the pictures exceed the worker's sample bound".into());
        }
        decoded.push(picture);
    }
    let references = references
        .iter()
        .map(|reference| reference.as_deref().map(tiff::parse).transpose())
        .collect::<Result<Vec<_>, _>>()?;
    let errors = compare(&decoded, &references)?;
    Ok(Outcome::Measured {
        pictures: decoded,
        references,
        errors,
    })
}

/// The rules that a file breaks, and what came of its pictures. None are known
/// of a file that is not read to its end.
fn measure(
    input: &[u8],
    references: &[Option<Vec<u8>>],
    max_threads: Option<usize>,
) -> (Vec<JpxDeparture>, Result<Outcome, String>) {
    let mut departures = Vec::new();
    let outcome = read_jpx(input, &JpxLimits::default())
        .map_err(Failure::from)
        .and_then(|file| {
            departures = file.departures().to_vec();
            pictures(&file, references, max_threads)
        });
    let outcome = match outcome {
        Ok(outcome) => Ok(outcome),
        Err(Failure::Codec(J2kError::Unsupported { feature, detail })) => {
            Ok(Outcome::Refused(feature, detail))
        }
        Err(Failure::Codec(error)) => Err(format!("decode failed: {error}")),
        Err(Failure::Other(error)) => Err(error),
    };
    (departures, outcome)
}

fn broken_rules(departures: &[JpxDeparture]) -> Vec<String> {
    departures
        .iter()
        .map(|departure| {
            format!(
                "departure={:?} clause={} offset={} leaves_doubt={}",
                departure.rule,
                departure.rule.clause(),
                departure.offset,
                departure.doubt.is_some()
            )
        })
        .collect()
}

fn records(outcome: &Outcome) -> Vec<String> {
    let mut lines = Vec::new();
    let Outcome::Measured {
        pictures,
        references,
        errors,
    } = outcome
    else {
        return lines;
    };
    for (index, picture) in pictures.iter().enumerate() {
        let (channels, pixel_format, source) = match &picture.samples {
            Samples::Integers(channels) => (channels.len(), "integer", "rendered-layer"),
            Samples::Numbers(channels) => (channels.len(), "half-float", "codestream-samples"),
        };
        lines.push(format!(
            "picture={index} codestream={} width={} height={} components={channels} bits_per_sample={} signed={} pixel_format={pixel_format} colour_space={} source={source}",
            picture.codestream,
            picture.width,
            picture.height,
            picture.bits_per_sample,
            picture.signed,
            picture.colour_space,
        ));
    }
    for (index, reference) in references.iter().enumerate() {
        let Some(reference) = reference else {
            continue;
        };
        let (sample_format, bits_per_sample) = match reference.samples {
            Samples::Integers(_) => ("unsigned-integer", 8),
            Samples::Numbers(_) => ("floating-point", 32),
        };
        lines.push(format!(
            "reference={index} width={} height={} sample_format={sample_format} bits_per_sample={bits_per_sample} extra_channel={} embedded_icc_profile={}",
            reference.width,
            reference.height,
            if reference.opaque_channel { "constant-opaque" } else { "none" },
            reference.icc_profile,
        ));
    }
    lines.extend(errors.iter().map(|errors| {
        format!(
            "errors_of={} against={} channel={} samples={} peak_error={:e} mean_squared_error={:e}",
            errors.picture,
            errors.reference,
            errors.channel,
            errors.samples,
            errors.peak_error,
            errors.mean_squared_error,
        )
    }));
    lines
}

/// Print a record for each broken rule. After them comes one for each picture,
/// reference and comparison, or the codec's refusal, or nothing on an error.
pub(super) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let arguments = parse_arguments(arguments)?;
    let input = read_bounded_scrubbed(&arguments.input, MAX_INPUT_BYTES, "input")?;
    let references = arguments
        .references
        .iter()
        .map(|path| {
            path.as_ref()
                .map(|path| read_bounded_scrubbed(path, MAX_REFERENCE_BYTES, "reference"))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (departures, outcome) = measure(&input, &references, arguments.max_threads);
    for line in broken_rules(&departures) {
        println!("{line}");
    }
    let outcome = outcome?;
    for line in records(&outcome) {
        println!("{line}");
    }
    match outcome {
        Outcome::Measured { .. } => Ok(()),
        Outcome::Refused(feature, detail) => report_refusal(feature, &detail),
    }
}

#[cfg(test)]
mod tests;
