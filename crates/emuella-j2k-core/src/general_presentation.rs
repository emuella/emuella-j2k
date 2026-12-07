//! Rendered presentation of inputs that only the general Part 1 path decodes.
//!
//! A JP2 file's palette, component mapping and channel definitions (ISO/IEC
//! 15444-1:2024 I.5.3.4 to I.5.3.6) are applied to the image components the
//! general path reconstructs, at any precision the path admits, either sign
//! and any component count. A raw codestream carries no channel metadata, so
//! one component renders as greyscale and three as RGB, as on the
//! profile-scoped routes. See docs/jp2-presentation.md for the contract.

use crate::*;
use alloc::vec;

/// One rendered output channel.
struct Output {
    /// Image component that supplies the samples or the palette indices.
    source: u16,
    /// Values of the palette column this channel takes, by palette entry, or
    /// `None` when the component is used directly.
    table: Option<Vec<i64>>,
    format: SampleFormat,
}

/// A resolved rendered request over a codestream the general path admits.
pub(crate) struct Plan<'a> {
    codestream: &'a [u8],
    parsed: codestream::Codestream,
    admission: codestream::GeneralPart1Admission,
    outputs: Vec<Output>,
    color_model: ColorModel,
}

fn unsupported_presentation(detail: &'static str) -> J2kError {
    unsupported(UnsupportedFeature::ContainerBox, detail)
}

/// Storage format of a rendered channel of `bits` precision: one byte up to
/// eight bits, otherwise little-endian whole bytes, as native output uses.
fn channel_format(bits: u8, signed: bool) -> Result<SampleFormat> {
    if bits > 32 {
        return Err(unsupported_presentation(
            "rendered palette columns above 32 bits are not implemented",
        ));
    }
    SampleFormat::with_byte_order(bits, signed, (bits > 8).then_some(SampleEndian::Little))
}

/// Resolve a rendered request that every established route refused, for a
/// JP2 file or raw codestream whose codestream the general Part 1 admission
/// accepts. Returns `None` when the general path does not apply, so the
/// established refusal stands.
pub(crate) fn for_request<'a>(
    input: &'a [u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: GeneralPart1Inspection,
) -> Result<Option<Plan<'a>>> {
    if options.mode != DecodeMode::Rendered {
        return Ok(None);
    }
    match metadata.format {
        InputFormat::J2kCodestream | InputFormat::Htj2kCodestream => {
            let Some((parsed, admission)) = general.into_admitted(input)? else {
                return Ok(None);
            };
            let count = parsed.siz.component_count();
            if !matches!(count, 1 | 3) {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    "a raw codestream renders as greyscale from one component or RGB from three; request component mode for other counts",
                ));
            }
            let outputs = (0..count)
                .map(|source| direct_output(&parsed, source))
                .collect::<Result<Vec<_>>>()?;
            let color_model = if count == 1 {
                ColorModel::Grayscale
            } else {
                ColorModel::Rgb
            };
            Plan::new(input, parsed, admission, outputs, color_model, options).map(Some)
        }
        InputFormat::Jp2 => {
            let container = container::parse(input).map_err(map_container_error)?;
            let Some(bytes) = container
                .primary_codestream(input)
                .map_err(map_container_error)?
            else {
                return Ok(None);
            };
            let admitted = match general {
                GeneralPart1Inspection::Admitted(admitted) => Some(*admitted),
                GeneralPart1Inspection::Refused => None,
                GeneralPart1Inspection::NotAttempted => {
                    let parsed = codestream::parse(bytes).map_err(map_codestream_error)?;
                    (parsed.kind == codestream::CodestreamKind::J2k)
                        .then(|| admit_general_part1_codestream(bytes, &parsed))
                        .flatten()
                        .map(|admission| (parsed, admission))
                }
            };
            let Some((parsed, admission)) = admitted else {
                return Ok(None);
            };
            let (outputs, color_model) = resolve_jp2(input, &container, &parsed)?;
            Plan::new(bytes, parsed, admission, outputs, color_model, options).map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether inspection should classify a JP2 file as supported because the
/// general path renders it, returning the admission it resolved so that a
/// later decode reuses it.
pub(crate) fn classify_jp2(
    input: &[u8],
    container: &container::Container,
    codestream_bytes: &[u8],
    parsed: &codestream::Codestream,
) -> GeneralPart1Inspection {
    if container.kind != container::ContainerKind::Jp2
        || parsed.kind != codestream::CodestreamKind::J2k
    {
        return GeneralPart1Inspection::NotAttempted;
    }
    let Some(admission) = admit_general_part1_codestream(codestream_bytes, parsed) else {
        return GeneralPart1Inspection::Refused;
    };
    match resolve_jp2(input, container, parsed) {
        Ok(_) => GeneralPart1Inspection::Admitted(Box::new((parsed.clone(), admission))),
        Err(J2kError::Unsupported { .. }) => GeneralPart1Inspection::Refused,
        // Classification reports no new errors; a decode resolves the
        // presentation again and fails closed there.
        Err(_) => GeneralPart1Inspection::NotAttempted,
    }
}

fn direct_output(parsed: &codestream::Codestream, source: u16) -> Result<Output> {
    let component = parsed
        .siz
        .components
        .get(usize::from(source))
        .ok_or_else(sample_size_overflow)?;
    Ok(Output {
        source,
        table: None,
        format: channel_format(component.bits_per_sample, component.signed)?,
    })
}

/// A channel of the JP2 file: an image component used directly or through
/// one palette column (I.5.3.5).
#[derive(Clone, Copy)]
struct Channel {
    source: u16,
    column: Option<usize>,
}

/// Resolve the rendered outputs and colour model of a JP2 file. The
/// container parser has already validated the boxes' structure, their
/// dependencies and the uniqueness rules of I.5.3.6, so this only selects.
fn resolve_jp2(
    input: &[u8],
    container: &container::Container,
    parsed: &codestream::Codestream,
) -> Result<(Vec<Output>, ColorModel)> {
    if container.codestreams.len() != 1 {
        return Err(unsupported_presentation(
            "general JP2 presentation requires exactly one codestream",
        ));
    }
    // The first colour specification governs (I.5.3.3); later ones are
    // ignored by a JP2 reader.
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
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "general JP2 presentation renders enumerated greyscale or sRGB; other colour specifications are not implemented",
            ));
        }
    };
    let header = container
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)
        .ok_or_else(sample_size_overflow)?;
    let end = header
        .data_offset
        .checked_add(header.data_len)
        .ok_or_else(sample_size_overflow)?;
    let child = |box_type| {
        container.boxes.iter().find(|record| {
            record.box_type == box_type
                && record.header_offset >= header.data_offset
                && record.header_offset < end
        })
    };

    let palette = child(container::boxes::PALETTE)
        .map(|record| jp2_presentation::payload(input, record))
        .transpose()?;
    let channels = match child(container::boxes::COMPONENT_MAPPING) {
        Some(record) => jp2_presentation::payload(input, record)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|entry| Channel {
                source: u16::from_be_bytes([entry[0], entry[1]]),
                column: (entry[2] == 1).then_some(usize::from(entry[3])),
            })
            .collect::<Vec<_>>(),
        None => (0..parsed.siz.component_count())
            .map(|source| Channel {
                source,
                column: None,
            })
            .collect(),
    };

    let mut colours = vec![None; colour_count];
    // Opacity as (channel, premultiplied) for the whole image (association
    // zero) and for each colour.
    let mut whole_opacity = None;
    let mut colour_opacity = vec![None; colour_count];
    if let Some(record) = child(container::boxes::CHANNEL_DEFINITION) {
        for entry in jp2_presentation::payload(input, record)?[2..]
            .as_chunks::<6>()
            .0
        {
            let channel = usize::from(u16::from_be_bytes([entry[0], entry[1]]));
            let kind = u16::from_be_bytes([entry[2], entry[3]]);
            let association = usize::from(u16::from_be_bytes([entry[4], entry[5]]));
            match (kind, association) {
                (0, _) => colours[association - 1] = Some(channel),
                (1 | 2, 0) => whole_opacity = Some((channel, kind == 2)),
                (1 | 2, 0xffff) => {
                    return Err(unsupported_presentation(
                        "opacity that is associated with no colour has no rendered meaning",
                    ));
                }
                (1 | 2, _) => colour_opacity[association - 1] = Some((channel, kind == 2)),
                // A channel of unspecified type is auxiliary data that the
                // rendered image does not include; component mode returns it.
                _ => {}
            }
        }
    } else {
        // Without a definition box every channel is a colour, in order.
        for (index, colour) in colours.iter_mut().enumerate() {
            *colour = Some(index);
        }
    }
    let colours = colours
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| J2kError::InvalidInput {
            offset: None,
            message: "JP2 channel definitions do not describe every colour".into(),
        })?;
    // One opacity channel that every colour shares is the whole-image
    // opacity; per-colour opacity that differs between colours has no RGBA
    // representation.
    let opacity = match (whole_opacity, colour_opacity.iter().any(Option::is_some)) {
        (whole, false) => whole,
        (whole, true) => {
            let shared = colour_opacity[0];
            if colour_opacity.iter().any(|opacity| *opacity != shared)
                || whole.is_some_and(|whole| Some(whole) != shared)
            {
                return Err(unsupported_presentation(
                    "colour-specific opacity that differs between colours is not implemented",
                ));
            }
            shared
        }
    };

    let mut order = colours;
    let color_model = match opacity {
        None if order.len() == 1 => ColorModel::Grayscale,
        None => ColorModel::Rgb,
        Some((channel, premultiplied)) => {
            // Greyscale with opacity repeats grey into R, G and B, as the
            // bounded presentation route does.
            if order.len() == 1 {
                order.resize(3, order[0]);
            }
            order.push(channel);
            if premultiplied {
                ColorModel::RgbaPremultiplied
            } else {
                ColorModel::Rgba
            }
        }
    };
    let outputs = order
        .into_iter()
        .map(|channel| jp2_output(parsed, channels[channel], palette))
        .collect::<Result<Vec<_>>>()?;
    // Enumerated greyscale and sRGB carry unsigned channel values only
    // (I.5.3.3, Table I.10). The container already rejects signed mapped or
    // defined colour and opacity channels; a signed component used directly
    // without those boxes has no rendered meaning either.
    if outputs.iter().any(|output| output.format.signed) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "enumerated greyscale and sRGB render unsigned channel values only; request component mode for signed components",
        ));
    }
    Ok((outputs, color_model))
}

fn jp2_output(
    parsed: &codestream::Codestream,
    channel: Channel,
    palette: Option<&[u8]>,
) -> Result<Output> {
    let Some(column) = channel.column else {
        return direct_output(parsed, channel.source);
    };
    let palette = palette.ok_or_else(sample_size_overflow)?;
    let (bits, signed, table) = palette_column(palette, column);
    Ok(Output {
        source: channel.source,
        table: Some(table),
        format: channel_format(bits, signed)?,
    })
}

/// The precision, sign and values of one column of a palette box payload
/// that the container parser has validated.
fn palette_column(palette: &[u8], column: usize) -> (u8, bool, Vec<i64>) {
    let entries = usize::from(u16::from_be_bytes([palette[0], palette[1]]));
    let columns = usize::from(palette[2]);
    let precisions = &palette[3..3 + columns];
    let widths = precisions
        .iter()
        .map(|precision| usize::from((precision & 0x7f) + 1).div_ceil(8))
        .collect::<Vec<_>>();
    let row_bytes = widths.iter().sum::<usize>();
    let offset = widths[..column].iter().sum::<usize>();
    let bits = (precisions[column] & 0x7f) + 1;
    let signed = precisions[column] & 0x80 != 0;
    let values = &palette[3 + columns..];
    // Each value is big-endian in whole bytes with the value in the low
    // `bits` bits (I.5.3.4); the parser rejected nonzero padding.
    let table = (0..entries)
        .map(|entry| {
            let start = entry * row_bytes + offset;
            let raw = values[start..start + widths[column]]
                .iter()
                .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
            if signed && raw >> (bits - 1) & 1 == 1 {
                raw as i64 - (1_i64 << bits)
            } else {
                raw as i64
            }
        })
        .collect();
    (bits, signed, table)
}

impl<'a> Plan<'a> {
    fn new(
        codestream: &'a [u8],
        parsed: codestream::Codestream,
        admission: codestream::GeneralPart1Admission,
        outputs: Vec<Output>,
        color_model: ColorModel,
        options: &DecodeOptions,
    ) -> Result<Self> {
        // Rendered channels share the image grid; no resampling is applied.
        for output in &outputs {
            let component = parsed
                .siz
                .components
                .get(usize::from(output.source))
                .ok_or_else(sample_size_overflow)?;
            if (
                component.horizontal_separation,
                component.vertical_separation,
            ) != (1, 1)
            {
                return Err(unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "rendered output does not resample subsampled components; request planar component mode",
                ));
            }
        }
        // Component registration (A.9.1) places components between grid
        // points for rendering; only its zero offsets need no resampling.
        let registered = parsed
            .markers
            .iter()
            .filter(|segment| segment.marker == codestream::Marker::Crg)
            .any(|segment| {
                segment
                    .data_offset
                    .checked_add(segment.data_len)
                    .and_then(|end| codestream.get(segment.data_offset..end))
                    .is_none_or(|offsets| offsets.iter().any(|byte| *byte != 0))
            });
        if registered {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "rendered output does not apply nonzero component registration; request component mode",
            ));
        }
        let first = outputs.first().ok_or_else(sample_size_overflow)?.format;
        if options.target_layout == ComponentLayout::Interleaved
            && outputs.iter().any(|output| output.format != first)
        {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "interleaved rendered output requires one sample format across its channels; use planar output",
            ));
        }
        // Every rendered channel is a plane on the image grid; the decoded
        // components it draws on never outnumber the channels.
        let samples = u64::from(parsed.image_width())
            * u64::from(parsed.image_height())
            * outputs.len() as u64;
        options.limits.lowered_max_output_samples()?;
        check_output_sample_limit(Some(samples), options.limits.max_output_samples)?;
        Ok(Self {
            codestream,
            parsed,
            admission,
            outputs,
            color_model,
        })
    }

    /// Whether the rendered channels differ in sample format, which
    /// caller-owned targets cannot describe.
    pub(crate) fn has_mixed_formats(&self) -> bool {
        self.outputs
            .iter()
            .any(|output| output.format != self.outputs[0].format)
    }

    pub(crate) fn shape(&self, layout: ComponentLayout) -> DecodeShape {
        let count = self.outputs.len() as u16;
        let sample_format = self.outputs[0].format;
        DecodeShape {
            width: self.parsed.image_width(),
            height: self.parsed.image_height(),
            codestream_components: self.parsed.siz.component_count(),
            colour_channels: count,
            output_components: count,
            sample_format,
            layout,
            byte_order: sample_format.byte_order,
            color_model: self.color_model,
            mode: DecodeMode::Rendered,
        }
    }

    pub(crate) fn decode(self, options: &DecodeOptions) -> Result<Image> {
        let mut sources = self
            .outputs
            .iter()
            .map(|output| output.source)
            .collect::<Vec<_>>();
        sources.sort_unstable();
        sources.dedup();
        let decoded = codestream::decode_general_part1_planned(
            self.codestream,
            &self.parsed,
            &self.admission,
            Some(&sources),
            None,
        )
        .map_err(map_codestream_error)?;
        let width = self.parsed.image_width();
        let height = self.parsed.image_height();
        let pixels = usize::try_from(u64::from(width) * u64::from(height))
            .map_err(|_| sample_size_overflow())?;
        if decoded.components.len() != sources.len() {
            return Err(J2kError::InternalInvariant {
                message: "general rendered reconstruction returned an unexpected component count"
                    .into(),
            });
        }
        let mut planes = Vec::with_capacity(self.outputs.len());
        for output in &self.outputs {
            let position = sources
                .binary_search(&output.source)
                .map_err(|_| sample_size_overflow())?;
            let native = &decoded.components[position].samples;
            let component = &self.parsed.siz.components[usize::from(output.source)];
            let native_bytes = usize::from(component.bits_per_sample).div_ceil(8);
            if native.len() != pixels * native_bytes {
                return Err(J2kError::InternalInvariant {
                    message: "general rendered reconstruction disagrees with the image grid".into(),
                });
            }
            let bytes = output.format.bytes_per_sample();
            let mut plane = Vec::new();
            plane
                .try_reserve_exact(pixels.checked_mul(bytes).ok_or_else(sample_size_overflow)?)
                .map_err(|_| sample_size_overflow())?;
            match &output.table {
                None => plane.extend_from_slice(native),
                Some(table) => {
                    for sample in native.chunks_exact(native_bytes) {
                        let index = native_value(sample, component.signed);
                        let value = usize::try_from(index)
                            .ok()
                            .and_then(|index| table.get(index))
                            .ok_or_else(|| {
                                unsupported_presentation(
                                    "palette index is outside the table; rendered sample is indeterminate (no clamping or substitution)",
                                )
                            })?;
                        plane.extend_from_slice(&value.to_le_bytes()[..bytes]);
                    }
                }
            }
            planes.push(plane);
        }
        let shape = self.shape(options.target_layout);
        let info = shape.image_info()?;
        let mut component_info = uniform_component_info(&info, false);
        for (descriptor, output) in component_info.iter_mut().zip(&self.outputs) {
            descriptor.sample_format = output.format;
        }
        let data = match options.target_layout {
            ComponentLayout::Planar => ImageData::Planes(planes),
            ComponentLayout::Interleaved => ImageData::Interleaved(interleave_planes(
                &planes,
                width,
                height,
                info.sample_format,
            )?),
        };
        Ok(Image {
            info,
            component_info,
            data,
        })
    }
}

/// A native sample stored little-endian and sign-extended to its storage
/// width.
fn native_value(sample: &[u8], signed: bool) -> i64 {
    let raw = sample
        .iter()
        .rev()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
    let bits = sample.len() * 8;
    if signed && raw >> (bits - 1) & 1 == 1 {
        raw as i64 - (1_i64 << bits)
    } else {
        raw as i64
    }
}

#[cfg(test)]
mod tests {
    use super::palette_column;
    use alloc::vec;

    #[test]
    fn palette_columns_decode_big_endian_values_in_their_sign() {
        // Two entries over columns of 1 bit unsigned, 7 bits signed, 12 bits
        // signed and 32 bits signed: whole bytes per value, the value in the
        // low bits and the precision byte's high bit for sign (I.5.3.4).
        let palette = [
            0, 2, 4, 0x00, 0x86, 0x8b, 0x9f, //
            0x01, 0x40, 0x08, 0x00, 0x80, 0x00, 0x00, 0x00, //
            0x00, 0x3f, 0x07, 0xff, 0x7f, 0xff, 0xff, 0xff,
        ];
        assert_eq!(palette_column(&palette, 0), (1, false, vec![1, 0]));
        assert_eq!(palette_column(&palette, 1), (7, true, vec![-64, 63]));
        assert_eq!(palette_column(&palette, 2), (12, true, vec![-2048, 2047]));
        assert_eq!(
            palette_column(&palette, 3),
            (32, true, vec![i64::from(i32::MIN), i64::from(i32::MAX)])
        );
    }
}
