//! What the compositing layers of a file to be written are.

use super::codestream::Coded;
use super::refuse;
use crate::jpx::layer::check::{Shape, check_layer};
use crate::*;
use alloc::collections::BTreeMap;
use container::jpx::write::CodestreamHeaders;

/// Check the layers of `file`, the outline of a file with `codestreams`, and
/// give those that differ. In a file with registrations, a repetition of an
/// extension that has no codestreams of its own is as the first one.
pub(super) fn check(
    file: &JpxFile<'_>,
    codestreams: &[&JpxCodestreamSource<'_>],
    contents: &JpxContents<'_>,
) -> Result<BTreeMap<usize, Shape>> {
    // M.11.23 (page 225). The reader has the rule for a file with registrations.
    let registered = file.registration(0).is_some();
    if !registered && file.layers > file.top_level_codestreams {
        return refuse(
            "codestream_groups",
            "without registrations, each layer that no extension has needs a codestream that is \
             in no group",
        );
    }
    let bytes: Vec<&[u8]> = codestreams.iter().map(|source| &*source.bytes).collect();
    let extended = file.extensions.iter().flat_map(|extension| {
        // Without registrations, each layer is of the codestream of its number.
        let repetitions = if registered && extension.codestream_headers.is_empty() {
            1
        } else {
            extension.repetitions as usize
        };
        extension.first_layer..extension.first_layer + repetitions * extension.layer_headers.len()
    });
    let mut layers = BTreeMap::new();
    for layer in (0..file.layers).chain(extended) {
        layers.insert(layer, check_layer(file, layer, &bytes)?);
    }

    if contents.composition.is_none()
        && contents
            .extensions
            .iter()
            .any(|extension| extension.start.is_some())
    {
        return refuse(
            "extensions",
            "an extension has instructions only in a file with a Composition box",
        );
    }
    Ok(layers)
}

/// Check that any reader of the baseline can show the first layer, and give
/// whether it needs to decode no more than ISO/IEC 15444-15: M.9.2 (pages 175
/// to 177). What the reader calls a departure is left to it.
pub(super) fn check_baseline(
    file: &JpxFile<'_>,
    contents: &JpxContents<'_>,
    headers: &CodestreamHeaders<'_>,
    coded: &[Coded],
) -> Result<bool> {
    let parameter = "baseline";
    if container::jpx::layer_codestreams(file, 0).map_err(crate::jpx::map_error)? != [0] {
        return refuse(
            parameter,
            "the first layer of a baseline file is of its first codestream alone",
        );
    }
    // M.9.2.3 (page 176). The array-based irreversible decorrelation that the
    // baseline also has cannot be told from what it does not have.
    let first = &coded[0];
    if first.part2 && !first.features.contains(&72) {
        return refuse(
            parameter,
            "the first codestream of a baseline file is of ISO/IEC 15444-1, or has a nonlinear \
             point transformation as its one extension",
        );
    }
    let only = match first.high_throughput {
        None => false,
        Some(codestream::Part15CodeBlockMode::HtOnly) => true,
        Some(_) => {
            return refuse(
                parameter,
                "the first codestream of a baseline file has high-throughput code-blocks only, \
                 or none",
            );
        }
    };
    // M.9.2.4 (page 176).
    let baseline = |color: &JpxColorSpecification<'_>| match color.method {
        JpxColorMethod::Enumerated { space, .. } => {
            matches!(space, 14 | 16..=21 | 24)
        }
        JpxColorMethod::RestrictedIcc(_) | JpxColorMethod::AnyIcc(_) => true,
        _ => false,
    };
    let colors = file.color_specifications(0);
    if !colors.iter().any(baseline) || colors.iter().all(|color| color.approximation > 3) {
        return refuse(
            parameter,
            "the first layer of a baseline file has a colour that the baseline lists, and one \
             that is approximated reasonably at worst",
        );
    }
    // M.9.2.7 (page 177).
    let codestream = headers.own.first();
    let layer = contents.layer_headers.first();
    if headers.default.image.is_none()
        || codestream.is_some_and(|own| {
            own.image.is_some() || own.palette.is_some() || own.component_mapping.is_some()
        })
        || layer.is_some_and(|own| {
            own.color_specifications.is_some()
                || own.channel_definitions.is_some()
                || own.resolution.is_some()
                || own.pixel_formats.is_some()
        })
    {
        return refuse(
            parameter,
            "the JP2 Header box of a baseline file describes its first codestream and layer, and \
             not their own headers",
        );
    }
    // M.9.2.8 and M.9.2.9 (page 177): what is not of the baseline does not
    // change what its reader shows.
    let integer = |one: &JpxPixelFormat| one.format == JpxChannelFormat::Integer;
    if !file
        .pixel_formats(0)
        .unwrap_or_default()
        .iter()
        .all(integer)
        || matches!(file.opacity(0), Some(JpxOpacity::ChromaKey { .. }))
    {
        return refuse(
            parameter,
            "the first layer of a baseline file has samples that are integers, and no chroma key",
        );
    }
    Ok(only)
}
