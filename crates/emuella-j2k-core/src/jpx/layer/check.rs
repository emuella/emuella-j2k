//! What a compositing layer is that a file to be written describes, and
//! whether it can be.

use super::channels::{Channel, Numbers, Used, entries, key_values, layer_channels, meaning};
use super::{Member, disagreement, invalid, members};
use crate::file_writer::icc_admission;
use crate::jpx::map_error;
use crate::*;
use alloc::format;

/// The size of a layer on its own grid, and whether it needs more than its
/// samples as they are.
pub(in crate::jpx) struct Shape {
    /// The points across.
    pub(in crate::jpx) width: u64,
    /// The points down.
    pub(in crate::jpx) height: u64,
}

/// Check `layer` of `file`, whose codestreams are `codestreams`, for what the
/// text requires of the numbers and kinds of its codestreams, channels and
/// colours.
///
/// # Errors
/// [`J2kError::InvalidInput`] or [`J2kError::InvalidParameter`] for a layer
/// that breaks a rule. What the text admits is no error, whether or not it is
/// rendered here.
pub(in crate::jpx) fn check_layer(
    file: &JpxFile<'_>,
    layer: usize,
    codestreams: &[&[u8]],
) -> Result<Shape> {
    let sources = container::jpx::layer_codestreams(file, layer).map_err(map_error)?;
    let mut numbers = sources.clone();
    numbers.sort_unstable();
    numbers.dedup();
    let bytes = numbers
        .iter()
        .map(|&number| codestreams.get(number).map(|bytes| Cow::Borrowed(*bytes)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| invalid("a layer is of a codestream that the file does not have"))?;
    let members = members(&sources, file.registration(layer), &numbers, &bytes)?;
    let channels = layer_channels(file, &members)?;

    let mut most = Some(0);
    for one in file.color_specifications(layer) {
        let Some(count) = colours(&one.method)? else {
            // Only who defined the colourspace knows.
            most = None;
            continue;
        };
        most = most.map(|most: usize| most.max(count));
        let meaning = meaning(file, layer, &channels, count, &mut Used::default());
        match meaning.map(|_| ()) {
            // What is only not rendered is for the reader.
            Ok(()) | Err(J2kError::Unsupported { .. }) => {}
            Err(other) => return Err(other),
        }
    }
    check_channels(file, layer, &channels, most)?;
    let extent = |axis: fn(&Member) -> u64| members.iter().map(axis).min();
    let width = extent(|member| member.across.extent()).ok_or_else(disagreement)?;
    let height = extent(|member| member.down.extent()).ok_or_else(disagreement)?;
    Ok(Shape { width, height })
}

/// The number of colours that `method` describes, or `None` when the text does
/// not say.
fn colours(method: &JpxColorMethod<'_>) -> Result<Option<usize>> {
    Ok(Some(match method {
        // Table M.24 and Part 1, Table I.10 (pages 195 to 197).
        JpxColorMethod::Enumerated { space, .. } => match space {
            0 | 15 | 17 | 26 => 1,
            1 | 3 | 4 | 9 | 11 | 14 | 16 | 18..=25 => 3,
            12 | 13 => 4,
            _ => {
                return Err(invalid(format!(
                    "enumerated colourspace {space} is not one that ISO/IEC 15444-2 lists"
                )));
            }
        },
        JpxColorMethod::RestrictedIcc(profile) => icc_admission::restricted(profile)?.count,
        JpxColorMethod::AnyIcc(profile) => icc_admission::any(profile)?.count,
        _ => return Ok(None),
    }))
}

/// Check what is said of `channels`, of which at most `colours` are of colours
/// of their own.
fn check_channels(
    file: &JpxFile<'_>,
    layer: usize,
    channels: &[Channel<'_>],
    colours: Option<usize>,
) -> Result<()> {
    // Part 1, Table I.16.
    let opacity = |number: usize| match channels.get(number) {
        Some(channel) if channel.format.signed => {
            Err(invalid("the samples of an opacity channel are unsigned"))
        }
        Some(_) => Ok(()),
        None => Err(invalid(
            "a channel definition is of a channel that the layer does not have",
        )),
    };
    match file.opacity(layer) {
        Some(JpxOpacity::ChromaKey {
            channels: count,
            values,
        }) => {
            key_values(channels, *count, values)?;
        }
        Some(_) => opacity(channels.len().saturating_sub(1))?,
        None => {}
    }
    for one in file.channel_definitions(layer).unwrap_or_default() {
        let channel = usize::from(one.channel);
        if channel >= channels.len() || matches!(one.kind, 1 | 2) {
            opacity(channel)?;
        }
        let association = usize::from(one.association);
        if one.association != u16::MAX && colours.is_some_and(|colours| association > colours) {
            return Err(invalid(
                "a channel is of a colour that the layer's colourspaces do not have",
            ));
        }
    }
    // M.11.7.8 (page 206).
    if let Some(formats) = file.pixel_formats(layer) {
        let mut numbers: Vec<_> = formats.iter().map(|one| usize::from(one.channel)).collect();
        numbers.sort_unstable();
        if !numbers.into_iter().eq(0..channels.len()) {
            return Err(invalid(
                "a Pixel Format box has one entry for each channel of the layer",
            ));
        }
    }
    let entries = entries(file, layer, channels)?;
    let numbers = Numbers::new(file.pixel_formats(layer), channels, &entries)?;
    numbers.check(&entries)?;
    // Table M.25 (page 196).
    let two_levels = |color: &JpxColorSpecification<'_>| {
        matches!(
            color.method,
            JpxColorMethod::Enumerated { space: 0 | 15, .. }
        )
    };
    let one_bit = |channel: usize| {
        let format = channels[channel].format;
        numbers.is_integer(channel) && !format.signed && format.bits_per_sample == 1
    };
    let mut colours = entries.iter().filter(|entry| entry.is_colour());
    if file.color_specifications(layer).iter().any(two_levels)
        && !colours.all(|entry| one_bit(entry.channel))
    {
        return Err(invalid(
            "a bi-level layer has samples that are not unsigned integers of one bit",
        ));
    }
    Ok(())
}
