//! Admission of the retired bounded JP2 presentation profile.
//!
//! The bounded `jp2-presentation` route (R1) rendered palette, component
//! mapping and channel definition files of one U8 Part 1 profile. It is
//! retired: the general presentation renders those files. Its admission
//! stays, because support classification, the rendered-projection gate's
//! refusal details and the rendered output-sample budget still follow it,
//! and the full decode hands its admitted requests to the general
//! presentation at its place in route order. See docs/jp2-presentation.md.

use crate::*;
use alloc::vec;

/// A request that the retired bounded JP2 presentation admitted.
pub(crate) struct Plan {
    /// Rendered channels: the colours, or four with an opacity channel.
    output_channels: u16,
}

fn declined(detail: &'static str) -> J2kError {
    unsupported(UnsupportedFeature::ContainerBox, detail)
}

fn invalid(detail: &'static str) -> J2kError {
    J2kError::InvalidInput {
        offset: None,
        message: detail.into(),
    }
}

pub(crate) fn payload<'a>(input: &'a [u8], record: &container::BoxRecord) -> Result<&'a [u8]> {
    input
        .get(
            record.data_offset
                ..record
                    .data_offset
                    .checked_add(record.data_len)
                    .ok_or_else(sample_size_overflow)?,
        )
        .ok_or_else(|| invalid("JP2 presentation box exceeds input"))
}

fn word(bytes: &[u8]) -> usize {
    usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))
}

/// Consume structurally validated metadata only. Native packet samples are not
/// examined during planning, so out-of-table indices can still fail at decode.
pub(crate) fn prepare(
    input: &[u8],
    container: &container::Container,
    primary: Option<(&[u8], &codestream::Codestream)>,
) -> Result<Option<Plan>> {
    if container.kind != container::ContainerKind::Jp2 {
        return Ok(None);
    }
    let Some(header) = container
        .boxes
        .iter()
        .find(|b| b.box_type == container::boxes::JP2_HEADER)
    else {
        return Ok(None);
    };
    let end = header
        .data_offset
        .checked_add(header.data_len)
        .ok_or_else(sample_size_overflow)?;
    let children = || {
        container
            .boxes
            .iter()
            .filter(|b| b.header_offset >= header.data_offset && b.header_offset < end)
    };
    let palette_box = children().find(|b| b.box_type == container::boxes::PALETTE);
    let mapping_box = children().find(|b| b.box_type == container::boxes::COMPONENT_MAPPING);
    let definition_box = children().find(|b| b.box_type == container::boxes::CHANNEL_DEFINITION);
    if palette_box.is_none() && mapping_box.is_none() && definition_box.is_none() {
        return Ok(None);
    }
    if container.codestreams.len() != 1 {
        return Err(declined(
            "mapped JP2 presentation requires exactly one codestream",
        ));
    }
    let colour_count = match container.color_specification {
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::Enumerated,
            enumerated_color_space: Some(container::EnumeratedColorSpace::Greyscale),
            ..
        }) => 1,
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::Enumerated,
            enumerated_color_space: Some(container::EnumeratedColorSpace::SRgb),
            ..
        }) => 3,
        _ => {
            return Err(declined(
                "mapped JP2 presentation requires enumerated greyscale or sRGB; ICC and other colourspaces are unsupported",
            ));
        }
    };
    if children()
        .filter(|b| b.box_type == container::boxes::COLOR_SPECIFICATION)
        .count()
        != 1
    {
        return Err(declined(
            "mapped JP2 presentation admits one colour description only; later descriptions never replace the first",
        ));
    }
    let formats = container
        .component_sample_formats()
        .ok_or_else(sample_size_overflow)?;
    let mut palette_formats = &[][..];
    if let Some(record) = palette_box {
        let bytes = payload(input, record)?;
        palette_formats = &bytes[3..3 + usize::from(bytes[2])];
    }
    let channels = if let Some(record) = mapping_box {
        if record.data_len / 4 > 4 {
            return Err(declined(
                "mapped JP2 presentation admits at most four logical channels",
            ));
        }
        payload(input, record)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|entry| {
                if entry[2] == 1 {
                    let value = palette_formats[usize::from(entry[3])];
                    container::ComponentSampleFormat {
                        bits_per_sample: (value & 127) + 1,
                        signed: value & 128 != 0,
                    }
                } else {
                    formats[word(entry)]
                }
            })
            .collect::<Vec<_>>()
    } else {
        if formats.len() > 4 {
            return Err(declined(
                "mapped JP2 presentation admits at most four logical channels",
            ));
        }
        formats
    };
    let mut colours = vec![None; colour_count];
    let mut alpha = None;
    if let Some(record) = definition_box {
        for entry in payload(input, record)?[2..].as_chunks::<6>().0.iter() {
            let channel = word(entry);
            match (word(&entry[2..]), word(&entry[4..])) {
                (0, association) => {
                    if channels[channel].signed {
                        return Err(invalid(
                            "mapped greyscale and sRGB colour channels require unsigned samples",
                        ));
                    }
                    colours[association - 1] = Some(channel);
                }
                (1, 0) => alpha = Some(channel),
                _ => {
                    return Err(declined(
                        "mapped JP2 presentation supports colour roles and one whole-image straight opacity channel only",
                    ));
                }
            }
        }
    } else {
        for (index, channel) in channels.iter().enumerate() {
            if channel.signed {
                return Err(invalid(
                    "mapped greyscale and sRGB colour channels require unsigned samples",
                ));
            }
            colours[index] = Some(index);
        }
    }
    if colours.contains(&None) {
        return Err(invalid(
            "mapped JP2 presentation is missing a required colour",
        ));
    }
    if channels
        .iter()
        .any(|channel| channel.signed || channel.bits_per_sample != 8)
        || palette_formats.iter().any(|format| *format != 7)
    {
        return Err(declined(
            "mapped JP2 presentation requires unsigned 8-bit channels and palette columns",
        ));
    }
    let (bytes, parsed) =
        primary.ok_or_else(|| declined("mapped JP2 presentation needs a Part 1 codestream"))?;
    if !native_planes::is_atomic_profile(bytes, parsed) {
        return Err(declined(
            "mapped JP2 presentation requires the bounded independent U8 zero-decomposition Part 1 profile",
        ));
    }
    let output_count = if alpha.is_some() { 4 } else { colour_count };
    // Expanded output is bounded separately from the native-index input. This
    // preflight runs before packet reconstruction or image-sample allocation.
    if u64::from(parsed.image_width()) * u64::from(parsed.image_height()) * output_count as u64
        > 16 * 1024 * 1024
    {
        return Err(declined(
            "mapped JP2 presentation exceeds 16 Mi expanded output samples",
        ));
    }
    Ok(Some(Plan {
        output_channels: output_count as u16,
    }))
}

pub(crate) fn for_request(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<Plan>> {
    if metadata.format != InputFormat::Jp2 || options.mode != DecodeMode::Rendered {
        return Ok(None);
    }
    let container = container::parse(input).map_err(map_container_error)?;
    let primary = container
        .primary_codestream(input)
        .map_err(map_container_error)?;
    let parsed = primary
        .map(codestream::parse)
        .transpose()
        .map_err(map_codestream_error)?;
    prepare(input, &container, primary.zip(parsed.as_ref()))
}

impl Plan {
    /// The number of rendered channels.
    pub(crate) fn output_channels(&self) -> u16 {
        self.output_channels
    }
}

/// Hand a rendered request that the retired bounded JP2 presentation
/// admitted to the general presentation, by refusing it as unsupported
/// before the kept admission predicates run, where that presentation ran.
/// Every caller of those predicates, the full decode and its shape, falls
/// back to the general presentation on such a refusal of a rendered request.
pub(crate) fn hand_off_to_general_presentation(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<()> {
    if for_request(input, metadata, options)?.is_some() {
        return Err(declined(
            "mapped JP2 presentation renders through the general presentation",
        ));
    }
    Ok(())
}
