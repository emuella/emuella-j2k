//! Rendered presentation of inputs that only the general Part 1 path decodes.
//!
//! A JP2 file's palette, component mapping and channel definitions (ISO/IEC
//! 15444-1:2024 I.5.3.4 to I.5.3.6) are applied to the image components the
//! general path reconstructs, at any precision the path admits, either sign
//! and any component count. A raw codestream carries no channel metadata, so
//! one component renders as greyscale and three as RGB, as on the
//! profile-scoped routes. Enumerated sYCC is converted to sRGB. See
//! docs/jp2-presentation.md for the contract.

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
    /// For enumerated sYCC, the format of the R, G and B channels that the
    /// first three outputs (Y, Cb and Cr) are converted to.
    sycc: Option<SampleFormat>,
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
            Plan::new(
                input,
                parsed,
                admission,
                outputs,
                color_model,
                None,
                options,
            )
            .map(Some)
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
                // Inspection found no rendering for the file. Where its
                // channels resolve but lie off the image grid, planning
                // names that refusal; otherwise the established refusal
                // stands.
                GeneralPart1Inspection::Unpresentable(admitted) => {
                    if resolve_jp2(input, &container, &admitted.0).is_err() {
                        return Ok(None);
                    }
                    Some(*admitted)
                }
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
            let (outputs, color_model, sycc) = resolve_jp2(input, &container, &parsed)?;
            Plan::new(
                bytes,
                parsed,
                admission,
                outputs,
                color_model,
                sycc,
                options,
            )
            .map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether inspection should classify a JP2 file as supported because the
/// general path renders it, returning the admission it resolved so that a
/// later decode reuses it. A file whose codestream the general path admits
/// but whose channels it does not render, including channels off the image
/// grid, is `Unpresentable`: component requests still decode it.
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
    let admitted = Box::new((parsed.clone(), admission));
    match resolve_jp2(input, container, parsed)
        .and_then(|(outputs, _, _)| check_grid(codestream_bytes, parsed, &outputs))
    {
        Ok(()) => GeneralPart1Inspection::Admitted(admitted),
        Err(J2kError::Unsupported { .. }) => GeneralPart1Inspection::Unpresentable(admitted),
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

/// The enumerated colourspaces of Part 1 (I.5.3.3, Table I.10).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Colourspace {
    Greyscale,
    SRgb,
    SYcc,
}

/// Resolve the rendered outputs, colour model and any sYCC output format of
/// a JP2 file. The container parser has already validated the boxes'
/// structure, their dependencies and the uniqueness rules of I.5.3.6, so
/// this only selects.
fn resolve_jp2(
    input: &[u8],
    container: &container::Container,
    parsed: &codestream::Codestream,
) -> Result<(Vec<Output>, ColorModel, Option<SampleFormat>)> {
    if container.codestreams.len() != 1 {
        return Err(unsupported_presentation(
            "general JP2 presentation requires exactly one codestream",
        ));
    }
    // The first colour specification governs (I.5.3.3); later ones are
    // ignored by a JP2 reader.
    let colourspace = match container.color_specification {
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::Enumerated,
            enumerated_color_space: Some(space),
            ..
        }) => match space {
            container::EnumeratedColorSpace::Greyscale => Colourspace::Greyscale,
            container::EnumeratedColorSpace::SRgb => Colourspace::SRgb,
            container::EnumeratedColorSpace::SYcc => Colourspace::SYcc,
            container::EnumeratedColorSpace::Unknown(_) => {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    "the first colour specification names a colourspace that Part 1 does not enumerate",
                ));
            }
        },
        Some(container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::RestrictedIccProfile,
            ..
        }) => {
            // Reading the profile's tags needs the ICC profile format
            // (ISO 15076-1), which Part 1 cites but does not reproduce.
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "rendering a restricted ICC colour specification is not implemented; request component mode",
            ));
        }
        _ => {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "general JP2 presentation renders enumerated greyscale, sRGB or sYCC; other colour specifications are not implemented",
            ));
        }
    };
    let colour_count = if colourspace == Colourspace::Greyscale {
        1
    } else {
        3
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
    // Every Part 1 enumerated colourspace carries unsigned channel values
    // only (I.5.3.3, Table I.10). The container already rejects signed
    // mapped or defined greyscale and sRGB colour and opacity channels; a
    // signed channel in any other position has no rendered meaning either.
    if outputs.iter().any(|output| output.format.signed) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "enumerated greyscale, sRGB and sYCC render unsigned channel values only; request component mode for signed components",
        ));
    }
    let sycc = if colourspace == Colourspace::SYcc {
        if color_model == ColorModel::RgbaPremultiplied {
            // Premultiplied luma and chroma have no defined conversion to
            // premultiplied sRGB.
            return Err(unsupported_presentation(
                "premultiplied opacity with sYCC colour is not implemented",
            ));
        }
        // The converted channels keep the finest of the luma and chroma
        // precisions.
        let bits = outputs[..3]
            .iter()
            .map(|output| output.format.bits_per_sample)
            .max()
            .ok_or_else(sample_size_overflow)?;
        Some(channel_format(bits, false)?)
    } else {
        None
    };
    Ok((outputs, color_model, sycc))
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

/// The format of each rendered channel: the stored format, except for the
/// R, G and B channels converted from sYCC.
fn rendered_formats(outputs: &[Output], sycc: Option<SampleFormat>) -> Vec<SampleFormat> {
    outputs
        .iter()
        .enumerate()
        .map(|(index, output)| match sycc {
            Some(format) if index < 3 => format,
            _ => output.format,
        })
        .collect()
}

/// Refuse rendered channels off the image grid: rendering applies no
/// resampling, so every channel's component is unit-sampled with zero or
/// absent registration.
fn check_grid(
    codestream: &[u8],
    parsed: &codestream::Codestream,
    outputs: &[Output],
) -> Result<()> {
    // Rendered channels share the image grid; no resampling is applied.
    for output in outputs {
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
    Ok(())
}

impl<'a> Plan<'a> {
    fn new(
        codestream: &'a [u8],
        parsed: codestream::Codestream,
        admission: codestream::GeneralPart1Admission,
        outputs: Vec<Output>,
        color_model: ColorModel,
        sycc: Option<SampleFormat>,
        options: &DecodeOptions,
    ) -> Result<Self> {
        check_grid(codestream, &parsed, &outputs)?;
        let formats = rendered_formats(&outputs, sycc);
        let first = *formats.first().ok_or_else(sample_size_overflow)?;
        if options.target_layout == ComponentLayout::Interleaved
            && formats.iter().any(|format| *format != first)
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
            sycc,
        })
    }

    /// Whether the rendered channels differ in sample format, which
    /// caller-owned targets cannot describe.
    pub(crate) fn has_mixed_formats(&self) -> bool {
        let formats = rendered_formats(&self.outputs, self.sycc);
        formats.iter().any(|format| *format != formats[0])
    }

    pub(crate) fn shape(&self, layout: ComponentLayout) -> DecodeShape {
        let count = self.outputs.len() as u16;
        let sample_format = rendered_formats(&self.outputs, self.sycc)[0];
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
        if let Some(format) = self.sycc {
            let [y, cb, cr, ..] = planes.as_mut_slice() else {
                return Err(sample_size_overflow());
            };
            let stored = [
                self.outputs[0].format,
                self.outputs[1].format,
                self.outputs[2].format,
            ];
            convert_sycc([y, cb, cr], stored, format)?;
        }
        let shape = self.shape(options.target_layout);
        let info = shape.image_info()?;
        let mut component_info = uniform_component_info(&info, false);
        for (descriptor, format) in component_info
            .iter_mut()
            .zip(rendered_formats(&self.outputs, self.sycc))
        {
            descriptor.sample_format = format;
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

/// Convert unsigned Y, Cb and Cr planes in place to R, G and B planes of
/// `format`.
///
/// Each channel value is first scaled to the 0 to 255 framework of the
/// colourspace (I.5.3.3, with `Lmin` 0 and `Lmax` 255 for sYCC in Table
/// I.10), so that 8-bit channels are used as stored. Chroma is centred on
/// 128 there, and the luma and chroma are combined with the coefficients of
/// the inverse irreversible component transform (G.3, Equations G-12 to
/// G-14), the same projection the bounded 4:2:0 sYCC route applies. Each
/// result is scaled to the output precision, rounded to the nearest
/// integer, halves upwards, and clipped to its range.
fn convert_sycc(
    planes: [&mut Vec<u8>; 3],
    stored: [SampleFormat; 3],
    format: SampleFormat,
) -> Result<()> {
    let bytes = stored.map(|format| format.bytes_per_sample());
    let pixels = planes[0].len() / bytes[0];
    if (0..3).any(|index| planes[index].len() != pixels * bytes[index]) {
        return Err(J2kError::InternalInvariant {
            message: "sYCC channel planes disagree in length".into(),
        });
    }
    let scale = stored.map(|format| 255.0 / maximum(format.bits_per_sample));
    let output_maximum = maximum(format.bits_per_sample);
    // Exactly one for eight-bit output, which then matches the bounded
    // 4:2:0 sYCC route sample for sample.
    let output_scale = output_maximum / 255.0;
    let output_bytes = format.bytes_per_sample();
    let mut rgb: [Vec<u8>; 3] = Default::default();
    for plane in &mut rgb {
        plane
            .try_reserve_exact(
                pixels
                    .checked_mul(output_bytes)
                    .ok_or_else(sample_size_overflow)?,
            )
            .map_err(|_| sample_size_overflow())?;
    }
    for pixel in 0..pixels {
        let value = |index: usize| {
            let sample = &planes[index][pixel * bytes[index]..(pixel + 1) * bytes[index]];
            native_value(sample, false) as f64 * scale[index]
        };
        let (y, cb, cr) = (value(0), value(1) - 128.0, value(2) - 128.0);
        let colours = [
            y + 1.402 * cr,
            y - 0.344_13 * cb - 0.714_14 * cr,
            y + 1.772 * cb,
        ];
        for (plane, colour) in rgb.iter_mut().zip(colours) {
            // Truncation floors the rounded value once it is positive.
            let rounded = colour * output_scale + 0.5;
            let clipped = if rounded < 1.0 {
                0
            } else if rounded >= output_maximum + 1.0 {
                output_maximum as u64
            } else {
                rounded as u64
            };
            plane.extend_from_slice(&clipped.to_le_bytes()[..output_bytes]);
        }
    }
    for (plane, converted) in planes.into_iter().zip(rgb) {
        *plane = converted;
    }
    Ok(())
}

/// The largest unsigned value of `bits` precision.
fn maximum(bits: u8) -> f64 {
    ((1_u64 << bits) - 1) as f64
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
    use super::{convert_sycc, palette_column};
    use crate::SampleFormat;
    use alloc::vec;
    use alloc::vec::Vec;

    #[test]
    fn eight_bit_sycc_matches_the_bounded_route() {
        // Every Y, Cb and Cr on a grid that includes both ends of the range
        // converts as the bounded 4:2:0 sYCC route projects it.
        let steps = (0..=255_u8).step_by(5).chain([1, 127, 128, 129, 254]);
        let values = steps.collect::<Vec<_>>();
        let (mut y, mut cb, mut cr) = (Vec::new(), Vec::new(), Vec::new());
        for &luma in &values {
            for &blue in &values {
                for &red in &values {
                    y.push(luma);
                    cb.push(blue);
                    cr.push(red);
                }
            }
        }
        let (luma, blue, red) = (y.clone(), cb.clone(), cr.clone());
        let format = SampleFormat::U8;
        convert_sycc([&mut y, &mut cb, &mut cr], [format; 3], format).unwrap();
        for index in 0..luma.len() {
            let luma = f64::from(luma[index]);
            let blue = f64::from(blue[index]) - 128.0;
            let red = f64::from(red[index]) - 128.0;
            assert_eq!(
                [y[index], cb[index], cr[index]],
                [
                    crate::round_and_clip_u8(luma + 1.402 * red),
                    crate::round_and_clip_u8(luma - 0.344_13 * blue - 0.714_14 * red),
                    crate::round_and_clip_u8(luma + 1.772 * blue),
                ]
            );
        }
    }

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
